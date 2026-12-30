//! 同义边（G3，借鉴 HippoRAG 2 的 synonymy edges）：标签实体的字符 trigram Jaccard +
//! 归一化编辑距离近邻，纯 Rust 无模型。用于把「说法相近的标签」连成边，供 PPR 多跳扩散。

use std::collections::HashSet;

use serde::Serialize;

/// 相似度阈值：max(trigram Jaccard, 归一化编辑相似) ≥ 阈值才连边
pub const SYNONYM_THRESHOLD: f64 = 0.6;
/// 每个实体的同义邻居上限（对齐 HippoRAG 的每节点 ≤100）
pub const SYNONYM_MAX_NEIGHBORS: usize = 100;
/// 归一化（只留字母/数字/汉字）后长度 ≤ 2 的实体不参与同义连边
pub const SYNONYM_MIN_CHARS: usize = 3;
/// 字符 n-gram 阶数
const NGRAM: usize = 3;

/// 实体归一化：去空白与标点，转小写，只保留字母/数字/汉字。
pub fn normalize_entity(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn grams(s: &str, n: usize) -> HashSet<String> {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return HashSet::new();
    }
    if chars.len() <= n {
        return [chars.into_iter().collect()].into_iter().collect();
    }
    chars
        .windows(n)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

/// 字符 3-gram Jaccard。
pub fn trigram_jaccard(a: &str, b: &str) -> f64 {
    let ga = grams(&normalize_entity(a), NGRAM);
    let gb = grams(&normalize_entity(b), NGRAM);
    if ga.is_empty() || gb.is_empty() {
        return 0.0;
    }
    let inter = ga.intersection(&gb).count();
    inter as f64 / (ga.len() + gb.len() - inter) as f64
}

/// 字符级 Levenshtein 距离（两行 DP）。
pub fn levenshtein(a: &str, b: &str) -> usize {
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();
    if ca.is_empty() {
        return cb.len();
    }
    if cb.is_empty() {
        return ca.len();
    }
    let mut prev: Vec<usize> = (0..=cb.len()).collect();
    let mut cur = vec![0usize; cb.len() + 1];
    for (i, x) in ca.iter().enumerate() {
        cur[0] = i + 1;
        for (j, y) in cb.iter().enumerate() {
            let cost = usize::from(x != y);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[cb.len()]
}

/// 归一化编辑相似度：1 - dist / max(len_a, len_b)。
pub fn edit_similarity(a: &str, b: &str) -> f64 {
    let na = normalize_entity(a);
    let nb = normalize_entity(b);
    let m = na.chars().count().max(nb.chars().count());
    if m == 0 {
        return 0.0;
    }
    1.0 - levenshtein(&na, &nb) as f64 / m as f64
}

/// 两个实体的综合相似度：max(trigram Jaccard, 归一化编辑相似)。
pub fn similarity(a: &str, b: &str) -> f64 {
    trigram_jaccard(a, b).max(edit_similarity(a, b))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SynonymEdge {
    pub a: String,
    pub b: String,
    pub sim: f64,
}

/// 从实体（标签）集合生成同义边：过滤短实体、相似度 ≥ `threshold`、
/// 每节点至多 `max_neighbors` 条（按相似度降序取，平局按字典序），输出 `a < b` 去重。
pub fn synonym_pairs(entities: &[String], threshold: f64, max_neighbors: usize) -> Vec<SynonymEdge> {
    if max_neighbors == 0 {
        return Vec::new();
    }
    let mut norm: Vec<String> = entities
        .iter()
        .map(|s| normalize_entity(s))
        .filter(|s| s.chars().count() >= SYNONYM_MIN_CHARS)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    norm.sort();
    let mut all: Vec<SynonymEdge> = Vec::new();
    for i in 0..norm.len() {
        for j in (i + 1)..norm.len() {
            let sim = similarity(&norm[i], &norm[j]);
            if sim >= threshold {
                all.push(SynonymEdge {
                    a: norm[i].clone(),
                    b: norm[j].clone(),
                    sim,
                });
            }
        }
    }
    all.sort_by(|x, y| y.sim.total_cmp(&x.sim).then_with(|| x.a.cmp(&y.a)).then_with(|| x.b.cmp(&y.b)));
    let mut deg: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<SynonymEdge> = Vec::new();
    for e in all {
        let da = deg.get(&e.a).copied().unwrap_or(0);
        let db = deg.get(&e.b).copied().unwrap_or(0);
        if da < max_neighbors && db < max_neighbors {
            *deg.entry(e.a.clone()).or_insert(0) += 1;
            *deg.entry(e.b.clone()).or_insert(0) += 1;
            out.push(e);
        }
    }
    out.sort_by(|x, y| x.a.cmp(&y.a).then_with(|| x.b.cmp(&y.b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_detects_morphological_variants_and_filters_short_entities() {
        assert_eq!(normalize_entity(" 缓存雪崩！ "), "缓存雪崩");
        // 4 字 vs 6 字：编辑相似 1-2/6≈0.667 ≥ 0.6 → 连边
        assert!((edit_similarity("缓存雪崩", "缓存雪崩处理") - 2.0 / 3.0).abs() < 1e-9);
        assert!(similarity("缓存雪崩", "缓存雪崩处理") >= SYNONYM_THRESHOLD);
        // 不相关标签不连边
        assert!(similarity("缓存雪崩", "灰度发布") < SYNONYM_THRESHOLD);
        assert!(similarity("cache", "caching") < SYNONYM_THRESHOLD);

        let pairs = synonym_pairs(
            &[
                "缓存雪崩".into(),
                "缓存雪崩处理".into(),
                "缓存".into(), // 2 字 → 过滤
                "灰度发布".into(),
                "灰度发布流程".into(),
            ],
            SYNONYM_THRESHOLD,
            100,
        );
        let texts: Vec<(&str, &str)> = pairs.iter().map(|p| (p.a.as_str(), p.b.as_str())).collect();
        assert!(texts.contains(&("缓存雪崩", "缓存雪崩处理")), "{texts:?}");
        assert!(texts.iter().all(|(a, b)| *a != "缓存" && *b != "缓存"));
        // 每节点上限
        let capped = synonym_pairs(
            &["缓存雪崩".into(), "缓存雪崩处理".into(), "缓存雪崩预案".into()],
            SYNONYM_THRESHOLD,
            1,
        );
        for p in &capped {
            let deg_a = capped.iter().filter(|q| q.a == p.a || q.b == p.a).count();
            assert!(deg_a <= 1);
        }
    }
}
