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

use quillbox_core::index::{Filter, Index};
use quillbox_core::audit;
use quillbox_core::context as ctx_pack;
use quillbox_core::lint;
use quillbox_core::meta_io;
use quillbox_core::model::Status;
use quillbox_core::project::{sanitize_filename, slugify};
use quillbox_core::{adopt, guard, index, lifecycle, scan, trash, Entry, Project};
use serde_json::{json, Value};

pub const SERVER_NAME: &str = "quillbox";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PROTOCOL: &str = "2025-06-18";

pub struct Server {
    root: Option<PathBuf>,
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
        Server { root }
    }

    pub fn at(root: impl Into<PathBuf>) -> Server {
        Server {
            root: Some(root.into()),
        }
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
                "result": { "tools": tool_specs() }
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
            other => Err(format!("未知工具：{other}")),
        };
        match outcome {
            Ok(v) => json!({
                "content": [{ "type": "text", "text": pretty(&v) }],
                "isError": false
            }),
            Err(e) => json!({
                "content": [{ "type": "text", "text": format!("错误：{e}") }],
                "isError": true
            }),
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

        let fetch = (limit * 4).max(16);
        let explain = args.get("explain").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut confidence: Option<quillbox_core::hopfield::Confidence> = None;
        let mut hits = if explain {
            let hits = idx.search_chunks_explained(&query, fetch).map_err(err)?;
            confidence = hits.iter().find_map(|h| h.explain.as_ref()).map(|ex| {
                quillbox_core::hopfield::Confidence {
                    confidence: ex.confidence,
                    margin: ex.confidence_margin,
                    concentration: ex.confidence_concentration,
                    low: ex.low_confidence,
                    candidates: hits.len(),
                    top_attractor: 1,
                }
            });
            hits
        } else {
            match opt_str(args, "as_of") {
                Some(a) => idx
                    .search_chunks_as_of(&query, fetch, &normalize_as_of(&a))
                    .map_err(err)?,
                None => {
                    let (h, c) = idx.search_chunks_assessed(&query, fetch).map_err(err)?;
                    confidence = Some(c);
                    h
                }
            }
        };
        if let Some(k) = &kind {
            hits.retain(|h| h.kind.eq_ignore_ascii_case(k));
        }
        hits.truncate(limit);
        // 使用强化 + Hebbian 联想（同批命中）
        let hit_ids: Vec<String> = hits.iter().map(|h| h.file_id.clone()).collect();
        let _ = idx.record_recall(&hit_ids);
        let found = !hits.is_empty();
        let low_conf = confidence.as_ref().map(|c| c.low).unwrap_or(false);
        let note = if !found {
            "知识库里没有与查询相关的内容；请如实告知用户，不要编造。可以换个说法，或先用 quillbox_list 看看有哪些文档。"
        } else if low_conf {
            "检索置信度较低：命中较分散，建议核对出处、人工复核或换个说法（explain:true 可看分数分解）。"
        } else {
            ""
        };

        Ok(json!({
            "query": query,
            "found": found,
            "note": note,
            "confidence": confidence,
            "hits": hits
                .iter()
                .map(|h| {
                    let mut v = json!({
                        "chunk_hash": h.chunk_hash,
                        "rel_path": h.rel_path,
                        "title": h.title,
                        "kind": h.kind,
                        "status": h.status,
                        "heading_path": h.heading_path,
                        "line_start": h.line_start,
                        "line_end": h.line_end,
                        "snippet": h.snippet
                    });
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
        let entries = idx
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
        let files: Vec<Value> = entries.iter().map(entry_brief).collect();
        Ok(json!({ "count": files.len(), "files": files }))
    }

    fn tool_read(&self, args: &Value) -> Result<Value, String> {
        let p = self.project()?;
        let idx = p.index().map_err(err)?;
        let r = req_str(args, "ref")?;
        let entry = resolve(&idx, &r)?;
        let loaded = meta_io::load(&p.abs(&entry.rel_path)).map_err(err)?;
        let lines: Vec<&str> = loaded.body.lines().collect();
        let total = lines.len();

        let slice = args.get("line_start").is_some() || args.get("line_end").is_some();
        let (ls, le, content) = if total == 0 {
            (1usize, 0usize, String::new())
        } else if slice {
            let ls = args
                .get("line_start")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(1)
                .clamp(1, total);
            let le = args
                .get("line_end")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(total)
                .clamp(ls, total);
            (ls, le, lines[ls - 1..le].join("\n"))
        } else {
            (1, total, loaded.body.clone())
        };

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
        let body = strip_frontmatter(body_raw.strip_prefix('\u{feff}').unwrap_or(&body_raw)).to_string();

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
                m
            }
        };
        if let Some(s) = opt_str(args, "supersedes") {
            meta.supersedes = s;
        }
        meta.hash = meta_io::content_hash(&body);
        meta_io::save(&path, &meta, &body).map_err(err)?;

        // 写入时近重复提示（advisory）：与现有文档 token 集合 Jaccard ≥ 0.45
        let sim_pairs = quillbox_core::similar::top_similar(&p, &idx, &body, Some(&rel), 3)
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
            "validation": validation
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
        Ok(json!({
            "id": pr.id,
            "kind": pr.kind,
            "status": pr.status,
            "preview": prev,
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
        let pack = quillbox_core::handoff::build(&p, &idx, days).map_err(err)?;
        serde_json::to_value(&pack).map_err(err)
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
}

// ── 工具声明（tools/list） ───────────────────────────────────────────────

fn tool_specs() -> Vec<Value> {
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
                    "kind": { "type": "string", "enum": ["gc", "trash_purge", "adopt_all", "cache_clean"] },
                    "reason": { "type": "string", "description": "提议理由（写入台账与审计）" },
                    "args": { "type": "object", "description": "可选参数，如 {\"force\": true} 或 {\"days\": 0}" }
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

// ── 小工具 ──────────────────────────────────────────────────────────────

fn normalize_as_of(s: &str) -> String {
    let t = s.trim();
    if t.len() == 10 && t.as_bytes().get(4) == Some(&b'-') {
        format!("{t}T23:59:59Z")
    } else {
        t.to_string()
    }
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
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
        "updated": e.meta.updated
    })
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

    #[test]
    fn no_project_gives_helpful_error() {
        let s = Server { root: None };
        let r = call(&s, "quillbox_status", json!({}));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("未找到 Quillbox 项目"));
    }
}
