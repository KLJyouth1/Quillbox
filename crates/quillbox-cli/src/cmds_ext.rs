//! Wave 2 扩展子命令实现：doctor / hook / rules / disk / review-queue / verify / eval / bench / mcp-schema 与扩展 handoff。

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use quillbox_core::{diskledger, doctor, eval, guard, handoff, hookcheck, meta_io, proposals, ruleaudit};
use quillbox_core::{Error, Project, Result};
use quillbox_mcp::schema::schema_stats;
use serde_json::{json, Value};

#[derive(Subcommand)]
pub enum HookCmd {
    /// 审计项目内 .claude / .cursor 等 hook 配置（默认只静态审计，不执行脚本）
    Audit {
        /// 显式开启后会在沙箱中抽样试跑脚本（默认 false）
        #[arg(long)]
        execute: bool,
        /// 额外指定要扫描的 hook 配置文件路径（可重复）
        #[arg(long)]
        config: Vec<PathBuf>,
    },
    /// 对单条 hook 命令跑十坑标准测试（人类 CLI 默认沙箱实测；--static-only 只做静态检查）
    Test(HookTestArgs),
}

#[derive(Args)]
pub struct HookTestArgs {
    /// Hook 命令行（与 --file 二选一）
    #[arg(long, required_unless_present = "file", conflicts_with = "file")]
    pub command: Option<String>,
    /// 本地 hook 脚本文件路径（与 --command 二选一；自动转为可在沙箱执行的绝对路径命令）
    #[arg(long, conflicts_with = "command", required_unless_present = "command")]
    pub file: Option<PathBuf>,
    #[arg(long, default_value = "PreToolUse")]
    pub event: String,
    #[arg(long, default_value = "")]
    pub matcher: String,
    /// 自定义样例 stdin：内联 JSON 对象字符串，或指向 JSON 文件的路径
    #[arg(long)]
    pub input: Option<String>,
    #[arg(long, default_value = "")]
    pub on_failure: String,
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    /// 只做静态检查，不在沙箱执行命令
    #[arg(long)]
    pub static_only: bool,
}

#[derive(Subcommand)]
pub enum DiskCmd {
    /// 对项目内可清理目录提交 clean_dirs 提案（只登记预演，等人 qb approve）
    Propose {
        /// 逗号分隔的项目相对目录路径，如 "web/node_modules,target"
        #[arg(long)]
        paths: String,
        #[arg(long, default_value_t = 0.0)]
        min_idle_days: f64,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// 从隔离批次恢复目录（默认预演，--yes 真正恢复）
    Restore {
        batch_id: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args)]
pub struct VerifyArgs {
    /// 文件 id / 相对路径 / 文件名
    pub reference: String,
    /// 人工确认后解除外部隔离标记
    #[arg(long)]
    pub clear_quarantine: bool,
    /// 不刷新 TTL（只写 verified_at / source_hash，不改动 updated）
    #[arg(long)]
    pub no_extend_ttl: bool,
    /// 显式设置新的 TTL 天数
    #[arg(long, conflicts_with = "clear_ttl")]
    pub ttl_days: Option<i64>,
    /// 清除 TTL（改为长期有效）
    #[arg(long)]
    pub clear_ttl: bool,
    /// 标记永不注入检索/上下文（人类显式设置）
    #[arg(long, conflicts_with = "allow_inject")]
    pub never_inject: bool,
    /// 取消永不注入标记（人类显式放行）
    #[arg(long)]
    pub allow_inject: bool,
}

#[derive(Args)]
pub struct EvalArgs {
    /// 金标 JSONL 路径（默认 examples/eval/golden.jsonl）
    #[arg(long)]
    pub dataset: Option<PathBuf>,
    /// 原始语料目录：复制到隔离临时项目里评测（不污染源目录，跑完自动清理）
    #[arg(long)]
    pub vault: Option<PathBuf>,
    #[arg(long, default_value_t = 20)]
    pub max_k: usize,
    /// 跳过预热
    #[arg(long)]
    pub no_warmup: bool,
    /// 四路消融：bm25_baseline / contextual_bm25 / bm25_ppr / contextual_bm25_ppr
    #[arg(long)]
    pub ablation: bool,
    /// 把报告 JSON 写到指定路径（UTF-8 无 BOM，自动创建父目录）
    #[arg(long)]
    pub out: Option<PathBuf>,
}

#[derive(Args)]
pub struct BenchArgs {
    #[arg(long)]
    pub dataset: Option<PathBuf>,
    #[arg(long)]
    pub vault: Option<PathBuf>,
    #[arg(long, default_value_t = 1200)]
    pub budget: usize,
    #[arg(long)]
    pub out: Option<PathBuf>,
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn write_json_file<T: serde::Serialize>(path: &Path, v: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let text = serde_json::to_string_pretty(v)?;
    std::fs::write(path, format!("{text}\n"))?;
    Ok(())
}

fn mcp_self_value() -> Value {
    json!({
        "profiles": {
            "core": schema_stats("core"),
            "readonly": schema_stats("readonly"),
            "full": schema_stats("full"),
        }
    })
}

pub fn run_doctor(p: &Project, scope: &str, json_out: bool) -> Result<()> {
    let idx = p.index()?;
    let mut report = doctor::run(p, &idx, scope)?;
    report.mcp_self = Some(mcp_self_value());
    if json_out {
        return print_json(&report);
    }

    println!(
        "Quillbox Doctor 体检 · 健康分 {}/100  [{}]",
        report.score,
        if report.ok { "通过" } else { "未通过" }
    );
    println!(
        "摘要：错误 {} / 警告 {} / 提示 {} / 通过 {}（scope={}，耗时 {} ms）",
        report.summary.errors,
        report.summary.warns,
        report.summary.infos,
        report.summary.oks,
        scope,
        report.duration_ms
    );
    println!();
    for c in &report.checks {
        println!("[{}] {}", c.severity.to_ascii_uppercase(), c.title);
        println!("  结论：{}", c.conclusion);
        if !c.impact.is_empty() {
            println!("  影响：{}", c.impact);
        }
        let fix_part = match c.fix_command.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(cmd) => format!("{} — {}", c.action_label, cmd),
            None => c.action_label.clone(),
        };
        println!("  建议：{fix_part}");
        if !c.evidence.is_empty() {
            for ev in c.evidence.iter().take(5) {
                println!("  证据：{ev}");
            }
        }
    }

    println!("\nMCP schema token 小账（按 tools/list 单工具 JSON 序列化估算）");
    if let Some(profiles) = report.mcp_self.as_ref().and_then(|m| m.get("profiles")) {
        for name in ["readonly", "core", "full"] {
            let st = &profiles[name];
            println!(
                "  {:<8} 工具 {:>2} 个 · schema 约 {:>5} tokens（占 200k {}%）· annotations 完整 {}",
                name, st["tool_count"], st["total_tokens"], st["context_200k_pct"], st["annotations_complete"]
            );
        }
    }
    Ok(())
}

pub fn run_rules(p: &Project, strict: bool, json_out: bool) -> Result<()> {
    let report = ruleaudit::audit_rules(p)?;
    if json_out {
        print_json(&report)?;
    } else {
        println!(
            "规则文件审计 · 常驻 token 估算合计 {} · {}",
            report.total_resident_tokens_estimate,
            if report.ok { "未触发规则预算问题" } else { "存在问题（见下）" }
        );
        println!("口径说明：{}", report.basis_note);
        println!("\n规则文件矩阵");
        if report.matrix.is_empty() {
            println!("  （未发现受支持的规则文件）");
        }
        for r in &report.matrix {
            println!(
                "  {:<12} {:<10} {:>6} tok  预算 {:>7} B（有效 {:>7} B）  {}  [{}]",
                r.tool, r.status, r.est_tokens, r.budget_bytes, r.effective_bytes, r.rule_file, r.basis
            );
            for issue in &r.issues {
                println!("      ! {issue}");
            }
        }
        if !report.conflicts.is_empty() {
            println!("\n跨工具规则冲突（{}）", report.conflicts.len());
            for c in &report.conflicts {
                println!("  · {c}");
            }
        }
        if !report.suggestions.is_empty() {
            println!("\n瘦身与治理建议");
            for s in &report.suggestions {
                println!("  → {s}");
            }
        }
    }
    if strict && !report.ok {
        return Err(Error::Gate("rules".into()));
    }
    Ok(())
}

pub fn run_hook_audit(
    p: &Project,
    execute: bool,
    configs: &[PathBuf],
    json_out: bool,
) -> Result<()> {
    let extra: Option<&[PathBuf]> = if configs.is_empty() { None } else { Some(configs) };
    let report = hookcheck::audit_configs(p, extra, execute)?;
    if json_out {
        return print_json(&report);
    }

    println!(
        "Hook 配置审计 · 扫描配置文件 {} 个 · hook 组 {} 个（总数 {}）· 模式 {}",
        report.configs_scanned.len(),
        report.groups.len(),
        report.total_hooks,
        if execute { "含沙箱抽样试跑" } else { "纯静态审计（未执行脚本）" }
    );
    println!(
        "结果：{} · {}",
        if report.ok { "通过" } else { "发现问题" },
        if report.executed_samples { "已执行样例" } else { "未执行样例" }
    );
    for f in &report.configs_scanned {
        println!("  配置文件：{f}");
    }
    println!();
    for g in &report.groups {
        let cmd_short: String = g.command.chars().take(70).collect();
        let ellipsis = if g.command.chars().count() > 70 { "…" } else { "" };
        println!("[{}] {} matcher={}", g.config_file, g.event, g.matcher);
        println!(
            "    命令：{cmd_short}{ellipsis}  timeout={:?}  on_failure声明={}  脚本存在={:?}",
            g.timeout, g.has_on_failure_policy, g.script_exists
        );
        if g.issues.is_empty() {
            println!("    未发现静态问题");
        } else {
            for issue in &g.issues {
                println!(
                    "    [{}] {} ({})：{}",
                    issue.status.to_ascii_uppercase(),
                    issue.name,
                    issue.id,
                    issue.evidence
                );
                if !issue.advice.is_empty() && matches!(issue.status.as_str(), "fail" | "warn") {
                    println!("        建议：{}", issue.advice);
                }
            }
        }
        if !g.script_source_note.is_empty() {
            println!("    备注：{}", g.script_source_note);
        }
    }
    if !report.cross_hook_issues.is_empty() {
        println!("\n跨 hook 问题（{}）", report.cross_hook_issues.len());
        for issue in &report.cross_hook_issues {
            println!("  [{}] {}：{}", issue.status.to_ascii_uppercase(), issue.name, issue.evidence);
        }
    }
    if !report.summary.is_empty() {
        println!("\n摘要");
        for s in &report.summary {
            println!("  · {s}");
        }
    }
    Ok(())
}

/// 把 `--file` 脚本路径转成沙箱 cwd 无关的绝对路径命令字符串。
fn command_from_script_file(path: &Path) -> Result<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let abs = abs.canonicalize().unwrap_or(abs);
    let s = abs.to_string_lossy().to_string();
    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "py" => Ok(format!("python \"{s}\"")),
        "ps1" => Ok(s),
        "js" | "mjs" | "cjs" => Ok(format!("node \"{s}\"")),
        "sh" => Ok(format!("sh \"{s}\"")),
        _ => Ok(s),
    }
}

fn resolve_hook_input(raw: Option<&str>) -> Result<String> {
    let Some(raw) = raw else {
        return Ok(String::new());
    };
    let candidate = Path::new(raw);
    let text = if candidate.is_file() {
        std::fs::read_to_string(candidate)?
    } else {
        raw.to_string()
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => Ok(text),
        _ => Err(Error::Invalid(
            "输入样例必须是合法 JSON 对象，或指向 JSON 文件的路径".into(),
        )),
    }
}

pub fn run_hook_test(args: &HookTestArgs, json_out: bool) -> Result<()> {
    let command = match (&args.command, &args.file) {
        (Some(c), _) => c.clone(),
        (None, Some(f)) => command_from_script_file(f)?,
        (None, None) => {
            return Err(Error::Invalid(
                "请提供 --command <命令> 或 --file <脚本路径>".into(),
            ))
        }
    };
    let input_json = resolve_hook_input(args.input.as_deref())?;
    let spec = hookcheck::HookTestSpec {
        command,
        event: args.event.clone(),
        matcher: args.matcher.clone(),
        input_json,
        timeout_ms: args.timeout_ms.clamp(200, 60_000),
        execute: !args.static_only,
        on_failure: args.on_failure.clone(),
    };
    let report = hookcheck::test_hook(&spec)?;
    if json_out {
        print_json(&report)?;
    } else {
        println!("Hook 测试 · {}", if report.ok { "通过" } else { "未通过" });
        println!("命令：{}", report.command);
        println!("事件：{}  matcher：{}  模式：{}\n",
            report.event,
            report.matcher,
            if report.executed { "沙箱实测" } else { "纯静态（未执行）" });

        println!("── 测试回执 ─────────────────────────────");
        println!("{}", report.receipt);
        println!("receipt_hash: {}", report.receipt_hash);
        println!("────────────────────────────────────────\n");

        println!("十项标准检查（pitfalls）");
        for p in &report.pitfalls {
            println!(
                "  {:<10} {:<20} {:<8} {}",
                p.status.to_ascii_uppercase(),
                p.id,
                p.severity,
                p.name
            );
            if !p.evidence.is_empty() {
                println!("      证据：{}", p.evidence);
            }
            if !p.advice.is_empty() && matches!(p.status.as_str(), "fail" | "warn") {
                println!("      建议：{}", p.advice);
            }
        }

        if !report.runs.is_empty() {
            println!("\n实测样例摘要");
            for r in &report.runs {
                println!(
                    "  {} · 退出码 {:?} · verdict={} · 超时={} · JSON解析={}",
                    r.scenario, r.exit_code, r.verdict, r.timed_out, r.parsed_json
                );
                for line in r.stdout.lines().take(2) {
                    let short: String = line.chars().take(100).collect();
                    println!("      stdout> {short}");
                }
                for line in r.stderr.lines().take(2) {
                    let short: String = line.chars().take(100).collect();
                    println!("      stderr> {short}");
                }
            }
        }
        println!("\n注：沙箱目录 {}（退出时已自动清理）", report.sandbox_dir);
    }
    if !report.ok {
        return Err(Error::Gate("hook-test".into()));
    }
    Ok(())
}

pub fn run_disk(p: &Project, cmd: Option<&DiskCmd>, json_out: bool) -> Result<()> {
    match cmd {
        None => {
            let idx = p.index()?;
            let report = diskledger::ledger(p, &idx)?;
            if json_out {
                return print_json(&report);
            }
            println!(
                "磁盘账本 · 水位 {} · 磁盘剩余 {} / {}（{:.1}%）",
                report.level,
                guard::human(report.disk_free),
                guard::human(report.disk_total),
                report.free_pct
            );
            println!(
                "三档字节：safe {} · confirm {} · protected {}（项目内 cleanable + 受管缓存合计 {}）",
                guard::human(report.safe_bytes),
                guard::human(report.confirm_bytes),
                guard::human(report.protected_bytes),
                guard::human(report.total_bytes)
            );
            println!(
                ".quillbox 分账：总 {} · 索引 {} · 真源文档 {} · index_ratio {:.2}",
                guard::human(report.managed_bytes),
                guard::human(report.index_bytes),
                guard::human(report.docs_bytes),
                report.index_ratio
            );
            println!("\n目录明细");
            if report.items.is_empty() {
                println!("  （未发现统计对象）");
            }
            for it in &report.items {
                println!(
                    "  {:<10} {:<15} {:>10}  闲置 {:>6.1} 天  {}  {}  可清理={}",
                    it.tier,
                    it.category,
                    guard::human(it.bytes),
                    it.age_days,
                    if it.active { "活跃" } else { "非活跃" },
                    it.path,
                    it.cleanable
                );
                println!("      理由：{}", it.reason);
            }
            if !report.notes.is_empty() {
                println!("\n附注");
                for n in &report.notes {
                    println!("  · {n}");
                }
            }
        }
        Some(DiskCmd::Propose {
            paths,
            min_idle_days,
            reason,
        }) => {
            let list: Vec<String> = paths
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            if list.is_empty() {
                return Err(Error::Invalid(
                    "--paths 至少给出一个逗号分隔的项目内相对目录路径".into(),
                ));
            }
            let args_json = json!({"paths": list, "min_idle_days": min_idle_days}).to_string();
            let idx = p.index()?;
            let (pr, prev) = proposals::create(p, &idx, "clean_dirs", &args_json, reason)?;
            if json_out {
                print_json(&json!({"proposal": pr, "preview_summary": prev}))?;
            } else {
                println!("已登记提案 {}（kind={}，status={}）", pr.id, pr.kind, pr.status);
                println!("  预演摘要：{prev}");
                println!("  args_sha256：{}", pr.args_sha256);
                println!(
                    "请由人执行 qb approve {} 批准隔离清理（不批准绝不执行）；如需拒绝用 qb reject {}",
                    pr.id, pr.id
                );
            }
        }
        Some(DiskCmd::Restore { batch_id, yes }) => {
            let receipt = diskledger::restore_batch(p, batch_id, !yes)?;
            if json_out {
                return print_json(&receipt);
            }
            println!(
                "批次 {} 恢复{}",
                batch_id,
                if *yes { "结果" } else { "预演（加 --yes 真正恢复）" }
            );
            if *yes {
                println!(
                    "  已恢复 {} 项（{} 字节）",
                    receipt["restored_count"],
                    guard::human(receipt["bytes"].as_u64().unwrap_or(0))
                );
                if let Some(arr) = receipt["restored"].as_array() {
                    for item in arr {
                        println!("    ✓ {}", item["path"]);
                    }
                }
            } else if let Some(arr) = receipt["will_restore"].as_array() {
                println!("  将恢复 {} 项：", arr.len());
                for item in arr {
                    println!("    → {}", item["path"]);
                }
            }
            if let Some(skipped) = receipt["skipped"].as_array() {
                if !skipped.is_empty() {
                    println!("  跳过 {} 项：", skipped.len());
                    for s in skipped {
                        println!("    - {}（{}）", s["path"], s["reason"]);
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn run_review_queue(p: &Project, filter: Option<&str>, json_out: bool) -> Result<()> {
    let idx = p.index()?;
    let v = quillbox_mcp::review_queue_value(p, &idx, filter)?;
    if json_out {
        return print_json(&v);
    }
    println!(
        "待人工复核队列 · 共 {} 条{}",
        v["total"],
        filter
            .filter(|f| !f.trim().is_empty() && *f != "all")
            .map(|f| format!("（filter={f}）"))
            .unwrap_or_default()
    );
    let c = &v["counts"];
    println!(
        "分类计数：stale_source={} · quarantine={} · expired={} · long_draft={} · never_inject={}\n",
        c["stale_source"], c["quarantine"], c["expired"], c["long_draft"], c["never_inject"]
    );
    if let Some(items) = v["items"].as_array() {
        if items.is_empty() {
            println!("当前没有待复核条目。");
        }
        for it in items {
            let flags = it["flags"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            println!("  [{flags}] {}  {}", it["title"], it["rel_path"]);
            if let Some(reasons) = it["reasons"].as_array() {
                for r in reasons {
                    println!("      原因：{}", r.as_str().unwrap_or(""));
                }
            }
        }
    }
    println!("\n放行隔离 / 核对源请由人执行：qb verify <id或路径> --clear-quarantine（MCP 不提供解除接口）");
    Ok(())
}

pub fn run_verify(p: &Project, args: &VerifyArgs, json_out: bool) -> Result<()> {
    let idx = p.index()?;
    let entry = resolve_entry(&idx, &args.reference)?;
    let abs = p.abs(&entry.rel_path);
    let mut meta = meta_io::load(&abs)?.meta;
    let keep_id = meta.id.clone();

    meta_io::human_verify_source(
        &p.root,
        &mut meta,
        args.clear_quarantine,
        !args.no_extend_ttl,
    );
    if let Some(d) = args.ttl_days {
        meta.ttl_days = Some(d);
    }
    if args.clear_ttl {
        meta.ttl_days = None;
    }
    if args.never_inject {
        meta.never_inject = true;
    }
    if args.allow_inject {
        meta.never_inject = false;
    }
    meta.id = keep_id.clone();

    meta_io::update_meta(&abs, &meta)?;
    p.sync()?;
    let idx2 = p.index()?;
    let detail = format!(
        "人工核对完成：clear_quarantine={} quarantine={} never_inject={} ttl_days={:?} extend_ttl={}",
        args.clear_quarantine, meta.quarantine, meta.never_inject, meta.ttl_days, !args.no_extend_ttl
    );
    idx2.log(&meta.id, "human_verify", &detail)?;

    let updated = idx2
        .get(&meta.id)?
        .or(idx2.by_path(&entry.rel_path)?)
        .unwrap_or(entry);
    if json_out {
        return print_json(&updated);
    }
    let sf = meta_io::source_freshness(&p.root, &updated.meta);
    println!("已人工核对并更新：{}", updated.rel_path);
    println!("  id            {}", updated.meta.id);
    println!("  verified_at   {}", updated.meta.verified_at);
    println!("  quarantine    {}", updated.meta.quarantine);
    println!("  never_inject  {}", updated.meta.never_inject);
    println!("  ttl_days      {:?}", updated.meta.ttl_days);
    println!("  days_left     {:?}", updated.days_left);
    println!("  source        fresh={}（{}）", sf.fresh, sf.reason);
    Ok(())
}

fn resolve_entry(idx: &quillbox_core::index::Index, r: &str) -> Result<quillbox_core::Entry> {
    if let Some(e) = idx.get(r)? {
        return Ok(e);
    }
    if let Some(e) = idx.by_path(r)? {
        return Ok(e);
    }
    let hits: Vec<_> = idx
        .all()?
        .into_iter()
        .filter(|e| e.rel_path.ends_with(r) || e.title == r || e.meta.id.contains(r))
        .collect();
    match hits.len() {
        0 => Err(Error::NotFound(r.to_string())),
        1 => Ok(hits.into_iter().next().expect("len==1")),
        n => Err(Error::Invalid(format!(
            "{r} 匹配到 {n} 个文件，请用更完整的路径或 id"
        ))),
    }
}

fn resolve_dataset(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
        return Err(Error::Invalid(format!(
            "指定的金标数据集不存在：{}",
            p.display()
        )));
    }
    let local = PathBuf::from("./examples/eval/golden.jsonl");
    if local.is_file() {
        return Ok(local);
    }
    let from_manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/eval/golden.jsonl");
    if from_manifest.is_file() {
        return Ok(from_manifest);
    }
    Err(Error::Invalid(
        "找不到默认金标集 examples/eval/golden.jsonl，请用 --dataset <path> 指定".into(),
    ))
}

fn open_project_at(path: Option<&Path>, global: bool) -> Result<Project> {
    if global {
        return quillbox_core::global::open_or_init();
    }
    let start = path.map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let abs = std::fs::canonicalize(&start).unwrap_or(start);
    match Project::discover(&abs) {
        Some(root) => Project::open(&root),
        None => Err(Error::NotInitialized(abs)),
    }
}

pub fn run_eval(
    cli_path: Option<&Path>,
    cli_global: bool,
    args: &EvalArgs,
    json_out: bool,
) -> Result<()> {
    let dataset = resolve_dataset(args.dataset.as_deref())?;
    let cases = eval::load_golden_jsonl(&dataset)?;
    if cases.is_empty() {
        return Err(Error::Invalid(format!(
            "金标集为空：{}",
            dataset.display()
        )));
    }

    if let Some(vault_dir) = &args.vault {
        // 注意：Index 句柄都在闭包内部创建并在返回时先 drop，随后才 drop Project 并清理临时 vault（Windows mmap 要求）
        let (tmp_root, proj) = eval::prepare_vault(vault_dir)?;
        let res = run_eval_inner(&proj, &dataset, Some(vault_dir), &cases, args, json_out);
        drop(proj);
        eval::cleanup_vault(&tmp_root);
        res
    } else {
        let proj = open_project_at(cli_path, cli_global)?;
        run_eval_inner(&proj, &dataset, None, &cases, args, json_out)
    }
}

fn run_eval_inner(
    p: &Project,
    dataset: &Path,
    vault: Option<&Path>,
    cases: &[eval::GoldenCase],
    args: &EvalArgs,
    json_out: bool,
) -> Result<()> {
    let idx = p.index()?;
    if !args.ablation {
        let opts = eval::EvalOptions {
            max_k: args.max_k.max(1),
            warmup: !args.no_warmup,
            with_context_route: true,
            with_ppr: true,
            label: "full".to_string(),
        };
        let rep = eval::run_eval(p, &idx, cases, &opts)?;
        if let Some(out_path) = &args.out {
            write_json_file(out_path, &rep)?;
        }
        if json_out {
            print_json(&rep)?;
        } else {
            print_eval_summary(&rep);
            if let Some(out_path) = &args.out {
                println!("\n报告已写入 {}", out_path.display());
            }
        }
        return Ok(());
    }

    let specs = [
        ("bm25_baseline", false, false),
        ("contextual_bm25", true, false),
        ("bm25_ppr", false, true),
        ("contextual_bm25_ppr", true, true),
    ];
    let mut runs: Vec<eval::EvalReport> = Vec::with_capacity(4);
    for (label, ctx_route, ppr) in specs {
        let opts = eval::EvalOptions {
            max_k: args.max_k.max(1),
            warmup: !args.no_warmup,
            with_context_route: ctx_route,
            with_ppr: ppr,
            label: label.to_string(),
        };
        runs.push(eval::run_eval(p, &idx, cases, &opts)?);
    }

    let out_val = json!({
        "ablation": true,
        "dataset": dataset.to_string_lossy(),
        "vault": vault.map(|v| v.to_string_lossy().to_string()),
        "runs": runs,
    });
    if let Some(out_path) = &args.out {
        write_json_file(out_path, &out_val)?;
    }
    if json_out {
        println!("{}", serde_json::to_string_pretty(&out_val)?);
    } else {
        print_ablation_table(&runs);
        if let Some(out_path) = &args.out {
            println!("\n报告已写入 {}", out_path.display());
        }
    }
    Ok(())
}

fn print_eval_summary(r: &eval::EvalReport) {
    println!(
        "Quillbox 金标评测 · label={} · 总题数 {}（计分 {} / 拒答 {}）",
        r.label, r.total_cases, r.scored_cases, r.absent_cases
    );
    println!(
        "Recall@1={:.4}  Recall@5={:.4}  Recall@10={:.4}  Recall@20={:.4}  Hit@10={:.4}",
        r.recall_at_1, r.recall_at_5, r.recall_at_10, r.recall_at_20, r.hit_rate_at_10
    );
    println!(
        "P@5={:.4}  MRR={:.4}  nDCG@10={:.4}  ECE={:.4}  stale_rate={:.4}",
        r.precision_at_5, r.mrr, r.ndcg_at_10, r.ece, r.stale_rate
    );
    println!(
        "拒答正确率 abstention_accuracy={:.4}  非拒答误拒率 over_abstain_rate={:.4}",
        r.abstention_accuracy, r.over_abstain_rate
    );
    println!(
        "延迟（ms）：P50={:.2}  P95={:.2}  P99={:.2}  mean={:.2}（n={}，warmup={}）",
        r.perf.p50_ms, r.perf.p95_ms, r.perf.p99_ms, r.perf.mean_ms, r.perf.samples, r.perf.warmup_ran
    );
    println!("语料：docs={}  chunks={}  环境：{}", r.corpus_docs, r.corpus_chunks, r.machine_note);
    println!("\n三档置信度统计");
    for t in &r.tier_stats {
        println!("  {:<8} 样本 {:>3}  top1 准确率 {:.4}", t.tier, t.count, t.top1_accuracy);
    }
    println!("\n分类型指标");
    for c in &r.by_category {
        println!(
            "  {:<18} n={:>3}  R@10={:.4}  Hit@10={:.4}  MRR={:.4}  abst={}  over_abst={}",
            c.category,
            c.cases,
            c.recall_at_10,
            c.hit_rate_at_10,
            c.mrr,
            c.abstention_accuracy
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "—".to_string()),
            c.over_abstain_rate
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "—".to_string()),
        );
    }
}

fn diff_phrase(delta_pp: f64) -> &'static str {
    if delta_pp.abs() < 1e-6 {
        "无差异（差异不显著）"
    } else if delta_pp > 0.0 {
        "提升"
    } else {
        "下降"
    }
}

fn print_ablation_table(runs: &[eval::EvalReport]) {
    if runs.is_empty() {
        return;
    }
    println!(
        "{:<22} {:>8} {:>8} {:>8} {:>8} {:>8} {:>10} {:>10} {:>8}",
        "label", "R@1", "R@5", "R@10", "R@20", "MRR", "nDCG@10", "拒答正确", "误拒率"
    );
    for r in runs {
        println!(
            "{:<22} {:>8.4} {:>8.4} {:>8.4} {:>8.4} {:>8.4} {:>10.4} {:>10.4} {:>8.4}",
            r.label,
            r.recall_at_1,
            r.recall_at_5,
            r.recall_at_10,
            r.recall_at_20,
            r.mrr,
            r.ndcg_at_10,
            r.abstention_accuracy,
            r.over_abstain_rate
        );
    }
    let base = &runs[0];
    println!("\n相对 bm25_baseline 差值（百分点）与按实测计算的结论");
    for r in runs.iter().skip(1) {
        let d_r10 = (r.recall_at_10 - base.recall_at_10) * 100.0;
        let d_abst = (r.abstention_accuracy - base.abstention_accuracy) * 100.0;
        println!(
            "  {}：Recall@10 差值 {:+.2} pp（{}），abstention_accuracy 差值 {:+.2} pp（{}）",
            r.label,
            d_r10,
            diff_phrase(d_r10),
            d_abst,
            diff_phrase(d_abst)
        );
    }
}

pub fn run_bench(
    cli_path: Option<&Path>,
    cli_global: bool,
    args: &BenchArgs,
    json_out: bool,
) -> Result<()> {
    let dataset = resolve_dataset(args.dataset.as_deref())?;
    let cases = eval::load_golden_jsonl(&dataset)?;
    if cases.is_empty() {
        return Err(Error::Invalid(format!("金标集为空：{}", dataset.display())));
    }

    if let Some(vault_dir) = &args.vault {
        let (tmp_root, proj) = eval::prepare_vault(vault_dir)?;
        let res = (|| -> Result<()> {
            let idx = proj.index()?;
            let rep = eval::bench_grep_vs_quillbox(&proj, &idx, &cases, args.budget)?;
            emit_bench(&rep, args.out.as_deref(), json_out)
        })();
        drop(proj);
        eval::cleanup_vault(&tmp_root);
        res
    } else {
        let proj = open_project_at(cli_path, cli_global)?;
        let idx = proj.index()?;
        let rep = eval::bench_grep_vs_quillbox(&proj, &idx, &cases, args.budget)?;
        emit_bench(&rep, args.out.as_deref(), json_out)
    }
}

fn emit_bench(rep: &eval::GrepBenchReport, out: Option<&Path>, json_out: bool) -> Result<()> {
    if let Some(path) = out {
        write_json_file(path, rep)?;
    }
    if json_out {
        return print_json(rep);
    }

    println!(
        "grep vs Quillbox 对照基准 · 题数 {} · Quillbox context 预算 {} tokens",
        rep.cases, rep.budget
    );
    println!(
        "{:<22} {:>16} {:>14} {:>14} {:>14}",
        "方案", "平均tokens/题", "平均ms/题", "证据命中率", "拒答正确率"
    );
    println!(
        "{:<22} {:>16.1} {:>14.3} {:>14.4} {:>14.4}",
        "Quillbox context",
        rep.qb_avg_tokens,
        rep.qb_ms_avg,
        rep.qb_evidence_hit_rate,
        rep.qb_absent_correct_rate
    );
    println!(
        "{:<22} {:>16.1} {:>14.3} {:>14.4} {:>14}",
        "grep 行窗口", rep.grep_lines_avg_tokens, rep.grep_lines_ms_avg, rep.grep_lines_evidence_hit_rate, "—"
    );
    println!(
        "{:<22} {:>16.1} {:>14.3} {:>14.4} {:>14.4}",
        "grep 读全文",
        rep.grep_files_avg_tokens,
        rep.grep_files_ms_avg,
        rep.grep_files_evidence_hit_rate,
        rep.grep_files_absent_correct_rate
    );
    println!("（注：核心基准仅对 Quillbox 与 grep 读全文统计 absent_correct；证据命中率对非拒答题求均值）");
    println!(
        "\ntoken 节省：vs grep 读全文 {:+.2}%（负值表示 Quillbox 更费 token）· vs grep 行窗口 {:+.2}%",
        rep.qb_token_saving_vs_files_pct, rep.qb_token_saving_vs_lines_pct
    );
    println!("\n方法说明（method_note 原文）：\n{}", rep.method_note);
    if let Some(path) = out {
        println!("\n报告已写入 {}", path.display());
    }
    Ok(())
}

pub fn run_mcp_schema(profile: &str, json_out: bool) -> Result<()> {
    let p_norm = profile.trim();
    if !matches!(p_norm, "core" | "readonly" | "full" | "all") {
        return Err(Error::Invalid(format!(
            "未知 profile「{profile}」，可用 core | readonly | full | all"
        )));
    }
    if p_norm == "all" {
        let v = json!({
            "profiles": {
                "core": schema_stats("core"),
                "readonly": schema_stats("readonly"),
                "full": schema_stats("full"),
            }
        });
        if json_out {
            return print_json(&v);
        }
        for name in ["readonly", "core", "full"] {
            print_mcp_schema_profile(&v["profiles"][name]);
        }
        return Ok(());
    }
    let st = schema_stats(p_norm);
    if json_out {
        print_json(&st)
    } else {
        print_mcp_schema_profile(&st);
        Ok(())
    }
}

fn print_mcp_schema_profile(st: &Value) {
    println!(
        "profile={}  工具数={}  schema tokens={}  占200k={}%  annotations完整={}  bytes={}",
        st["profile"].as_str().unwrap_or(""),
        st["tool_count"],
        st["total_tokens"],
        st["context_200k_pct"],
        st["annotations_complete"],
        st["total_bytes"]
    );
    let mut groups: Vec<(&str, u64)> = Vec::new();
    for t in st["tools"].as_array().into_iter().flatten() {
        let g = t["group"].as_str().unwrap_or("");
        let tok = t["tokens"].as_u64().unwrap_or(0);
        if let Some(slot) = groups.iter_mut().find(|(k, _)| *k == g) {
            slot.1 += tok;
        } else {
            groups.push((g, tok));
        }
    }
    println!(
        "  各组 tokens：{}",
        groups
            .iter()
            .map(|(g, n)| format!("{g}={n}"))
            .collect::<Vec<_>>()
            .join("，")
    );
    for t in st["tools"].as_array().into_iter().flatten() {
        println!(
            "  {:<26} {:<8} schema={:<5} desc={:<4} bytes={}",
            t["name"].as_str().unwrap_or(""),
            t["group"].as_str().unwrap_or(""),
            t["tokens"],
            t["description_tokens"],
            t["bytes"]
        );
    }
    println!("  注：{}", st["note"].as_str().unwrap_or(""));
}

pub struct HandoffExtra<'a> {
    pub goal: Option<&'a str>,
    pub next_step: Option<&'a str>,
    pub run_notes: Option<&'a str>,
    pub exclude: &'a [String],
    pub failed: &'a [String],
    pub save: bool,
    pub sweep: bool,
}

fn split_failed_entry(s: &str) -> Option<handoff::FailedAttempt> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    match t.find(['|', '：']) {
        Some(i) => {
            let ch_len = t[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            let attempt = t[..i].trim().to_string();
            if attempt.is_empty() {
                return None;
            }
            Some(handoff::FailedAttempt {
                attempt,
                reason: t[i + ch_len..].trim().to_string(),
            })
        }
        None => Some(handoff::FailedAttempt {
            attempt: t.to_string(),
            reason: String::new(),
        }),
    }
}

pub fn run_handoff(
    p: &Project,
    days: i64,
    out: Option<&Path>,
    extra: &HandoffExtra<'_>,
    json_out: bool,
) -> Result<()> {
    let goal = extra.goal.unwrap_or("").trim().to_string();
    let next_step = extra.next_step.unwrap_or("").trim().to_string();
    let run_notes = extra.run_notes.unwrap_or("").trim().to_string();
    let failed_attempts: Vec<handoff::FailedAttempt> = extra
        .failed
        .iter()
        .filter_map(|s| split_failed_entry(s))
        .collect();

    let has_structured_input = !goal.is_empty()
        || !next_step.is_empty()
        || !run_notes.is_empty()
        || !extra.exclude.is_empty()
        || !failed_attempts.is_empty()
        || extra.save;

    let idx = p.index()?;
    let pack = if !has_structured_input {
        handoff::build(p, &idx, days)?
    } else {
        let input = handoff::HandoffInput {
            goal,
            next_step,
            run_notes,
            excluded_hypotheses: extra.exclude.to_vec(),
            failed_attempts,
            ..Default::default()
        };
        handoff::build_with_input(p, &idx, days, &input)?
    };
    drop(idx);

    let saved_path = if extra.save {
        Some(handoff::save_latest(p, &pack)?)
    } else {
        None
    };
    let swept_count = if extra.sweep {
        Some(handoff::sweep_expired(p)?)
    } else {
        None
    };

    if json_out {
        print_json(&pack)?;
        return Ok(());
    }
    match out {
        Some(path) => {
            std::fs::write(path, &pack.text)?;
            println!("已写入 {}", path.display());
        }
        None => print!("{}", pack.text),
    }
    if let Some(sp) = saved_path {
        println!("交接快照已保存：{sp}");
    }
    if let Some(n) = swept_count {
        println!("已清理过期交接快照 {n} 个");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_qb_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "qb-cli-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Project::init(&dir).unwrap().root
    }

    #[test]
    fn script_file_and_hook_input_resolution() {
        let cmd = command_from_script_file(Path::new("examples/nonexist_test.py")).unwrap();
        assert!(cmd.starts_with("python \"") && cmd.ends_with("nonexist_test.py\""));

        assert_eq!(resolve_hook_input(None).unwrap(), "");
        assert_eq!(
            resolve_hook_input(Some("{\"tool_name\":\"Bash\"}")).unwrap(),
            "{\"tool_name\":\"Bash\"}"
        );
        assert!(matches!(
            resolve_hook_input(Some("not json")),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            resolve_hook_input(Some("[1,2]")),
            Err(Error::Invalid(_))
        ));

        let d = std::env::temp_dir().join(format!("qb-hook-input-{}.json", std::process::id()));
        std::fs::write(&d, "{\"a\":1}").unwrap();
        let got = resolve_hook_input(Some(d.to_str().unwrap())).unwrap();
        assert_eq!(got, "{\"a\":1}");
        let _ = std::fs::remove_file(&d);
    }

    #[test]
    fn verify_and_review_queue_and_disk_flow() {
        let root = temp_qb_project("verify");
        let p = Project::open(&root).unwrap();
        std::fs::write(
            root.join(".quillbox/docs/待核.md"),
            "---\nqb_id: qb-verify-1\nqb_kind: doc\nqb_status: draft\nqb_created: 2026-01-01T00:00:00Z\nqb_updated: 2026-01-01T00:00:00Z\nqb_ttl_days: 7\n---\n\n# 待核文档\n\n正文内容。\n",
        )
        .unwrap();
        p.sync().unwrap();
        // 手工标隔离与 never_inject
        let abs = root.join(".quillbox/docs/待核.md");
        let mut m = meta_io::load(&abs).unwrap().meta;
        m.quarantine = true;
        m.never_inject = true;
        m.ttl_days = Some(7);
        meta_io::update_meta(&abs, &m).unwrap();
        p.sync().unwrap();

        run_review_queue(&p, Some("quarantine"), true).unwrap();
        run_disk(&p, None, false).unwrap();
        run_rules(&p, false, false).unwrap();
        run_doctor(&p, "index", false).unwrap();

        // 默认 verify 解除隔离并续期 TTL，但不动 never_inject
        run_verify(
            &p,
            &VerifyArgs {
                reference: "待核.md".into(),
                clear_quarantine: true,
                no_extend_ttl: false,
                ttl_days: None,
                clear_ttl: false,
                never_inject: false,
                allow_inject: false,
            },
            false,
        )
        .unwrap();
        let m2 = meta_io::load(&abs).unwrap().meta;
        assert!(!m2.quarantine, "人工 verify --clear-quarantine 应解除隔离");
        assert!(m2.never_inject, "verify 默认不擅自清除 never_inject");
        assert!(!m2.verified_at.is_empty());
        let idx = p.index().unwrap();
        let e = idx.get(&m2.id).unwrap().unwrap();
        assert!(e.days_left.unwrap_or(-1) > 0, "默认应续期 TTL：{:?}", e.days_left);
        assert!(idx.events(Some(&m2.id), 20).unwrap().iter().any(|ev| ev.action == "human_verify"));
        drop(idx);

        // 人类显式 --allow-inject --clear-ttl
        run_verify(
            &p,
            &VerifyArgs {
                reference: "qb-verify-1".into(),
                clear_quarantine: false,
                no_extend_ttl: true,
                ttl_days: None,
                clear_ttl: true,
                never_inject: false,
                allow_inject: true,
            },
            true,
        )
        .unwrap();
        let m3 = meta_io::load(&abs).unwrap().meta;
        assert!(!m3.never_inject);
        assert_eq!(m3.ttl_days, None);

        // disk propose 只登记不执行
        std::fs::create_dir_all(root.join("dist")).unwrap();
        std::fs::write(root.join("dist/bundle.js"), "x".repeat(100)).unwrap();
        run_disk(
            &p,
            Some(&DiskCmd::Propose {
                paths: "dist".into(),
                min_idle_days: 0.0,
                reason: "单测".into(),
            }),
            false,
        )
        .unwrap();
        assert!(root.join("dist/bundle.js").exists());
        let prs = p.index().unwrap().proposals().unwrap();
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].kind, "clean_dirs");
        assert_eq!(prs[0].status, "pending");
        assert_eq!(prs[0].args_sha256, meta_io::content_hash(&prs[0].args));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mcp_schema_and_handoff_and_hook_cli() {
        run_mcp_schema("all", false).unwrap();
        run_mcp_schema("core", true).unwrap();
        assert!(run_mcp_schema("nope", true).is_err());

        let root = temp_qb_project("handoff");
        let p = Project::open(&root).unwrap();
        run_handoff(
            &p,
            7,
            None,
            &HandoffExtra {
                goal: None,
                next_step: None,
                run_notes: None,
                exclude: &[],
                failed: &[],
                save: false,
                sweep: false,
            },
            false,
        )
        .unwrap();

        run_handoff(
            &p,
            7,
            None,
            &HandoffExtra {
                goal: Some("验证交接"),
                next_step: Some("继续测试"),
                run_notes: None,
                exclude: &["排除 A".to_string()],
                failed: &["试 X：失败".to_string()],
                save: true,
                sweep: true,
            },
            false,
        )
        .unwrap();
        let latest = handoff::load_latest(&p, 24).unwrap().unwrap();
        assert_eq!(latest.goal, "验证交接");
        assert_eq!(latest.failed_attempts.len(), 1);

        // 静态 hook test：echo ok 通过（exit 0、无 stdout 污染问题，但 exit-code 在非交互 echo 下的静态判定视核心规则）
        let ok_args = HookTestArgs {
            command: Some("echo ok".into()),
            file: None,
            event: "PreToolUse".into(),
            matcher: "Bash".into(),
            input: None,
            on_failure: "block".into(),
            timeout_ms: 5000,
            static_only: true,
        };
        let res = run_hook_test(&ok_args, false);
        assert!(res.is_ok() || matches!(res, Err(Error::Gate(_))));

        let mut bad_args = HookTestArgs {
            input: Some("not-json".into()),
            ..ok_args
        };
        assert!(matches!(run_hook_test(&bad_args, true), Err(Error::Invalid(_))));
        bad_args.input = None;
        bad_args.command = None;
        assert!(matches!(run_hook_test(&bad_args, true), Err(Error::Invalid(_))));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn eval_and_bench_with_temp_vault_cleanup_and_out_json() {
        let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/eval/vault");
        if !src_root.is_dir() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!(
            "qb-cli-eval-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        // 取 4 道小题构造小数据集以加快单测（真实 100 题全量消融通过二进制命令执行）
        let full_ds = resolve_dataset(None).unwrap();
        let cases = eval::load_golden_jsonl(&full_ds).unwrap();
        let subset: Vec<_> = cases.into_iter().take(4).collect();
        let ds_path = tmp.join("mini.jsonl");
        let lines: Vec<String> = subset
            .iter()
            .map(|c| serde_json::to_string(c).unwrap())
            .collect();
        std::fs::write(&ds_path, lines.join("\n")).unwrap();

        let vault_dirs_now = || -> std::collections::BTreeSet<PathBuf> {
            std::fs::read_dir(std::env::temp_dir())
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().starts_with("qb-eval-vault-"))
                        .unwrap_or(false)
                })
                .collect()
        };
        let before_dirs = vault_dirs_now();

        let out_file = tmp.join("nested").join("ablation.json");
        run_eval(
            None,
            false,
            &EvalArgs {
                dataset: Some(ds_path.clone()),
                vault: Some(src_root.clone()),
                max_k: 10,
                no_warmup: true,
                ablation: true,
                out: Some(out_file.clone()),
            },
            true,
        )
        .unwrap();
        let raw = std::fs::read(&out_file).unwrap();
        assert!(!raw.starts_with(&[0xEF, 0xBB, 0xBF]), "输出 JSON 不得带 BOM");
        let v: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["ablation"], true);
        assert_eq!(v["runs"].as_array().unwrap().len(), 4);
        assert_eq!(v["runs"][0]["label"], "bm25_baseline");
        assert_eq!(v["runs"][1]["label"], "contextual_bm25");
        assert_eq!(v["runs"][2]["label"], "bm25_ppr");
        assert_eq!(v["runs"][3]["label"], "contextual_bm25_ppr");
        assert_eq!(v["runs"][0]["total_cases"], 4);

        let bench_out = tmp.join("bench.json");
        run_bench(
            None,
            false,
            &BenchArgs {
                dataset: Some(ds_path),
                vault: Some(src_root),
                budget: 1200,
                out: Some(bench_out.clone()),
            },
            true,
        )
        .unwrap();
        let bv: Value = serde_json::from_slice(&std::fs::read(&bench_out).unwrap()).unwrap();
        assert_eq!(bv["cases"], 4);
        assert!(bv["method_note"].as_str().unwrap().len() > 10);

        // 确认本次新建的临时 vault 目录已全部清理（忽略并行进程创建的目录）
        let after_dirs = vault_dirs_now();
        let leaked: Vec<_> = after_dirs.difference(&before_dirs).collect();
        assert!(leaked.is_empty(), "临时 vault 未清理干净：{leaked:?}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hook_audit_static_and_real_sandbox_gate() {
        let root = temp_qb_project("hook-audit");
        let claude_dir = root.join(".claude");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(
            claude_dir.join("settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo ok"}]}]}}"#,
        )
        .unwrap();
        let p = Project::open(&root).unwrap();
        run_hook_audit(&p, false, &[], true).unwrap();

        if cfg!(windows) {
            // 真实沙箱：exit 1 在非 2 阻断语义下应触发 fail → 返回 Error::Gate 使 CLI 以退出码 1 结束
            let args = HookTestArgs {
                command: Some("$null = [Console]::In.ReadToEnd(); exit 1".into()),
                file: None,
                event: "PreToolUse".into(),
                matcher: "Bash".into(),
                input: None,
                on_failure: String::new(),
                timeout_ms: 5000,
                static_only: false,
            };
            let r = run_hook_test(&args, true);
            assert!(matches!(r, Err(Error::Gate(_))), "预期 Gate 非零退出，实际：{r:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dataset_fallback_resolution_works_from_repo_manifest() {
        let ds = resolve_dataset(None).unwrap();
        assert!(ds.is_file(), "应能找到仓库自带 golden.jsonl：{}", ds.display());
        let cases = eval::load_golden_jsonl(&ds).unwrap();
        assert_eq!(cases.len(), 100);
    }
}
