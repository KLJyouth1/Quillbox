//! Modern Hopfield 检索分布与**尺度鲁棒置信度**（G1，借鉴 Hopfield-layers / Ramsauer et al. 2020）。
//!
//! 历史教训（实测场景 2）：曾用 `softmax(6·(rrf/max_rrf))` 的归一化熵作置信度。
//! RRF 是倒数排名 `1/(60+r)`，第 1 名到第 8 名的比值被压缩在 `[0.88, 1.0]`，乘 β=6 后分布仍近乎均匀；
//! 且归一化熵会随候选数量增长而偏高——导致大语料里 7/8 道题都误判 `low`。
//!
//! 现在改为**尺度鲁棒**的组合指标：
//! - **优势间隔** `margin = (s1 − s2) / s1`：尺度不变（同时适用于 RRF、BM25、余弦分数）；
//! - **质量集中度** `concentration = (HHI − 1/n) / (1 − 1/n)`：前 K 名份额的归一化 Herfindahl 指数，
//!   均匀分布为 0、完全集中在第 1 名为 1，长尾候选再多也不会被惩罚；
//! - `confidence = 0.7·margin + 0.3·concentration`；`low = confidence < 0.35`。
//!
//! `softmax` / `entropy_norm` / `refine_weights` 仍保留用于 Modern Hopfield 检索分布演示与调参。

use serde::{Deserialize, Serialize};

/// 逆温度 β（用于 softmax 与多步精化演示；置信度公式不依赖 β）
pub const HOPFIELD_BETA: f64 = 6.0;
/// 多步精化上限
pub const HOPFIELD_MAX_STEPS: usize = 8;
/// 收敛阈值（L2 差）
pub const HOPFIELD_EPS: f64 = 1e-4;
/// 低于该置信度判为「低置信度，需人工复核」。
/// 校准依据（小/大语料实测，见 index.rs 的校准测试与 docs/TESTING.md I35/I44）：
/// - 真实并列/相邻名次（RRF 相对差 1–2%）→ 0.01–0.03；
/// - 宽泛查询但头名略占优（RRF 领先 ~14%，如 recall_quality 夹具的「缓存」「报告」）→ ~0.10–0.11，仍应提示复核；
/// - 明确领先（RRF 相对领先 ≥20%，如多路命中或间隔明显）→ ≥0.14；单候选 → 1.0。
///   因此阈值取 0.12：低于它说明头名没有足够优势，应提示人工复核。
pub const CONFIDENCE_LOW: f64 = 0.12;
/// 置信度只评估前 K 个候选（长尾不参与）
pub const CONFIDENCE_TOP_K: usize = 8;
/// 置信度权重：优势间隔占 0.7，质量集中度占 0.3
pub const CONF_MARGIN_WEIGHT: f64 = 0.7;
pub const CONF_CONCENTRATION_WEIGHT: f64 = 0.3;

/// 数值稳定 softmax：`p_i = exp(β·(x_i - max x)) / Z`；空输入返回空。
pub fn softmax(beta: f64, xs: &[f64]) -> Vec<f64> {
    if xs.is_empty() {
        return Vec::new();
    }
    let m = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = xs.iter().map(|x| (beta * (x - m)).exp()).collect();
    let z: f64 = exps.iter().sum();
    if z <= 0.0 || !z.is_finite() {
        return vec![1.0 / xs.len() as f64; xs.len()];
    }
    exps.into_iter().map(|e| e / z).collect()
}

/// 香农熵（nats）。
pub fn entropy(p: &[f64]) -> f64 {
    p.iter()
        .filter(|&&x| x > 0.0)
        .map(|&x| -x * x.ln())
        .sum()
}

/// 归一化熵：H / ln(n)（n ≤ 1 时为 0），范围 [0,1]。
pub fn entropy_norm(p: &[f64]) -> f64 {
    let n = p.len();
    if n <= 1 {
        return 0.0;
    }
    (entropy(p) / (n as f64).ln()).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Confidence {
    /// 尺度鲁棒置信度 = 0.7·margin + 0.3·concentration
    pub confidence: f64,
    /// top1 相对优势 `(s1 − s2) / s1`（尺度不变，对压缩的 RRF 值域同样有效）
    pub margin: f64,
    /// 质量集中度：前 K 名份额的 HHI 归一化（均匀 → 0，全在 top1 → 1；长尾候选数量不惩罚）
    pub concentration: f64,
    /// `confidence < CONFIDENCE_LOW`：命中分散，建议人工复核或换个说法
    pub low: bool,
    pub candidates: usize,
    /// 权重最大的候选名次（1-based；输入约定为已按分数降序，因此恒为 1）
    pub top_attractor: usize,
}

/// 对已按分数降序排列的候选分数（正相关证据，如 RRF/BM25 变换/余弦相似度）计算尺度鲁棒置信度。
/// 仅取前 `CONFIDENCE_TOP_K` 个；空输入 low=true；单候选 confidence=1。
pub fn assess(sorted_scores: &[f64]) -> Confidence {
    let top: Vec<f64> = sorted_scores
        .iter()
        .take(CONFIDENCE_TOP_K)
        .map(|x| if x.is_finite() { *x } else { 0.0 })
        .collect();
    let n = top.len();
    if n == 0 {
        return Confidence {
            confidence: 0.0,
            margin: 0.0,
            concentration: 0.0,
            low: true,
            candidates: 0,
            top_attractor: 0,
        };
    }
    if n == 1 {
        return Confidence {
            confidence: 1.0,
            margin: 1.0,
            concentration: 1.0,
            low: false,
            candidates: 1,
            top_attractor: 1,
        };
    }
    let s1 = top[0];
    if s1.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        // 非正/退化分数尺度：无法判断相对优势，保守判低置信
        return Confidence {
            confidence: 0.0,
            margin: 0.0,
            concentration: 0.0,
            low: true,
            candidates: n,
            top_attractor: 1,
        };
    }
    let floor = |x: f64| x.max(0.0);
    let margin = ((s1 - floor(top[1])) / s1).clamp(0.0, 1.0);
    let sum: f64 = top.iter().map(|x| floor(*x)).sum();
    let hhi: f64 = if sum > 0.0 {
        top.iter()
            .map(|x| {
                let share = floor(*x) / sum;
                share * share
            })
            .sum()
    } else {
        1.0 / n as f64
    };
    let uniform = 1.0 / n as f64;
    let concentration = ((hhi - uniform) / (1.0 - uniform).max(f64::EPSILON)).clamp(0.0, 1.0);
    let confidence =
        (CONF_MARGIN_WEIGHT * margin + CONF_CONCENTRATION_WEIGHT * concentration).clamp(0.0, 1.0);
    Confidence {
        confidence,
        margin,
        concentration,
        low: confidence < CONFIDENCE_LOW,
        candidates: n,
        top_attractor: 1,
    }
}

/// 三档置信度评估结果（融合分数分布、强词覆盖率、多路佐证与精确标识符命中）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeatureAssessment {
    /// 综合置信度分数（0.50·base + 0.35·coverage + 0.15·route_agreement，值域 [0,1]）
    pub confidence: f64,
    /// 三档标签：`"high"` / `"medium"` / `"low"`
    pub tier: String,
    /// top1−top2 相对优势间隔（来自 `assess`）
    pub margin: f64,
    /// 前 8 名质量集中度（来自 `assess`）
    pub concentration: f64,
    /// top1 对查询强词（≥2 字符的过滤后词项）的字面覆盖率 [0,1]
    pub coverage: f64,
    /// 是否低置信（恒等于 `tier == "low"`）
    pub low: bool,
    /// 建议拒答（咨询性信号：无候选或强词覆盖极低且无优势间隔/精确标识符）
    pub abstain: bool,
    /// 中文可解释依据，供 UI / MCP / 上下文包展示「为什么给这一档」
    pub reasons: Vec<String>,
}

/// 特征融合三档置信度评估（尺度鲁棒、纯函数）。
///
/// - `sorted_scores`：候选排序分数（如 RRF），降序，传全部候选即可（内部只取前 `CONFIDENCE_TOP_K` 个算分布特征）；
/// - `query_coverage`：top1 对查询强词的覆盖率（自动截断到 `[0,1]`）；
/// - `route_hits`：top1 命中的不同检索路数（bm25 / heading / meta / assoc / ppr），用于多路交叉印证；
/// - `exact_identifier_hit`：查询含文件路径/扩展名/错误码/引号短语等精确标识符且字面命中 top1；
/// - `stale_top1`：top1 上游源文件已变更或缺失（stale_source），会封顶到 medium 并给出原因。
pub fn assess_features(
    sorted_scores: &[f64],
    query_coverage: f64,
    route_hits: usize,
    exact_identifier_hit: bool,
    stale_top1: bool,
) -> FeatureAssessment {
    let base = assess(sorted_scores);
    let coverage = if query_coverage.is_finite() {
        query_coverage.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let route_agreement = (route_hits as f64 / 3.0).clamp(0.0, 1.0);
    let score = (0.50 * base.confidence + 0.35 * coverage + 0.15 * route_agreement).clamp(0.0, 1.0);

    let low_rule = score < 0.28
        || coverage < 0.34
        || (base.margin < 0.04 && route_hits <= 1 && !exact_identifier_hit);

    let mut tier = (if low_rule {
        "low"
    } else if score >= 0.52
        && coverage >= 0.6
        && (exact_identifier_hit || base.margin >= 0.12 || route_hits >= 2)
        && !stale_top1
    {
        "high"
    } else {
        "medium"
    })
    .to_string();

    let abstain = sorted_scores.is_empty()
        || (coverage < 0.25 && !exact_identifier_hit && base.margin < 0.15);
    let low = tier == "low";

    let mut reasons = Vec::new();
    if sorted_scores.is_empty() {
        reasons.push("无检索候选命中".to_string());
    }
    reasons.push(format!(
        "top1-top2 优势间隔 {:.3}、质量集中度 {:.3}（分布置信度 {:.3}）",
        base.margin, base.concentration, base.confidence
    ));
    reasons.push(format!("查询强词覆盖率 {:.0}%", coverage * 100.0));
    reasons.push(format!("命中路数 {route_hits}"));
    if exact_identifier_hit {
        reasons.push("精确标识符字面命中".to_string());
    }
    if coverage < 0.34 && !sorted_scores.is_empty() {
        reasons.push("top1 强词覆盖不足，可能只漂中边缘词".to_string());
    }
    if !sorted_scores.is_empty()
        && base.margin < 0.04
        && route_hits <= 1
        && !exact_identifier_hit
    {
        reasons.push("头名与次名接近并列且缺少多路佐证".to_string());
    }
    if stale_top1 {
        if tier == "high" {
            tier = "medium".to_string();
        }
        reasons.push("top1 上游源已变更（stale_source），已降级置信度，请核对原文".to_string());
    }
    if abstain && !sorted_scores.is_empty() {
        reasons.push("证据覆盖极低且无显著优势，建议拒答并如实说明未找到可靠内容".to_string());
    }

    FeatureAssessment {
        confidence: score,
        tier,
        margin: base.margin,
        concentration: base.concentration,
        coverage,
        low,
        abstain,
        reasons,
    }
}

/// 多步精化（Modern Hopfield 吸引子迭代）：`x_{t+1} = softmax(β·x_t)`，直到 `‖Δ‖₂ < eps` 或达 `max_steps`。
/// 返回最终权重与迭代步数（0 = 空输入）。
pub fn refine_weights(
    sorted_scores: &[f64],
    beta: f64,
    max_steps: usize,
    eps: f64,
) -> (Vec<f64>, usize) {
    if sorted_scores.is_empty() {
        return (Vec::new(), 0);
    }
    let mut p = softmax(beta, sorted_scores);
    for step in 1..=max_steps {
        let next = softmax(beta, &p);
        let diff = next
            .iter()
            .zip(&p)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        p = next;
        if diff < eps {
            return (p, step);
        }
    }
    (p, max_steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_winner_is_high_confidence_and_dispersed_hits_are_low() {
        // 明确赢家：0.93 vs 0.23 → margin≈0.75，高置信
        let clear = assess(&[0.93, 0.23]);
        assert!(!clear.low, "{clear:?}");
        assert!(clear.margin > 0.7, "{clear:?}");
        assert!(clear.confidence > 0.5, "{clear:?}");

        // 三候选几乎同分 → margin≈0.04，低置信
        let dispersed = assess(&[0.52, 0.50, 0.49]);
        assert!(dispersed.low, "{dispersed:?}");
        assert!(dispersed.confidence < 0.1, "{dispersed:?}");

        // 单候选 / 空 / 非正分数
        assert_eq!(assess(&[0.4]).confidence, 1.0);
        assert!(!assess(&[0.4]).low);
        assert!(assess(&[]).low);
        assert!(assess(&[0.0, 0.0]).low);
        assert!(assess(&[f64::NAN, 1.0]).low, "NaN 排序首位应保守判低置信");

        // softmax 数值稳定（极大/极小分数不产生 NaN）——保留 Hopfield 分布原语
        let p = softmax(6.0, &[1000.0, 0.0, -1000.0]);
        assert_eq!(p.len(), 3);
        assert!((p[0] - 1.0).abs() < 1e-12 && p[0].is_finite());
        assert!((p.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn confidence_is_scale_invariant_and_does_not_penalize_long_tail() {
        // 尺度不变：同一组分数的任意正比例缩放应得到相同置信度（RRF 小值域不再失效）
        let base = assess(&[0.93, 0.23, 0.18]);
        let big = assess(&[93.0, 23.0, 18.0]);
        let tiny = assess(&[0.00093, 0.00023, 0.00018]);
        assert!((base.confidence - big.confidence).abs() < 1e-12, "{base:?} vs {big:?}");
        assert!((base.confidence - tiny.confidence).abs() < 1e-12, "{base:?} vs {tiny:?}");

        // 真实 RRF 场景（值域被 1/(60+r) 压缩）：并列 top1≈top2 → 低置信
        let rrf_tie = assess(&[1.0 / 61.0, 1.0 / 62.0, 1.0 / 63.0]);
        assert!(rrf_tie.low && rrf_tie.confidence < 0.05, "{rrf_tie:?}");
        // 多路命中使 top1 明显领先（约 2.4×）→ 非低置信
        let rrf_clear = assess(&[(1.0 + 0.6 + 0.8) / 61.0, 1.0 / 61.0, 1.0 / 62.0, 1.0 / 63.0]);
        assert!(!rrf_clear.low, "{rrf_clear:?}");
        assert!(rrf_clear.margin > 0.5, "{rrf_clear:?}");

        // 长尾不惩罚：在清晰赢家（2~4 候选）后追加 4 个相近的低分候选，前后置信度接近
        let short = assess(&[1.0, 0.5, 0.45]);
        let long = assess(&[1.0, 0.5, 0.45, 0.4, 0.35, 0.3, 0.28, 0.25]);
        assert!((short.confidence - long.confidence).abs() < 0.08, "{short:?} vs {long:?}");
        assert!(!short.low && !long.low, "{short:?} {long:?}");
        // 候选超过 K 的更多尾部不影响结果
        let mut more = vec![1.0, 0.5, 0.45, 0.4, 0.35, 0.3, 0.28, 0.25];
        more.extend(std::iter::repeat(0.24).take(40));
        let longer = assess(&more);
        assert!((long.confidence - longer.confidence).abs() < 1e-12);
    }

    #[test]
    fn refine_weights_converges_toward_sharp_attractor() {
        let (w, steps) = refine_weights(&[0.90, 0.40, 0.35], HOPFIELD_BETA, HOPFIELD_MAX_STEPS, HOPFIELD_EPS);
        assert!(steps >= 1 && steps <= HOPFIELD_MAX_STEPS);
        let initial = softmax(HOPFIELD_BETA, &[0.90, 0.40, 0.35]);
        assert!(w[0] >= initial[0], "精化后应更集中在头部: {w:?}");
        assert!(w[0] > 0.8 && w[1] < 0.2, "{w:?}");
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        let (empty, s) = refine_weights(&[], HOPFIELD_BETA, HOPFIELD_MAX_STEPS, HOPFIELD_EPS);
        assert!(empty.is_empty() && s == 0);
    }

    #[test]
    fn feature_assessment_tiers_abstention_and_stale_cap() {
        // 明确赢家 + 高覆盖 + 多路佐证 → high
        let high = assess_features(&[0.10, 0.02, 0.015], 0.9, 3, true, false);
        assert_eq!(high.tier, "high", "{high:?}");
        assert!(!high.low && !high.abstain, "{high:?}");
        assert!(high.confidence > 0.52);
        assert!(!high.reasons.is_empty());

        // 单候选清晰命中且覆盖高 → high
        let single = assess_features(&[0.016], 0.85, 2, false, false);
        assert_eq!(single.tier, "high", "{single:?}");

        // 强词覆盖极低且并列（宽泛问句漂中边缘词）→ low + abstain
        let edge = assess_features(&[0.05, 0.048], 0.2, 1, false, false);
        assert_eq!(edge.tier, "low");
        assert!(edge.low && edge.abstain, "{edge:?}");

        // 强词覆盖中等偏低（0.28 < 0.34）但不足以触发 abstain 的极严条件 → low 不一定 abstain
        let cov_low = assess_features(&[0.10, 0.02], 0.30, 3, true, false);
        assert!(cov_low.low && cov_low.tier == "low", "{cov_low:?}");
        assert!(!cov_low.abstain, "{cov_low:?}");

        // 覆盖满但同分真并列、仅 1 路、无精确标识符 → low（真并列规则）
        let tie = assess_features(&[1.0 / 61.0, 1.0 / 61.0], 1.0, 1, false, false);
        assert_eq!(tie.tier, "low", "{tie:?}");

        // 同分并列但覆盖满且有多路佐证 → 不是低置信，但也达不到 high（margin 小）→ medium
        let corroborated = assess_features(&[0.05, 0.05, 0.04], 1.0, 2, false, false);
        assert_eq!(corroborated.tier, "medium", "{corroborated:?}");
        assert!(!corroborated.low);

        // stale_top1 把 high 封顶为 medium 并追加原因
        let stale = assess_features(&[0.10, 0.02, 0.015], 0.9, 3, true, true);
        assert_eq!(stale.tier, "medium", "{stale:?}");
        assert!(stale.reasons.iter().any(|r| r.contains("stale_source")));

        // 空候选 → abstain + low
        let empty = assess_features(&[], 0.0, 0, false, false);
        assert!(empty.abstain && empty.low && empty.tier == "low");

        // low 字段恒等于 tier == "low"
        for r in [high, single, edge, cov_low, tie, corroborated, stale, empty] {
            assert_eq!(r.low, r.tier == "low");
            assert!((0.0..=1.0).contains(&r.confidence));
        }

        // 尺度不变性
        let a = assess_features(&[0.05, 0.02, 0.01], 0.75, 2, false, false);
        let b = assess_features(&[50.0, 20.0, 10.0], 0.75, 2, false, false);
        assert_eq!(a.tier, b.tier);
        assert!((a.confidence - b.confidence).abs() < 1e-12);
    }
}
