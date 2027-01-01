//! 检索金标集评估台与 grep 对照基准（Recall/Precision/MRR/nDCG/拒答率/ECE/分段 P50-P95-P99）。
//!
//! # 指标口径（全部显式定义，不编造概率）
//! - **文档级去重排序**：同一文档（按归一化 `rel_path`）的多个 chunk 合并为该文档首次出现的名次；
//!   同一文档任一片段满足 `gold_substr`（非空时，大小写不敏感，匹配 `text` 或 `snippet`）则该文档具备内容证据 `evidence_ok`。
//! - **金标路径匹配**：`rel == gold`、或 `rel` 以 `/{gold}` 结尾（`\` 统一归一为 `/`）、或 `gold` 不含 `/` 时文件名等于 `gold`。
//! - **非拒答样本（`expect_absent == false`）**：
//!   - `recall@k` = 前 k 个去重文档覆盖的不同 `gold_paths` 数 ÷ `max(gold_paths.len(), 1)`（多文档题按覆盖比例计），
//!     对非拒答题宏平均得到 `recall_at_1 / 5 / 10 / 20`（检索候选上限 `max(opts.max_k, 20)`，保证 @20 可算）；
//!   - `hit_rate_at_10` = 前 10 个文档至少命中 1 个金标的非拒答题占比；
//!   - `precision_at_5` = 前 5 个文档覆盖的不同金标数（≤5）÷ 5（经典 IR `/k` 分母口径）；
//!   - `mrr` = 第一个「匹配任一金标且 `evidence_ok`」文档名次 `r` 的 `1/r` 均值（无命中为 0）；
//!   - `ndcg_at_10` = 文档级二元相关，每个金标至多贡献一次增益（避免同名多文件虚增 DCG），
//!     `DCG = Σ gain_r / log2(r+1)`（`r` 从 1 起，rank1 权重 1），`IDCG` 取前 `min(G,10)` 个理想名次；
//!   - `stale_rate` = top-1 命中 `stale_source == true` 的非拒答题占比；
//!   - `over_abstain_rate` = 有金标可找但 `outcome.abstain` 被判真了的非拒答题占比；
//!   - `CaseEval.correct` = top-1 文档是否命中金标（即 `recall_at_1 > 0`）；`CaseEval.abstain` 透传 `outcome.abstain`。
//! - **拒答样本（`expect_absent == true`）**：`correct_absent = hits.is_empty() || outcome.abstain`；
//!   `abstention_accuracy` = 正确拒答数 ÷ 拒答题数（无拒答题时为 0.0，并在 bench 的 `method_note` 说明）。
//! - **校准 ECE**：仅在非拒答样本上，用 `confidence.confidence` 预测「top1 是否命中金标（`correct`）」，
//!   划分 `[0,0.1), ..., [0.9,1.0]` 共 10 桶（空桶也输出，`mean_confidence/accuracy` 记 0），
//!   `ECE = Σ (桶样本数 / 非拒答样本总数) * |桶准确率 - 桶平均置信度|`；`tier_stats` 固定给出 high/medium/low 三档样本数与 top1 准确率。
//! - **延迟**：每次正式查询在 `search_chunks_full` 外层用 `Instant` 计真实墙钟毫秒（含全部开销），
//!   分位采用 nearest-rank `ceil(p * N)`（1-based 名次）；`avg_stage_us` 为 `SearchTiming` 各字段的微秒整数均值。
//! - `run_eval` 与 `search_chunks_full` 全程只读，不调用 `record_recall`，可重复运行且结果确定。
//!
//! 全部为 MIT 自研实现，零外部进程依赖。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::context;
use crate::error::{Error, Result};
use crate::index::{
    now, query_terms, strong_query_terms, ChunkHit, Index, SearchOptions, SearchOutcome, SearchTiming,
};
use crate::layout::INDEXED;
use crate::project::Project;
use crate::textio;

/// 金标评估单条用例（JSONL 一行一个对象）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GoldenCase {
    pub id: String,
    pub question: String,
    /// 金标文件：支持完整项目相对路径（`.quillbox/docs/x.md`）、子路径（`sub/x.md`）或纯文件名（`x.md`）
    pub gold_paths: Vec<String>,
    /// 可选内容证据子串：非空时命中片段需包含其中至少一个子串（忽略大小写）才计为该金标命中
    pub gold_substr: Vec<String>,
    /// `extraction` | `multi_doc` | `temporal` | `knowledge_update` | `abstention` | `paraphrase` | 自定义
    pub category: String,
    /// true 表示库中应无答案、期望拒答（abstention 类）
    pub expect_absent: bool,
}

/// 从 JSONL 读取金标集：跳过空行、`//` 与 `#` 开头注释行（含前导空白）；解析错误带 1-based 行号。
pub fn load_golden_jsonl(path: &Path) -> Result<Vec<GoldenCase>> {
    let raw = fs::read_to_string(path)?;
    let body = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") || t.starts_with('#') {
            continue;
        }
        let case = serde_json::from_str::<GoldenCase>(t).map_err(|e| {
            Error::Invalid(format!("金标 JSONL 第 {} 行解析失败：{e}", i + 1))
        })?;
        out.push(case);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EvalOptions {
    /// 检索候选上限（默认 20，最小 10；实际检索 limit 取 `max(max_k, 20)` 以支持 Recall@20）
    pub max_k: usize,
    /// 正式计时前先用前 ≤3 条问题预热索引 mmap/缓存（默认 true）
    pub warmup: bool,
    /// Contextual BM25 上下文前缀消融开关（默认 true）
    pub with_context_route: bool,
    /// PPR 扩散路消融开关（默认 true）
    pub with_ppr: bool,
    /// 运行标签（如 `"contextual+ppr"` / `"bm25-only"`）
    pub label: String,
}

impl Default for EvalOptions {
    fn default() -> Self {
        Self {
            max_k: 20,
            warmup: true,
            with_context_route: true,
            with_ppr: true,
            label: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationBin {
    pub bin_low: f64,
    pub bin_high: f64,
    pub count: usize,
    pub mean_confidence: f64,
    pub accuracy: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TierStat {
    pub tier: String,
    pub count: usize,
    pub top1_accuracy: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryMetric {
    pub category: String,
    pub cases: usize,
    pub recall_at_10: f64,
    pub hit_rate_at_10: f64,
    pub mrr: f64,
    pub abstention_accuracy: Option<f64>,
    pub over_abstain_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfReport {
    pub samples: usize,
    pub warmup_ran: bool,
    pub mean_ms: f64,
    pub min_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub avg_stage_us: SearchTiming,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseEval {
    pub id: String,
    pub question: String,
    pub category: String,
    pub expect_absent: bool,
    pub recall_at_10: f64,
    pub mrr: f64,
    pub top1_path: String,
    pub top1_score: f64,
    pub confidence: f64,
    pub confidence_tier: String,
    pub abstain: bool,
    /// 非拒答类 = top1 文档是否命中金标；拒答类 = 是否正确拒答（`hits` 为空或建议 abstain）
    pub correct: bool,
    pub total_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub generated_at: String,
    pub label: String,
    pub options: EvalOptions,
    pub total_cases: usize,
    /// 参与 Recall/MRR/nDCG/ECE 统计的非拒答题数（`scored_cases + absent_cases == total_cases`）
    pub scored_cases: usize,
    pub absent_cases: usize,
    pub recall_at_1: f64,
    pub recall_at_5: f64,
    pub recall_at_10: f64,
    pub recall_at_20: f64,
    pub hit_rate_at_10: f64,
    pub precision_at_5: f64,
    pub mrr: f64,
    pub ndcg_at_10: f64,
    pub abstention_accuracy: f64,
    pub over_abstain_rate: f64,
    pub stale_rate: f64,
    pub ece: f64,
    pub calibration_bins: Vec<CalibrationBin>,
    pub tier_stats: Vec<TierStat>,
    pub by_category: Vec<CategoryMetric>,
    pub perf: PerfReport,
    pub corpus_docs: usize,
    pub corpus_chunks: usize,
    pub machine_note: String,
    pub per_case: Vec<CaseEval>,
}

fn r4(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    (x * 10_000.0).round() / 10_000.0
}

fn clamp01(x: f64) -> f64 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn any_substr_lower(hay_lower: &str, needles_lower: &[String]) -> bool {
    needles_lower
        .iter()
        .any(|n| !n.is_empty() && hay_lower.contains(n.as_str()))
}

/// 金标路径匹配：`rel == gold`、后缀 `/{gold}`、或 `gold` 无 `/` 时文件名相等。
pub(crate) fn path_matches(rel_path: &str, gold: &str) -> bool {
    let rel = rel_path.replace('\\', "/");
    let g_norm = gold.trim().replace('\\', "/");
    let g = g_norm
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string();
    if g.is_empty() {
        return false;
    }
    if rel == g || rel.ends_with(&format!("/{g}")) {
        return true;
    }
    if !g.contains('/') && rel.rsplit('/').next() == Some(g.as_str()) {
        return true;
    }
    false
}

fn substr_ok(h: &ChunkHit, subs_lower: &[String]) -> bool {
    if subs_lower.is_empty() {
        return true;
    }
    any_substr_lower(&h.text.to_lowercase(), subs_lower)
        || any_substr_lower(&h.snippet.to_lowercase(), subs_lower)
}

struct DocEntry {
    rel_path: String,
    evidence_ok: bool,
}

struct CaseCalc {
    row: CaseEval,
    conf_raw: f64,
    r1: f64,
    r5: f64,
    r10: f64,
    r20: f64,
    hit10: f64,
    p5: f64,
    mrr: f64,
    ndcg10: f64,
    stale: f64,
    over_abstain: f64,
    correct_absent: bool,
}

fn calc_case(case: &GoldenCase, outcome: &SearchOutcome, total_ms: f64) -> CaseCalc {
    let subs_lower: Vec<String> = case.gold_substr.iter().map(|s| s.to_lowercase()).collect();
    let mut docs: Vec<DocEntry> = Vec::new();
    for h in &outcome.hits {
        let rel = h.rel_path.replace('\\', "/");
        if let Some(existing) = docs.iter_mut().find(|d| d.rel_path == rel) {
            existing.evidence_ok = existing.evidence_ok || substr_ok(h, &subs_lower);
        } else {
            docs.push(DocEntry {
                rel_path: rel,
                evidence_ok: substr_ok(h, &subs_lower),
            });
        }
    }

    let top1_path = outcome
        .hits
        .first()
        .map(|h| h.rel_path.clone())
        .unwrap_or_default();
    let top1_score = outcome.hits.first().map(|h| h.score).unwrap_or(0.0);

    if case.expect_absent {
        let correct_absent = outcome.hits.is_empty() || outcome.abstain;
        return CaseCalc {
            row: CaseEval {
                id: case.id.clone(),
                question: case.question.clone(),
                category: case.category.clone(),
                expect_absent: true,
                recall_at_10: 0.0,
                mrr: 0.0,
                top1_path,
                top1_score: r4(top1_score),
                confidence: r4(outcome.confidence.confidence),
                confidence_tier: outcome.confidence.tier.clone(),
                abstain: outcome.abstain,
                correct: correct_absent,
                total_ms: r4(total_ms),
            },
            conf_raw: outcome.confidence.confidence,
            r1: 0.0,
            r5: 0.0,
            r10: 0.0,
            r20: 0.0,
            hit10: 0.0,
            p5: 0.0,
            mrr: 0.0,
            ndcg10: 0.0,
            stale: 0.0,
            over_abstain: 0.0,
            correct_absent,
        };
    }

    let gold_n = case.gold_paths.len().max(1);
    let matched_golds = |k: usize| -> usize {
        let mut cnt = 0usize;
        for g in &case.gold_paths {
            if docs
                .iter()
                .take(k)
                .any(|d| d.evidence_ok && path_matches(&d.rel_path, g))
            {
                cnt += 1;
            }
        }
        cnt
    };

    let r1 = matched_golds(1) as f64 / gold_n as f64;
    let r5 = matched_golds(5) as f64 / gold_n as f64;
    let r10 = matched_golds(10) as f64 / gold_n as f64;
    let r20 = matched_golds(20) as f64 / gold_n as f64;
    let hit10 = if matched_golds(10) > 0 { 1.0 } else { 0.0 };
    let p5 = matched_golds(5).min(5) as f64 / 5.0;

    let first_rel_pos = docs.iter().position(|d| {
        d.evidence_ok && case.gold_paths.iter().any(|g| path_matches(&d.rel_path, g))
    });
    let mrr = first_rel_pos.map(|p| 1.0 / (p + 1) as f64).unwrap_or(0.0);

    // 文档级 nDCG@10：每个金标至多贡献一次增益，保证 DCG <= IDCG 从而 nDCG ∈ [0,1]
    let mut covered: HashSet<usize> = HashSet::new();
    let mut dcg = 0.0f64;
    for (i, d) in docs.iter().take(10).enumerate() {
        if !d.evidence_ok {
            continue;
        }
        let matched_now: Vec<usize> = case
            .gold_paths
            .iter()
            .enumerate()
            .filter(|(gi, g)| !covered.contains(gi) && path_matches(&d.rel_path, g))
            .map(|(gi, _)| gi)
            .collect();
        if !matched_now.is_empty() {
            let rank = (i + 1) as f64;
            dcg += 1.0 / (rank + 1.0).log2();
            for gi in matched_now {
                covered.insert(gi);
            }
        }
    }
    let idcg: f64 = (1..=gold_n.min(10))
        .map(|r| 1.0 / ((r + 1) as f64).log2())
        .sum();
    let ndcg10 = if idcg > 0.0 { (dcg / idcg).clamp(0.0, 1.0) } else { 0.0 };

    let stale = if outcome.hits.first().is_some_and(|h| h.stale_source) {
        1.0
    } else {
        0.0
    };
    let over_abstain = if outcome.abstain { 1.0 } else { 0.0 };
    let correct = r1 > 0.0;

    CaseCalc {
        row: CaseEval {
            id: case.id.clone(),
            question: case.question.clone(),
            category: case.category.clone(),
            expect_absent: false,
            recall_at_10: r4(r10),
            mrr: r4(mrr),
            top1_path,
            top1_score: r4(top1_score),
            confidence: r4(outcome.confidence.confidence),
            confidence_tier: outcome.confidence.tier.clone(),
            abstain: outcome.abstain,
            correct,
            total_ms: r4(total_ms),
        },
        conf_raw: outcome.confidence.confidence,
        r1: clamp01(r1),
        r5: clamp01(r5),
        r10: clamp01(r10),
        r20: clamp01(r20),
        hit10,
        p5: clamp01(p5),
        mrr: clamp01(mrr),
        ndcg10,
        stale,
        over_abstain,
        correct_absent: false,
    }
}

fn nearest_rank(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (pct * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

#[derive(Default)]
struct CatAcc {
    cases: usize,
    n_scored: usize,
    sum_r10: f64,
    sum_hit10: f64,
    sum_mrr: f64,
    sum_over_abstain: f64,
    n_abs: usize,
    n_correct_abs: usize,
}

/// 运行金标评估（只读、可重复、不记录 recall 强化）。
pub fn run_eval(
    p: &Project,
    idx: &Index,
    cases: &[GoldenCase],
    opts: &EvalOptions,
) -> Result<EvalReport> {
    let _root = &p.root;
    let fetch_limit = opts.max_k.max(20);
    let search_opts = SearchOptions {
        with_context_route: opts.with_context_route,
        with_ppr: opts.with_ppr,
        explain: false,
        ..Default::default()
    };

    let mut warmup_ran = false;
    if opts.warmup && !cases.is_empty() {
        for c in cases.iter().take(3) {
            let _ = idx.search_chunks_full(&c.question, fetch_limit, &search_opts)?;
        }
        warmup_ran = true;
    }

    let mut calcs: Vec<CaseCalc> = Vec::with_capacity(cases.len());
    let mut timings: Vec<SearchTiming> = Vec::with_capacity(cases.len());
    let mut total_ms_list: Vec<f64> = Vec::with_capacity(cases.len());

    for c in cases {
        let t0 = Instant::now();
        let outcome = idx.search_chunks_full(&c.question, fetch_limit, &search_opts)?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        timings.push(outcome.timing.clone());
        total_ms_list.push(ms);
        calcs.push(calc_case(c, &outcome, ms));
    }

    let mut scored_n = 0usize;
    let mut absent_n = 0usize;
    let mut sum_r1 = 0.0;
    let mut sum_r5 = 0.0;
    let mut sum_r10 = 0.0;
    let mut sum_r20 = 0.0;
    let mut sum_hit10 = 0.0;
    let mut sum_p5 = 0.0;
    let mut sum_mrr = 0.0;
    let mut sum_ndcg = 0.0;
    let mut sum_stale = 0.0;
    let mut sum_over_abstain = 0.0;
    let mut n_correct_abs = 0usize;

    let mut cal_pairs: Vec<(f64, f64)> = Vec::new();
    let mut tier_buckets: [(usize, usize); 3] = [(0, 0); 3]; // (count, top1_correct) for high/medium/low
    let mut cats: BTreeMap<String, CatAcc> = BTreeMap::new();

    for (c, calc) in cases.iter().zip(calcs.iter()) {
        let cat = cats.entry(c.category.clone()).or_default();
        cat.cases += 1;

        if c.expect_absent {
            absent_n += 1;
            cat.n_abs += 1;
            if calc.correct_absent {
                n_correct_abs += 1;
                cat.n_correct_abs += 1;
            }
        } else {
            scored_n += 1;
            sum_r1 += calc.r1;
            sum_r5 += calc.r5;
            sum_r10 += calc.r10;
            sum_r20 += calc.r20;
            sum_hit10 += calc.hit10;
            sum_p5 += calc.p5;
            sum_mrr += calc.mrr;
            sum_ndcg += calc.ndcg10;
            sum_stale += calc.stale;
            sum_over_abstain += calc.over_abstain;

            cat.n_scored += 1;
            cat.sum_r10 += calc.r10;
            cat.sum_hit10 += calc.hit10;
            cat.sum_mrr += calc.mrr;
            cat.sum_over_abstain += calc.over_abstain;

            let conf = clamp01(calc.conf_raw);
            cal_pairs.push((conf, if calc.row.correct { 1.0 } else { 0.0 }));

            let t_idx = match calc.row.confidence_tier.as_str() {
                "high" => 0,
                "medium" => 1,
                _ => 2,
            };
            tier_buckets[t_idx].0 += 1;
            if calc.row.correct {
                tier_buckets[t_idx].1 += 1;
            }
        }
    }

    let sn = scored_n as f64;
    let macro_avg = |s: f64| -> f64 {
        if scored_n > 0 { r4(clamp01(s / sn)) } else { 0.0 }
    };

    // 10 桶 ECE（非拒答样本：confidence 预测 top1 是否命中金标）
    let mut calibration_bins = Vec::with_capacity(10);
    let mut ece = 0.0f64;
    for b in 0..10 {
        let lo = b as f64 / 10.0;
        let hi = (b + 1) as f64 / 10.0;
        let mut cnt = 0usize;
        let mut sum_c = 0.0;
        let mut sum_y = 0.0;
        for (conf, y) in &cal_pairs {
            let in_bin = if b == 9 {
                *conf >= lo && *conf <= 1.0 + 1e-9
            } else {
                *conf >= lo && *conf < hi
            };
            if in_bin {
                cnt += 1;
                sum_c += *conf;
                sum_y += *y;
            }
        }
        let mean_c = if cnt > 0 { sum_c / cnt as f64 } else { 0.0 };
        let acc = if cnt > 0 { sum_y / cnt as f64 } else { 0.0 };
        if scored_n > 0 && cnt > 0 {
            ece += (cnt as f64 / sn) * (acc - mean_c).abs();
        }
        calibration_bins.push(CalibrationBin {
            bin_low: lo,
            bin_high: hi,
            count: cnt,
            mean_confidence: r4(mean_c),
            accuracy: r4(acc),
        });
    }

    let tier_stats: Vec<TierStat> = ["high", "medium", "low"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let (cnt, corr) = tier_buckets[i];
            TierStat {
                tier: (*name).to_string(),
                count: cnt,
                top1_accuracy: if cnt > 0 { r4(corr as f64 / cnt as f64) } else { 0.0 },
            }
        })
        .collect();

    let by_category: Vec<CategoryMetric> = cats
        .into_iter()
        .map(|(category, a)| CategoryMetric {
            category,
            cases: a.cases,
            recall_at_10: if a.n_scored > 0 {
                r4(clamp01(a.sum_r10 / a.n_scored as f64))
            } else {
                0.0
            },
            hit_rate_at_10: if a.n_scored > 0 {
                r4(clamp01(a.sum_hit10 / a.n_scored as f64))
            } else {
                0.0
            },
            mrr: if a.n_scored > 0 {
                r4(clamp01(a.sum_mrr / a.n_scored as f64))
            } else {
                0.0
            },
            abstention_accuracy: if a.n_abs > 0 {
                Some(r4(a.n_correct_abs as f64 / a.n_abs as f64))
            } else {
                None
            },
            over_abstain_rate: if a.n_scored > 0 {
                Some(r4(clamp01(a.sum_over_abstain / a.n_scored as f64)))
            } else {
                None
            },
        })
        .collect();

    // 延迟统计
    let mut sorted_ms = total_ms_list.clone();
    sorted_ms.sort_by(|a, b| a.total_cmp(b));
    let n_ms = sorted_ms.len();
    let mean_ms = if n_ms > 0 {
        sorted_ms.iter().sum::<f64>() / n_ms as f64
    } else {
        0.0
    };
    let mut stage_sum = SearchTiming::default();
    for t in &timings {
        stage_sum.t_parse_us = stage_sum.t_parse_us.saturating_add(t.t_parse_us);
        stage_sum.t_bm25_us = stage_sum.t_bm25_us.saturating_add(t.t_bm25_us);
        stage_sum.t_routes_us = stage_sum.t_routes_us.saturating_add(t.t_routes_us);
        stage_sum.t_fuse_us = stage_sum.t_fuse_us.saturating_add(t.t_fuse_us);
        stage_sum.t_rank_us = stage_sum.t_rank_us.saturating_add(t.t_rank_us);
        stage_sum.t_total_us = stage_sum.t_total_us.saturating_add(t.t_total_us);
    }
    let avg_stage_us = if n_ms > 0 {
        let d = n_ms as u64;
        SearchTiming {
            t_parse_us: stage_sum.t_parse_us / d,
            t_bm25_us: stage_sum.t_bm25_us / d,
            t_routes_us: stage_sum.t_routes_us / d,
            t_fuse_us: stage_sum.t_fuse_us / d,
            t_rank_us: stage_sum.t_rank_us / d,
            t_total_us: stage_sum.t_total_us / d,
        }
    } else {
        SearchTiming::default()
    };
    let perf = PerfReport {
        samples: n_ms,
        warmup_ran,
        mean_ms: r4(mean_ms),
        min_ms: sorted_ms.first().map(|v| r4(*v)).unwrap_or(0.0),
        p50_ms: r4(nearest_rank(&sorted_ms, 0.50)),
        p95_ms: r4(nearest_rank(&sorted_ms, 0.95)),
        p99_ms: r4(nearest_rank(&sorted_ms, 0.99)),
        max_ms: sorted_ms.last().map(|v| r4(*v)).unwrap_or(0.0),
        avg_stage_us,
    };

    let (corpus_docs, corpus_chunks) = idx.corpus_counts()?;
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let machine_note = format!(
        "{} {} · {} logical CPUs · Rust",
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpus
    );

    Ok(EvalReport {
        generated_at: now(),
        label: opts.label.clone(),
        options: opts.clone(),
        total_cases: cases.len(),
        scored_cases: scored_n,
        absent_cases: absent_n,
        recall_at_1: macro_avg(sum_r1),
        recall_at_5: macro_avg(sum_r5),
        recall_at_10: macro_avg(sum_r10),
        recall_at_20: macro_avg(sum_r20),
        hit_rate_at_10: macro_avg(sum_hit10),
        precision_at_5: macro_avg(sum_p5),
        mrr: macro_avg(sum_mrr),
        ndcg_at_10: macro_avg(sum_ndcg),
        abstention_accuracy: if absent_n > 0 {
            r4(n_correct_abs as f64 / absent_n as f64)
        } else {
            0.0
        },
        over_abstain_rate: macro_avg(sum_over_abstain),
        stale_rate: macro_avg(sum_stale),
        ece: r4(ece.clamp(0.0, 1.0)),
        calibration_bins,
        tier_stats,
        by_category,
        perf,
        corpus_docs,
        corpus_chunks,
        machine_note,
        per_case: calcs.into_iter().map(|c| c.row).collect(),
    })
}

/// 脚本扩展名集合：拷入 `<tmp>/.quillbox/scripts/`，其余文本扩展名拷入 `<tmp>/.quillbox/docs/`。
const SCRIPT_EXTS: [&str; 10] = ["py", "sh", "ps1", "bat", "js", "ts", "rs", "go", "rb", "sql"];

/// 把任意目录型语料库复制进隔离的临时 Quillbox 项目并完成 `sync`（frontmatter 中的 `qb_kind`、
/// `qb_supersedes` 会被保留与执行，因此 supersede 旧卡自动变为 `superseded` 并在默认检索中排除）。
///
/// 返回 `(项目根目录绝对路径, Project)`。**本函数不实现 Drop 自动删除**：Windows 下 Tantivy mmap
/// 文件仍被 `Index`/`Engine` 打开时删目录会失败。调用方用完先 drop 所有 `Index` 句柄，再调用 `cleanup_vault`。
pub fn prepare_vault(vault_dir: &Path) -> Result<(PathBuf, Project)> {
    if !vault_dir.is_dir() {
        return Err(Error::Invalid(format!(
            "vault 目录不存在或不是目录：{}",
            vault_dir.display()
        )));
    }
    let tmp = std::env::temp_dir().join(format!("qb-eval-vault-{}", uuid::Uuid::new_v4().simple()));

    let copy_result = (|tmp_root: &Path| -> Result<Project> {
        let p = Project::init(tmp_root)?;
        for entry in WalkDir::new(vault_dir)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                name != ".git" && name != ".quillbox"
            })
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy();
            if fname.ends_with(".qbtmp") || fname == "Thumbs.db" {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(vault_dir)
                .map_err(|e| Error::Invalid(format!("剥离 vault 相对路径失败：{e}")))?;
            let base = rel
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let ext = base
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .unwrap_or_default();
            let sub = if SCRIPT_EXTS.contains(&ext.as_str()) {
                "scripts"
            } else {
                "docs"
            };
            let dst = p.layout.dir(sub).join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(entry.path(), &dst)?;
        }
        p.sync()?;
        Ok(p)
    })(&tmp);

    match copy_result {
        Ok(p) => {
            let root_out = p.root.clone();
            Ok((root_out, p))
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

/// 删除 `prepare_vault` 创建的临时项目目录（调用前请先 drop 全部打开的 `Index` 句柄以释放 mmap 文件锁）。
pub fn cleanup_vault(root: &Path) {
    let _ = fs::remove_dir_all(root);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepBenchRow {
    pub id: String,
    pub question: String,
    pub expect_absent: bool,
    pub qb_tokens: usize,
    pub qb_ms: f64,
    pub qb_file_hit: bool,
    pub qb_evidence_hit: bool,
    pub qb_absent_correct: bool,
    pub grep_lines_tokens: usize,
    pub grep_lines_ms: f64,
    pub grep_lines_file_hit: bool,
    pub grep_lines_evidence_hit: bool,
    pub grep_files_tokens: usize,
    pub grep_files_ms: f64,
    pub grep_files_file_hit: bool,
    pub grep_files_evidence_hit: bool,
    pub grep_files_absent_correct: bool,
    pub grep_matched_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepBenchReport {
    pub generated_at: String,
    pub vault_root: String,
    pub budget: usize,
    pub cases: usize,
    pub qb_avg_tokens: f64,
    pub grep_lines_avg_tokens: f64,
    pub grep_files_avg_tokens: f64,
    pub qb_token_saving_vs_files_pct: f64,
    pub qb_token_saving_vs_lines_pct: f64,
    pub qb_ms_avg: f64,
    pub grep_lines_ms_avg: f64,
    pub grep_files_ms_avg: f64,
    pub qb_evidence_hit_rate: f64,
    pub grep_lines_evidence_hit_rate: f64,
    pub grep_files_evidence_hit_rate: f64,
    pub qb_absent_correct_rate: f64,
    pub grep_files_absent_correct_rate: f64,
    pub method_note: String,
    pub rows: Vec<GrepBenchRow>,
}

struct GrepSimOut {
    text: String,
    /// 实际贡献了文本到返回材料中的文件相对路径
    contributed_rels: Vec<String>,
    /// grep 字面匹配到（含行）的文件总数（截断读取前）
    matched_files: usize,
}

fn corpus_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir_name in INDEXED {
        let dir = root.join(".quillbox").join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
            if entry.file_type().is_file() && !crate::project::is_ignored_file(entry.path()) {
                files.push(entry.path().to_path_buf());
            }
        }
    }
    files.sort();
    files
}

fn line_matches(line_lower: &str, terms_lower: &[String]) -> bool {
    any_substr_lower(line_lower, terms_lower)
}

/// 基线 1：`grep -rn -i` 命中行 ±2 行合并窗口（每文件最多输出 200 行），带 `path:line:` 前缀。
fn simulate_grep_lines(p: &Project, terms_lower: &[String]) -> GrepSimOut {
    let mut text = String::new();
    let mut contributed_rels: Vec<String> = Vec::new();
    let mut matched_files = 0usize;

    if terms_lower.is_empty() {
        return GrepSimOut {
            text,
            contributed_rels,
            matched_files: 0,
        };
    }

    for path in corpus_files(&p.root) {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let (content, _) = textio::decode(&bytes);
        let lines: Vec<&str> = content.lines().collect();
        let lines_l: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
        let mut hit_lines: Vec<usize> = Vec::new();
        for (i, ll) in lines_l.iter().enumerate() {
            if line_matches(ll, terms_lower) {
                hit_lines.push(i);
            }
        }
        if hit_lines.is_empty() {
            continue;
        }
        matched_files += 1;

        let mut selected = vec![false; lines.len()];
        for &h in &hit_lines {
            let s = h.saturating_sub(2);
            let e = (h + 2).min(lines.len().saturating_sub(1));
            for slot in selected.iter_mut().take(e + 1).skip(s) {
                *slot = true;
            }
        }
        let rel = p.rel(&path);
        let mut emitted = 0usize;
        for (i, &flag) in selected.iter().enumerate() {
            if !flag || emitted >= 200 {
                continue;
            }
            text.push_str(&format!("{rel}:{lineno}:{line}\n", lineno = i + 1, line = lines[i]));
            emitted += 1;
        }
        if emitted > 0 {
            contributed_rels.push(rel);
        }
    }
    GrepSimOut {
        text,
        contributed_rels,
        matched_files,
    }
}

/// 基线 2：`grep -r` 先定位文件，再按匹配行数从高到低（同分按路径字典序）读最多前 20 个文件的全文。
fn simulate_grep_files(p: &Project, terms_lower: &[String]) -> GrepSimOut {
    let mut matched: Vec<(String, usize, String)> = Vec::new();

    if !terms_lower.is_empty() {
        for path in corpus_files(&p.root) {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let (content, _) = textio::decode(&bytes);
            let content_l = content.to_lowercase();
            let match_lines = content_l
                .lines()
                .filter(|l| line_matches(l, terms_lower))
                .count();
            if match_lines > 0 {
                matched.push((p.rel(&path), match_lines, content));
            }
        }
    }

    matched.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let matched_files = matched.len();
    let mut text = String::new();
    let mut contributed_rels = Vec::new();
    for (rel, _, content) in matched.into_iter().take(20) {
        text.push_str(&format!("--- {rel} ---\n{content}\n"));
        contributed_rels.push(rel);
    }
    GrepSimOut {
        text,
        contributed_rels,
        matched_files,
    }
}

fn files_match_gold(file_rels: &[String], case: &GoldenCase) -> bool {
    if case.expect_absent {
        return false;
    }
    case.gold_paths
        .iter()
        .any(|g| file_rels.iter().any(|r| path_matches(r, g)))
}

fn text_evidence_hit(text: &str, case: &GoldenCase, subs_lower: &[String], terms_lower: &[String]) -> bool {
    if case.expect_absent {
        return false;
    }
    let low = text.to_lowercase();
    if !subs_lower.is_empty() {
        return any_substr_lower(&low, subs_lower);
    }
    any_substr_lower(&low, terms_lower)
}

/// grep 对照基准（零外部命令依赖，纯 Rust 可复现）。
///
/// - 关键词提取：与检索一致的 `query_terms` + 虚词过滤 + 强词提取（≥2 字符优先），取前 3 个强词做并集匹配
///   （对基线 generous：任何命中任一词的行都会被 grep 出来，而非要求所有词同时在一行）。
/// - `grep_lines`：模拟 `grep -r -i` 后对命中行各读 ±2 行合并上下文（每文件封顶 200 行），返回文本带 `path:line:` 前缀。
/// - `grep_files`：模拟 agent `grep -r` 后打开匹配文件读全文——按匹配行数降序（同分按路径字典序）取前 20 个文件全文拼接。
/// - 扫描语料范围：`.quillbox` 下 `docs / scripts / cards / archive`（与索引受管目录一致），排除二进制、隐藏临时文件，
///   也排除 `.quillbox/index`、`.quillbox/logs` 与 `.quillbox/cache`（避免基线作弊式命中 Quillbox 自己写的编译日志）。
/// - Quillbox 侧调用 `context::build(p, idx, question, budget, 8)` 取真实 `tokens_used` 与返回 `text`。
/// - `evidence_hit`（非拒答题）：`gold_substr` 非空时要求任一子串出现在返回文本中；为空时要求返回文本含任一强查询词。
///   `file_hit`（非拒答题）：金标路径出现在基线实际返回材料对应的文件中。`expect_absent` 题上 `file_hit` 与 `evidence_hit` 恒为 false。
/// - `qb_absent_correct` 用严格口径 `pack.items.is_empty()`；`grep_files_absent_correct` 用 `grep 零文件匹配`（`matched_files == 0`）。
/// - 命中率/证据率对非拒答题求均值；`absent_correct` 率对拒答题求均值（某类题数为 0 时对应率记 0.0 并在 `method_note` 注明）。
/// - 所有平均延迟与 token 均值对全部用例求均值；token 节省百分比 = `(1 - qb_avg / grep_avg) * 100`（负数如实表示 Quillbox 更费 token）。
pub fn bench_grep_vs_quillbox(
    p: &Project,
    idx: &Index,
    cases: &[GoldenCase],
    budget: usize,
) -> Result<GrepBenchReport> {
    let eff_budget = budget.max(context::MIN_BUDGET);
    let mut rows = Vec::with_capacity(cases.len());

    for case in cases {
        let subs_lower: Vec<String> = case.gold_substr.iter().map(|s| s.to_lowercase()).collect();
        let raw_terms = query_terms(&case.question);
        let filtered = crate::index::filter_query_terms(&raw_terms);
        let use_terms = if filtered.is_empty() { raw_terms } else { filtered };
        let terms_lower: Vec<String> = strong_query_terms(&use_terms)
            .into_iter()
            .take(3)
            .collect();

        // 基线 1：grep + 行窗口
        let g1_t0 = Instant::now();
        let g_lines = simulate_grep_lines(p, &terms_lower);
        let g1_ms = g1_t0.elapsed().as_secs_f64() * 1000.0;

        // 基线 2：grep + 读前 20 个文件全文
        let g2_t0 = Instant::now();
        let g_files = simulate_grep_files(p, &terms_lower);
        let g2_ms = g2_t0.elapsed().as_secs_f64() * 1000.0;

        // Quillbox 上下文包
        let qb_t0 = Instant::now();
        let pack = context::build(p, idx, &case.question, eff_budget, 8)?;
        let qb_ms = qb_t0.elapsed().as_secs_f64() * 1000.0;

        let qb_item_paths: Vec<String> = pack.items.iter().map(|i| i.rel_path.clone()).collect();
        rows.push(GrepBenchRow {
            id: case.id.clone(),
            question: case.question.clone(),
            expect_absent: case.expect_absent,
            qb_tokens: pack.tokens_used,
            qb_ms: r4(qb_ms),
            qb_file_hit: files_match_gold(&qb_item_paths, case),
            qb_evidence_hit: text_evidence_hit(&pack.text, case, &subs_lower, &terms_lower),
            qb_absent_correct: pack.items.is_empty(),
            grep_lines_tokens: context::estimate_tokens(&g_lines.text),
            grep_lines_ms: r4(g1_ms),
            grep_lines_file_hit: files_match_gold(&g_lines.contributed_rels, case),
            grep_lines_evidence_hit: text_evidence_hit(&g_lines.text, case, &subs_lower, &terms_lower),
            grep_files_tokens: context::estimate_tokens(&g_files.text),
            grep_files_ms: r4(g2_ms),
            grep_files_file_hit: files_match_gold(&g_files.contributed_rels, case),
            grep_files_evidence_hit: text_evidence_hit(&g_files.text, case, &subs_lower, &terms_lower),
            grep_files_absent_correct: g_files.matched_files == 0,
            grep_matched_files: g_files.matched_files,
        });
    }

    fn row_avg(rows: &[GrepBenchRow], f: impl Fn(&GrepBenchRow) -> f64) -> f64 {
        if rows.is_empty() {
            0.0
        } else {
            rows.iter().map(f).sum::<f64>() / rows.len() as f64
        }
    }
    fn row_rate(rows: &[&GrepBenchRow], pred: impl Fn(&GrepBenchRow) -> bool) -> f64 {
        if rows.is_empty() {
            0.0
        } else {
            let cnt = rows.iter().filter(|r| pred(r)).count();
            r4(cnt as f64 / rows.len() as f64)
        }
    }

    let qb_avg_tokens = row_avg(&rows, |r| r.qb_tokens as f64);
    let gl_avg_tokens = row_avg(&rows, |r| r.grep_lines_tokens as f64);
    let gf_avg_tokens = row_avg(&rows, |r| r.grep_files_tokens as f64);

    let saving = |base: f64| -> f64 {
        if base > 0.0 {
            r4((1.0 - qb_avg_tokens / base) * 100.0)
        } else {
            0.0
        }
    };

    let non_abs: Vec<&GrepBenchRow> = rows.iter().filter(|r| !r.expect_absent).collect();
    let abs: Vec<&GrepBenchRow> = rows.iter().filter(|r| r.expect_absent).collect();

    let mut method_note = String::from(
        "纯 Rust 实现的递归子串匹配基线（语义等价于 grep -r -i 固定串命中后读取，不调用外部进程）。\
        检索词 = 去虚词后强词（≥2 字符优先）前 3 个做 OR 并集；基线 1 返回命中行 ±2 行合并窗口（每文件最多 200 行，带 path:line 前缀）；\
        基线 2 按匹配行数降序（同分按路径升序）读取最多前 20 个匹配文件的全文（grep_matched_files 记截断前的全部匹配文件数）；\
        基线扫描范围为 .quillbox 下 docs/scripts/cards/archive（排除 index/logs/cache，防基线命中 Quillbox 自身编译日志）；\
        evidence_hit：gold_substr 非空时任一子串出现在返回文本，为空时返回文本含任一强词（expect_absent 恒 false）；\
        file_hit：基线实际返回材料对应的文件覆盖金标路径（qb 按 items 中的文件判定）；\
        qb_absent_correct 采用严格口径 pack.items.is_empty()，grep_files_absent_correct 采用 grep 零匹配文件；\
        evidence 命中率仅在非拒答题上平均，absent_correct 率仅在拒答题上平均，token/延迟均值在全部题上平均。",
    );
    if abs.is_empty() {
        method_note.push_str(" 本次金标无 expect_absent 拒答题，故 absent_correct_rate 记 0.0（非实测为 0）。");
    }
    if non_abs.is_empty() {
        method_note.push_str(" 本次金标无非拒答题，故 evidence_hit_rate 记 0.0（非实测为 0）。");
    }

    Ok(GrepBenchReport {
        generated_at: now(),
        vault_root: p.root.to_string_lossy().to_string(),
        budget: eff_budget,
        cases: cases.len(),
        qb_avg_tokens: r4(qb_avg_tokens),
        grep_lines_avg_tokens: r4(gl_avg_tokens),
        grep_files_avg_tokens: r4(gf_avg_tokens),
        qb_token_saving_vs_files_pct: saving(gf_avg_tokens),
        qb_token_saving_vs_lines_pct: saving(gl_avg_tokens),
        qb_ms_avg: r4(row_avg(&rows, |r| r.qb_ms)),
        grep_lines_ms_avg: r4(row_avg(&rows, |r| r.grep_lines_ms)),
        grep_files_ms_avg: r4(row_avg(&rows, |r| r.grep_files_ms)),
        qb_evidence_hit_rate: row_rate(&non_abs, |r| r.qb_evidence_hit),
        grep_lines_evidence_hit_rate: row_rate(&non_abs, |r| r.grep_lines_evidence_hit),
        grep_files_evidence_hit_rate: row_rate(&non_abs, |r| r.grep_files_evidence_hit),
        qb_absent_correct_rate: row_rate(&abs, |r| r.qb_absent_correct),
        grep_files_absent_correct_rate: row_rate(&abs, |r| r.grep_files_absent_correct),
        method_note,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;

    fn write_raw_vault(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qb-raw-vault-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(dir.join("guides")).unwrap();
        fs::create_dir_all(dir.join("tools")).unwrap();
        fs::write(
            dir.join("guides/rollback.md"),
            "# 数据库回滚手册\n\n## 回滚步骤\n\n数据库迁移回滚必须先停止写入流量，再执行 rollback 校验脚本并核对表结构，确认无误后才允许恢复写入。\n",
        )
        .unwrap();
        fs::write(
            dir.join("cache-a.md"),
            "# 缓存抖动方案\n\n缓存雪崩治理需要给 TTL 加随机抖动并错峰过期，避免大量键同时失效。\n",
        )
        .unwrap();
        fs::write(
            dir.join("cache-b.md"),
            "# 缓存预热方案\n\n缓存预热在启动前批量加载热点键，避免冷启动请求直接打穿数据库造成尖峰。\n",
        )
        .unwrap();
        fs::write(
            dir.join("tools/check.py"),
            "def check_rollback():\n    # 校验回滚脚本 migration guard\n    return True\n",
        )
        .unwrap();
        fs::write(
            dir.join("old-card.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 旧结论卡\n\n旧缓存方案采用固定 TTL 五百秒。\n",
        )
        .unwrap();
        fs::write(
            dir.join("new-card.md"),
            "---\nqb_kind: card\nqb_status: active\nqb_supersedes: old-card.md\n---\n\n# 新结论卡\n\n新缓存方案采用动态 TTL 加随机抖动。\n",
        )
        .unwrap();
        dir
    }

    fn sample_cases() -> Vec<GoldenCase> {
        vec![
            GoldenCase {
                id: "g1".into(),
                question: "数据库迁移回滚必须先做什么".into(),
                gold_paths: vec!["guides/rollback.md".into()],
                gold_substr: vec!["停止写入流量".into()],
                category: "extraction".into(),
                expect_absent: false,
            },
            GoldenCase {
                id: "g2".into(),
                question: "缓存雪崩 随机抖动 缓存预热".into(),
                gold_paths: vec!["cache-a.md".into(), "cache-b.md".into()],
                gold_substr: Vec::new(),
                category: "multi_doc".into(),
                expect_absent: false,
            },
            GoldenCase {
                id: "g3".into(),
                question: "量子纠缠与曲率驱动飞船原理".into(),
                gold_paths: Vec::new(),
                gold_substr: Vec::new(),
                category: "abstention".into(),
                expect_absent: true,
            },
            GoldenCase {
                id: "g4".into(),
                question: "TTL 加随机抖动防雪崩".into(),
                gold_paths: vec!["cache-a.md".into()],
                gold_substr: Vec::new(),
                category: "paraphrase".into(),
                expect_absent: false,
            },
            GoldenCase {
                id: "g5".into(),
                question: "check_rollback migration".into(),
                gold_paths: vec!["check.py".into()],
                gold_substr: Vec::new(),
                category: "extraction".into(),
                expect_absent: false,
            },
        ]
    }

    #[test]
    fn prepare_vault_copies_docs_and_scripts_and_applies_supersedes() {
        let raw_vault = write_raw_vault("prepare");
        let (tmp_root, p) = prepare_vault(&raw_vault).unwrap();

        assert!(tmp_root.join(".quillbox/docs/guides/rollback.md").is_file());
        assert!(tmp_root.join(".quillbox/scripts/tools/check.py").is_file());

        {
            let idx = p.index().unwrap();
            let old = idx.by_path(".quillbox/docs/old-card.md").unwrap().unwrap();
            assert_eq!(old.meta.status, Status::Superseded, "supersede 旧卡应变为 superseded");
            let hits = idx.search_chunks("固定 TTL 五百秒", 10).unwrap();
            assert!(hits.iter().all(|h| !h.rel_path.ends_with("old-card.md")));
            assert!(idx
                .search_chunks("check_rollback", 10)
                .unwrap()
                .iter()
                .any(|h| h.rel_path.contains("check.py")));
            let (docs, chunks) = idx.corpus_counts().unwrap();
            assert_eq!(docs, 6);
            assert!(chunks >= 6);
        }

        drop(p);
        cleanup_vault(&tmp_root);
        assert!(!tmp_root.exists(), "cleanup_vault 后临时目录应已删除");
        let _ = fs::remove_dir_all(&raw_vault);
    }

    #[test]
    fn load_golden_jsonl_handles_comments_blank_lines_and_line_number_errors() {
        let dir = std::env::temp_dir().join(format!("qb-golden-jsonl-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("golden.jsonl");
        fs::write(
            &f,
            "# 金标测试文件\n// 注释行\n\n{\"id\":\"a\",\"question\":\"q1\",\"gold_paths\":[\"a.md\"],\"category\":\"extraction\"}\n   \n{\"id\":\"b\",\"question\":\"q2\",\"expect_absent\":true}\n",
        )
        .unwrap();
        let cases = load_golden_jsonl(&f).unwrap();
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].id, "a");
        assert!(cases[1].expect_absent);
        assert!(cases[1].gold_paths.is_empty());

        let bad = dir.join("bad.jsonl");
        fs::write(&bad, "{\"id\":\"ok\",\"question\":\"q\"}\n\n{bad json}\n").unwrap();
        let err = load_golden_jsonl(&bad).unwrap_err();
        assert!(err.to_string().contains('3'), "错误信息应含行号 3: {err}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_eval_metrics_calibration_and_perf_are_well_formed_and_repeatable() {
        let raw_vault = write_raw_vault("eval");
        let (tmp_root, p) = prepare_vault(&raw_vault).unwrap();
        let cases = sample_cases();

        {
            let idx = p.index().unwrap();
            let opts = EvalOptions {
                label: "test-full".into(),
                ..Default::default()
            };
            let r1 = run_eval(&p, &idx, &cases, &opts).unwrap();

            assert_eq!(r1.total_cases, 5);
            assert_eq!(r1.scored_cases, 4);
            assert_eq!(r1.absent_cases, 1);
            assert_eq!(r1.label, "test-full");

            for v in [
                r1.recall_at_1,
                r1.recall_at_5,
                r1.recall_at_10,
                r1.recall_at_20,
                r1.hit_rate_at_10,
                r1.precision_at_5,
                r1.mrr,
                r1.ndcg_at_10,
                r1.abstention_accuracy,
                r1.over_abstain_rate,
                r1.stale_rate,
                r1.ece,
            ] {
                assert!((0.0..=1.0).contains(&v), "指标应落在 [0,1]: {v}");
            }

            assert_eq!(r1.calibration_bins.len(), 10);
            assert_eq!(r1.calibration_bins.iter().map(|b| b.count).sum::<usize>(), 4);
            for w in r1.calibration_bins.windows(2) {
                assert!((w[0].bin_high - w[1].bin_low).abs() < 1e-12);
            }

            assert_eq!(r1.tier_stats.len(), 3);
            assert_eq!(r1.tier_stats[0].tier, "high");
            assert_eq!(r1.tier_stats[1].tier, "medium");
            assert_eq!(r1.tier_stats[2].tier, "low");
            assert_eq!(r1.tier_stats.iter().map(|t| t.count).sum::<usize>(), 4);

            assert_eq!(r1.by_category.iter().map(|c| c.cases).sum::<usize>(), 5);
            for w in r1.by_category.windows(2) {
                assert!(w[0].category <= w[1].category);
            }
            let abst_cat = r1.by_category.iter().find(|c| c.category == "abstention").unwrap();
            assert!(abst_cat.abstention_accuracy.is_some());
            assert!(abst_cat.over_abstain_rate.is_none());
            let ext_cat = r1.by_category.iter().find(|c| c.category == "extraction").unwrap();
            assert_eq!(ext_cat.cases, 2);
            assert!(ext_cat.abstention_accuracy.is_none());
            assert!(ext_cat.over_abstain_rate.is_some());

            assert_eq!(r1.per_case.len(), 5);
            for pc in &r1.per_case {
                assert!((0.0..=1.0).contains(&pc.recall_at_10));
                assert!((0.0..=1.0).contains(&pc.mrr));
            }

            assert_eq!(r1.perf.samples, cases.len());
            assert!(r1.perf.warmup_ran);
            assert!(r1.perf.min_ms <= r1.perf.p50_ms + 1e-9);
            assert!(r1.perf.p50_ms <= r1.perf.p95_ms + 1e-9);
            assert!(r1.perf.p95_ms <= r1.perf.p99_ms + 1e-9);
            assert!(r1.perf.p99_ms <= r1.perf.max_ms + 1e-9);
            assert!(r1.perf.mean_ms >= 0.0);
            assert!(r1.corpus_docs == 6 && r1.corpus_chunks > 0);
            assert!(r1.machine_note.contains("logical CPUs"));

            // 只读可重复：第二次运行质量指标完全一致（不触发 record_recall 改变排序）
            let r2 = run_eval(&p, &idx, &cases, &opts).unwrap();
            assert_eq!(r1.recall_at_10, r2.recall_at_10);
            assert_eq!(r1.mrr, r2.mrr);
            assert_eq!(r1.ndcg_at_10, r2.ndcg_at_10);
            assert_eq!(r1.recall_at_1, r2.recall_at_1);

            // 消融选项可关闭 context / ppr，且 warmup=false 时如实上报
            let r3 = run_eval(
                &p,
                &idx,
                &cases,
                &EvalOptions {
                    warmup: false,
                    with_context_route: false,
                    with_ppr: false,
                    label: "bm25-ish".into(),
                    max_k: 20,
                },
            )
            .unwrap();
            assert!(!r3.perf.warmup_ran);
            assert_eq!(r3.perf.samples, cases.len());

            // grep 对照基准结构与一致性
            let bench = bench_grep_vs_quillbox(&p, &idx, &cases, 900).unwrap();
            assert_eq!(bench.cases, 5);
            assert_eq!(bench.rows.len(), 5);
            assert_eq!(bench.budget, 900);
            assert!(bench.method_note.contains("20") && bench.method_note.contains("±2"));
            assert!(bench.method_note.contains("纯 Rust"));
            assert!(bench.vault_root.contains("qb-eval-vault-"));
            for rate in [
                bench.qb_evidence_hit_rate,
                bench.grep_lines_evidence_hit_rate,
                bench.grep_files_evidence_hit_rate,
                bench.qb_absent_correct_rate,
                bench.grep_files_absent_correct_rate,
            ] {
                assert!((0.0..=1.0).contains(&rate), "bench 比率应在 [0,1]: {rate}");
            }
            assert!(bench.qb_avg_tokens >= 0.0 && bench.grep_files_avg_tokens >= 0.0);
            assert!(bench.qb_ms_avg >= 0.0);
            // 用例确实在检索：至少非拒答的抽取题在 Quillbox 包里有正文片段或命中文件
            assert!(bench.rows.iter().any(|r| !r.expect_absent && r.qb_file_hit));

            // JSON 序列化往返可序列化（Wave 2 CLI --json 输出）
            let ser = serde_json::to_string(&r1).unwrap();
            assert!(ser.contains("\"calibration_bins\"") && ser.contains("\"avg_stage_us\""));
        }

        drop(p);
        cleanup_vault(&tmp_root);
        assert!(!tmp_root.exists());
        let _ = fs::remove_dir_all(&raw_vault);
    }

    #[test]
    fn golden_matching_rules_cover_full_suffix_and_filename() {
        assert!(path_matches(".quillbox/docs/a.md", ".quillbox/docs/a.md"));
        assert!(path_matches(".quillbox/docs/a.md", "docs/a.md"));
        assert!(path_matches(".quillbox/docs/a.md", "a.md"));
        assert!(path_matches(".quillbox\\docs\\a.md", "a.md"));
        assert!(path_matches("guides/rollback.md", "guides/rollback.md"));
        assert!(!path_matches(".quillbox/docs/b.md", "a.md"));
        assert!(!path_matches(".quillbox/docs/ba.md", "a.md"));
    }
}
