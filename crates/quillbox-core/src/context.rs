//! 上下文包：在 token 预算内为智能体组装「可引用的知识片段」。
//!
//! 借鉴：
//! - Marguerite `context/budget.rs`、`context/handoff.rs`：预算硬约束、逐条整条装入、放不下跳过并计数；
//! - xerj `xerj-mcp/token_budget.rs`：超预算命中降级为 locator（只给 `path:line`），仍放不下则丢弃并计数；
//! - token 估算：非 ASCII 每字 1 token + ASCII 每 4 字符 1 token（向上取整）。
//!
//! 不变量：`tokens_used <= budget`；`truncated` 如实反映是否有降级/丢弃；查不到时明确写“没有”，不编造。

use serde::Serialize;

use crate::error::Result;
use crate::index::Index;
use crate::project::Project;

pub const DEFAULT_BUDGET: usize = 1200;
pub const MIN_BUDGET: usize = 160;
/// 正文片段至少给到这么多 token 才值得带正文，否则降级为 locator
pub const MIN_PASSAGE_TOKENS: usize = 80;

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
pub struct ContextPack {
    pub query: String,
    pub budget: usize,
    pub tokens_used: usize,
    pub truncated: bool,
    pub items: Vec<ContextItem>,
    pub excluded: usize,
    pub text: String,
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
    other + (ascii + 3) / 4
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
        if no + (na + 3) / 4 > max_tokens {
            break;
        }
        ascii = na;
        other = no;
        out.push(ch);
    }
    out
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
    let project_name = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut text = format!(
        "# Quillbox 上下文包 · {project_name}\n> 查询：{query}\n> 预算：{budget} tokens（估算：中文每字 1、ASCII 每 4 字符 1）\n\n"
    );

    let hits = idx.search_chunks(query, limit.clamp(1, 50))?;
    // 使用强化 + Hebbian 联想：同批命中计入 usage 与突触（失败不阻断上下文包）
    let ids: Vec<String> = hits.iter().map(|h| h.file_id.clone()).collect();
    let _ = idx.record_recall(&ids);
    let mut items: Vec<ContextItem> = Vec::new();
    let mut excluded = 0usize;
    let mut truncated = false;

    for hit in &hits {
        let cite = format!("{}#L{}-L{}", hit.rel_path, hit.line_start, hit.line_end);
        let path_part = if hit.heading_path.is_empty() {
            String::new()
        } else {
            format!(" · {}", hit.heading_path)
        };
        let head_line = format!("### {} · `{}`{}\n", hit.title, cite, path_part);

        // 1) 完整块
        let full_block = format!("{head_line}{}\n\n", hit.text);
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
        if remaining >= MIN_PASSAGE_TOKENS + head_tokens {
            let avail = remaining - head_tokens;
            let cut = truncate_to_tokens(&hit.text, avail);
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
            }
        }

        // 3) 降级为 locator（只给出处）
        let locator = format!("- `{cite}` · {}{path_part}\n", hit.title);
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
        } else {
            excluded += 1;
        }
    }

    if hits.is_empty() {
        let none = "知识库里没有与查询相关的内容（found=false）。请如实告知用户，不要编造。\n";
        if estimate_tokens(&format!("{text}{none}")) <= budget {
            text.push_str(none);
        }
    } else if excluded > 0 {
        let footer = format!(
            "\n（另有 {excluded} 条因预算未展示；可放宽 --budget 或用 qb recall 查看）\n"
        );
        if estimate_tokens(&format!("{text}{footer}")) <= budget {
            text.push_str(&footer);
        }
    }

    let tokens_used = estimate_tokens(&text);
    Ok(ContextPack {
        query: query.to_string(),
        budget,
        tokens_used,
        truncated,
        items,
        excluded,
        text,
    })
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
}
