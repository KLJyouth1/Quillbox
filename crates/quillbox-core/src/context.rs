//! 上下文包：在 token 预算内为智能体组装「可引用的知识片段」，并输出编译决策日志与分段计时。
//!
//! 借鉴：
//! - Marguerite `context/budget.rs`、`context/handoff.rs`：预算硬约束、逐条整条装入、放不下跳过并计数；
//! - xerj `xerj-mcp/token_budget.rs`：超预算命中降级为 locator（只给 `path:line`），仍放不下则丢弃并计数；
//! - token 估算：非 ASCII 每字 1 token + ASCII 每 4 字符 1 token（向上取整）。
//!
//! 不变量：`tokens_used <= budget`；`truncated` 如实反映是否有降级/丢弃；查不到时明确写“没有”，不编造。
//! I4 修复：YAML frontmatter 不进入片段与展示文本；孤立代理转义被清理；纯标题/极小正文块
//! （非标题正文估算 < `MIN_BODY_CONTENT_TOKENS`）不以 `full`/`excerpt` 挤占预算，记入 `dropped` 说明原因。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::index::{now, Index, SearchOptions};
use crate::project::Project;
use crate::{chunk, textio};

pub const DEFAULT_BUDGET: usize = 1200;
pub const MIN_BUDGET: usize = 160;
/// 正文片段至少给到这么多 token 才值得带正文，否则降级为 locator
pub const MIN_PASSAGE_TOKENS: usize = 80;
/// 非标题正文估算 token 低于该值视为纯标题/极小块，不消耗片段预算槽位
pub const MIN_BODY_CONTENT_TOKENS: usize = 30;
/// 上下文编译 JSONL 日志的项目相对路径（每行一条紧凑 JSON，仅追加）
pub const COMPILE_LOG_REL_PATH: &str = ".quillbox/logs/context-compile.jsonl";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextItem {
    pub rel_path: String,
    pub title: String,
    pub heading_path: String,
    pub line_start: usize,
    pub line_end: usize,
    /// full（完整块）/ excerpt（头截断）/ locator（只给出处）
    pub level: String,
    pub tokens: usize,
}

/// 未获得完整片段安置的原因记录（降级为 excerpt/locator 或完全丢弃/跳过均留痕）。
/// `reason` 取值：
/// - `heading_only_or_tiny`：纯标题或非标题正文 < 30 token，跳过不占槽位；
/// - `below_min_passage`：降级片段长度达不到 `MIN_PASSAGE_TOKENS` → 降级 locator；
/// - `over_budget_excerpt`：预算不足以装下完整块 → 降级 locator；
/// - `over_budget_locator`：连 locator 也放不下 → 完全排除（计入 `excluded`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DroppedContextItem {
    pub rel_path: String,
    pub title: String,
    pub reason: String,
    pub est_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ContextTiming {
    pub t_search_us: u64,
    pub t_select_us: u64,
    pub t_render_us: u64,
    pub t_total_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextPack {
    pub query: String,
    pub budget: usize,
    pub tokens_used: usize,
    pub truncated: bool,
    pub items: Vec<ContextItem>,
    /// 完全未进入 `items` 的条数（保持原语义；locator 不计入 excluded）
    pub excluded: usize,
    pub text: String,
    #[serde(default)]
    pub dropped: Vec<DroppedContextItem>,
    #[serde(default)]
    pub timing: ContextTiming,
    /// 成功追加 JSONL 编译日志时填 `.quillbox/logs/context-compile.jsonl`，写日志失败保持空串（不影响 build）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub log_path: String,
}

/// token 估算：非 ASCII 每字符 1 token；ASCII 每 4 字符 1 token（向上取整）。
pub fn estimate_tokens(s: &str) -> usize {
    let mut ascii = 0usize;
    let mut other = 0usize;
    for ch in s.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            other += 1;
        }
    }
    other + ascii.div_ceil(4)
}

/// 按 token 估算截取前缀（与 `estimate_tokens` 同一口径）。
fn truncate_to_tokens(text: &str, max_tokens: usize) -> String {
    let mut out = String::new();
    let mut ascii = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        let (na, no) = if ch.is_ascii() {
            (ascii + 1, other)
        } else {
            (ascii, other + 1)
        };
        if no + na.div_ceil(4) > max_tokens {
            break;
        }
        ascii = na;
        other = no;
        out.push(ch);
    }
    out
}

fn compile_log_abs_path(p: &Project) -> PathBuf {
    let mut path = p.root.clone();
    for seg in COMPILE_LOG_REL_PATH.split('/') {
        path.push(seg);
    }
    path
}

/// 兜底剥离开头 YAML frontmatter（正常链路 chunk.rs 已剥；此处保证旧缓存/直接 upsert 也不漏到 text）。
fn strip_leading_frontmatter(text: &str) -> String {
    let (fm, body) = crate::frontmatter::Frontmatter::parse(text);
    if fm.fields.is_empty() {
        text.to_string()
    } else {
        body
    }
}

/// 组装上下文包。`limit` 是最多考虑多少条命中（默认 8）；预算下限 `MIN_BUDGET`。
pub fn build(
    p: &Project,
    idx: &Index,
    query: &str,
    budget: usize,
    limit: usize,
) -> Result<ContextPack> {
    let budget = budget.max(MIN_BUDGET);
    let t_start = Instant::now();
    let project_name = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut text = format!(
        "# Quillbox 上下文包 · {project_name}\n> 查询：{query}\n> 预算：{budget} tokens（估算：中文每字 1、ASCII 每 4 字符 1）\n\n"
    );

    let t_search0 = Instant::now();
    let outcome = idx.search_chunks_full(query, limit.clamp(1, 50), &SearchOptions::default())?;
    let t_search_us = t_search0.elapsed().as_micros() as u64;

    // 使用强化 + Hebbian 联想保持原 F5 行为：对检索命中的批次计入 usage 与突触（失败不阻断上下文包）
    let ids: Vec<String> = outcome.hits.iter().map(|h| h.file_id.clone()).collect();
    let _ = idx.record_recall(&ids);

    let t_sel0 = Instant::now();
    let mut items: Vec<ContextItem> = Vec::new();
    let mut dropped: Vec<DroppedContextItem> = Vec::new();
    let mut excluded = 0usize;
    let mut truncated = false;

    for hit in &outcome.hits {
        let clean_body = strip_leading_frontmatter(&hit.text);
        let clean_text = textio::sanitize_surrogates(&clean_body);
        let title_clean = textio::sanitize_surrogates(&hit.title);
        let heading_clean = textio::sanitize_surrogates(&hit.heading_path);
        let cite = format!("{}#L{}-L{}", hit.rel_path, hit.line_start, hit.line_end);
        let path_part = if heading_clean.is_empty() {
            String::new()
        } else {
            format!(" · {heading_clean}")
        };
        let head_line = format!("### {title_clean} · `{cite}`{path_part}\n");
        let est_hit_tokens = estimate_tokens(&clean_text);

        // 0) 纯标题或极小正文块：绝不用 full/excerpt 占预算（记录 dropped，避免光秃标题冒充正文片段）
        let body_tokens = estimate_tokens(&chunk::non_heading_body(&clean_text));
        if !chunk::has_body_content(&clean_text) || body_tokens < MIN_BODY_CONTENT_TOKENS {
            dropped.push(DroppedContextItem {
                rel_path: hit.rel_path.clone(),
                title: title_clean,
                reason: "heading_only_or_tiny".into(),
                est_tokens: est_hit_tokens,
            });
            excluded += 1;
            truncated = true;
            continue;
        }

        // 1) 完整块
        let full_block = format!("{head_line}{clean_text}\n\n");
        if estimate_tokens(&format!("{text}{full_block}")) <= budget {
            text.push_str(&full_block);
            items.push(ContextItem {
                rel_path: hit.rel_path.clone(),
                title: hit.title.clone(),
                heading_path: hit.heading_path.clone(),
                line_start: hit.line_start,
                line_end: hit.line_end,
                level: "full".into(),
                tokens: estimate_tokens(&full_block),
            });
            continue;
        }

        // 2) 截断块（正文至少 MIN_PASSAGE_TOKENS 才值得带）
        let head_tokens = estimate_tokens(&head_line);
        let remaining = budget.saturating_sub(estimate_tokens(&text));
        let mut locator_reason = "over_budget_excerpt";
        if remaining >= MIN_PASSAGE_TOKENS + head_tokens {
            let avail = remaining - head_tokens;
            let cut = truncate_to_tokens(&clean_text, avail);
            if estimate_tokens(&cut) >= MIN_PASSAGE_TOKENS {
                let block = format!("{head_line}{cut}…\n\n");
                if estimate_tokens(&format!("{text}{block}")) <= budget {
                    text.push_str(&block);
                    items.push(ContextItem {
                        rel_path: hit.rel_path.clone(),
                        title: hit.title.clone(),
                        heading_path: hit.heading_path.clone(),
                        line_start: hit.line_start,
                        line_end: hit.line_end,
                        level: "excerpt".into(),
                        tokens: estimate_tokens(&block),
                    });
                    truncated = true;
                    continue;
                }
            } else {
                locator_reason = "below_min_passage";
            }
        }

        // 3) 降级为 locator（只给出处），并把降级原因写进 dropped
        let locator = format!("- `{cite}` · {title_clean}{path_part}\n");
        if estimate_tokens(&format!("{text}{locator}")) <= budget {
            text.push_str(&locator);
            items.push(ContextItem {
                rel_path: hit.rel_path.clone(),
                title: hit.title.clone(),
                heading_path: hit.heading_path.clone(),
                line_start: hit.line_start,
                line_end: hit.line_end,
                level: "locator".into(),
                tokens: estimate_tokens(&locator),
            });
            truncated = true;
            dropped.push(DroppedContextItem {
                rel_path: hit.rel_path.clone(),
                title: title_clean,
                reason: locator_reason.to_string(),
                est_tokens: est_hit_tokens,
            });
        } else {
            excluded += 1;
            truncated = true;
            dropped.push(DroppedContextItem {
                rel_path: hit.rel_path.clone(),
                title: title_clean,
                reason: "over_budget_locator".into(),
                est_tokens: est_hit_tokens,
            });
        }
    }
    let t_select_us = t_sel0.elapsed().as_micros() as u64;

    let t_ren0 = Instant::now();
    if outcome.hits.is_empty() {
        let none = "知识库里没有与查询相关的内容（found=false）。请如实告知用户，不要编造。\n";
        if estimate_tokens(&format!("{text}{none}")) <= budget {
            text.push_str(none);
        }
    } else {
        if excluded > 0 {
            let footer = format!(
                "\n（另有 {excluded} 条因预算或正文过短未展示正文；可放宽 --budget 或用 qb recall 查看）\n"
            );
            if estimate_tokens(&format!("{text}{footer}")) <= budget {
                text.push_str(&footer);
            }
        }
        if outcome.abstain || outcome.confidence.tier == "low" {
            let advice = if outcome.abstain {
                "\n提示：检索证据不足（建议拒答），以上内容仅供人工核对；请如实说明未找到可靠依据，不要编造。\n"
            } else {
                "\n提示：检索置信度较低，命中可能不可靠；引用前请核对出处原文，不确定时如实说明。\n"
            };
            if estimate_tokens(&format!("{text}{advice}")) <= budget {
                text.push_str(advice);
            }
        }
    }

    let tokens_used = estimate_tokens(&text);
    let t_render_us = t_ren0.elapsed().as_micros() as u64;
    let mut timing = ContextTiming {
        t_search_us,
        t_select_us,
        t_render_us,
        t_total_us: 0,
    };
    timing.t_total_us = t_start.elapsed().as_micros() as u64;

    // 追加一条紧凑 JSONL 编译日志（非致命：失败不阻断上下文包、log_path 留空）
    let mut log_path = String::new();
    let timing_val = serde_json::to_value(&timing).unwrap_or_default();
    let log_json = serde_json::json!({
        "ts": now(),
        "query": query,
        "budget": budget,
        "tokens_used": tokens_used,
        "selected": items.iter().map(|it| serde_json::json!({
            "rel_path": it.rel_path,
            "line_start": it.line_start,
            "line_end": it.line_end,
            "level": it.level,
            "tokens": it.tokens,
        })).collect::<Vec<_>>(),
        "dropped": dropped.iter().map(|d| serde_json::json!({
            "rel_path": d.rel_path,
            "reason": d.reason,
            "est_tokens": d.est_tokens,
        })).collect::<Vec<_>>(),
        "timing_us": timing_val,
    });
    let log_abs = compile_log_abs_path(p);
    if let Some(dir) = log_abs.parent() {
        if fs::create_dir_all(dir).is_ok() {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_abs) {
                if let Ok(mut line) = serde_json::to_string(&log_json) {
                    line.push('\n');
                    if f.write_all(line.as_bytes()).is_ok() {
                        log_path = COMPILE_LOG_REL_PATH.to_string();
                    }
                }
            }
        }
    }

    Ok(ContextPack {
        query: query.to_string(),
        budget,
        tokens_used,
        truncated,
        items,
        excluded,
        text,
        dropped,
        timing,
        log_path,
    })
}

/// 读取最近的上下文编译日志（按时间正序返回最多 `limit.clamp(1, 500)` 行；文件不存在返回空 vec，坏行跳过）。
pub fn read_compile_logs(p: &Project, limit: usize) -> Result<Vec<serde_json::Value>> {
    let path = compile_log_abs_path(p);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&path)?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut out: Vec<serde_json::Value> = raw
        .lines()
        .rev()
        .take(limit.clamp(1, 500))
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    out.reverse();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-context-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn estimate_tokens_follows_rule() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("缓存"), 2);
        assert_eq!(estimate_tokens("a缓存"), 3);
    }

    #[test]
    fn build_respects_budget_downgrades_and_reports_absence() {
        let (root, p) = temp_project("pack");
        let para = "缓存雪崩来自大量键在同一秒过期，需要在 TTL 上加入随机抖动，并在写入时分散过期时间。";
        let body = format!("# 缓存方案\n\n{para}\n\n{para}\n\n{para}\n\n{para}\n");
        fs::write(root.join(".quillbox/docs/缓存方案.md"), &body).unwrap();
        fs::write(
            root.join(".quillbox/docs/缓存压测.md"),
            format!("# 缓存压测\n\n{para}\n"),
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        // 小预算：放不下完整块 → 降级（excerpt 或 locator），且 tokens_used 不超预算
        let small = build(&p, &idx, "缓存雪崩", 160, 5).unwrap();
        assert!(small.tokens_used <= small.budget, "{} > {}", small.tokens_used, small.budget);
        assert!(small.truncated, "160 token 必然有降级: {:?}", small.items);
        assert!(small.items.iter().any(|i| i.level != "full"), "应有降级项: {:?}", small.items);
        assert!(small.text.contains("#L"), "降级项仍带出处: {}", small.text);
        assert!(small
            .items
            .iter()
            .all(|i| matches!(i.level.as_str(), "full" | "excerpt" | "locator")));

        // 大预算：至少一条完整块
        let big = build(&p, &idx, "缓存雪崩", 3000, 5).unwrap();
        assert!(big.tokens_used <= big.budget);
        assert!(big.items.iter().any(|i| i.level == "full"), "{:?}", big.items);
        assert!(!big.truncated);

        // 查不到：明确写“没有”，items 为空
        let none = build(&p, &idx, "zzq-不存在的主题xyz", 400, 5).unwrap();
        assert!(none.items.is_empty());
        assert!(!none.truncated);
        assert!(none.text.contains("没有与查询相关"));
        assert!(none.tokens_used <= none.budget);
    }

    #[test]
    fn heading_only_chunks_skipped_and_compile_logs_written_and_read_back() {
        let (root, p) = temp_project("log-drop");
        let idx = p.index().unwrap();

        // 空库先确认 read_compile_logs 返回空 vec
        assert!(read_compile_logs(&p, 5).unwrap().is_empty());

        // 纯标题文件：只有连续 ATX 标题，没有任何非标题正文
        fs::write(
            root.join(".quillbox/docs/纯标题目录.md"),
            "# 孤立小标题甲\n\n## 孤立小标题乙\n",
        )
        .unwrap();
        p.sync().unwrap();

        let pack = build(&p, &idx, "孤立小标题", 800, 8).unwrap();
        assert!(pack.tokens_used <= pack.budget);
        assert!(
            pack.dropped.iter().any(|d| d.reason == "heading_only_or_tiny"),
            "纯标题块应记入 dropped/heading_only_or_tiny: {:?}",
            pack.dropped
        );
        for it in &pack.items {
            assert_ne!(it.level, "full", "纯标题块不得以 full 展示: {it:?}");
        }

        // 直接 upsert 一段含字面代理转义的正文，验证 snippet / pack.text 均清理
        let entry = crate::model::Entry {
            rel_path: ".quillbox/docs/代理转义说明.md".into(),
            title: "代理转义说明".into(),
            size: 60,
            meta: crate::model::Meta {
                id: "qb-sur-context".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(
            &entry,
            "## 转义清洗\n\n孤立代理转义测试文本：坏值 \\ud800 与合法对 \\ud83d\\ude00 混排展示。这段文字专门用于确认上下文包在渲染完整正文片段前会清理字面代理转义并保留正常的中文句子内容与可读性。",
        )
        .unwrap();
        let s_pack = build(&p, &idx, "孤立代理转义测试文本", 1200, 8).unwrap();
        assert!(s_pack.text.contains('\u{FFFD}'), "孤立代理应替换为 U+FFFD: {}", s_pack.text);
        assert!(!s_pack.text.contains("\\ud800"), "不得残留原始 \\ud800 字面串");
        assert!(s_pack.text.contains("😀"), "合法代理对应还原为 emoji: {}", s_pack.text);
        assert!(s_pack.log_path == COMPILE_LOG_REL_PATH);
        assert!(root.join(".quillbox/logs/context-compile.jsonl").is_file());

        // 连续两次不同查询，日志按时间正序读回，且坏行不致命
        let _ = build(&p, &idx, "第一条查询甲", 800, 4).unwrap();
        let p2 = build(&p, &idx, "第二条查询乙", 800, 4).unwrap();
        assert!(p2.timing.t_total_us >= p2.timing.t_search_us);
        {
            use std::io::Write as _;
            let mut f = OpenOptions::new()
                .append(true)
                .open(root.join(".quillbox/logs/context-compile.jsonl"))
                .unwrap();
            writeln!(f, "这不是JSON坏行").unwrap();
        }
        let logs = read_compile_logs(&p, 5).unwrap();
        assert_eq!(logs.len(), 4, "坏行被跳过，共 4 条合法 JSON: {logs:?}");
        assert_eq!(logs[0]["query"].as_str(), Some("孤立小标题"));
        assert_eq!(logs[1]["query"].as_str(), Some("孤立代理转义测试文本"));
        assert_eq!(logs[2]["query"].as_str(), Some("第一条查询甲"));
        assert_eq!(logs[3]["query"].as_str(), Some("第二条查询乙"));
        assert_eq!(
            logs[3]["tokens_used"].as_u64(),
            Some(u64::try_from(p2.tokens_used).unwrap())
        );
        assert!(logs[3]["selected"].is_array() && logs[3]["dropped"].is_array());
        assert!(logs[3]["timing_us"]["t_total_us"].as_u64().is_some());
        assert_eq!(read_compile_logs(&p, 500).unwrap().len(), 4);
    }
}
