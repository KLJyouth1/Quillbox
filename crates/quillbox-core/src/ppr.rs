//! 个性化 PageRank（G2，借鉴 HippoRAG 2 的海马体扩散）：无向带权图上的幂迭代。
//! 纯函数、零依赖：输入节点、边（带权）、种子权重，输出每个节点的稳态分数。

use std::collections::HashMap;

/// 阻尼系数（HippoRAG 2 默认 0.5）
pub const PPR_DAMPING: f64 = 0.5;
pub const PPR_MAX_ITERS: usize = 50;
pub const PPR_TOL: f64 = 1e-9;

/// 无向带权个性化 PageRank。
/// - 种子权重会自动归一化；种子总权重 ≤ 0 时返回全 0；无边时质量停留在种子自身。
/// - 边权重 ≤ 0 或自环忽略；非有限权重按 0 处理。
/// - 迭代到 L1 差 < `tol` 或达 `max_iters`。
pub fn personalized_pagerank(
    nodes: &[String],
    edges: &[(String, String, f64)],
    seeds: &HashMap<String, f64>,
    damping: f64,
    max_iters: usize,
    tol: f64,
) -> HashMap<String, f64> {
    let mut out: HashMap<String, f64> = nodes.iter().map(|n| (n.clone(), 0.0)).collect();
    let seed_sum: f64 = seeds
        .values()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .sum();
    if seed_sum <= 0.0 || nodes.is_empty() {
        return out;
    }
    let idx: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    // 邻接表（无向）：adj[u] = Vec<(v, w)>
    let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); nodes.len()];
    for (a, b, w) in edges {
        if !w.is_finite() || *w <= 0.0 || a == b {
            continue;
        }
        let (Some(&ia), Some(&ib)) = (idx.get(a.as_str()), idx.get(b.as_str())) else {
            continue;
        };
        adj[ia].push((ib, *w));
        adj[ib].push((ia, *w));
    }
    let deg: Vec<f64> = adj
        .iter()
        .map(|v| v.iter().map(|(_, w)| *w).sum::<f64>())
        .collect();
    let reset: Vec<f64> = nodes
        .iter()
        .map(|n| {
            seeds
                .get(n)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.0)
                / seed_sum
        })
        .collect();

    let mut r: Vec<f64> = reset.clone();
    let d = damping.clamp(0.0, 1.0);
    for _ in 0..max_iters {
        let mut next: Vec<f64> = vec![0.0; nodes.len()];
        let mut dangling = 0.0;
        for u in 0..nodes.len() {
            let ru = r[u];
            if ru <= 0.0 {
                continue;
            }
            if deg[u] > 0.0 {
                let share = ru / deg[u];
                for (v, w) in &adj[u] {
                    next[*v] += share * *w;
                }
            } else {
                // 悬空节点：质量回退到 reset 分布，避免总量流失
                dangling += ru;
            }
        }
        let mut diff = 0.0;
        for v in 0..nodes.len() {
            let val = (1.0 - d) * reset[v] + d * next[v] + d * dangling * reset[v];
            diff += (val - r[v]).abs();
            r[v] = val;
        }
        if diff < tol {
            break;
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        out.insert(n.clone(), r[i]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn ppr_spreads_mass_multi_hop_and_survives_dangling_nodes() {
        let nodes = vec![n("a"), n("b"), n("c"), n("isolated")];
        let edges = vec![(n("a"), n("b"), 1.0), (n("b"), n("c"), 1.0)];
        let mut seeds = HashMap::new();
        seeds.insert(n("a"), 1.0);
        let r = personalized_pagerank(&nodes, &edges, &seeds, PPR_DAMPING, PPR_MAX_ITERS, PPR_TOL);
        assert!(r["a"] > r["b"] && r["b"] > 0.0, "{r:?}");
        assert!(r["c"] > 0.0, "c 应通过 a→b→c 多跳获得质量: {r:?}");
        assert_eq!(r["isolated"], 0.0);
        let total: f64 = r.values().sum();
        assert!((total - 1.0).abs() < 1e-6, "总质量应守恒: {total}");

        // 无边：质量停留在种子自身；零种子 → 全 0
        let z = personalized_pagerank(&nodes, &[], &seeds, PPR_DAMPING, PPR_MAX_ITERS, PPR_TOL);
        assert!((z["a"] - 1.0).abs() < 1e-9 && z["b"] == 0.0, "{z:?}");
        let empty = HashMap::new();
        let z = personalized_pagerank(&nodes, &edges, &empty, PPR_DAMPING, PPR_MAX_ITERS, PPR_TOL);
        assert!(z.values().all(|v| *v == 0.0));

        // 度归一化：hub 邻居分散时单个远端得分更低
        let nodes2 = vec![n("s"), n("hub"), n("x"), n("y"), n("z")];
        let e1 = vec![
            (n("s"), n("hub"), 1.0),
            (n("hub"), n("x"), 1.0),
            (n("hub"), n("y"), 1.0),
            (n("hub"), n("z"), 1.0),
        ];
        let mut s2 = HashMap::new();
        s2.insert(n("s"), 1.0);
        let r2 = personalized_pagerank(&nodes2, &e1, &s2, PPR_DAMPING, PPR_MAX_ITERS, PPR_TOL);
        assert!(r2["x"] > 0.0 && (r2["x"] - r2["y"]).abs() < 1e-9);
    }
}
