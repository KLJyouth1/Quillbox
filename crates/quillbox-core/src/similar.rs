//! 写入时近重复提示：与现有受管文档做 token 集合 Jaccard（与 lint `near-duplicate` 同口径，阈值更低）。
//!
//! 只做提示（advisory），不阻止写入：agent 拿到 `similar` 后可决定复用、合并或显式 supersede。

use std::collections::HashSet;

use serde::Serialize;

use crate::error::Result;
use crate::index::{index_tokens, Index};
use crate::model::Status;
use crate::project::Project;

/// 提示阈值（低于 lint 的 0.65：写入时宁可多提醒）
pub const ADVISORY_JACCARD: f64 = 0.45;
/// 达到该相似度时视为「合并 / supersede」候选（与 lint near-duplicate 同口径）
pub const EVOLVE_MERGE_JACCARD: f64 = 0.65;
const MIN_TOKENS: usize = 12;

/// 写入时演化建议（A-mem `strengthen` 的去 LLM 化）：只建议，不自动改邻居内容。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EvolutionHint {
    /// strengthen_link（>=0.45 建议互链）| merge_or_supersede（>=0.65 建议合并/替代）
    pub action: String,
    pub rel_path: String,
    pub jaccard: f64,
    pub suggestion: String,
}

pub fn evolution_hints(similar: &[(String, f64)]) -> Vec<EvolutionHint> {
    similar
        .iter()
        .map(|(rel, j)| {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            if *j >= EVOLVE_MERGE_JACCARD {
                EvolutionHint {
                    action: "merge_or_supersede".into(),
                    rel_path: rel.clone(),
                    jaccard: *j,
                    suggestion: format!(
                        "与 {name} 高度重合（Jaccard {:.2}）：合并内容，或用新卡 + qb_supersedes 替代旧版",
                        j
                    ),
                }
            } else {
                EvolutionHint {
                    action: "strengthen_link".into(),
                    rel_path: rel.clone(),
                    jaccard: *j,
                    suggestion: format!("正文提到 {name} 可形成引用边，或在 frontmatter 互相加 tags 关联"),
                }
            }
        })
        .collect()
}

pub fn token_set(text: &str) -> HashSet<String> {
    index_tokens(text)
        .split_whitespace()
        .map(|s| s.to_string())
        .collect()
}

pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    inter as f64 / (a.len() + b.len() - inter) as f64
}

/// 返回与 `body` 最相似的至多 `limit` 篇现有文档（Jaccard ≥ `ADVISORY_JACCARD`，排除 `exclude_rel`）。
pub fn top_similar(
    p: &Project,
    idx: &Index,
    body: &str,
    exclude_rel: Option<&str>,
    limit: usize,
) -> Result<Vec<(String, f64)>> {
    let probe = token_set(body);
    if probe.len() < MIN_TOKENS || limit == 0 {
        return Ok(Vec::new());
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for e in idx.all()? {
        if Some(e.rel_path.as_str()) == exclude_rel {
            continue;
        }
        if matches!(e.meta.status, Status::Archived | Status::Superseded) {
            continue;
        }
        if let Ok(loaded) = crate::meta_io::load(&p.abs(&e.rel_path)) {
            let set = token_set(&loaded.body);
            if set.len() < MIN_TOKENS {
                continue;
            }
            let j = jaccard(&probe, &set);
            if j >= ADVISORY_JACCARD {
                out.push((e.rel_path, j));
            }
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(limit);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn top_similar_finds_near_duplicates_and_skips_self_and_distinct() {
        let root = std::env::temp_dir().join(format!("qb-similar-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        let a = "# 缓存方案设计\n\n本文档描述缓存方案：采用两级缓存，并在 TTL 上加入随机抖动以规避雪崩。\n";
        fs::write(root.join(".quillbox/docs/方案A.md"), a).unwrap();
        fs::write(
            root.join(".quillbox/docs/方案B.md"),
            "# 缓存方案设计\n\n本文档描述缓存方案：采用两级缓存，并在 TTL 上加入随机抖动以规避缓存雪崩。\n",
        )
        .unwrap();
        fs::write(
            root.join(".quillbox/docs/无关文档.md"),
            "# 发布流程\n\n灰度发布时先切百分之五的流量，观察监控面板十分钟后再逐步放量。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let hits = top_similar(&p, &idx, a, None, 3).unwrap();
        let paths: Vec<&str> = hits.iter().map(|(r, _)| r.as_str()).collect();
        assert!(paths.contains(&".quillbox/docs/方案A.md"));
        assert!(paths.contains(&".quillbox/docs/方案B.md"));
        assert!(!paths.contains(&".quillbox/docs/无关文档.md"));

        // 排除自身
        let hits = top_similar(&p, &idx, a, Some(".quillbox/docs/方案A.md"), 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, ".quillbox/docs/方案B.md");
        assert!(hits[0].1 >= ADVISORY_JACCARD);

        // 演化建议：高相似（>=0.65）→ merge_or_supersede；中等 → strengthen_link
        let hints = evolution_hints(&[(".quillbox/docs/方案B.md".into(), 0.80), (".quillbox/docs/方案C.md".into(), 0.50)]);
        assert_eq!(hints[0].action, "merge_or_supersede");
        assert!(hints[0].suggestion.contains("supersedes"));
        assert_eq!(hints[1].action, "strengthen_link");
    }
}
