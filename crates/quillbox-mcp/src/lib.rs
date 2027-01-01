//! Quillbox MCP 服务器（stdio）——把「知识检索 / 收编 / 守卫」暴露给智能体。
//!
//! 只实现工具面：`initialize`、`ping`、`tools/list`、`tools/call`。
//! 传输遵循 MCP stdio 约定：一行一条 JSON-RPC 消息；stdout 只输出协议消息。
//!
//! 安全边界与 CLI / 桌面端完全一致：
//! - 所有写操作都落在 `.quillbox/` 内（写文档只写受管目录，收编只移动根目录游离产物）；
//! - 清理只暴露预演（`quillbox_gc_preview`）；真正删除必须由 `qb gc --yes` 或桌面端二次确认；
//! - 收编保留已声明的 kind / status，不覆盖。

use std::path::{Path, PathBuf};

use quillbox_core::index::{Filter, Index, SearchOptions};
use quillbox_core::{audit, doctor, handoff, hookcheck, privacy};
use quillbox_core::context as ctx_pack;
use quillbox_core::lint;
use quillbox_core::meta_io;
use quillbox_core::model::Status;
use quillbox_core::project::{sanitize_filename, slugify};
use quillbox_core::{adopt, diskledger, guard, index, lifecycle, proposals, scan, trash, Entry, Project};
use serde_json::{json, Value};

pub mod offload;
pub mod schema;

pub const SERVER_NAME: &str = "quillbox";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PROTOCOL: &str = "2025-06-18";

/// 待复核队列（MCP `full` 档与桌面端共用的单一数据源，保证 JSON 形状完全一致）：
/// 过期 TTL、上游源 hash 已变更、外部隔离未放行、永不注入标记、长期草稿。
pub fn review_queue_value(
    p: &Project,
    idx: &Index,
    filter: Option<&str>,
) -> quillbox_core::Result<Value> {
    let entries = idx.all()?;
    let mut items = Vec::new();
    let (mut c_exp, mut c_stale, mut c_quar, mut c_never, mut c_draft) = (0usize, 0, 0, 0, 0);
    for e in &entries {
        let m = &e.meta;
        let expired = e.is_expired();
        let fresh = if m.source_path.trim().is_empty() {
            None
        } else {
            Some(meta_io::source_freshness(&p.root, m))
        };
        let stale_source = fresh.as_ref().is_some_and(|s| s.has_source && !s.fresh);
        let quarantine = m.quarantine;
        let never_inject = m.never_inject;
        let long_draft = m.status == Status::Draft && index::age_days(&m.updated) >= 14;

        if expired {
            c_exp += 1;
        }
        if stale_source {
            c_stale += 1;
        }
        if quarantine {
            c_quar += 1;
        }
        if never_inject {
            c_never += 1;
        }
        if long_draft {
            c_draft += 1;
        }

        let mut flags: Vec<String> = Vec::new();
        let mut reasons: Vec<String> = Vec::new();
        if stale_source {
            flags.push("stale_source".into());
            reasons.push(
                fresh
                    .as_ref()
                    .map(|s| format!("源文件异常：{}", s.reason))
                    .unwrap_or_else(|| "上游源文件已变更".into()),
            );
        }
        if quarantine {
            flags.push("quarantine".into());
            reasons.push("外部来源导入，仍在隔离区待人工放行".into());
        }
        if expired {
            flags.push("expired".into());
            reasons.push(format!(
                "TTL 已超期 {} 天，待人工核对续期或归档",
                e.days_left.unwrap_or(0).abs()
            ));
        }
        if long_draft {
            flags.push("long_draft".into());
            reasons.push("草稿超过 14 天未激活".into());
        }
        if never_inject {
            flags.push("never_inject".into());
            reasons.push("已标记「永不注入」（不进入检索/上下文包）".into());
        }
        if flags.is_empty() {
            continue;
        }
        items.push(json!({
            "id": m.id,
            "rel_path": e.rel_path,
            "title": e.title,
            "kind": m.kind_key(),
            "status": m.status.as_str(),
            "updated": m.updated,
            "days_left": e.days_left,
            "reasons": reasons,
            "flags": flags,
            "source_path": m.source_path,
            "quarantine": quarantine,
            "never_inject": never_inject,
            "source_hash": m.source_hash,
            "verified_at": m.verified_at,
        }));
    }

    let prio = |v: &Value| -> u8 {
        let f = v.get("flags").and_then(Value::as_array).cloned().unwrap_or_default();
        if f.iter().any(|x| x == "stale_source" || x == "quarantine") {
            0
        } else if f.iter().any(|x| x == "expired") {
            1
        } else if f.iter().any(|x| x == "long_draft") {
            2
        } else {
            3
        }
    };
    items.sort_by(|a, b| {
        prio(a).cmp(&prio(b)).then_with(|| {
            a["rel_path"]
                .as_str()
                .unwrap_or("")
                .cmp(b["rel_path"].as_str().unwrap_or(""))
        })
    });
    let filtered: Vec<Value> = match filter.map(str::trim) {
        None | Some("") | Some("all") => items,
        Some(f) => items
            .into_iter()
            .filter(|v| {
                v.get("flags")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| arr.iter().any(|x| x.as_str() == Some(f)))
            })
            .collect(),
    };
    Ok(json!({
        "items": filtered,
        "total": filtered.len(),
        "counts": {
            "expired": c_exp,
            "stale_source": c_stale,
            "quarantine": c_quar,
            "never_inject": c_never,
            "long_draft": c_draft
        }
    }))
}

/// 规范化 profile：未知值安全回退为 `"core"`。
pub fn normalize_profile(profile: &str) -> &'static str {
    match profile.trim() {
        "readonly" => "readonly",
        "full" => "full",
        _ => "core",
    }
}

fn mcp_self_stats() -> Value {
    json!({
        "profiles": {
            "core": schema::schema_stats("core"),
            "readonly": schema::schema_stats("readonly"),
            "full": schema::schema_stats("full"),
        }
    })
}

pub struct Server {
    root: Option<PathBuf>,
    profile: String,
    max_return_tokens: usize,
}

impl Server {
    /// `explicit` 为 None 时从当前目录向上发现 `.quillbox`。
    pub fn discover(explicit: Option<&Path>) -> Server {
        let start = explicit
            .map(|p| p.to_path_buf())
            .or_else(|| std::env::current_dir().ok());
        let root = start.as_deref().and_then(|s| {
            if s.is_file() {
                s.parent().and_then(Project::discover)
            } else {
                Project::discover(s)
            }
        });
        if let Some(r) = &root {
            offload::sweep_offload_cache_once(r);
        }
        Server {
            root,
            profile: "core".to_string(),
            max_return_tokens: 8000,
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Server {
        let root = root.into();
        offload::sweep_offload_cache_once(&root);
        Server {
            root: Some(root),
            profile: "core".to_string(),
            max_return_tokens: 8000,
        }
    }

    pub fn with_profile(mut self, profile: &str) -> Self {
        self.profile = normalize_profile(profile).to_string();
        self
    }

    pub fn with_max_return_tokens(mut self, max_tokens: usize) -> Self {
        self.max_return_tokens = max_tokens;
        self
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn max_return_tokens(&self) -> usize {
        self.max_return_tokens
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// 处理一行输入；通知（无 `id`）返回 None。
    pub fn handle_line(&self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("JSON 解析失败：{e}") }
                    })
                    .to_string(),
                );
            }
        };
        self.handle_message(&msg)
            .map(|resp| serde_json::to_string(&resp).unwrap_or_default())
    }

    pub fn handle_message(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // 通知没有 id，不回包（如 notifications/initialized）
        let id = msg.get("id")?.clone();

        match method {
            "initialize" => {
                let client_ver = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or(DEFAULT_PROTOCOL);
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": client_ver,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION }
                    }
                }))
            }
            "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_specs_for_profile(&self.profile) }
            })),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": self.call_tool(name, &args)
                }))
            }
            other => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("未知方法：{other}") }
            })),
        }
    }

    // ── 工具实现 ────────────────────────────────────────────────────────

    fn call_tool(&self, name: &str, args: &Value) -> Value {
        if is_known_tool(name) && !is_allowed_in_profile(name, &self.profile) {
            let msg = json!({
                "ok": false,
                "code": "tool_not_in_profile",
                "error": format!("工具 {name} 未在当前 MCP profile={} 中启用", self.profile),
                "profile": self.profile,
                "hint": "如需写入/治理请使用 profile=core；如仅需只读检索请保持 readonly",
            })
            .to_string();
            return tool_error_value(msg);
        }

        let outcome: Result<Value, String> = match name {
            "quillbox_status" => self.tool_status(),
            "quillbox_recall" => self.tool_recall(args),
            "quillbox_list" => self.tool_list(args),
            "quillbox_read" => self.tool_read(args),
            "quillbox_write_doc" => self.tool_write_doc(args),
            "quillbox_strays" => self.tool_strays(),
            "quillbox_adopt" => self.tool_adopt(args),
            "quillbox_guard" => self.tool_guard(),
            "quillbox_gc_preview" => self.tool_gc_preview(args),
            "quillbox_lint" => self.tool_lint(args),
            "quillbox_reuse" => self.tool_reuse(args),
            "quillbox_audit" => self.tool_audit(args),
            "quillbox_import" => self.tool_import(args),
            "quillbox_context" => self.tool_context(args),
            "quillbox_preflight" => self.tool_preflight(args),
            "quillbox_propose" => self.tool_propose(args),
            "quillbox_proposals" => self.tool_proposals(),
            "quillbox_handoff" => self.tool_handoff(args),
            "quillbox_doctor" => self.tool_doctor(args),
            "quillbox_hook_test" => self.tool_hook_test(args),
            "quillbox_disk_ledger" => self.tool_disk_ledger(args),
            "quillbox_review_queue" => self.tool_review_queue(args),
            other => Err(format!("未知工具：{other}")),
        };
        match outcome {
            Ok(v) => {
                let text = offload::render_or_offload(
                    self.root.as_deref(),
                    name,
                    args,
                    &v,
                    self.max_return_tokens,
                );
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })
            }
            Err(e) => tool_error_value(e),
        }
    }

    fn project(&self) -> Result<Project, String> {
        let root = self.root.as_ref().ok_or_else(|| {
            "未找到 Quillbox 项目：请在 .quillbox 所在目录或其子目录下运行 quillbox-mcp，或传 --path <项目目录>".to_string()
        })?;
        Project::open(root).map_err(err)
    }

    fn tool_status(&self) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let counts = idx.count_by_status().map_err(err)?;
        let expired = idx
            .list(&Filter {
                expired_only: true,
                ..Default::default()
            })
            .map_err(err)?
            .len();
        let strays = scan::scan_strays(&p).map_err(err)?.len();
        let trash_n = trash::list(&p).map_err(err)?.len();
        let links = idx.link_edges().map_err(err)?.len();
        let manifest = idx.manifest_status().map_err(err)?;
        Ok(json!({
            "project": p.root.to_string_lossy(),
            "counts": counts.iter().map(|(k, v)| json!({ "status": k, "count": v })).collect::<Vec<_>>(),
            "expired": expired,
            "strays": strays,
            "trash": trash_n,
            "links": links,
            "manifest": { "ok": manifest.ok, "built_at": manifest.built_at }
        }))
    }

    fn tool_recall(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let query = req_str(args, "query")?;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(6)
            .clamp(1, 50) as usize;
        let kind = opt_str(args, "kind");
        let explain = args.get("explain").and_then(|v| v.as_bool()).unwrap_or(false);
        let as_of = opt_str(args, "as_of").map(|a| normalize_as_of(&a));
        let include_superseded = args
            .get("include_superseded")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || as_of.is_some();

        let opts = SearchOptions {
            kind: kind.clone(),
            as_of: as_of.clone(),
            include_superseded,
            explain,
            ..Default::default()
        };
        let outcome = idx
            .search_chunks_full(&query, limit, &opts)
            .map_err(err)?;
        let hits = &outcome.hits;

        // 兼容原 `confidence` 口径：用 core 的 RRF 分布 margin/concentration 与同一权重公式还原 base Confidence
        let base_score = (quillbox_core::hopfield::CONF_MARGIN_WEIGHT * outcome.confidence.margin
            + quillbox_core::hopfield::CONF_CONCENTRATION_WEIGHT * outcome.confidence.concentration)
            .clamp(0.0, 1.0);
        let base_conf = quillbox_core::hopfield::Confidence {
            confidence: base_score,
            margin: outcome.confidence.margin,
            concentration: outcome.confidence.concentration,
            low: hits.is_empty() || base_score < quillbox_core::hopfield::CONFIDENCE_LOW,
            candidates: hits.len(),
            top_attractor: if hits.is_empty() { 0 } else { 1 },
        };

        // 使用强化 + Hebbian 联想（同批命中）
        let hit_ids: Vec<String> = hits.iter().map(|h| h.file_id.clone()).collect();
        let _ = idx.record_recall(&hit_ids);
        let found = !hits.is_empty();
        let low_conf = base_conf.low || outcome.confidence.low;
        let mut note = if !found {
            if outcome.note.is_empty() {
                "知识库里没有与查询相关的内容；请如实告知用户，不要编造。可以换个说法，或先用 quillbox_list 看看有哪些文档。"
                    .to_string()
            } else {
                outcome.note.clone()
            }
        } else if low_conf {
            if outcome.confidence.tier == "low" && !outcome.note.is_empty() {
                outcome.note.clone()
            } else {
                "检索置信度较低：命中较分散，建议核对出处、人工复核或换个说法（explain:true 可看分数分解）。"
                    .to_string()
            }
        } else {
            String::new()
        };
        if note.is_empty() && (outcome.abstain || outcome.confidence.tier == "low") {
            note = outcome.note.clone();
        }

        let timing_ms = ((outcome.timing.t_total_us as f64 / 1000.0) * 100.0).round() / 100.0;
        Ok(json!({
            "query": query,
            "found": found,
            "note": note,
            "confidence": base_conf,
            "tier": outcome.confidence.tier,
            "confidence_detail": outcome.confidence,
            "abstain": outcome.abstain,
            "tried_queries": outcome.tried_queries,
            "timing_us": outcome.timing,
            "timing_ms": timing_ms,
            "filtered_never_inject": outcome.filtered_never_inject,
            "relaxed": outcome.relaxed,
            "hits": hits
                .iter()
                .map(|h| {
                    let mut v = json!({
                        "file_id": h.file_id,
                        "chunk_hash": h.chunk_hash,
                        "rel_path": h.rel_path,
                        "title": h.title,
                        "kind": h.kind,
                        "status": h.status,
                        "heading_path": h.heading_path,
                        "line_start": h.line_start,
                        "line_end": h.line_end,
                        "snippet": h.snippet,
                        "score": h.score,
                        "untrusted": h.untrusted,
                        "stale_source": h.stale_source,
                    });
                    if !h.source_note.is_empty() {
                        v["source_note"] = json!(h.source_note);
                    }
                    if explain {
                        v["explain"] = serde_json::to_value(&h.explain).unwrap_or(Value::Null);
                    }
                    v
                })
                .collect::<Vec<_>>()
        }))
    }

    fn tool_list(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let quarantine_only = args
            .get("quarantine_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let stale_source_only = args
            .get("stale_source_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut entries = idx
            .list(&Filter {
                status: opt_str(args, "status"),
                kind: opt_str(args, "kind"),
                query: opt_str(args, "query"),
                expired_only: args
                    .get("expired_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            })
            .map_err(err)?;
        if quarantine_only {
            entries.retain(|e| e.meta.quarantine);
        }
        if stale_source_only {
            entries.retain(|e| {
                let sf = meta_io::source_freshness(&p.root, &e.meta);
                sf.has_source && !sf.fresh
            });
        }
        let files: Vec<Value> = entries.iter().map(entry_brief).collect();
        Ok(json!({ "count": files.len(), "files": files }))
    }

    fn tool_read(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let r = req_str(args, "ref")?;
        let entry = match resolve(&idx, &r) {
            Ok(e) => e,
            Err(e) => {
                if let Some(v) = read_offload_file(&p, &r, args)? {
                    return Ok(v);
                }
                return Err(e);
            }
        };
        let loaded = meta_io::load(&p.abs(&entry.rel_path)).map_err(err)?;
        let lines: Vec<&str> = loaded.body.lines().collect();
        let total = lines.len();

        let slice = args.get("line_start").is_some() || args.get("line_end").is_some();
        let (ls, le, content) = slice_lines(&lines, &loaded.body, args);

        Ok(json!({
            "id": entry.meta.id,
            "rel_path": entry.rel_path,
            "title": entry.title,
            "kind": entry.meta.kind.as_str(),
            "status": entry.meta.status.as_str(),
            "updated": entry.meta.updated,
            "line_count": total,
            "line_start": if slice { json!(ls) } else { Value::Null },
            "line_end": if slice { json!(le) } else { Value::Null },
            "content": content
        }))
    }

    fn tool_write_doc(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let title = req_str(args, "title")?;
        let body_raw = req_str(args, "body")?;
        let clean_raw = strip_frontmatter(body_raw.strip_prefix('\u{feff}').unwrap_or(&body_raw));
        let redact = args.get("redact").and_then(Value::as_bool).unwrap_or(false);

        // 入库前密钥硬门禁（MCP 永远不允许人工绕过：allow_human_confirmed 恒为 false）
        let (gate, body_to_write) =
            privacy::gate_secrets(clean_raw, redact, false).map_err(|e| {
                format!("密钥门禁扫描失败（fail-closed，未写入任何文件）：{e}")
            })?;
        if !gate.allowed {
            return Err(json!({
                "ok": false,
                "code": "secret_blocked",
                "error": gate.message,
                "hits": gate.hits,
                "hint": "请移除明文凭据或使用占位符 <API_KEY>，或传 redact=true 脱敏后重写；MCP 不支持人工确认绕过",
            })
            .to_string());
        }
        let redacted = gate.action == "redacted";
        let body = if redacted {
            body_to_write.as_str()
        } else {
            clean_raw
        };

        let kind_raw = args
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("doc")
            .trim()
            .to_string();
        let (kind, kind_ttl) = p.config.resolve_kind(&kind_raw);
        let kind_name = if kind_raw.is_empty() || kind_raw.eq_ignore_ascii_case(kind.as_str()) {
            String::new()
        } else {
            kind_raw.clone()
        };
        let status_opt = args.get("status").and_then(|v| v.as_str()).map(Status::parse);
        let task = args
            .get("task")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let tags: Vec<String> = args
            .get("tags")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let filename = match args.get("filename").and_then(|v| v.as_str()) {
            Some(f) => sanitize_filename(f, kind)?,
            None => format!("{}.md", slugify(&title)),
        };
        let dir = p.layout.dir(kind.dir());
        std::fs::create_dir_all(&dir).map_err(err)?;
        let path = dir.join(&filename);
        let rel = p.rel(&path);
        let existed = idx.by_path(&rel).map_err(err)?;
        let ts = index::now();

        let mut meta = match &existed {
            Some(entry) => {
                let mut m = entry.meta.clone();
                m.updated = ts;
                if let Some(s) = status_opt {
                    m.status = s;
                }
                if !task.is_empty() {
                    m.task = task;
                }
                if !tags.is_empty() {
                    m.tags = tags;
                }
                m
            }
            None => {
                let mut m = p.new_meta(kind, "agent", &task);
                m.kind_name = kind_name.clone();
                m.ttl_days = kind_ttl;
                m.status = status_opt.unwrap_or(Status::Draft);
                m.tags = tags;
                m.provenance = "agent".to_string();
                m
            }
        };
        if let Some(s) = opt_str(args, "supersedes") {
            meta.supersedes = s;
        }
        // MCP 只能新增 never_inject 保护，不能清除已有 true；quarantine 由 clone 保留，也不在此解除。
        if args
            .get("never_inject")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            meta.never_inject = true;
        }
        let mut source_freshness_json = Value::Null;
        if let Some(sp) = opt_str(args, "source_path") {
            meta.source_path = sp.clone();
            let sp_path = Path::new(&sp);
            let abs_src = if sp_path.is_absolute() {
                sp_path.to_path_buf()
            } else {
                p.root.join(sp_path)
            };
            if abs_src.is_file() {
                if let Ok((src_text, _)) = quillbox_core::textio::read_text(&abs_src) {
                    meta.source_hash = meta_io::content_hash(&src_text);
                    meta.verified_at = index::now();
                }
            }
            source_freshness_json =
                serde_json::to_value(meta_io::source_freshness(&p.root, &meta)).map_err(err)?;
        }
        meta.hash = meta_io::content_hash(body);
        meta_io::save(&path, &meta, body).map_err(err)?;

        // 写入时近重复提示（advisory）：与现有文档 token 集合 Jaccard ≥ 0.45
        let sim_pairs = quillbox_core::similar::top_similar(&p, &idx, body, Some(&rel), 3)
            .map_err(err)?;
        let similar: Vec<Value> = sim_pairs
            .iter()
            .map(|(r, j)| json!({ "rel_path": r, "jaccard": (j * 100.0).round() / 100.0 }))
            .collect();
        // 写时演化建议（A-mem strengthen 的去 LLM 化）：互链 / 合并 / supersede，只建议不自动改
        let evolution = quillbox_core::similar::evolution_hints(&sim_pairs);

        p.sync().map_err(err)?;

        // 统一校验结果（Guardrails ValidationOutcome 形态）：对本文件跑一次 lint
        let idx2 = p.index().map_err(err)?;
        let my_issues: Vec<_> = quillbox_core::lint::lint(&p, &idx2)
            .map_err(err)?
            .issues
            .into_iter()
            .filter(|i| i.rel_path == rel)
            .collect();
        let validation = quillbox_core::lint::outcome(&my_issues);

        Ok(json!({
            "id": meta.id,
            "rel_path": rel,
            "created": existed.is_none(),
            "kind": meta.kind_key(),
            "status": meta.status.as_str(),
            "similar": similar,
            "evolution": evolution,
            "validation": validation,
            "secret_gate": gate,
            "redacted": redacted,
            "never_inject": meta.never_inject,
            "quarantine": meta.quarantine,
            "source_freshness": source_freshness_json,
        }))
    }

    fn tool_strays(&self) -> Result<Value, String> {
        let p = self.project()?;
        let strays = scan::scan_strays(&p).map_err(err)?;
        let items: Vec<Value> = strays
            .iter()
            .map(|s| {
                json!({
                    "rel_path": s.rel_path,
                    "kind": s.kind.as_str(),
                    "size": s.size,
                    "has_identity": s.has_identity,
                    "reason": s.reason
                })
            })
            .collect();
        Ok(json!({ "count": items.len(), "strays": items }))
    }

    fn tool_adopt(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let paths: Vec<String> = match args.get("paths").and_then(|v| v.as_array()) {
            Some(arr) => arr
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            None => scan::scan_strays(&p)
                .map_err(err)?
                .into_iter()
                .map(|s| s.rel_path)
                .collect(),
        };
        let dry_run = args
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let report = adopt::adopt(&p, &paths, dry_run).map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_guard(&self) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let report = guard::report(&p, &idx).map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_context(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let query = req_str(args, "query")?;
        let budget = args
            .get("budget")
            .and_then(|v| v.as_u64())
            .unwrap_or(ctx_pack::DEFAULT_BUDGET as u64)
            .clamp(ctx_pack::MIN_BUDGET as u64, 200_000) as usize;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(8)
            .clamp(1, 50) as usize;
        let pack = ctx_pack::build(&p, &idx, &query, budget, limit).map_err(err)?;
        serde_json::to_value(&pack).map_err(err)
    }

    fn tool_preflight(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let strict = args.get("strict").and_then(|v| v.as_bool()).unwrap_or(false);
        let plugins = args.get("plugins").and_then(|v| v.as_bool()).unwrap_or(false);
        let rep = quillbox_core::preflight::run(&p, &idx, strict, plugins).map_err(err)?;
        serde_json::to_value(&rep).map_err(err)
    }

    fn tool_propose(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let kind = req_str(args, "kind")?;
        let reason = opt_str(args, "reason").unwrap_or_default();
        let args_str = args.get("args").map(|v| v.to_string()).unwrap_or_default();
        let (pr, prev) = quillbox_core::proposals::create(&p, &idx, &kind, &args_str, &reason)
            .map_err(err)?;
        let preview_detail = proposals::preview_value(&p, &idx, &pr.kind, &pr.args)
            .unwrap_or(Value::Null);
        Ok(json!({
            "id": pr.id,
            "kind": pr.kind,
            "status": pr.status,
            "preview": prev,
            "preview_detail": preview_detail,
            "args_sha256": pr.args_sha256,
            "note": "提案已登记但未执行；需由人运行 qb approve <id> 或在桌面端批准"
        }))
    }

    fn tool_proposals(&self) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let list = idx.proposals().map_err(err)?;
        Ok(json!({ "count": list.len(), "proposals": list }))
    }

    fn tool_handoff(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let days = args.get("days").and_then(|v| v.as_i64()).unwrap_or(7).clamp(0, 3650);
        let input = handoff_input_from_value(args);
        let pack = handoff::build_with_input(&p, &idx, days, &input).map_err(err)?;
        let mut v = serde_json::to_value(&pack).map_err(err)?;
        if args.get("save").and_then(Value::as_bool).unwrap_or(false) {
            let saved_path = handoff::save_latest(&p, &pack).map_err(err)?;
            v["saved_path"] = json!(saved_path);
        }
        let _ = handoff::sweep_expired(&p);
        Ok(v)
    }

    fn tool_audit(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let days = args
            .get("days")
            .and_then(|v| v.as_i64())
            .unwrap_or(30)
            .clamp(0, 3650);
        let report = audit::audit(&p, &idx, days).map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_import(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let path = req_str(args, "bundle")?;
        let overwrite = args
            .get("overwrite")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let dry_run = args
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let report = quillbox_core::bundle::import(&p, Path::new(&path), overwrite, dry_run)
            .map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_lint(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let mut report = lint::lint(&p, &idx).map_err(err)?;
        if args.get("plugins").and_then(|v| v.as_bool()).unwrap_or(false) {
            report.issues.extend(lint::run_external_plugins(&p));
            lint::sort_issues(&mut report.issues);
        }
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_reuse(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let query = req_str(args, "query")?;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(5)
            .clamp(1, 30) as usize;
        let g = quillbox_core::global::open_if_exists();
        let gidx = match &g {
            Some(gp) => Some(gp.index().map_err(err)?),
            None => None,
        };
        let report = quillbox_core::reuse::find(&p, &idx, &query, limit, g.as_ref().zip(gidx.as_ref()))
            .map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_gc_preview(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let force = args
            .get("force")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let report = lifecycle::gc(&p, &idx, true, force).map_err(err)?;
        let mut v = serde_json::to_value(&report).map_err(err)?;
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "note".into(),
                json!("仅预演，未删除任何文件；确认清理请运行 qb gc --yes 或在桌面端确认"),
            );
        }
        Ok(v)
    }

    fn tool_doctor(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let scope = opt_str(args, "scope").unwrap_or_else(|| "all".to_string());
        let mut report = doctor::run(&p, &idx, &scope).map_err(err)?;
        report.mcp_self = Some(mcp_self_stats());
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_hook_test(&self, args: &Value) -> Result<Value, String> {
        let command = req_str(args, "command")?;
        let input_json = match args.get("input_json") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        };
        let timeout_ms = args
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(5_000)
            .clamp(200, 60_000);
        let spec = hookcheck::HookTestSpec {
            command,
            event: opt_str(args, "event").unwrap_or_else(|| "PreToolUse".to_string()),
            matcher: opt_str(args, "matcher").unwrap_or_default(),
            input_json,
            timeout_ms,
            execute: args
                .get("execute")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            on_failure: opt_str(args, "on_failure").unwrap_or_default(),
        };
        let report = hookcheck::test_hook(&spec).map_err(err)?;
        serde_json::to_value(&report).map_err(err)
    }

    fn tool_disk_ledger(&self, _args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let report = diskledger::ledger(&p, &idx).map_err(err)?;
        let mut v = serde_json::to_value(&report).map_err(err)?;
        v["note"] = json!("只读账本。清理项目内可再生目录请用 quillbox_propose kind=clean_dirs 提交提案，由人执行 qb approve 批准。");
        Ok(v)
    }

    fn tool_review_queue(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        review_queue_value(&p, &idx, opt_str(args, "filter").as_deref()).map_err(err)
    }
}

// ── 工具声明（tools/list） ───────────────────────────────────────────────

fn core_tool_specs() -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "quillbox_status",
            "description": "项目概览：各状态的受管文件数、已超期数、游离产物数、回收站条目数、引用边数。开始工作前先调用它了解项目现状。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "quillbox_recall",
            "description": "在项目知识库中做块级检索（按标题分块，中文按单字+二元组匹配）。返回命中块的标题路径、1-based 行区间（含端点）和片段，可用 quillbox_read 的 line_start/line_end 回读原文。查不到时 found=false——请如实告知用户，不要编造。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "查询语句" },
                    "limit": { "type": "integer", "description": "最多返回多少块，默认 6", "minimum": 1, "maximum": 50 },
                    "kind": { "type": "string", "enum": ["doc", "script", "report", "log"], "description": "只看某一类文件" },
                    "as_of": { "type": "string", "description": "双时态：YYYY-MM-DD 或 RFC3339 UTC；只返回该时刻可见的块（被替代的旧卡在该时刻仍有效则可见）" },
                    "explain": { "type": "boolean", "default": false, "description": "为每条命中附带分数分解（routes/rrf/retention/importance/relaxed）" }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "quillbox_list",
            "description": "列出受管文件（可按状态、类型、是否超期、关键词过滤）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["draft", "active", "stale", "archived"] },
                    "kind": { "type": "string", "enum": ["doc", "script", "report", "log"] },
                    "query": { "type": "string" },
                    "expired_only": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "quillbox_read",
            "description": "读取受管文件正文（不含身份块）。ref 可以是文件 id、相对路径或文件名；可用 line_start/line_end 只读片段。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "文件 id / 相对路径 / 文件名" },
                    "line_start": { "type": "integer", "minimum": 1 },
                    "line_end": { "type": "integer", "minimum": 1 }
                },
                "required": ["ref"]
            }
        }),
        json!({
            "name": "quillbox_write_doc",
            "description": "把文档写入受管目录（doc/report → .quillbox/docs，script/log → .quillbox/scripts，card → .quillbox/cards）并自动写入身份（id/任务/标签/TTL）。不要直接往项目根目录写 md 或脚本。同名文件会被覆盖并保留原 id。返回的 similar[] 是写入时近重复提示（Jaccard≥0.45，建议复用或显式 supersede）。kind=card 时用 supersedes 显式替代旧卡（旧卡只改状态，内容不改写）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "标题（未给 filename 时用于生成文件名）" },
                    "body": { "type": "string", "description": "Markdown 正文（不要带 frontmatter）" },
                    "kind": { "type": "string", "default": "doc", "description": "内置：doc | script | report | log | card；也可用 .quillbox/config.toml [[kinds]] 注册的自定义 id（如 adr）" },
                    "status": { "type": "string", "enum": ["draft", "active"], "description": "默认 draft" },
                    "task": { "type": "string", "description": "产出任务" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "filename": { "type": "string", "description": "可选文件名，如 接口规范.md" },
                    "supersedes": { "type": "string", "description": "仅 kind=card：被本卡替代的旧卡（id / 相对路径 / 文件名）" }
                },
                "required": ["title", "body"]
            }
        }),
        json!({
            "name": "quillbox_strays",
            "description": "列出项目根目录里散落的、尚未被收编的 md/脚本（游离产物）。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "quillbox_adopt",
            "description": "把根目录游离产物移入受管目录并补全身份（保留已声明的 kind/status，原路径记在 origin）。不传 paths 表示收编全部；dry_run=true 只预演。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "相对项目根的路径列表；省略表示全部" },
                    "dry_run": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "quillbox_guard",
            "description": "磁盘守卫报告：剩余空间与水位等级、受管目录占用、可回收量、重复内容分组与建议。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "quillbox_reuse",
            "description": "找可复用的脚本：在项目内（以及已存在的跨项目全局库）搜索 kind=script 的文件，按正文/标题/文件名/标签/任务匹配。返回 candidates[{scope: project|global, rel_path, title, size, tags, snippet}]；found=false 时再新建脚本并写到 .quillbox/scripts/。写新脚本前先调用它，别重复造轮子。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "关键词，如 缓存预热 / deploy" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "default": 5 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "quillbox_import",
            "description": "把 .qbpkg 知识包导入当前项目的受管目录（docs/scripts/cards/archive）。同名且内容相同跳过；内容不同默认跳过，overwrite=true 才覆盖（保留目标侧原 id）。越界路径一律拒绝。dry_run=true 只预演。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bundle": { "type": "string", "description": ".qbpkg 文件路径" },
                    "overwrite": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false }
                },
                "required": ["bundle"]
            }
        }),
        json!({
            "name": "quillbox_handoff",
            "description": "生成结构化交接包（Markdown）：现状、未决风险（preflight）、最近变更、关键知识（知识卡/高引用文档）、下一步建议。会话结束或换 agent 前调用，把 text 交给接手方。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "minimum": 0, "maximum": 3650, "default": 7 }
                }
            }
        }),
        json!({
            "name": "quillbox_audit",
            "description": "生成审计 / 交接报告（只读）：最近 N 天的事件统计与时间线（收编/状态变更/过期/归档/替代/回收站）、受管文件现状、体检提示。用于任务收尾汇报或交接。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "minimum": 0, "maximum": 3650, "default": 30, "description": "统计最近多少天；0 = 全部" }
                }
            }
        }),
        json!({
            "name": "quillbox_context",
            "description": "在 token 预算内组装「上下文包」（Markdown，块级命中带 出处#L行区间）：按预算先尝试完整块，放不下则头截断（excerpt），再放不下降级为只给出处的 locator，仍放不下丢弃并计数（excluded）。返回 {tokens_used, budget, truncated, items[], text}；tokens_used 永不超预算。回答用户问题前先取上下文包，可显著节省 token。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "查询语句" },
                    "budget": { "type": "integer", "minimum": 160, "maximum": 200000, "default": 1200, "description": "token 预算（估算：中文每字 1、ASCII 每 4 字符 1）" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 8 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "quillbox_preflight",
            "description": "完成前自检门禁：聚合 lint（断链/密钥/PII/重复/极性/过期/漂移等）+ 根目录游离产物；返回 {ok, errors, warns, infos, strays, pending_proposals, issues[], notes[]}。agent 在宣布任务完成前必须调用它，ok=false 时如实汇报并尽量修复。plugins=true 运行外部 lint 插件，strict=true 时 info 也算不通过。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "strict": { "type": "boolean", "default": false },
                    "plugins": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "quillbox_propose",
            "description": "登记一个「待批准提案」（只登记 + 返回预演，不执行任何副作用）：kind ∈ gc | trash_purge | adopt_all | cache_clean。agent 不得自行执行清理；由人运行 qb approve <id> 或在桌面端批准。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["gc", "trash_purge", "adopt_all", "cache_clean", "clean_dirs"] },
                    "reason": { "type": "string", "description": "提议理由（写入台账与审计）" },
                    "args": { "type": "object", "description": "可选参数，如 {\"force\": true} 或 {\"days\": 0}；clean_dirs 需 {\"paths\": [\"web/node_modules\"], \"min_idle_days\": 0}" }
                },
                "required": ["kind"]
            }
        }),
        json!({
            "name": "quillbox_proposals",
            "description": "列出提案台账（含 pending / approved / rejected 状态与结果）。只读。",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "quillbox_lint",
            "description": "项目体检（只读）：断链、密钥/PII 泄漏、重复/近重复、极性冲突、过期未处理、孤立页、缺失 TTL、索引漂移等。每条问题带 severity、位置与修复建议。plugins=true 时额外运行 config.toml 里显式配置的外部 lint 插件。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plugins": { "type": "boolean", "default": false, "description": "是否运行外部 lint 插件（[[lint.plugins]]）" }
                }
            }
        }),
        json!({
            "name": "quillbox_gc_preview",
            "description": "预演清理已过期的报告/日志：只返回将被移入回收站的文件清单与跳过原因，不删除任何文件。真正执行需 qb gc --yes 或在桌面端确认。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "force": { "type": "boolean", "description": "连被引用的文件也列入（默认 false）", "default": false }
                }
            }
        }),
    ];
    inject_core_schema_extras(&mut tools);
    // MCP 工具注解：只读 / 写入 / 幂等提示（供客户端决定是否需确认）
    for t in &mut tools {
        let name = t["name"].as_str().unwrap_or("");
        let ann = match name {
            "quillbox_write_doc" => json!({
                "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false
            }),
            "quillbox_adopt" | "quillbox_import" | "quillbox_propose" => json!({
                "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false
            }),
            _ => json!({
                "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false
            }),
        };
        t["annotations"] = ann;
    }
    tools
}

const CORE_TOOL_NAMES: [&str; 18] = [
    "quillbox_status",
    "quillbox_recall",
    "quillbox_list",
    "quillbox_read",
    "quillbox_write_doc",
    "quillbox_strays",
    "quillbox_adopt",
    "quillbox_guard",
    "quillbox_reuse",
    "quillbox_import",
    "quillbox_handoff",
    "quillbox_audit",
    "quillbox_context",
    "quillbox_preflight",
    "quillbox_propose",
    "quillbox_proposals",
    "quillbox_lint",
    "quillbox_gc_preview",
];

const READONLY_TOOL_NAMES: [&str; 8] = [
    "quillbox_status",
    "quillbox_recall",
    "quillbox_list",
    "quillbox_read",
    "quillbox_context",
    "quillbox_lint",
    "quillbox_reuse",
    "quillbox_handoff",
];

const EXTENDED_TOOL_NAMES: [&str; 4] = [
    "quillbox_doctor",
    "quillbox_hook_test",
    "quillbox_disk_ledger",
    "quillbox_review_queue",
];

fn when_not_to_use(name: &str) -> &'static str {
    match name {
        "quillbox_status" => "何时不要用我：查具体文档正文请用 quillbox_read。",
        "quillbox_recall" => "何时不要用我：已知精确路径或要读全文请直接用 quillbox_read，不要反复全文翻查。",
        "quillbox_list" => "何时不要用我：不知道关键词时别反复列全库，优先用 quillbox_recall 检索。",
        "quillbox_read" => "何时不要用我：不知道文件在哪时先用 quillbox_recall 或 quillbox_list 定位。",
        "quillbox_write_doc" => "何时不要用我：不要写入密钥/密码/Token 明文（入库前会硬拦截）；不要用来替代人工审批；临时日志请用 kind=log。",
        "quillbox_strays" => "何时不要用我：已收编文件不在游离列表里，查它们请用 quillbox_list。",
        "quillbox_adopt" => "何时不要用我：不要用来批准提案或删除文件；含密钥文件会被跳过。",
        "quillbox_guard" => "何时不要用我：不要用来清理目录；磁盘清理提案请用 quillbox_propose。",
        "quillbox_reuse" => "何时不要用我：查结论文档请用 quillbox_recall；找到候选仍要回读确认是否适用。",
        "quillbox_import" => "何时不要用我：不要把外部包当已核实事实；导入内容默认进入隔离区待人工放行。",
        "quillbox_handoff" => "何时不要用我：交接包是摘要快照，不能替代阅读具体证据原文。",
        "quillbox_audit" => "何时不要用我：审计不含事件全文，别用它代替检索知识正文。",
        "quillbox_context" => "何时不要用我：超预算会被截断或丢弃条目；已知单篇路径直接 quillbox_read 更完整。",
        "quillbox_preflight" => "何时不要用我：plugins=true 会运行外部脚本；MCP 侧仅在确知项目可信时开启。",
        "quillbox_propose" => "何时不要用我：它不会执行清理也不能自我批准；批准必须由人运行 qb approve。",
        "quillbox_proposals" => "何时不要用我：列表只给状态与摘要，不含完整预演明细。",
        "quillbox_lint" => "何时不要用我：只查问题不改文件；plugins=true 会执行外部插件脚本。",
        "quillbox_gc_preview" => "何时不要用我：它只覆盖过期报告/日志预演，环境依赖目录清理请走 propose clean_dirs。",
        _ => "",
    }
}

fn max_return_tokens_prop() -> Value {
    json!({"type": "integer", "minimum": 512, "description": "返回内容估算 token 超过该预算时落盘到缓存并只返回摘要与 full_ref（默认 8000）"})
}

fn offload_prop() -> Value {
    json!({"type": "boolean", "default": true, "description": "默认 true：超预算自动落盘；显式 false 强制完整内联返回"})
}

fn inject_core_schema_extras(tools: &mut [Value]) {
    for t in tools.iter_mut() {
        let name = t["name"].as_str().unwrap_or("").to_string();
        let mut desc = t["description"].as_str().unwrap_or("").to_string();
        if name == "quillbox_propose" {
            desc = desc.replace(
                "kind ∈ gc | trash_purge | adopt_all | cache_clean。",
                "kind ∈ gc | trash_purge | adopt_all | cache_clean | clean_dirs。clean_dirs 需 args: {\"paths\": [...]}（来自磁盘账本的可清理目录，可选 min_idle_days），args_sha256 绑定参数（批准前复核参数防篡改）。",
            );
        }
        let suffix = when_not_to_use(&name);
        if !suffix.is_empty() && !desc.contains("何时不要用我：") {
            desc.push_str(suffix);
        }
        t["description"] = json!(desc);

        let Some(props) = t["inputSchema"]["properties"].as_object_mut() else {
            continue;
        };
        match name.as_str() {
            "quillbox_recall" => {
                props.insert("max_return_tokens".into(), max_return_tokens_prop());
                props.insert("offload".into(), offload_prop());
                props.insert("include_superseded".into(), json!({"type": "boolean", "default": false, "description": "同时纳入已 superseded 的旧卡（默认排除；指定 as_of 时自动按该时刻可见性纳入）"}));
            }
            "quillbox_write_doc" => {
                props.insert("redact".into(), json!({"type": "boolean", "default": false, "description": "true 时检出凭据自动脱敏后写入；false 且检出凭据则整篇拒绝写入（fail-closed）"}));
                props.insert("never_inject".into(), json!({"type": "boolean", "default": false, "description": "标记永不进入检索/上下文注入。MCP 只能把 false 变 true（新增保护），不能清除已有 true"}));
                props.insert("source_path".into(), json!({"type": "string", "description": "可选上游源文件路径（项目相对或绝对）；记录其内容哈希基准用于源新鲜度核对"}));
            }
            "quillbox_list" => {
                props.insert("quarantine_only".into(), json!({"type": "boolean", "default": false, "description": "只列出仍处于外部隔离区（quarantine=true）的条目"}));
                props.insert("stale_source_only".into(), json!({"type": "boolean", "default": false, "description": "只列出上游源文件已变更或缺失（stale_source）的条目"}));
            }
            "quillbox_read" => {
                props.insert("max_return_tokens".into(), max_return_tokens_prop());
                props.insert("offload".into(), offload_prop());
                let new_ref_d = props
                    .get("ref")
                    .and_then(|r| r.get("description"))
                    .and_then(Value::as_str)
                    .map(|d| format!("{d}；也支持本工具落盘的 .quillbox/cache/mcp-out/ 内相对路径"));
                if let Some(nd) = new_ref_d {
                    props.insert("ref".into(), json!({"type": "string", "description": nd}));
                }
            }
            "quillbox_handoff" => {
                props.insert("goal".into(), json!({"type": "string", "description": "当前任务目标"}));
                props.insert("next_step".into(), json!({"type": "string", "description": "明确的下一步动作"}));
                props.insert("run_notes".into(), json!({"type": "string", "description": "运行备注（写入 run_log）"}));
                props.insert("touched_files".into(), json!({"type": "array", "items": {"type": "string"}, "description": "本次改动过的文件路径"}));
                props.insert("verified_paths".into(), json!({"type": "array", "items": {"type": "string"}, "description": "已验证通过的代码/文档路径"}));
                props.insert("excluded_hypotheses".into(), json!({"type": "array", "items": {"type": "string"}, "description": "已排除的假设（负知识，避免接手方重复踩坑）"}));
                props.insert("failed_attempts".into(), json!({"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "object"}]}, "description": "失败尝试：字符串「尝试：原因」或「尝试|原因」，或对象 {\"attempt\":..., \"reason\":...}"}));
                props.insert("save".into(), json!({"type": "boolean", "default": false, "description": "true 时额外保存到缓存交接快照并返回 saved_path（默认 false 不写快照）"}));
                props.insert("max_return_tokens".into(), max_return_tokens_prop());
                props.insert("offload".into(), offload_prop());
            }
            "quillbox_context" | "quillbox_lint" | "quillbox_audit" => {
                props.insert("max_return_tokens".into(), max_return_tokens_prop());
                props.insert("offload".into(), offload_prop());
            }
            _ => {}
        }
    }
}

fn extended_tool_specs() -> Vec<Value> {
    let mut specs = vec![
        json!({
            "name": "quillbox_doctor",
            "description": "MCP / 检索 / 规则 / Hook / 安全 / 磁盘全维体检（只读）：返回健康分 0-100、每条检查的三段式结论/影响/建议与 fix_command，并附 mcp_self（core/readonly/full 三档真实 schema token 账本）。何时不要用我：只给体检建议不自动修复；修复需按 fix_command 由人或显式命令执行。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["all", "index", "rules", "hooks", "mcp", "security", "disk"], "default": "all", "description": "体检范围子集，默认 all 全部" },
                    "max_return_tokens": max_return_tokens_prop(),
                    "offload": offload_prop()
                }
            }
        }),
        json!({
            "name": "quillbox_hook_test",
            "description": "Hook 脚本六坑/十项标准测试：默认 execute=false 只做静态检查不执行命令；execute=true 会在本机临时沙箱中运行该命令并喂入样例输入（不读取调用方敏感环境变量），仅在用户明确要求试跑本机脚本时使用。返回 10 项 pitfalls、runs、receipt 回执与 receipt_hash。何时不要用我：不要对来源不明的命令开 execute=true；结果不能替代人工安全审查。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Hook 命令行（如 python .claude/hooks/check.py）" },
                    "event": { "type": "string", "default": "PreToolUse", "description": "Hook 事件名（如 PreToolUse / PostToolUse / UserPromptSubmit / Stop）" },
                    "matcher": { "type": "string", "description": "工具匹配器（如 Bash 或 Edit|Write），可空" },
                    "input_json": { "description": "自定义样例 stdin：JSON 对象（自动序列化）或 JSON 字符串；省略用内置样例", "anyOf": [{"type": "string"}, {"type": "object"}] },
                    "on_failure": { "type": "string", "description": "失败策略声明（如 block 表示失败阻断；省略按未声明策略评估）" },
                    "timeout_ms": { "type": "integer", "minimum": 200, "maximum": 60000, "default": 5000, "description": "单样例超时毫秒数（200–60000）" },
                    "execute": { "type": "boolean", "default": false, "description": "默认 false 仅静态检查；true 在本机临时沙箱实际运行命令" }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "quillbox_disk_ledger",
            "description": "生态磁盘账本（只读）：磁盘水位、safe/confirm/protected 三档字节汇总、.quillbox 索引/文档分账与 index_ratio、逐目录大小/闲置天数/活跃状态与保护理由。何时不要用我：它只统计不清理；清理项目内可清理目录请用 quillbox_propose kind=clean_dirs 由人批准。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "max_return_tokens": max_return_tokens_prop(),
                    "offload": offload_prop()
                }
            }
        }),
        json!({
            "name": "quillbox_review_queue",
            "description": "待人工复核队列（只读）：上游源已变更 stale_source、外部导入隔离 quarantine、TTL 过期 expired、长期草稿 long_draft、永不注入 never_inject。何时不要用我：MCP 不提供放行/核实/批准工具；解除隔离与核对源必须由人执行 qb verify 或在桌面端确认。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filter": { "type": "string", "enum": ["stale_source", "quarantine", "expired", "long_draft", "never_inject", "all"], "description": "可选标记过滤；省略或 all 返回全部待复核条目" },
                    "max_return_tokens": max_return_tokens_prop(),
                    "offload": offload_prop()
                }
            }
        }),
    ];
    for t in &mut specs {
        let name = t["name"].as_str().unwrap_or("");
        t["annotations"] = if name == "quillbox_hook_test" {
            json!({"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false})
        } else {
            json!({"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false})
        };
    }
    specs
}

/// 按 profile 返回 `tools/list` 工具声明：
/// - `readonly`：8 个只读检索/概览工具（按 core 原始相对顺序）；
/// - `full`：18 个核心工具 + 4 个体检/审计扩展工具（共 22 个）；
/// - 其它任意值（含 `core`、空串、未知值）：安全回退为 `core` 的 18 个核心工具。
pub fn tool_specs_for_profile(profile: &str) -> Vec<Value> {
    match profile.trim() {
        "readonly" => core_tool_specs()
            .into_iter()
            .filter(|t| {
                t["name"]
                    .as_str()
                    .is_some_and(|n| READONLY_TOOL_NAMES.contains(&n))
            })
            .collect(),
        "full" => {
            let mut v = core_tool_specs();
            v.extend(extended_tool_specs());
            v
        }
        _ => core_tool_specs(),
    }
}

fn is_known_tool(name: &str) -> bool {
    CORE_TOOL_NAMES.contains(&name) || EXTENDED_TOOL_NAMES.contains(&name)
}

fn is_allowed_in_profile(name: &str, profile: &str) -> bool {
    match normalize_profile(profile) {
        "readonly" => READONLY_TOOL_NAMES.contains(&name),
        "full" => CORE_TOOL_NAMES.contains(&name) || EXTENDED_TOOL_NAMES.contains(&name),
        _ => CORE_TOOL_NAMES.contains(&name),
    }
}

fn tool_error_value(e: String) -> Value {
    let trimmed = e.trim_start();
    let is_json_obj = trimmed.starts_with('{')
        && serde_json::from_str::<Value>(trimmed)
            .map(|v| v.is_object())
            .unwrap_or(false);
    let text = if is_json_obj { e } else { format!("错误：{e}") };
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true
    })
}

// ── 小工具 ──────────────────────────────────────────────────────────────

fn normalize_as_of(s: &str) -> String {
    let t = s.trim();
    if t.len() == 10 && t.as_bytes().get(4) == Some(&b'-') {
        format!("{t}T23:59:59Z")
    } else {
        t.to_string()
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn req_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("缺少必填参数：{key}"))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn entry_brief(e: &Entry) -> Value {
    json!({
        "id": e.meta.id,
        "rel_path": e.rel_path,
        "title": e.title,
        "kind": e.meta.kind_key(),
        "status": e.meta.status.as_str(),
        "days_left": e.days_left,
        "task": e.meta.task,
        "tags": e.meta.tags,
        "summary": e.summary,
        "updated": e.meta.updated,
        "quarantine": e.meta.quarantine,
        "never_inject": e.meta.never_inject,
        "provenance": e.meta.effective_provenance(),
    })
}

fn slice_lines(lines: &[&str], raw: &str, args: &Value) -> (usize, usize, String) {
    let total = lines.len();
    if total == 0 {
        return (1, 0, String::new());
    }
    let slice = args.get("line_start").is_some() || args.get("line_end").is_some();
    if !slice {
        return (1, total, raw.to_string());
    }
    let ls = args
        .get("line_start")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(1)
        .clamp(1, total);
    let le = args
        .get("line_end")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(total)
        .clamp(ls, total);
    (ls, le, lines[ls - 1..le].join("\n"))
}

/// 仅允许回读本服务写入 `.quillbox/cache/mcp-out/` 的落盘文件（严格 canonicalize 前缀约束防目录穿越）。
/// 非 mcp-out 路径返回 `Ok(None)` 交由上层报错；前缀匹配但越界/不存在/超限返回明确 `Err`。
fn read_offload_file(p: &Project, r: &str, args: &Value) -> Result<Option<Value>, String> {
    let rel_norm = r.trim().trim_start_matches("./").replace('\\', "/");
    let prefix = format!("{}/", offload::OFFLOAD_REL_DIR);
    if !rel_norm.starts_with(&prefix) {
        return Ok(None);
    }
    let base_dir = offload::offload_dir(&p.root);
    let canon_base = base_dir
        .canonicalize()
        .map_err(|_| "MCP 落盘缓存目录尚不存在（禁止越界读取其它路径）".to_string())?;
    let candidate = p.abs(&rel_norm);
    let canon_file = candidate.canonicalize().map_err(|e| {
        format!("落盘缓存文件不存在或路径非法（仅允许 {prefix} 内真实文件）：{rel_norm}（{e}）")
    })?;
    if !canon_file.starts_with(&canon_base) {
        return Err(format!(
            "拒绝读取：路径越出允许的 MCP 落盘缓存目录（{prefix}），禁止目录穿越"
        ));
    }
    let md = std::fs::metadata(&canon_file).map_err(err)?;
    if !md.is_file() {
        return Err(format!("落盘缓存目标不是普通文件：{rel_norm}"));
    }
    const MAX_OFFLOAD_READ_BYTES: u64 = 2 * 1024 * 1024;
    if md.len() > MAX_OFFLOAD_READ_BYTES {
        return Err(format!(
            "落盘文件超过 2MB 单次读取上限（{} 字节），请缩小查询范围重新生成或减小单次输出",
            md.len()
        ));
    }
    let (text, _) = quillbox_core::textio::read_text(&canon_file).map_err(err)?;
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let (ls, le, content) = slice_lines(&lines, &text, args);
    Ok(Some(json!({
        "id": Value::Null,
        "ref": rel_norm,
        "rel_path": rel_norm,
        "title": "MCP 落盘缓存文件",
        "kind": "offload",
        "status": "",
        "updated": "",
        "line_count": total,
        "total_lines": total,
        "line_start": ls,
        "line_end": le,
        "content": content,
        "offload_file": true,
    })))
}

fn opt_str_vec(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_failed_attempt(v: &Value) -> Option<handoff::FailedAttempt> {
    if let Some(obj) = v.as_object() {
        let attempt = obj
            .get("attempt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if attempt.is_empty() {
            return None;
        }
        let reason = obj
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        return Some(handoff::FailedAttempt { attempt, reason });
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    // 只在第一个 `|` 或全角 `：` 处切分（不用半角 `:`，避免误切 `C:\...` 路径）
    let pos = s.find(['|', '：']);
    let (attempt, reason) = match pos {
        Some(i) => {
            let ch_len = s[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            (s[..i].trim().to_string(), s[i + ch_len..].trim().to_string())
        }
        None => (s.to_string(), String::new()),
    };
    if attempt.is_empty() {
        return None;
    }
    Some(handoff::FailedAttempt { attempt, reason })
}

fn handoff_input_from_value(args: &Value) -> handoff::HandoffInput {
    let failed_attempts = args
        .get("failed_attempts")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_failed_attempt).collect())
        .unwrap_or_default();
    handoff::HandoffInput {
        goal: opt_str(args, "goal").unwrap_or_default(),
        touched_files: opt_str_vec(args, "touched_files"),
        verified_paths: opt_str_vec(args, "verified_paths"),
        failed_attempts,
        excluded_hypotheses: opt_str_vec(args, "excluded_hypotheses"),
        next_step: opt_str(args, "next_step").unwrap_or_default(),
        run_notes: opt_str(args, "run_notes").unwrap_or_default(),
    }
}

fn resolve(idx: &Index, r: &str) -> Result<Entry, String> {
    if let Some(e) = idx.get(r).map_err(err)? {
        return Ok(e);
    }
    if let Some(e) = idx.by_path(r).map_err(err)? {
        return Ok(e);
    }
    let suffix = format!("/{r}");
    let all = idx.all().map_err(err)?;
    if let Some(e) = all
        .iter()
        .find(|e| e.rel_path.ends_with(&suffix) || e.title == r)
    {
        return Ok(e.clone());
    }
    Err(format!("找不到文件：{r}"))
}

/// 去掉正文开头自带的 YAML frontmatter（避免与身份块叠加成两份）。
fn strip_frontmatter(body: &str) -> &str {
    let Some(rest) = body.strip_prefix("---\n").or_else(|| body.strip_prefix("---\r\n")) else {
        return body;
    };
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let t = line.trim_end();
        if t == "---" || t == "..." {
            return &rest[offset..];
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("qb-mcp-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Project::init(&dir).unwrap();
        dir
    }

    fn call(server: &Server, name: &str, args: Value) -> Value {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        });
        let resp = server.handle_message(&msg).expect("应返回响应");
        resp["result"].clone()
    }

    fn payload(result: &Value) -> Value {
        assert_eq!(result["isError"], false, "工具返回错误：{result}");
        let text = result["content"][0]["text"].as_str().expect("应含 text 内容");
        serde_json::from_str(text).expect("text 应为 JSON")
    }

    #[test]
    fn initialize_and_list_tools() {
        let s = Server::discover(None);
        let resp = s
            .handle_message(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"} }
            }))
            .unwrap();
        assert_eq!(resp["result"]["protocolVersion"], "2025-06-18");
        assert!(resp["result"]["capabilities"]["tools"].is_object());
        assert_eq!(resp["result"]["serverInfo"]["name"], "quillbox");

        let resp = s
            .handle_message(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for want in [
            "quillbox_status",
            "quillbox_recall",
            "quillbox_list",
            "quillbox_read",
            "quillbox_write_doc",
            "quillbox_strays",
            "quillbox_adopt",
            "quillbox_guard",
            "quillbox_gc_preview",
            "quillbox_lint",
        ] {
            assert!(names.contains(&want), "缺少工具 {want}");
        }
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
            assert!(t["description"].as_str().is_some_and(|d| !d.is_empty()));
            assert!(t["annotations"]["readOnlyHint"].is_boolean(), "{}", t["name"]);
        }
        let ro = |n: &str| {
            tools
                .iter()
                .find(|t| t["name"] == n)
                .map(|t| t["annotations"]["readOnlyHint"].clone())
                .unwrap()
        };
        assert_eq!(ro("quillbox_recall"), json!(true));
        assert_eq!(ro("quillbox_write_doc"), json!(false));
        assert_eq!(ro("quillbox_adopt"), json!(false));
    }

    #[test]
    fn notifications_and_errors() {
        let s = Server::discover(None);
        // 通知没有 id → 不回包
        assert!(s
            .handle_message(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none());
        // 未知方法 → JSON-RPC -32601
        let resp = s
            .handle_message(&json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"}))
            .unwrap();
        assert_eq!(resp["error"]["code"], -32601);
        // 非法 JSON → -32700
        let line = s.handle_line("{not json").unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["error"]["code"], -32700);
        // 未知工具 → isError=true
        let r = call(&s, "no_such_tool", json!({}));
        assert_eq!(r["isError"], true);
    }

    #[test]
    fn write_read_recall_roundtrip() {
        let root = temp_project("rw");
        let s = Server::at(&root);

        let r = call(
            &s,
            "quillbox_write_doc",
            json!({
                "title": "缓存方案",
                "body": "# 缓存方案\n\n## 雪崩\n\nTTL 加随机抖动。\n",
                "kind": "doc",
                "tags": ["cache"],
                "task": "性能治理"
            }),
        );
        let out = payload(&r);
        assert_eq!(out["rel_path"], ".quillbox/docs/缓存方案.md");
        assert_eq!(out["created"], true);
        let id = out["id"].as_str().unwrap().to_string();

        // 身份写进了文件自身
        let text = std::fs::read_to_string(root.join(".quillbox/docs/缓存方案.md")).unwrap();
        assert!(text.contains(&format!("qb_id: {id}")));
        assert!(text.contains("qb_task: 性能治理"));

        // list
        let out = payload(&call(&s, "quillbox_list", json!({})));
        assert_eq!(out["count"], 1);
        assert_eq!(out["files"][0]["kind"], "doc");

        // read 片段（L3–L5 是「## 雪崩」到正文）
        let out = payload(&call(
            &s,
            "quillbox_read",
            json!({ "ref": "缓存方案.md", "line_start": 3, "line_end": 5 }),
        ));
        assert_eq!(out["line_start"], 3);
        assert_eq!(out["line_end"], 5);
        assert!(out["content"].as_str().unwrap().contains("随机抖动"));

        // read 全文（id 与文件名都能解析）
        let out = payload(&call(&s, "quillbox_read", json!({ "ref": id })));
        assert!(out["content"].as_str().unwrap().contains("## 雪崩"));

        // recall 命中：带标题路径与行区间
        let out = payload(&call(&s, "quillbox_recall", json!({ "query": "随机抖动" })));
        assert_eq!(out["found"], true);
        assert_eq!(out["hits"][0]["heading_path"], "缓存方案 > 雪崩");
        assert_eq!(out["hits"][0]["line_start"], 3);

        // recall 未命中：found=false
        let out = payload(&call(&s, "quillbox_recall", json!({ "query": "完全不存在的主题" })));
        assert_eq!(out["found"], false);
        assert_eq!(out["hits"].as_array().unwrap().len(), 0);

        // 覆盖写：保留 id，created=false
        let r = call(
            &s,
            "quillbox_write_doc",
            json!({ "title": "缓存方案", "body": "# 缓存方案\n\n## 雪崩\n\nTTL 加随机抖动与预热。\n" }),
        );
        let out = payload(&r);
        assert_eq!(out["created"], false);
        assert_eq!(out["id"], id);
    }

    #[test]
    fn strays_and_adopt_tools() {
        let root = temp_project("adopt");
        std::fs::write(root.join("排查报告.md"), "# 排查报告\n\n正文。\n").unwrap();
        let s = Server::at(&root);

        let out = payload(&call(&s, "quillbox_strays", json!({})));
        assert_eq!(out["count"], 1);
        assert_eq!(out["strays"][0]["rel_path"], "排查报告.md");

        // 预演不动文件
        let out = payload(&call(&s, "quillbox_adopt", json!({ "dry_run": true })));
        assert_eq!(out["moved"].as_array().unwrap().len(), 1);
        assert!(root.join("排查报告.md").exists());

        // 真正收编
        let out = payload(&call(&s, "quillbox_adopt", json!({})));
        assert_eq!(out["moved"][0]["to"], ".quillbox/docs/排查报告.md");
        assert!(!root.join("排查报告.md").exists());
        assert!(root.join(".quillbox/docs/排查报告.md").exists());

        let out = payload(&call(&s, "quillbox_status", json!({})));
        assert_eq!(out["strays"], 0);
        assert_eq!(out["expired"], 0);
    }

    #[test]
    fn guard_and_gc_preview_are_safe() {
        let root = temp_project("guard");
        let s = Server::at(&root);
        let out = payload(&call(&s, "quillbox_guard", json!({})));
        assert!(out["disk_total"].as_u64().unwrap() > 0);
        assert!(out["level"].as_str().is_some());

        let out = payload(&call(&s, "quillbox_gc_preview", json!({})));
        assert_eq!(out["dry_run"], true);
        assert!(out["note"].as_str().unwrap().contains("仅预演"));
        assert_eq!(out["trashed"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn cards_and_supersede_via_mcp() {
        let root = temp_project("cards");
        let s = Server::at(&root);
        // 证据文档
        let r = call(
            &s,
            "quillbox_write_doc",
            json!({ "title": "压测报告", "body": "# 压测报告\n\nP99 318ms。\n", "kind": "report" }),
        );
        assert_eq!(payload(&r)["created"], true);

        // 旧卡
        let old = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({
                "title": "缓存结论",
                "body": "# 缓存结论\n\n## 结论\n\n- 旧结论（证据：压测报告.md）\n",
                "kind": "card",
                "status": "active"
            }),
        ));
        let old_id = old["id"].as_str().unwrap().to_string();
        assert_eq!(old["rel_path"], ".quillbox/cards/缓存结论.md");

        // 新卡显式替代旧卡
        let new = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({
                "title": "缓存结论 v2",
                "body": "# 缓存结论 v2\n\n## 结论\n\n- 新结论（证据：压测报告.md）\n",
                "kind": "card",
                "status": "active",
                "supersedes": old_id
            }),
        ));
        assert_eq!(new["rel_path"], ".quillbox/cards/缓存结论-v2.md");

        // 旧卡被标记为 superseded（内容不动）
        let out = payload(&call(&s, "quillbox_list", json!({ "kind": "card" })));
        let files = out["files"].as_array().unwrap();
        let old_file = files.iter().find(|f| f["id"] == old_id.as_str()).unwrap();
        assert_eq!(old_file["status"], "superseded");
        let old_text =
            std::fs::read_to_string(root.join(".quillbox/cards/缓存结论.md")).unwrap();
        assert!(old_text.contains("旧结论"));

        // 新卡结论有证据 → 不应有 claim-without-evidence
        let lint = payload(&call(&s, "quillbox_lint", json!({})));
        assert!(lint["issues"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["rule"] != "claim-without-evidence"));
    }

    #[test]
    fn reuse_tool_finds_scripts_and_reports_absent() {
        let root = temp_project("reuse");
        std::fs::write(
            root.join(".quillbox/scripts/warmup.sh"),
            "#!/usr/bin/env bash\n# 缓存预热脚本\necho warm\n",
        )
        .unwrap();
        Project::open(&root).unwrap().sync().unwrap();
        let s = Server::at(&root);

        let out = payload(&call(&s, "quillbox_reuse", json!({ "query": "预热" })));
        assert_eq!(out["found"], true, "{out}");
        assert!(out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["scope"] == "project" && c["rel_path"].as_str().unwrap().ends_with("warmup.sh")));

        let out = payload(&call(&s, "quillbox_reuse", json!({ "query": "zzq-none-9182" })));
        assert_eq!(out["found"], false);
    }

    #[test]
    fn audit_tool_reports_events_and_files() {
        let root = temp_project("audit");
        std::fs::write(root.join("排查报告.md"), "# 排查报告\n\n正文。\n").unwrap();
        let s = Server::at(&root);
        let out = payload(&call(&s, "quillbox_adopt", json!({})));
        assert_eq!(out["moved"].as_array().unwrap().len(), 1);

        let rep = payload(&call(&s, "quillbox_audit", json!({ "days": 30 })));
        assert!(rep["totals"]["events"].as_u64().unwrap() >= 1);
        assert!(rep["by_action"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a[0] == "adopted"));
        assert!(rep["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rel_path"] == ".quillbox/docs/排查报告.md"));
    }

    #[test]
    fn import_tool_imports_bundle() {
        // 源项目：导出一个包
        let sroot = temp_project("imp-src");
        std::fs::write(sroot.join(".quillbox/docs/方案.md"), "# 方案\n\n内容。\n").unwrap();
        let sp = Project::open(&sroot).unwrap();
        sp.sync().unwrap();
        let sidx = sp.index().unwrap();
        let out = sroot.join("k.qbpkg");
        quillbox_core::bundle::export(&sp, &sidx, &Default::default(), &out).unwrap();

        // 目标项目：通过 MCP 导入
        let droot = temp_project("imp-dst");
        let s = Server::at(&droot);
        let rep = payload(&call(
            &s,
            "quillbox_import",
            json!({ "bundle": out.to_string_lossy(), "dry_run": true }),
        ));
        assert_eq!(rep["imported"].as_array().unwrap().len(), 1);
        assert!(!droot.join(".quillbox/docs/方案.md").exists());

        let rep = payload(&call(
            &s,
            "quillbox_import",
            json!({ "bundle": out.to_string_lossy() }),
        ));
        assert_eq!(rep["imported"].as_array().unwrap().len(), 1);
        assert!(droot.join(".quillbox/docs/方案.md").exists());
        let list = payload(&call(&s, "quillbox_list", json!({})));
        assert_eq!(list["count"], 1);
    }

    #[test]
    fn context_tool_respects_budget() {
        let root = temp_project("context");
        let long = "缓存雪崩来自大量键在同一秒过期，需要在 TTL 上加入随机抖动并分散过期时间。".repeat(6);
        std::fs::write(root.join(".quillbox/docs/缓存方案.md"), format!("# 缓存方案\n\n{long}\n")).unwrap();
        Project::open(&root).unwrap().sync().unwrap();
        let s = Server::at(&root);

        let out = payload(&call(&s, "quillbox_context", json!({ "query": "缓存雪崩", "budget": 200 })));
        assert!(out["tokens_used"].as_u64().unwrap() <= 200, "{out}");
        assert!(out["text"].as_str().unwrap().contains("#L"));
        assert!(out["truncated"].as_bool().is_some());

        let big = payload(&call(&s, "quillbox_context", json!({ "query": "缓存雪崩", "budget": 5000 })));
        assert!(big["items"].as_array().unwrap().iter().any(|i| i["level"] == "full"));
        assert!(big["tokens_used"].as_u64().unwrap() <= 5000);
    }

    #[test]
    fn write_doc_reports_similar_documents() {
        let root = temp_project("similar");
        let s = Server::at(&root);
        let body_a = "# 缓存方案\n\n本文档描述缓存方案：采用两级缓存，并在 TTL 上加入随机抖动以规避雪崩。\n";
        payload(&call(
            &s,
            "quillbox_write_doc",
            json!({ "title": "方案A", "body": body_a, "filename": "方案A.md" }),
        ));
        let body_b = "# 缓存方案\n\n本文档描述缓存方案：采用两级缓存，并在 TTL 上加入随机抖动以规避缓存雪崩。\n";
        let out = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({ "title": "方案B", "body": body_b, "filename": "方案B.md" }),
        ));
        let sim = out["similar"].as_array().unwrap();
        assert!(
            sim.iter().any(|x| x["rel_path"] == ".quillbox/docs/方案A.md"
                && x["jaccard"].as_f64().unwrap() >= 0.45),
            "应提示相似文档: {out}"
        );
        // G6 写时演化建议：相似文档给出 strengthen / merge 建议（只建议，不自动改）
        let evo = out["evolution"].as_array().unwrap();
        assert!(!evo.is_empty(), "应给出演化建议: {out}");
        assert!(
            evo.iter().any(|e| {
                e["rel_path"] == ".quillbox/docs/方案A.md"
                    && matches!(e["action"].as_str(), Some("strengthen_link") | Some("merge_or_supersede"))
            }),
            "{out}"
        );
        // G4 统一 ValidationOutcome：写后对本文件 lint
        assert!(out["validation"]["passed"].is_boolean(), "{out}");
        assert!(out["validation"]["messages"].is_array(), "{out}");
    }

    #[test]
    fn recall_reports_confidence_and_flags_dispersed_hits() {
        let root = temp_project("conf");
        let s = Server::at(&root);
        // 三篇几乎相同的文档 → 模糊查询命中分散 → 低置信度
        for name in ["方案一", "方案二", "方案三"] {
            payload(&call(
                &s,
                "quillbox_write_doc",
                json!({
                    "title": name,
                    "filename": format!("{name}.md"),
                    "body": format!("# {name}\n\n灰度发布流程说明：先切百分之五流量，观察十分钟再放量。\n")
                }),
            ));
        }
        let amb = payload(&call(&s, "quillbox_recall", json!({ "query": "灰度发布 流程", "limit": 5 })));
        assert_eq!(amb["found"], true, "{amb}");
        assert_eq!(amb["confidence"]["low"], true, "{amb}");
        assert!(amb["note"].as_str().unwrap().contains("置信度"), "{amb}");

        // 一篇独特词文档 → 明确赢家 → 高置信度
        payload(&call(
            &s,
            "quillbox_write_doc",
            json!({
                "title": "熔断预案",
                "filename": "熔断预案.md",
                "body": "# 熔断预案\n\n熔断器降级时返回兜底数据，并通知值班。\n"
            }),
        ));
        let clear = payload(&call(&s, "quillbox_recall", json!({ "query": "熔断器 兜底" })));
        assert_eq!(clear["found"], true, "{clear}");
        assert_eq!(clear["confidence"]["low"], false, "{clear}");
        assert!(clear["confidence"]["confidence"].as_f64().unwrap() > 0.35, "{clear}");
        assert_eq!(clear["note"], "", "{clear}");
    }

    #[test]
    fn preflight_and_proposal_tools_flow() {
        let root = temp_project("preflight");
        std::fs::write(
            root.join("游离说明.md"),
            "# 游离说明\n\n这是根目录的游离产物内容，用来验证提案与门禁。\n",
        )
        .unwrap();
        Project::open(&root).unwrap().sync().unwrap();
        let s = Server::at(&root);

        let rep = payload(&call(&s, "quillbox_preflight", json!({})));
        assert_eq!(rep["ok"], false);
        assert!(rep["strays"].as_u64().unwrap() >= 1);

        let pr = payload(&call(
            &s,
            "quillbox_propose",
            json!({ "kind": "adopt_all", "reason": "收尾" }),
        ));
        assert!(pr["id"].as_str().unwrap().starts_with("pr-"));
        assert!(pr["preview"].as_str().unwrap().contains("游离产物"));
        assert!(root.join("游离说明.md").exists(), "propose 不能执行副作用");

        // 刻意不提供 approve 工具：未知工具返回 isError
        let r = call(&s, "quillbox_approve", json!({}));
        assert_eq!(r["isError"], true);

        let list = payload(&call(&s, "quillbox_proposals", json!({})));
        assert_eq!(list["count"], 1);
    }

    fn list_tool_names(server: &Server) -> Vec<String> {
        let resp = server
            .handle_message(&json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list"}))
            .unwrap();
        resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    fn error_json(result: &Value) -> Value {
        assert_eq!(result["isError"], true, "预期工具报错：{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap_or_else(|e| panic!("错误 text 应为结构化 JSON（{e}）：{text}"))
    }

    #[test]
    fn profiles_whitelist_order_annotations_and_descriptions() {
        let core = tool_specs_for_profile("core");
        let unknown = tool_specs_for_profile("bogus");
        let empty = tool_specs_for_profile("");
        assert_eq!(core.len(), 18);
        assert_eq!(unknown.len(), 18);
        assert_eq!(empty.len(), 18);
        let core_names: Vec<&str> = core.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(core_names, CORE_TOOL_NAMES.to_vec());
        assert_eq!(
            tool_specs_for_profile("bogus")[5]["name"],
            tool_specs_for_profile("core")[5]["name"]
        );

        let ro = tool_specs_for_profile("readonly");
        assert_eq!(ro.len(), 8);
        let ro_names: Vec<&str> = ro.iter().map(|t| t["name"].as_str().unwrap()).collect();
        let expected_ro: Vec<&str> = CORE_TOOL_NAMES
            .iter()
            .copied()
            .filter(|n| READONLY_TOOL_NAMES.contains(n))
            .collect();
        assert_eq!(ro_names, expected_ro);

        let full = tool_specs_for_profile("full");
        assert_eq!(full.len(), 22);
        for (i, n) in CORE_TOOL_NAMES.iter().enumerate() {
            assert_eq!(full[i]["name"], *n);
        }
        for (j, n) in EXTENDED_TOOL_NAMES.iter().enumerate() {
            assert_eq!(full[18 + j]["name"], *n);
        }

        for specs in [&core, &ro, &full] {
            for t in specs {
                for k in ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"] {
                    assert!(t["annotations"][k].is_boolean(), "{} 缺 {k}", t["name"]);
                }
                assert_eq!(t["annotations"]["destructiveHint"], json!(false));
                assert!(t["description"]
                    .as_str()
                    .unwrap()
                    .contains("何时不要用我："), "{} 缺少何时不要用我", t["name"]);
            }
        }
        let find = |specs: &[Value], name: &str| {
            specs.iter().find(|t| t["name"] == name).unwrap().clone()
        };
        assert_eq!(find(&full, "quillbox_doctor")["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(find(&full, "quillbox_disk_ledger")["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(find(&full, "quillbox_review_queue")["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(find(&full, "quillbox_hook_test")["annotations"]["readOnlyHint"], json!(false));
        assert_eq!(find(&full, "quillbox_hook_test")["inputSchema"]["properties"]["execute"]["default"], json!(false));

        let wd = find(&core, "quillbox_write_doc");
        for k in ["redact", "never_inject", "source_path"] {
            assert!(wd["inputSchema"]["properties"].get(k).is_some(), "write_doc 缺 {k}");
        }
        assert_eq!(wd["inputSchema"]["required"], json!(["title", "body"]));
        assert_eq!(wd["annotations"]["readOnlyHint"], json!(false));
        for n in ["quillbox_adopt", "quillbox_import", "quillbox_propose"] {
            assert_eq!(find(&core, n)["annotations"]["readOnlyHint"], json!(false));
        }
        let pr = find(&core, "quillbox_propose");
        assert!(pr["inputSchema"]["properties"]["kind"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("clean_dirs")));
        assert!(pr["description"].as_str().unwrap().contains("args_sha256"));

        let rc = find(&core, "quillbox_recall");
        assert!(rc["description"].as_str().unwrap().contains("块级检索"));
        for t in &core {
            if matches!(
                t["name"].as_str().unwrap(),
                "quillbox_recall" | "quillbox_read" | "quillbox_context" | "quillbox_lint" | "quillbox_audit" | "quillbox_handoff"
            ) {
                assert!(t["inputSchema"]["properties"]["max_return_tokens"].is_object(), "{}", t["name"]);
                assert!(t["inputSchema"]["properties"]["offload"].is_object(), "{}", t["name"]);
            }
        }
    }

    #[test]
    fn profile_whitelist_enforced_on_server_calls() {
        let root = temp_project("profile-guard");
        let ro = Server::at(&root).with_profile("readonly");
        assert_eq!(ro.profile(), "readonly");
        assert_eq!(list_tool_names(&ro).len(), 8);

        let r = call(&ro, "quillbox_write_doc", json!({"title": "越权写入", "body": "# x\n正文"}));
        let e = error_json(&r);
        assert_eq!(e["code"], "tool_not_in_profile");
        assert_eq!(e["profile"], "readonly");
        assert!(e["error"].as_str().unwrap().contains("quillbox_write_doc"));
        assert!(e["hint"].as_str().unwrap().contains("profile=core"));
        let p = Project::open(&root).unwrap();
        assert!(p.index().unwrap().all().unwrap().is_empty(), "越权调用绝不能落盘");

        // full 专属工具在 core / readonly 下均不可调用
        let core = Server::at(&root);
        assert_eq!(core.profile(), "core");
        assert_eq!(list_tool_names(&core).len(), 18);
        assert_eq!(core.max_return_tokens(), 8000);
        let e2 = error_json(&call(&core, "quillbox_doctor", json!({})));
        assert_eq!(e2["code"], "tool_not_in_profile");
        assert_eq!(e2["profile"], "core");
        let e3 = error_json(&call(&ro, "quillbox_review_queue", json!({})));
        assert_eq!(e3["code"], "tool_not_in_profile");

        // 任何档位都不存在审批工具：返回 isError
        let full = Server::at(&root).with_profile("full");
        assert_eq!(full.profile(), "full");
        assert_eq!(list_tool_names(&full).len(), 22);
        assert_eq!(call(&full, "quillbox_approve", json!({}))["isError"], true);
        assert_eq!(call(&full, "quillbox_verify", json!({}))["isError"], true);

        // 未知 profile 安全回退 core
        let fb = Server::at(&root).with_profile("totally-unknown");
        assert_eq!(fb.profile(), "core");
        assert_eq!(list_tool_names(&fb).len(), 18);
    }

    #[test]
    fn secret_gate_block_redact_and_flag_protection() {
        let root = temp_project("secret-gate");
        let s = Server::at(&root);
        let secret = "sk-ABCDEFGHIJKLMNOP1234567890";
        let body = format!("# 配置说明\n\n上游密钥 key = {secret} 请妥善保管。\n");

        // 1) 默认拦截：不落文件、不进索引
        let r = call(
            &s,
            "quillbox_write_doc",
            json!({"title": "机密配置", "body": body, "filename": "机密配置.md"}),
        );
        let e = error_json(&r);
        assert_eq!(e["ok"], false);
        assert_eq!(e["code"], "secret_blocked");
        assert!(!e["hits"].as_array().unwrap().is_empty());
        assert!(!root.join(".quillbox/docs/机密配置.md").exists(), "被拦截文件绝不能写盘");
        let p = Project::open(&root).unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        assert!(idx.all().unwrap().is_empty(), "被拦截密钥绝不能进入索引");
        drop(idx);

        // 2) redact=true 脱敏后落盘，正文不含明文密钥
        let out = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "机密配置", "body": body, "filename": "机密配置.md", "redact": true}),
        ));
        assert_eq!(out["redacted"], true, "{out}");
        assert_eq!(out["secret_gate"]["action"], "redacted");
        let on_disk = std::fs::read_to_string(root.join(".quillbox/docs/机密配置.md")).unwrap();
        assert!(!on_disk.contains(secret), "落盘文件不得残留明文凭据：{on_disk}");
        assert!(out["validation"]["passed"].is_boolean());

        // 3) 标记 never_inject=true 后，MCP 传 false 也不能清除
        payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "标记保护", "body": "# 标记保护\n\n内容甲。\n", "filename": "标记保护.md", "never_inject": true}),
        ));
        let again = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "标记保护", "body": "# 标记保护\n\n内容乙。\n", "filename": "标记保护.md", "never_inject": false}),
        ));
        assert_eq!(again["never_inject"], true);

        // 手工把该文件放进外部隔离区，再经 MCP 覆盖写 → quarantine 仍为 true
        let p = Project::open(&root).unwrap();
        let abs = p.abs(".quillbox/docs/标记保护.md");
        let mut m = meta_io::load(&abs).unwrap().meta;
        assert!(m.never_inject);
        m.quarantine = true;
        m.provenance = "external".to_string();
        meta_io::update_meta(&abs, &m).unwrap();
        p.sync().unwrap();

        let third = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "标记保护", "body": "# 标记保护\n\n内容丙。\n", "filename": "标记保护.md"}),
        ));
        assert_eq!(third["quarantine"], true);
        assert_eq!(third["never_inject"], true);

        // 4) quarantine_only / stale_source_only / list 新字段
        let ql = payload(&call(&s, "quillbox_list", json!({"quarantine_only": true})));
        assert_eq!(ql["count"], 1, "{ql}");
        assert_eq!(ql["files"][0]["quarantine"], true);
        assert_eq!(ql["files"][0]["provenance"], "external");
        let ql2 = payload(&call(&s, "quillbox_list", json!({"quarantine_only": false})));
        assert_eq!(ql2["count"], 2);
        assert!(ql2["files"].as_array().unwrap().iter().all(|f| f["never_inject"].is_boolean()));

        // source_path 绑定与源变更 stale_source_only
        std::fs::write(root.join("upstream.txt"), "版本一内容").unwrap();
        payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "带源摘要", "body": "# 带源摘要\n\n来自上游。\n", "source_path": "upstream.txt"}),
        ));
        let stale0 = payload(&call(&s, "quillbox_list", json!({"stale_source_only": true})));
        assert_eq!(stale0["count"], 0);
        std::fs::write(root.join("upstream.txt"), "版本二内容已修改").unwrap();
        let stale1 = payload(&call(&s, "quillbox_list", json!({"stale_source_only": true})));
        assert_eq!(stale1["count"], 1, "{stale1}");
        let rq = review_queue_value(&p, &p.index().unwrap(), Some("stale_source")).unwrap();
        assert_eq!(rq["total"], 1);
    }

    #[test]
    fn write_doc_source_freshness_reported() {
        let root = temp_project("src-fresh");
        std::fs::write(root.join("origin.md"), "# 原始来源\n\nABC\n").unwrap();
        let s = Server::at(&root);
        let out = payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "源摘要", "body": "# 源摘要\n\n概括。\n", "source_path": "origin.md"}),
        ));
        assert_eq!(out["source_freshness"]["has_source"], true);
        assert_eq!(out["source_freshness"]["fresh"], true);
        assert_eq!(out["source_freshness"]["checked"], true);
        assert_eq!(out["redacted"], false);
        assert_eq!(out["secret_gate"]["action"], "allow");
    }

    #[test]
    fn offload_roundtrip_read_slice_traversal_and_opt_out() {
        let root = temp_project("offload");
        let s = Server::at(&root);
        for i in 0..6 {
            let para = format!(
                "缓存雪崩治理第 {i} 节：需要在 TTL 上增加随机抖动并配合多级缓存预热，避免同一时刻大量键同时失效。\
                 本节补充说明容量水位、回源限流、熔断降级与值班响应细则。"
            )
            .repeat(4);
            payload(&call(
                &s,
                "quillbox_write_doc",
                json!({"title": format!("缓存雪崩专篇{i}"), "filename": format!("专篇{i}.md"), "body": format!("# 缓存雪崩专篇{i}\n\n{para}\n")}),
            ));
        }

        // 低预算触发 JSON 落盘
        let out = payload(&call(
            &s,
            "quillbox_recall",
            json!({"query": "缓存雪崩", "limit": 6, "max_return_tokens": 700}),
        ));
        assert_eq!(out["offloaded"], true, "{out}");
        assert_eq!(out["full_format"], "json");
        let full_ref = out["full_ref"].as_str().unwrap().to_string();
        assert!(full_ref.starts_with(".quillbox/cache/mcp-out/") && full_ref.ends_with(".json"));
        assert!(out["summary"].as_str().unwrap().contains("完整结果已落盘"));
        assert!(out["original_tokens_estimate"].as_u64().unwrap() > out["budget_tokens"].as_u64().unwrap());
        assert!(root.join(&full_ref).is_file(), "落盘文件必须真实存在");

        // quillbox_read 读取 full_ref 行片段与全文
        let sliced = payload(&call(
            &s,
            "quillbox_read",
            json!({"ref": full_ref, "line_start": 1, "line_end": 20, "offload": false}),
        ));
        assert_eq!(sliced["offload_file"], true);
        assert_eq!(sliced["line_start"], 1);
        assert_eq!(sliced["line_end"], 20);
        assert_eq!(sliced["content"].as_str().unwrap().lines().count(), 20);
        assert!(sliced["total_lines"].as_u64().unwrap() > 20);

        let whole = payload(&call(&s, "quillbox_read", json!({"ref": full_ref, "offload": false})));
        let reconstructed: Value = serde_json::from_str(whole["content"].as_str().unwrap()).unwrap();
        assert_eq!(reconstructed["query"], "缓存雪崩");
        assert!(reconstructed["hits"].as_array().unwrap().len() >= 2);

        // 目录穿越一律拒绝（isError=true）
        let trav = call(
            &s,
            "quillbox_read",
            json!({"ref": ".quillbox/cache/mcp-out/../../../Cargo.toml", "offload": false}),
        );
        assert_eq!(trav["isError"], true, "目录穿越必须拒绝：{trav}");
        let trav2 = call(
            &s,
            "quillbox_read",
            json!({"ref": ".quillbox\\cache\\mcp-out\\..\\..\\..\\Cargo.toml", "offload": false}),
        );
        assert_eq!(trav2["isError"], true);

        // offload=false 强制内联不落盘
        let inline = payload(&call(
            &s,
            "quillbox_recall",
            json!({"query": "缓存雪崩", "limit": 6, "max_return_tokens": 512, "offload": false}),
        ));
        assert!(inline.get("offloaded").is_none(), "offload:false 不得落盘");
        assert!(inline["hits"].is_array());

        // context 带 text → 落盘 .md（markdown）并可按行回读
        let ctx_out = payload(&call(
            &s,
            "quillbox_context",
            json!({"query": "缓存雪崩", "budget": 4000, "max_return_tokens": 512}),
        ));
        assert_eq!(ctx_out["offloaded"], true, "{ctx_out}");
        assert_eq!(ctx_out["full_format"], "markdown");
        assert!(ctx_out["full_ref"].as_str().unwrap().ends_with(".md"));
        assert!(ctx_out["summary"].as_str().unwrap().contains("章节目录"));
        let md_read = payload(&call(
            &s,
            "quillbox_read",
            json!({"ref": ctx_out["full_ref"], "line_start": 1, "line_end": 5}),
        ));
        assert_eq!(md_read["offload_file"], true);
        assert_eq!(md_read["content"].as_str().unwrap().lines().count(), 5);

        // 清扫不会触碰 mcp-out 之外的文件
        std::fs::write(root.join(".quillbox/cache/keep-me.txt"), "重要缓存标记").unwrap();
        offload::sweep_offload_cache_now(&root);
        assert!(root.join(".quillbox/cache/keep-me.txt").exists());
        assert!(root.join(&full_ref).exists(), "新写入的落盘文件不应被立即清除");
    }

    #[test]
    fn recall_never_inject_and_full_confidence_fields() {
        let root = temp_project("recall-fields");
        let p = Project::open(&root).unwrap();
        std::fs::write(
            root.join(".quillbox/docs/普通.md"),
            "# 普通文档\n\n量子香蕉保鲜方法讨论。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/docs/禁注.md"),
            "# 禁注文档\n\n量子香蕉保鲜绝密配方。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let abs = p.abs(".quillbox/docs/禁注.md");
        let mut m = meta_io::load(&abs).unwrap().meta;
        m.never_inject = true;
        meta_io::update_meta(&abs, &m).unwrap();
        p.sync().unwrap();
        drop(p);

        let s = Server::at(&root);
        let out = payload(&call(&s, "quillbox_recall", json!({"query": "量子香蕉保鲜"})));
        assert_eq!(out["filtered_never_inject"], 1, "{out}");
        assert!(out["hits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["rel_path"] != ".quillbox/docs/禁注.md"));
        assert!(out["tier"].is_string());
        assert!(out["confidence_detail"]["tier"].is_string());
        assert!(out["timing_us"]["t_total_us"].is_u64());
        assert!(out["timing_ms"].is_number());
        assert!(out["tried_queries"].is_array());
        assert!(out["abstain"].is_boolean());
        for k in ["confidence", "low", "margin", "concentration"] {
            assert!(out["confidence"][k].is_number() || k == "low" && out["confidence"][k].is_boolean(), "{k}");
        }
        assert!(out["hits"][0]["untrusted"].is_boolean());
        assert!(out["hits"][0]["stale_source"].is_boolean());
    }

    #[test]
    fn handoff_negative_knowledge_save_and_load_latest() {
        let root = temp_project("handoff-input");
        let s = Server::at(&root);
        let out = payload(&call(
            &s,
            "quillbox_handoff",
            json!({
                "days": 7,
                "goal": "完成缓存改造",
                "next_step": "补充压测并复核报告",
                "run_notes": "本地 dev 已跑通",
                "touched_files": [".quillbox/docs/缓存方案.md"],
                "verified_paths": [".quillbox/docs/缓存方案.md"],
                "excluded_hypotheses": ["排除 DNS 解析抖动"],
                "failed_attempts": [
                    "把重试次数调到 5 次：引发重试风暴",
                    "改用 UDP 广播|可靠性不达标",
                    "纯文本失败记录",
                    {"attempt": "对象式失败尝试", "reason": "对象原因"},
                    "C:\\temp\\build.log 编译失败"
                ],
                "save": true,
                "offload": false
            }),
        ));
        assert_eq!(out["goal"], "完成缓存改造");
        assert_eq!(out["next_step"], "补充压测并复核报告");
        assert_eq!(out["touched_files"][0], ".quillbox/docs/缓存方案.md");
        assert_eq!(out["excluded_hypotheses"][0], "排除 DNS 解析抖动");
        let fa = out["failed_attempts"].as_array().unwrap();
        assert_eq!(fa.len(), 5, "{fa:?}");
        assert_eq!(fa[0]["attempt"], "把重试次数调到 5 次");
        assert_eq!(fa[0]["reason"], "引发重试风暴");
        assert_eq!(fa[1]["attempt"], "改用 UDP 广播");
        assert_eq!(fa[1]["reason"], "可靠性不达标");
        assert_eq!(fa[2]["reason"], "");
        assert_eq!(fa[3]["attempt"], "对象式失败尝试");
        assert!(fa[4]["attempt"].as_str().unwrap().contains("C:\\temp"), "Windows 盘符冒号不能被误切");
        assert!(out["saved_path"].as_str().unwrap().ends_with("latest.json"));
        assert!(out["text"].as_str().unwrap().contains("缓存"));

        let p = Project::open(&root).unwrap();
        let latest = handoff::load_latest(&p, 24).unwrap().expect("save 后应能读回 latest");
        assert_eq!(latest.goal, "完成缓存改造");
        assert_eq!(latest.failed_attempts.len(), 5);

        // save 默认 false 时不写快照
        let root2 = temp_project("handoff-nosave");
        let s2 = Server::at(&root2);
        let o2 = payload(&call(&s2, "quillbox_handoff", json!({"offload": false})));
        assert!(o2.get("saved_path").is_none());
        let p2 = Project::open(&root2).unwrap();
        assert!(handoff::load_latest(&p2, 24).unwrap().is_none());
    }

    #[test]
    fn propose_clean_dirs_preview_detail_and_args_hash() {
        let root = temp_project("propose-clean");
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "console.log(1)\n").unwrap();
        let s = Server::at(&root);
        let out = payload(&call(
            &s,
            "quillbox_propose",
            json!({
                "kind": "clean_dirs",
                "reason": "磁盘账本提示可清理依赖目录",
                "args": {"paths": ["node_modules"], "min_idle_days": 0},
                "offload": false
            }),
        ));
        assert_eq!(out["kind"], "clean_dirs");
        assert_eq!(out["status"], "pending");
        assert!(out["preview_detail"]["summary"].is_string(), "{out}");
        assert!(out["preview_detail"]["preview"]["paths"].is_array());
        assert!(out["preview_detail"]["risk_level"].is_string());

        let p = Project::open(&root).unwrap();
        let idx = p.index().unwrap();
        let pr = idx
            .proposal(out["id"].as_str().unwrap())
            .unwrap()
            .expect("提案已入库");
        assert_eq!(pr.args_sha256.len(), 64);
        assert_eq!(pr.args_sha256, meta_io::content_hash(&pr.args));
        assert!(root.join("node_modules/pkg/index.js").exists(), "提案不能执行副作用");
    }

    #[test]
    fn full_profile_four_new_tools_and_context_pack_fields() {
        let root = temp_project("full-tools");
        let s = Server::at(&root)
            .with_profile("full")
            .with_max_return_tokens(500_000);

        let d = payload(&call(&s, "quillbox_doctor", json!({"scope": "all", "offload": false})));
        assert!(d["score"].is_number());
        assert!(d["checks"].is_array());
        assert_eq!(d["mcp_self"]["profiles"]["core"]["tool_count"], 18);
        assert_eq!(d["mcp_self"]["profiles"]["readonly"]["tool_count"], 8);
        assert_eq!(d["mcp_self"]["profiles"]["full"]["tool_count"], 22);
        assert!(d["mcp_self"]["profiles"]["core"]["total_tokens"].as_u64().unwrap() > 0);

        let d_mcp = payload(&call(&s, "quillbox_doctor", json!({"scope": "mcp", "offload": false})));
        assert!(d_mcp["checks"].is_array());

        // 默认静态不执行
        let h_static = payload(&call(&s, "quillbox_hook_test", json!({"command": "echo ok"})));
        assert_eq!(h_static["executed"], false);
        assert_eq!(h_static["pitfalls"].as_array().unwrap().len(), 10);
        assert!(h_static["receipt"].as_str().unwrap().contains("receipt") || !h_static["receipt_hash"].as_str().unwrap().is_empty());

        // 对象 input_json 自动序列化；--static 下传入对象不报错
        let h_obj = payload(&call(
            &s,
            "quillbox_hook_test",
            json!({"command": "echo ok", "input_json": {"tool_name": "Bash", "tool_input": {"command": "ls"}}}),
        ));
        assert_eq!(h_obj["executed"], false);

        let ledger = payload(&call(&s, "quillbox_disk_ledger", json!({"offload": false})));
        assert!(ledger["disk_total"].as_u64().unwrap() > 0);
        assert!(ledger["safe_bytes"].is_u64());
        assert!(ledger["confirm_bytes"].is_u64());
        assert!(ledger["protected_bytes"].is_u64());
        assert!(ledger["index_ratio"].is_number());
        assert!(ledger["note"].as_str().unwrap().contains("只读账本"));

        // review_queue 与共享函数逐字节一致
        payload(&call(
            &s,
            "quillbox_write_doc",
            json!({"title": "待审文档", "body": "# 待审文档\n\n正文。\n"}),
        ));
        let abs_dir = root.join(".quillbox/docs");
        assert!(abs_dir.exists());
        // 通过人工写盘修改 quarantine 后再同步
        let doc_path = std::fs::read_dir(&abs_dir).unwrap().next().unwrap().unwrap().path();
        let mut m = meta_io::load(&doc_path).unwrap().meta;
        m.quarantine = true;
        meta_io::update_meta(&doc_path, &m).unwrap();
        let p = Project::open(&root).unwrap();
        p.sync().unwrap();
        drop(p);

        let rq_mcp = payload(&call(&s, "quillbox_review_queue", json!({"filter": "quarantine"})));
        let p = Project::open(&root).unwrap();
        let direct = review_queue_value(&p, &p.index().unwrap(), Some("quarantine")).unwrap();
        assert_eq!(rq_mcp, direct);
        assert_eq!(rq_mcp["total"], 1);
        assert_eq!(rq_mcp["counts"]["quarantine"], 1);
        drop(p);

        std::fs::write(
            root.join(".quillbox/docs/长文.md"),
            format!("# 长文\n\n{}", "缓存一致性需要版本号与失效广播配合。".repeat(80)),
        )
        .unwrap();
        Project::open(&root).unwrap().sync().unwrap();
        let ctx = payload(&call(
            &s,
            "quillbox_context",
            json!({"query": "缓存一致性", "budget": 200, "offload": false}),
        ));
        assert!(ctx["tokens_used"].as_u64().unwrap() <= 200);
        assert!(ctx["dropped"].is_array());
        assert!(ctx["timing"]["t_total_us"].is_u64());
        assert!(ctx["items"].is_array());
        assert!(ctx["text"].is_string());
    }

    #[test]
    fn no_project_gives_helpful_error() {
        let s = Server {
            root: None,
            profile: "core".to_string(),
            max_return_tokens: 8000,
        };
        let r = call(&s, "quillbox_status", json!({}));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("未找到 Quillbox 项目"));
    }
}
