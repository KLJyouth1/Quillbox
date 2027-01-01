//! 交接包（Handoff Pack）：会话结束 / 换人 / 换 agent 时的结构化交接。
//!
//! 不变量：
//! - 交接必须带「负知识」（已失败尝试与原因、已排除假设），避免下一任重复验证已失败路径；
//!   未显式提供时只做诚实推导（来自被拒绝提案与审计失败事件），绝不编造实验结果。
//! - `text` 只放精简摘要（每段列表最多展示 10 条 + 溢出计数），完整结构化字段原样保留在 JSON 字段里。
//! - 交接快照只落在 `.quillbox/cache/handoffs/` 缓存区，不污染文档真源；带 72h 默认有效期与过期体检。

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::index::{age_days, Index};
use crate::model::{Kind, Status};
use crate::project::Project;
use crate::{meta_io, preflight, trash};

/// 默认交接有效期（小时）。
const DEFAULT_TTL_HOURS: i64 = 72;
/// 文本列表单段最大展示条数（超出给计数）。
const TEXT_LIST_LIMIT: usize = 10;
/// 交接快照缓存清理阈值（7 天）。
const SNAPSHOT_KEEP_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct FailedAttempt {
    pub attempt: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct HandoffInput {
    pub goal: String,
    pub touched_files: Vec<String>,
    pub verified_paths: Vec<String>,
    pub failed_attempts: Vec<FailedAttempt>,
    pub excluded_hypotheses: Vec<String>,
    pub next_step: String,
    pub run_notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HandoffPack {
    pub generated_at: String,
    pub project: String,
    pub days: i64,
    pub ok: bool,
    pub open_risks: usize,
    pub pending_proposals: usize,
    pub text: String,
    pub goal: String,
    pub next_step: String,
    pub failed_attempts: Vec<FailedAttempt>,
    pub excluded_hypotheses: Vec<String>,
    pub verified_paths: Vec<String>,
    pub touched_files: Vec<String>,
    pub run_log: Vec<String>,
    pub validation_warnings: Vec<String>,
    pub expires_at: String,
}

pub fn build(p: &Project, idx: &Index, days: i64) -> Result<HandoffPack> {
    build_with_input(p, idx, days, &HandoffInput::default())
}

pub fn build_with_input(
    p: &Project,
    idx: &Index,
    days: i64,
    input: &HandoffInput,
) -> Result<HandoffPack> {
    let pf = preflight::run(p, idx, false, false)?;
    let events: Vec<_> = idx
        .events(None, 500)?
        .into_iter()
        .filter(|e| days <= 0 || age_days(&e.at) <= days)
        .collect();
    let entries = idx.all()?;
    let counts = idx.count_by_status()?;
    let proposals = idx.proposals()?;
    let trash_count = trash::list(p)?.len();
    let generated_dt = chrono::Utc::now();
    let generated_at = generated_dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let expires_at =
        (generated_dt + chrono::Duration::hours(DEFAULT_TTL_HOURS)).to_rfc3339_opts(
            chrono::SecondsFormat::Secs,
            true,
        );
    let project = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    let rel_by_id: HashMap<&str, &str> = entries
        .iter()
        .map(|e| (e.meta.id.as_str(), e.rel_path.as_str()))
        .collect();
    let title_by_path: HashMap<&str, &str> = entries
        .iter()
        .map(|e| (e.rel_path.as_str(), e.title.as_str()))
        .collect();

    // 窗口内被拒绝提案（诚实负知识来源）
    let rejected_in_window: Vec<_> = proposals
        .iter()
        .filter(|pr| {
            if pr.status != "rejected" {
                return false;
            }
            let ts = if pr.decided_at.trim().is_empty() {
                &pr.created_at
            } else {
                &pr.decided_at
            };
            days <= 0 || age_days(ts) <= days
        })
        .collect();

    let failed_attempts = if !input.failed_attempts.is_empty() {
        input.failed_attempts.clone()
    } else {
        derive_failed_attempts(&rejected_in_window, &events, &rel_by_id)
    };

    let excluded_hypotheses = if !input.excluded_hypotheses.is_empty() {
        input.excluded_hypotheses.clone()
    } else {
        let mut out = Vec::new();
        for pr in &rejected_in_window {
            let reason = if pr.result.trim().is_empty() {
                "未填写拒绝理由".to_string()
            } else {
                one_line(&pr.result, 120)
            };
            out.push(format!(
                "方向「{}」（提案 {}）— 未获人批准的方向（勿自行绕过审批重提）；拒绝理由：{}",
                pr.kind, pr.id, reason
            ));
        }
        out
    };

    let touched_files = if !input.touched_files.is_empty() {
        input.touched_files.clone()
    } else {
        let mut out: Vec<String> = Vec::new();
        for e in &events {
            if e.file_id == "*" {
                continue;
            }
            let target = rel_by_id
                .get(e.file_id.as_str())
                .copied()
                .unwrap_or(e.file_id.as_str());
            if target.is_empty() || out.iter().any(|x| x == target) {
                continue;
            }
            out.push(target.to_string());
            if out.len() >= 50 {
                break;
            }
        }
        out
    };

    let verified_paths = if !input.verified_paths.is_empty() {
        input.verified_paths.clone()
    } else {
        derive_verified_defaults(&entries)
    };

    let goal = if !input.goal.trim().is_empty() {
        input.goal.clone()
    } else {
        derive_goal(&entries, &project)
    };

    let next_step = if !input.next_step.trim().is_empty() {
        input.next_step.clone()
    } else {
        derive_next_step(&pf)
    };

    // Run Log：显式优先保留拒绝/失败/gc/回收站类事件，避免「只报成功」的清洗偏差。
    let run_log = build_run_log(&events, &rel_by_id, &input.run_notes);

    let mut text = String::new();
    text.push_str(&format!(
        "# Quillbox 交接包 · {project}\n\n- 生成时间：{generated_at}\n- 有效期至：{expires_at}\n- 覆盖区间：最近 {days} 天 / 事件 {} 条\n",
        events.len()
    ));
    // 顶部负知识速览：让接手 agent 第一眼看到「别重走哪些弯路」
    text.push_str(&format!(
        "\n> ⚠️ 负知识速览：已失败尝试 {} 条 / 已排除假设 {} 条。接手先看「失败与原因」「已排除假设」，勿重复验证已失败路径。\n\n",
        failed_attempts.len(),
        excluded_hypotheses.len()
    ));

    text.push_str("## 目标\n\n");
    text.push_str(&format!("- {}\n", one_line(&goal, 300)));
    if input.goal.trim().is_empty() {
        text.push_str("- （目标未显式传入，以上由最近任务/现状自动推导，请确认）\n");
    }
    if !failed_attempts.is_empty() || !excluded_hypotheses.is_empty() {
        text.push_str("- 接手先避坑（速览）：\n");
        for fa in failed_attempts.iter().take(2) {
            text.push_str(&format!(
                "  - 勿重试 `{}`：{}\n",
                one_line(&fa.attempt, 60),
                one_line(&fa.reason, 100)
            ));
        }
        for eh in excluded_hypotheses.iter().take(2) {
            text.push_str(&format!("  - 已排除：{}\n", one_line(eh, 120)));
        }
        let shown = failed_attempts.len().min(2) + excluded_hypotheses.len().min(2);
        let total_neg = failed_attempts.len() + excluded_hypotheses.len();
        if total_neg > shown {
            text.push_str(&format!(
                "  - …其余 {} 条负知识见下方专节\n",
                total_neg - shown
            ));
        }
    }
    text.push('\n');

    push_string_section(
        &mut text,
        "## 已验证路径",
        &verified_paths,
        |s| {
            let extra = title_by_path
                .get(s)
                .filter(|t| !t.trim().is_empty())
                .map(|t| format!("（{t}）"))
                .unwrap_or_default();
            format!("`{s}`{extra}")
        },
        "（未显式登记已验证路径；接手方勿假定未列出的路径已验证）",
    );

    text.push_str("## 失败与原因\n\n");
    if failed_attempts.is_empty() {
        text.push_str("- （未记录到已确认的失败尝试；不代表所有路径都验证过）\n");
    } else {
        for fa in failed_attempts.iter().take(TEXT_LIST_LIMIT) {
            text.push_str(&format!(
                "- {} → 原因：{}\n",
                one_line(&fa.attempt, 120),
                one_line(&fa.reason, 200)
            ));
        }
        push_overflow_line(&mut text, failed_attempts.len(), "条失败记录");
    }
    text.push('\n');

    push_string_section(
        &mut text,
        "## 已排除假设（do not reinvestigate）",
        &excluded_hypotheses,
        |s| one_line(s, 200),
        "（暂无显式登记的已排除假设）",
    );

    push_string_section(
        &mut text,
        "## 触碰文件",
        &touched_files,
        |s| format!("`{s}`"),
        "（本轮未显式登记触碰文件）",
    );

    text.push_str("## 现状\n\n");
    for (s, n) in &counts {
        text.push_str(&format!("- {s}：{n}\n"));
    }
    text.push_str(&format!(
        "- 游离产物：{}\n- 待批准提案：{}\n- 回收站：{}\n\n",
        pf.strays, pf.pending_proposals, trash_count
    ));

    text.push_str("## 未决风险（preflight）\n\n");
    if pf.issues.is_empty() && pf.strays == 0 {
        text.push_str("- 无阻塞项\n\n");
    } else {
        for i in pf.issues.iter().take(TEXT_LIST_LIMIT) {
            let loc = match i.line {
                Some(n) => format!("{}:{}", i.rel_path, n),
                None => i.rel_path.clone(),
            };
            text.push_str(&format!(
                "- [{}] {} `{}` — {}\n",
                i.severity, i.rule, loc, i.message
            ));
        }
        if pf.issues.len() > TEXT_LIST_LIMIT {
            text.push_str(&format!(
                "- …另有 {} 条，运行 qb lint / qb preflight 查看\n",
                pf.issues.len() - TEXT_LIST_LIMIT
            ));
        }
        if pf.strays > 0 {
            text.push_str(&format!(
                "- 游离产物 {} 个（qb adopt --all 或 qb propose adopt_all）\n",
                pf.strays
            ));
        }
        text.push('\n');
    }

    text.push_str("## 最近变更\n\n");
    if events.is_empty() {
        text.push_str("- 区间内无审计事件\n\n");
    } else {
        for e in events.iter().take(8) {
            let target = rel_by_id.get(e.file_id.as_str()).copied().unwrap_or(&e.file_id);
            text.push_str(&format!(
                "- {} {} `{}` {}\n",
                e.at,
                e.action,
                target,
                one_line(&e.detail, 120)
            ));
        }
        text.push('\n');
    }
    text.push_str("### Run Log\n\n");
    if run_log.is_empty() {
        text.push_str("- （区间内无可记录运行日志）\n\n");
    } else {
        for line in run_log.iter().take(20) {
            text.push_str(&format!("- {line}\n"));
        }
        if run_log.len() > 20 {
            text.push_str(&format!("- …另有 {} 条运行日志见 JSON `run_log`\n", run_log.len() - 20));
        }
        text.push('\n');
    }

    text.push_str("## 关键知识\n\n");
    let mut cards: Vec<_> = entries
        .iter()
        .filter(|e| e.meta.kind == Kind::Card && e.meta.status == Status::Active)
        .collect();
    cards.sort_by(|a, b| b.meta.updated.cmp(&a.meta.updated));
    if !cards.is_empty() {
        text.push_str("### 生效知识卡\n\n");
        for c in cards.iter().take(5) {
            text.push_str(&format!("- {}（`{}`）\n", c.title, c.rel_path));
        }
        text.push('\n');
    }
    let mut top: Vec<_> = entries.iter().filter(|e| e.refs > 0).collect();
    top.sort_by(|a, b| b.refs.cmp(&a.refs).then_with(|| a.rel_path.cmp(&b.rel_path)));
    if !top.is_empty() {
        text.push_str("### 被引用最多的文档\n\n");
        for t in top.iter().take(5) {
            text.push_str(&format!(
                "- {}（`{}`，refs {}）\n",
                t.title, t.rel_path, t.refs
            ));
        }
        text.push('\n');
    }
    if cards.is_empty() && top.is_empty() {
        text.push_str("- （暂无生效知识卡或高引用文档）\n\n");
    }

    text.push_str("## 唯一下一步\n\n");
    text.push_str(&format!("- {}\n\n", one_line(&next_step, 300)));
    text.push_str("---\n收尾纪律：完成上述唯一步后跑 `qb preflight`，未通过不要宣布完成。\n");

    let mut pack = HandoffPack {
        generated_at,
        project,
        days,
        ok: pf.ok,
        open_risks: pf.issues.len(),
        pending_proposals: pf.pending_proposals,
        text,
        goal,
        next_step,
        failed_attempts,
        excluded_hypotheses,
        verified_paths,
        touched_files,
        run_log,
        validation_warnings: Vec::new(),
        expires_at,
    };
    pack.validation_warnings = validate_handoff(&pack);
    Ok(pack)
}

fn derive_failed_attempts(
    rejected: &[&crate::model::Proposal],
    events: &[crate::model::Event],
    rel_by_id: &HashMap<&str, &str>,
) -> Vec<FailedAttempt> {
    let mut out: Vec<FailedAttempt> = Vec::new();
    let mut push_unique = |fa: FailedAttempt| {
        if !out.iter().any(|x| x.attempt == fa.attempt && x.reason == fa.reason) {
            out.push(fa);
        }
    };
    for pr in rejected {
        let reason = if pr.result.trim().is_empty() {
            if pr.reason.trim().is_empty() {
                "被人拒绝（未填写具体拒绝理由）".to_string()
            } else {
                format!("提案理由「{}」未获批准", one_line(&pr.reason, 100))
            }
        } else {
            one_line(&pr.result, 200)
        };
        push_unique(FailedAttempt {
            attempt: format!("提案 {}（{}）", pr.kind, pr.id),
            reason,
        });
    }
    for e in events {
        let act = e.action.to_ascii_lowercase();
        if act == "rejected" {
            continue;
        }
        let is_failure = matches!(
            act.as_str(),
            "failed" | "failure" | "error" | "timeout" | "timed_out" | "denied" | "crash"
        ) || act.contains("failed");
        if !is_failure {
            continue;
        }
        let target = rel_by_id.get(e.file_id.as_str()).copied().unwrap_or(&e.file_id);
        push_unique(FailedAttempt {
            attempt: format!("{} `{}`", e.action, target),
            reason: if e.detail.trim().is_empty() {
                "事件未记录失败详情".to_string()
            } else {
                one_line(&e.detail, 200)
            },
        });
    }
    out
}

fn derive_verified_defaults(entries: &[crate::model::Entry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cards: Vec<_> = entries
        .iter()
        .filter(|e| e.meta.kind == Kind::Card && e.meta.status == Status::Active)
        .collect();
    cards.sort_by(|a, b| b.meta.updated.cmp(&a.meta.updated));
    for c in cards {
        if !out.contains(&c.rel_path) {
            out.push(c.rel_path.clone());
        }
    }
    let mut referenced: Vec<_> = entries.iter().filter(|e| e.refs > 0).collect();
    referenced.sort_by(|a, b| b.refs.cmp(&a.refs).then_with(|| a.rel_path.cmp(&b.rel_path)));
    for e in referenced {
        if out.len() >= 20 {
            break;
        }
        if !out.contains(&e.rel_path) {
            out.push(e.rel_path.clone());
        }
    }
    out
}

fn derive_goal(entries: &[crate::model::Entry], project: &str) -> String {
    let mut recent: Vec<_> = entries
        .iter()
        .filter(|e| !e.meta.task.trim().is_empty() && e.meta.status != Status::Archived)
        .collect();
    recent.sort_by(|a, b| b.meta.updated.cmp(&a.meta.updated));
    if let Some(first) = recent.first() {
        format!("延续最近任务：{}", one_line(&first.meta.task, 120))
    } else {
        format!("推进 {project} 当前未完成任务并消除未决风险（未显式指定目标）")
    }
}

fn derive_next_step(pf: &preflight::PreflightReport) -> String {
    if pf.pending_proposals > 0 {
        return format!(
            "请人审阅 {} 条待批准提案：运行 qb approvals 查看明细后由人执行 qb approve（agent 勿绕过审批）",
            pf.pending_proposals
        );
    }
    if pf.strays > 0 {
        return format!(
            "收编 {} 个根目录游离产物：运行 qb adopt --all（收编后再跑 qb preflight）",
            pf.strays
        );
    }
    if let Some(top) = pf.issues.first() {
        let loc = match top.line {
            Some(n) => format!("{}:{}", top.rel_path, n),
            None => top.rel_path.clone(),
        };
        return format!(
            "修复首个未决问题 [{}] {}（{}）：{}",
            top.rule,
            loc,
            one_line(&top.message, 80),
            one_line(&top.hint, 120)
        );
    }
    "按目标推进下一可验证小步并跑 qb preflight".to_string()
}

fn build_run_log(
    events: &[crate::model::Event],
    rel_by_id: &HashMap<&str, &str>,
    run_notes: &str,
) -> Vec<String> {
    let fmt_ev = |e: &crate::model::Event| {
        let target = rel_by_id.get(e.file_id.as_str()).copied().unwrap_or(&e.file_id);
        format!(
            "{} [{}] {} — {}",
            e.at,
            e.action,
            target,
            one_line(&e.detail, 140)
        )
    };
    let is_risk = |e: &crate::model::Event| {
        let a = e.action.to_ascii_lowercase();
        matches!(
            a.as_str(),
            "rejected" | "failed" | "error" | "timeout" | "stale" | "trashed" | "purged" | "gc"
        ) || a.contains("gc")
            || a.contains("trash")
            || a.contains("fail")
            || a.contains("reject")
    };
    let mut out: Vec<String> = Vec::new();
    if !run_notes.trim().is_empty() {
        out.push(format!("本轮备注：{}", one_line(run_notes, 240)));
    }
    // 先保底纳入风险/失败/清理事件（各取前 15 条，按时间倒序），再补最近普通事件，总计 ≤ 30 条。
    let mut chosen: Vec<&crate::model::Event> = events.iter().filter(|e| is_risk(e)).take(15).collect();
    for e in events.iter().filter(|e| !is_risk(e)).take(15) {
        chosen.push(e);
    }
    // 保持 events 原有的「新在前」相对顺序，避免阅读时时间跳跃
    let chosen_set: std::collections::HashSet<(String, String, String)> = chosen
        .iter()
        .map(|e| (e.at.clone(), e.action.clone(), e.detail.clone()))
        .collect();
    let mut count = 0usize;
    for e in events {
        if count >= 30 {
            break;
        }
        let key = (e.at.clone(), e.action.clone(), e.detail.clone());
        if chosen_set.contains(&key) {
            out.push(fmt_ev(e));
            count += 1;
        }
    }
    out
}

fn push_string_section<F>(
    text: &mut String,
    heading: &str,
    items: &[String],
    fmt_item: F,
    empty_note: &str,
) where
    F: Fn(&str) -> String,
{
    text.push_str(&format!("{heading}\n\n"));
    if items.is_empty() {
        text.push_str(&format!("{empty_note}\n\n"));
        return;
    }
    for s in items.iter().take(TEXT_LIST_LIMIT) {
        text.push_str(&format!("- {}\n", fmt_item(s)));
    }
    push_overflow_line(text, items.len(), "项");
    text.push('\n');
}

fn push_overflow_line(text: &mut String, total: usize, unit: &str) {
    if total > TEXT_LIST_LIMIT {
        text.push_str(&format!(
            "- …另有 {} {unit}未在此展开（共 {total}，完整见 JSON 字段）\n",
            total - TEXT_LIST_LIMIT
        ));
    }
}

fn one_line(s: &str, max_chars: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

/// 结构化校验：返回中文告警列表（空 = 通过）。
///
/// 规则：
/// - `goal` 为空 → 告警；`next_step` 为空 → 告警（自动兜底文案非空，不会误报）。
/// - `failed_attempts` 与 `excluded_hypotheses` 同时为空 → 负知识缺失告警。
/// - `expires_at` 早于当前时间 → 过期告警；`expires_at` 为空或无法按 RFC3339 解析 → 格式告警。
pub fn validate_handoff(pack: &HandoffPack) -> Vec<String> {
    let mut warnings = Vec::new();
    if pack.goal.trim().is_empty() {
        warnings.push("缺少目标（goal），接手方不知道本轮要达成什么".to_string());
    }
    if pack.next_step.trim().is_empty() {
        warnings.push("缺少唯一下一步（next_step），接手方不知道先做什么".to_string());
    }
    if pack.failed_attempts.is_empty() && pack.excluded_hypotheses.is_empty() {
        warnings.push(
            "缺少负知识（失败尝试/已排除假设），接手方可能重复验证已失败路径".to_string(),
        );
    }
    match parse_rfc3339(&pack.expires_at) {
        Some(exp) => {
            if exp < chrono::Utc::now() {
                warnings.push("交接包已过期，请重新生成".to_string());
            }
        }
        None => {
            warnings.push("交接包有效期 expires_at 缺失或不是合法 RFC3339 时间".to_string());
        }
    }
    warnings
}

fn handoff_dir(p: &Project) -> PathBuf {
    p.layout.cache().join("handoffs")
}

/// 保存交接包到 `.quillbox/cache/handoffs/handoff-<时间戳>-<短id>.json`，并更新同目录 `latest.json`。
///
/// 返回值是 `latest.json` 的项目相对路径（`/` 分隔）。同时写一条 `handoff` 审计事件。
pub fn save_latest(p: &Project, pack: &HandoffPack) -> Result<String> {
    let dir = handoff_dir(p);
    fs::create_dir_all(&dir)?;
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S");
    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
    let snapshot_path = dir.join(format!("handoff-{stamp}-{suffix}.json"));
    let json = serde_json::to_string_pretty(pack)?;
    meta_io::write_atomic(&snapshot_path, &json)?;
    let latest_path = dir.join("latest.json");
    meta_io::write_atomic(&latest_path, &json)?;

    let idx = p.index()?;
    idx.log(
        "*",
        "handoff",
        &format!(
            "保存交接包（排除假设 {} 条 / 失败 {} 条）",
            pack.excluded_hypotheses.len(),
            pack.failed_attempts.len()
        ),
    )?;

    Ok(p.rel(&latest_path))
}

/// 读取 `.quillbox/cache/handoffs/latest.json`。
///
/// 精确行为（供 MCP / CLI 判断 `stale`）：
/// - 文件不存在、读取失败或 JSON 损坏 → 返回 `Ok(None)`（绝不 panic，也不抛非致命 IO 错）。
/// - 始终用当前时间重跑 `validate_handoff` 并合并进 `validation_warnings`（去重）：
///   因此只要硬过期（`expires_at < now`），告警里必有 `"交接包已过期，请重新生成"`。
/// - 当 `max_age_hours > 0` 且包龄（优先按 `generated_at` 计算，解析失败回退到文件 mtime）超过
///   `max_age_hours` 小时时，**仍返回 `Ok(Some(pack))`**，并向 `validation_warnings` 追加
///   含 `"超过 max_age_hours"` 与 `"过期"` 字样的软过期提示；硬过期告警也同时保留。
pub fn load_latest(p: &Project, max_age_hours: i64) -> Result<Option<HandoffPack>> {
    let path = handoff_dir(p).join("latest.json");
    if !path.is_file() {
        return Ok(None);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    let mut pack: HandoffPack = match serde_json::from_str(&raw) {
        Ok(pk) => pk,
        Err(_) => return Ok(None),
    };

    let mut warnings = pack.validation_warnings.clone();
    for w in validate_handoff(&pack) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }

    if max_age_hours > 0 {
        let now_dt = chrono::Utc::now();
        let base_dt = parse_rfc3339(&pack.generated_at).or_else(|| {
            fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .map(chrono::DateTime::<chrono::Utc>::from)
        });
        if let Some(dt) = base_dt {
            let age_hours = now_dt.signed_duration_since(dt).num_seconds() as f64 / 3600.0;
            if age_hours > max_age_hours as f64 {
                let soft = format!(
                    "交接包生成于 {age_hours:.1} 小时前，超过 max_age_hours（{max_age_hours} 小时）阈值，内容可能已过期（stale）"
                );
                if !warnings.contains(&soft) {
                    warnings.push(soft);
                }
            }
        }
    }

    pack.validation_warnings = warnings;
    Ok(Some(pack))
}

/// 清理 `.quillbox/cache/handoffs/` 下修改时间超过 7 天的 `handoff-*.json` 历史快照。
///
/// 只删我们自己生成的 `handoff-*.json` 缓存快照；`latest.json` 和其它文件一律不碰。返回删除个数。
pub fn sweep_expired(p: &Project) -> Result<usize> {
    let dir = handoff_dir(p);
    if !dir.is_dir() {
        return Ok(0);
    }
    let cutoff = chrono::Utc::now() - chrono::Duration::seconds(SNAPSHOT_KEEP_SECS as i64);
    let mut removed = 0usize;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("handoff-") || !name.ends_with(".json") || name == "latest.json" {
            continue;
        }
        let path = entry.path();
        let mtime_dt: Option<chrono::DateTime<chrono::Utc>> = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(chrono::DateTime::<chrono::Utc>::from);
        let expired_by_mtime = mtime_dt.map(|t| t < cutoff).unwrap_or(false);
        if expired_by_mtime {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn parse_rfc3339(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proposals;
    use std::time::{Duration, SystemTime};

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-handoff-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    fn cleanup(root: &std::path::Path) {
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn handoff_composes_status_risks_changes_and_next_steps() {
        let (root, p) = temp_project("compose");
        fs::write(
            root.join(".quillbox/cards/结论卡.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 结论卡\n\n## 结论\n\n- 有证据（证据：方案.md）\n",
        )
        .unwrap();
        fs::write(
            root.join(".quillbox/docs/方案.md"),
            "# 方案\n\n这是方案正文，包含足够长度以通过最短检查。\n",
        )
        .unwrap();
        fs::write(root.join("游离说明.md"), "# 游离\n\n根目录游离产物，交接时提示收编。\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let pack = build(&p, &idx, 7).unwrap();
        assert!(pack.text.starts_with("# Quillbox 交接包"));
        assert!(pack.text.contains("## 现状"));
        assert!(pack.text.contains("## 未决风险（preflight）"));
        assert!(pack.text.contains("## 最近变更"));
        assert!(pack.text.contains("## 关键知识"));
        assert!(pack.text.contains("结论卡"));
        assert!(pack.text.contains("## 唯一下一步"));
        assert!(pack.text.contains("游离产物"));
        assert!(!pack.ok);
        assert_eq!(pack.pending_proposals, 0);

        // 新段与有效期默认值
        for sec in [
            "## 目标",
            "## 已验证路径",
            "## 失败与原因",
            "## 已排除假设（do not reinvestigate）",
            "## 触碰文件",
        ] {
            assert!(pack.text.contains(sec), "缺少段落 {sec}");
        }
        assert_eq!(pack.next_step, format!("收编 1 个根目录游离产物：运行 qb adopt --all（收编后再跑 qb preflight）"));
        let exp = chrono::DateTime::parse_from_rfc3339(&pack.expires_at).unwrap();
        let gen = chrono::DateTime::parse_from_rfc3339(&pack.generated_at).unwrap();
        assert_eq!((exp - gen).num_hours(), 72);
        // 无失败/排除知识时应给负知识缺失告警
        assert!(pack
            .validation_warnings
            .iter()
            .any(|w| w.contains("缺少负知识")));

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn negative_knowledge_honestly_derived_from_rejected_proposals_and_failures() {
        let (root, p) = temp_project("neg");
        fs::write(
            root.join(".quillbox/docs/排查.md"),
            "# 排查记录\n\n记录一条失败路径的原因，正文长度足够通过检查。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        // 构造一条失败事件 + 一个被拒绝提案
        idx.log("qb-test", "failed", "缓存目录只读导致批量写入失败").unwrap();
        let (pr, _) = proposals::create(&p, &idx, "cache_clean", "", "清理全部缓存").unwrap();
        proposals::reject(&idx, &pr.id, "human", "缓存里还有未导出的证据，先别清").unwrap();

        // 未传 input 时自动诚实推导，且不产生负知识缺失告警
        let auto = build_with_input(&p, &idx, 7, &HandoffInput::default()).unwrap();
        assert!(auto.failed_attempts.iter().any(|fa| fa.reason.contains("缓存里还有未导出的证据")));
        assert!(auto.failed_attempts.iter().any(|fa| fa.attempt.contains("failed")));
        assert!(auto.excluded_hypotheses.iter().any(|e| e.contains("未获人批准的方向")));
        assert!(!auto.validation_warnings.iter().any(|w| w.contains("缺少负知识")));
        // run_log 必须保留 rejected / failed 事件，不能被洗白
        assert!(auto.run_log.iter().any(|l| l.contains("[rejected]")));
        assert!(auto.run_log.iter().any(|l| l.contains("[failed]")));
        assert!(auto.text.contains("缓存里还有未导出的证据"));

        // 显式 input 优先，且 JSON 字段原样保留（不受文本 10 条上限截断）
        let input = HandoffInput {
            goal: "完成支付模块幂等改造".into(),
            touched_files: vec!["a.rs".into(), "b.rs".into()],
            verified_paths: vec![".quillbox/docs/排查.md".into()],
            failed_attempts: vec![FailedAttempt {
                attempt: "直接同步加锁方案".into(),
                reason: "压测 QPS 掉到 120，低于 500 目标".into(),
            }],
            excluded_hypotheses: (0..15).map(|i| format!("假设{i}：改库表结构可解")).collect(),
            next_step: "先给支付回调加唯一键去重并跑 200 并发压测".into(),
            run_notes: "压测环境为 staging-2，数据库已快照".into(),
        };
        let pack = build_with_input(&p, &idx, 7, &input).unwrap();
        assert_eq!(pack.goal, input.goal);
        assert_eq!(pack.next_step, input.next_step);
        assert_eq!(pack.touched_files, input.touched_files);
        assert_eq!(pack.verified_paths, input.verified_paths);
        assert_eq!(pack.failed_attempts, input.failed_attempts);
        assert_eq!(pack.excluded_hypotheses, input.excluded_hypotheses);
        assert_eq!(pack.excluded_hypotheses.len(), 15);
        // 文本展示 ≤10 条 + 溢出计数
        assert!(pack.text.contains("…另有 5 项未在此展开（共 15"));
        assert!(!pack.text.contains("假设12："));
        assert!(pack.text.contains("## 唯一下一步\n\n- 先给支付回调加唯一键去重"));
        assert!(pack.text.contains("本轮备注：压测环境为 staging-2"));
        assert!(pack.validation_warnings.is_empty(), "{:?}", pack.validation_warnings);

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn next_step_priority_and_generic_fallback() {
        let (root, p) = temp_project("nextstep");
        p.sync().unwrap();
        let idx = p.index().unwrap();

        // 干净项目（无游离、无待批提案、无 warn/error lint）→ 兜底文案
        let clean = build_with_input(&p, &idx, 7, &HandoffInput::default()).unwrap();
        assert_eq!(clean.next_step, "按目标推进下一可验证小步并跑 qb preflight");

        // 有游离产物 → 优先收编
        fs::write(root.join("临时产物.md"), "# 临时产物\n\n一段用于测试游离产物优先级的正文内容。\n").unwrap();
        p.sync().unwrap();
        let stray = build_with_input(&p, &idx, 7, &HandoffInput::default()).unwrap();
        assert!(stray.next_step.contains("游离产物"));

        // 同时有待批提案 → 审批优先于收编
        let (_pr, _) = proposals::create(&p, &idx, "adopt_all", "", "收编游离").unwrap();
        let pending = build_with_input(&p, &idx, 7, &HandoffInput::default()).unwrap();
        assert!(pending.next_step.contains("待批准提案"));
        assert!(pending.next_step.contains("qb approvals"));

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn validate_handoff_flags_all_required_cases() {
        let mut pack = HandoffPack::default();
        let warns = validate_handoff(&pack);
        assert_eq!(warns.len(), 4, "{warns:?}");
        assert!(warns.iter().any(|w| w.contains("goal")));
        assert!(warns.iter().any(|w| w.contains("next_step")));
        assert!(warns.contains(&"缺少负知识（失败尝试/已排除假设），接手方可能重复验证已失败路径".to_string()));

        pack.goal = "目标".into();
        pack.next_step = "按目标推进下一可验证小步并跑 qb preflight".into();
        pack.excluded_hypotheses = vec!["不要直接改生产表".into()];
        pack.expires_at = "2020-01-01T00:00:00Z".into();
        let warns2 = validate_handoff(&pack);
        assert_eq!(warns2.len(), 1);
        assert_eq!(warns2[0], "交接包已过期，请重新生成");
    }

    #[test]
    fn persistence_latest_load_stale_and_sweep() {
        let (root, p) = temp_project("persist");
        p.sync().unwrap();
        let idx = p.index().unwrap();

        assert!(load_latest(&p, 72).unwrap().is_none());

        let input = HandoffInput {
            goal: "持久化测试目标".into(),
            excluded_hypotheses: vec!["不要重提 X".into()],
            next_step: "执行第一步".into(),
            ..Default::default()
        };
        let pack = build_with_input(&p, &idx, 7, &input).unwrap();
        let rel = save_latest(&p, &pack).unwrap();
        assert_eq!(rel, ".quillbox/cache/handoffs/latest.json");
        assert!(p.root.join(&rel).is_file());

        // 快照文件确实生成，且写入了 handoff 审计事件
        let dir = handoff_dir(&p);
        let snapshots: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("handoff-") && n.ends_with(".json")
            })
            .collect();
        assert_eq!(snapshots.len(), 1);
        assert!(idx.events(None, 20).unwrap().iter().any(|e| e.action == "handoff"));

        // 正常读取无过期告警
        let loaded = load_latest(&p, 72).unwrap().unwrap();
        assert_eq!(loaded.goal, "持久化测试目标");
        assert!(!loaded.validation_warnings.iter().any(|w| w.contains("过期")));

        // 软过期（max_age_hours）：修改 generated_at 到 10 小时前，max_age=2
        let mut old_gen = loaded.clone();
        old_gen.generated_at = (chrono::Utc::now() - chrono::Duration::hours(10))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        fs::write(dir.join("latest.json"), serde_json::to_string_pretty(&old_gen).unwrap()).unwrap();
        let soft = load_latest(&p, 2).unwrap().unwrap();
        assert!(soft.validation_warnings.iter().any(|w| w.contains("max_age_hours") && w.contains("过期")));
        assert!(!soft.validation_warnings.iter().any(|w| w == "交接包已过期，请重新生成"));

        // 硬过期（expires_at）：仍返回 Some，但带精确硬过期告警
        let mut hard = loaded.clone();
        hard.expires_at = "2020-01-01T00:00:00Z".into();
        fs::write(dir.join("latest.json"), serde_json::to_string_pretty(&hard).unwrap()).unwrap();
        let hard_loaded = load_latest(&p, 72).unwrap().unwrap();
        assert!(hard_loaded.validation_warnings.contains(&"交接包已过期，请重新生成".to_string()));

        // 损坏 JSON → Ok(None) 不 panic
        fs::write(dir.join("latest.json"), "{ broken json !!!").unwrap();
        assert!(load_latest(&p, 72).unwrap().is_none());

        // sweep_expired：只删 7 天前的 handoff-*.json，不碰 latest.json / 其它文件 / 新快照
        fs::write(dir.join("handoff-old.json"), "{}").unwrap();
        fs::write(dir.join("handoff-fresh.json"), "{}").unwrap();
        fs::write(dir.join("other.json"), "{}").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
        for name in ["handoff-old.json", "other.json"] {
            let f = fs::OpenOptions::new().write(true).open(dir.join(name)).unwrap();
            f.set_modified(old_time).unwrap();
        }
        let removed = sweep_expired(&p).unwrap();
        assert_eq!(removed, 1);
        assert!(!dir.join("handoff-old.json").exists());
        assert!(dir.join("handoff-fresh.json").exists());
        assert!(dir.join("other.json").exists());
        assert!(dir.join("latest.json").exists());

        drop(idx);
        cleanup(&root);
    }
}
