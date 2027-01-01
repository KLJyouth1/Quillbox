//! Tantivy 检索引擎：可随时用 `Project::sync` 从磁盘重建，不作为唯一事实来源。
//!
//! 索引目录里只有 Tantivy 索引（倒排 + stored fields + mmap 快照），不再依赖 SQLite。
//! 文件/块/usage/synapses/links/edges/proposals/events/manifest 以带 `doc_type` 的文档
//! 统一存储；写操作延迟提交，读入口先 `commit + reload`，保证批量同步只提交一次。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tantivy::collector::{Count, TopDocs};
use tantivy::query::{BooleanQuery, BoostQuery, Occur, Query, TermQuery};
use tantivy::schema::{IndexRecordOption, TantivyDocument};
use tantivy::{Searcher, Term};

use crate::chunk;
use crate::engine::{self, Engine, Fields};
use crate::error::Result;
use crate::model::{Entry, Event, Meta, Proposal, Status};
#[cfg(test)]
use crate::model::Kind;
use crate::{hopfield, ppr, synonym, textio};
use serde_json::json;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub query: Option<String>,
    pub expired_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    pub hash: String,
    pub paths: Vec<String>,
    pub bytes: u64,
}

/// 文档间的引用边（src 正文提到 dst）。
#[derive(Debug, Clone, Serialize)]
pub struct LinkEdge {
    pub src: String,
    pub dst: String,
}

/// 通用派生边（知识图谱）：`kind ∈ mention | supersede | tag | synonym | synapse`。
#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub src: String,
    pub dst: String,
    pub kind: String,
    pub weight: f64,
    /// 来源计数 JSON（如 `{"file:<id>":1}`、`{"co_recall":3.0}`、`{"synonym":1}`）
    pub source_counts: String,
}

/// 块级检索命中。`line_start..=line_end` 为原文 1-based 行区间（含端点）。
#[derive(Debug, Clone, Serialize)]
pub struct ChunkHit {
    pub file_id: String,
    /// 内容寻址块 ID（`chk-<16hex>`，由标题路径 + 块正文决定，跨重建稳定）
    pub chunk_hash: String,
    pub rel_path: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub heading_path: String,
    pub line_start: usize,
    pub line_end: usize,
    pub snippet: String,
    pub score: f64,
    #[serde(skip)]
    pub text: String,
    /// 仅 `search_chunks_explained` / `SearchOptions.explain` 填充：分数分解
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explain: Option<Explain>,
    /// 来源处于外部隔离区（未核实资料，`meta.untrusted()`）
    #[serde(default)]
    pub untrusted: bool,
    /// 绑定的上游源文件已缺失或哈希与索引记录不一致（`meta_io::source_freshness`）
    #[serde(default)]
    pub stale_source: bool,
    /// 源新鲜度说明：stale 时给原因，已核对新鲜源给「源哈希已核对」，未跟踪源为空串
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_note: String,
}

/// 三档特征置信度类型别名（定义在 `hopfield::FeatureAssessment`，纯校准数学与搜索域解耦）。
pub type AssessedConfidence = crate::hopfield::FeatureAssessment;

/// 块级检索完整可选参数（供 `Index::search_chunks_full`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchOptions {
    pub kind: Option<String>,
    pub status: Option<String>,
    /// 双时态可见时刻（RFC3339 UTC）；设置时按 created/updated 近似回放历史可见块
    pub as_of: Option<String>,
    pub include_superseded: bool,
    /// 是否允许检索外部隔离区（`meta.quarantine`）资料；默认 true 但命中标记 `untrusted` 并封顶 medium。
    /// 无论该项为何值，`never_inject == true` 的文件永不注入。
    pub include_quarantine: bool,
    pub explain: bool,
    /// Contextual BM25 上下文前缀路（消融实验可关）
    pub with_context_route: bool,
    /// PPR 图扩散路（消融实验可关）
    pub with_ppr: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            kind: None,
            status: None,
            as_of: None,
            include_superseded: false,
            include_quarantine: true,
            explain: false,
            with_context_route: true,
            with_ppr: true,
        }
    }
}

/// 检索分段延迟（微秒）。各段口径：
/// - `t_parse_us`：查询分词、虚词过滤、强词与标识符提取；
/// - `t_bm25_us`：主 BM25 路（含 context_idx 子句与 OR 放宽重查）及语料块计数；
/// - `t_routes_us`：heading / meta / assoc / PPR 其余召回路；
/// - `t_fuse_us`：候选准入过滤（never_inject / kind / status / quarantine）、RRF 融合与候选构造；
/// - `t_rank_us`：排序后处理、源新鲜度核对、三档置信度计算、Explain 与命中组装；
/// - `t_total_us`：本次检索内部函数端到端墙钟总耗时。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SearchTiming {
    pub t_parse_us: u64,
    pub t_bm25_us: u64,
    pub t_routes_us: u64,
    pub t_fuse_us: u64,
    pub t_rank_us: u64,
    pub t_total_us: u64,
}

/// `search_chunks_full` 结构化结果：命中 + 三档置信度 + 拒答建议 + 分段计时 + 过滤透明度。
/// 纯只读检索：不调用 `record_recall`，不修改 usage / synapse，便于评估台重复测量。
#[derive(Debug, Clone, Serialize)]
pub struct SearchOutcome {
    pub hits: Vec<ChunkHit>,
    pub confidence: AssessedConfidence,
    pub relaxed: bool,
    /// 建议拒答（空命中或特征评估建议 abstain）；此时 hits 仍保留供人工核查，note 给出明确不编造建议
    pub abstain: bool,
    /// 人类可读建议：abstain / low 时必非空；medium 提示核对原文；high 提示可引用并附行号
    pub note: String,
    /// 实际执行过的查询记录（原始查询，以及执行了 OR 放宽时追加的标注项；绝不编造未跑过的变体）
    pub tried_queries: Vec<String>,
    pub timing: SearchTiming,
    /// 本次检索候选中因 `never_inject` 被剔除的不同文件数（在 limit 截断前过滤）
    pub filtered_never_inject: usize,
    /// 当前索引中块文档总数（用于评估报告语料规模归一）
    pub corpus_chunks: usize,
}

pub struct Index {
    engine: Arc<Engine>,
}

struct InternalSearchResult {
    hits: Vec<ChunkHit>,
    base: hopfield::Confidence,
    feature: hopfield::FeatureAssessment,
    timing: SearchTiming,
    relaxed: bool,
    filtered_never_inject: usize,
    tried_queries: Vec<String>,
    abstain: bool,
    note: String,
    corpus_chunks: usize,
}

struct Cand {
    chunk_id: i64,
    hit: ChunkHit,
    rrf: f64,
    retention: f64,
    importance: f64,
    /// 覆盖率闸门用的全文（标题路径 + 正文 + 标题 + 摘要 + 标签，已繁简折叠）
    hay: String,
    created: String,
    updated_s: String,
}

struct StageOutcome {
    cands: Vec<Cand>,
    contribs: HashMap<i64, Vec<RouteContrib>>,
    lo_r: f64,
    hi_r: f64,
    lo_i: f64,
    hi_i: f64,
    filtered_never_inject: usize,
}

/// Contextual BM25 确定性上下文前缀（只进 `context_idx` 索引列，不进展示正文与 snippet）：
/// 项目名 + 相对路径（含父目录 token）+ 文件名主干 + 标题与标题路径 + kind + 标签。
fn context_prefix_for(entry: &Entry, project_name: &str, heading_path: &str) -> String {
    let file_name = entry.rel_path.rsplit('/').next().unwrap_or(entry.rel_path.as_str());
    let stem = file_name.rsplit_once('.').map(|(s, _)| s).unwrap_or(file_name);
    let hp = if entry.title.trim().is_empty() {
        heading_path.to_string()
    } else {
        format!("{} {}", entry.title, heading_path)
    };
    format!(
        "{} {} {} {} {} {}",
        project_name,
        entry.rel_path,
        stem,
        hp,
        entry.meta.kind_key(),
        entry.meta.tags.join(" ")
    )
}

/// 索引清单身份常量：任一变化都会使旧索引失效（fail-closed，自动从磁盘重建）。
pub const MANIFEST_SCHEMA: &str = "3";
pub const CHUNKER_ID: &str = "markdown-section-600";
pub const TOKENIZER_ID: &str = "cjk-single-bigram+unicode61+t2s:3221";
pub const SCORING_ID: &str =
    "rrf60:w1.0,0.6,0.8,0.5,0.55;final0.70/0.15/0.15;hopfield6;synonym0.6;ppr0.5;ctx";

/// Contextual BM25 上下文前缀列（`context_idx`）在正文/标题 BM25 主路里的词权重：
/// 低于标题（8.0）与正文（1.0），只做上下文补位而不盖过正文直接命中；工程默认值，可经 eval 消融调参。
pub const W_CONTEXT: f32 = 0.8;

/// 内容寻址 ID：`<prefix>-<sha256 前 16 位十六进制>`（统一换行后计算，跨平台/跨库稳定）。
pub fn content_id(prefix: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let normalized = text.replace("\r\n", "\n");
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        let _ = write!(hex, "{b:02x}");
    }
    format!("{prefix}-{hex}")
}

/// 块的内容寻址 ID（`chk-<16hex>`）：由标题路径 + 块正文决定，与文件位置/索引顺序无关。
pub fn chunk_content_id(heading_path: &str, text: &str) -> String {
    content_id("chk", &format!("{heading_path}\n{text}"))
}

fn engine_identity() -> String {
    let raw = tantivy::version_string();
    let ver = raw
        .split_whitespace()
        .map(|tok| tok.trim_start_matches('v').trim_end_matches(','))
        .find(|tok| tok.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or("unknown");
    format!("tantivy-{ver}")
}

/// 当前版本期望的索引清单（不随构建时间变化的部分）。
pub fn expected_manifest() -> Vec<(String, String)> {
    vec![
        ("schema".into(), MANIFEST_SCHEMA.into()),
        ("chunker".into(), CHUNKER_ID.into()),
        ("tokenizer".into(), TOKENIZER_ID.into()),
        ("scoring".into(), SCORING_ID.into()),
        ("engine".into(), engine_identity()),
    ]
}

/// 索引清单校验结果。
#[derive(Debug, Clone, Serialize, Default)]
pub struct ManifestStatus {
    pub ok: bool,
    pub built_at: String,
    pub mismatches: Vec<String>,
}

/// 与旧 `row_to_entry` 一致：days_left 始终按 updated 动态计算。
pub(crate) fn normalize_days_left(e: &mut Entry) {
    e.days_left = e
        .meta
        .ttl_days
        .map(|t| t - age_days(&e.meta.updated));
}

fn normalize_entry(mut e: Entry) -> Entry {
    normalize_days_left(&mut e);
    e
}

fn out_entry(e: &Entry) -> Entry {
    let mut c = e.clone();
    normalize_days_left(&mut c);
    c
}

// ── 查询构造 ──────────────────────────────────────────────────────────────

fn text_term(field: tantivy::schema::Field, value: &str) -> TermQuery {
    TermQuery::new(
        Term::from_field_text(field, value),
        IndexRecordOption::WithFreqs,
    )
}

#[allow(clippy::too_many_arguments)]
fn chunk_query(
    fields: &Fields,
    terms: &[String],
    or_mode: bool,
    w_heading: f32,
    w_text: f32,
    w_context: f32,
    include_superseded: bool,
) -> Box<dyn Query> {
    let mut term_clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    for term in terms {
        let lt = term.to_lowercase();
        let mut inner_clauses: Vec<(Occur, Box<dyn Query>)> = vec![
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.heading_idx, &lt)),
                    w_heading,
                )) as Box<dyn Query>,
            ),
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.text_idx, &lt)),
                    w_text,
                )) as Box<dyn Query>,
            ),
        ];
        // Contextual BM25：上下文前缀折进主 BM25 路（不新增 Explain.routes 路由名，消融可关）
        if w_context > 0.0 {
            inner_clauses.push((
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.context_idx, &lt)),
                    w_context,
                )) as Box<dyn Query>,
            ));
        }
        let inner = BooleanQuery::new(inner_clauses);
        let occur = if or_mode { Occur::Should } else { Occur::Must };
        term_clauses.push((occur, Box::new(inner) as Box<dyn Query>));
    }
    let terms_q = BooleanQuery::new(term_clauses);
    let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![
        (
            Occur::Must,
            Box::new(engine::raw_term(fields.doc_type, "chunk")) as Box<dyn Query>,
        ),
        (Occur::Must, Box::new(terms_q) as Box<dyn Query>),
    ];
    if !include_superseded {
        clauses.push((
            Occur::MustNot,
            Box::new(engine::raw_term(fields.status, "superseded")) as Box<dyn Query>,
        ));
    }
    Box::new(BooleanQuery::new(clauses))
}

fn meta_query(
    fields: &Fields,
    terms: &[String],
    or_mode: bool,
    include_superseded: bool,
) -> Box<dyn Query> {
    let mut term_clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    for term in terms {
        let lt = term.to_lowercase();
        let inner = BooleanQuery::new(vec![
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.title_idx, &lt)),
                    5.0,
                )) as Box<dyn Query>,
            ),
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.task_idx, &lt)),
                    2.0,
                )) as Box<dyn Query>,
            ),
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.tags_idx, &lt)),
                    3.0,
                )) as Box<dyn Query>,
            ),
            (
                Occur::Should,
                Box::new(BoostQuery::new(
                    Box::new(text_term(fields.summary_idx, &lt)),
                    2.0,
                )) as Box<dyn Query>,
            ),
        ]);
        let occur = if or_mode { Occur::Should } else { Occur::Must };
        term_clauses.push((occur, Box::new(inner) as Box<dyn Query>));
    }
    let terms_q = BooleanQuery::new(term_clauses);
    let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![
        (
            Occur::Must,
            Box::new(engine::raw_term(fields.doc_type, "file")) as Box<dyn Query>,
        ),
        (Occur::Must, Box::new(terms_q) as Box<dyn Query>),
    ];
    if !include_superseded {
        clauses.push((
            Occur::MustNot,
            Box::new(engine::raw_term(fields.status, "superseded")) as Box<dyn Query>,
        ));
    }
    Box::new(BooleanQuery::new(clauses))
}

fn file_search_query(fields: &Fields, terms: &[String]) -> Box<dyn Query> {
    let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![(
        Occur::Must,
        Box::new(engine::raw_term(fields.doc_type, "file")) as Box<dyn Query>,
    )];
    for term in terms {
        let lt = term.to_lowercase();
        let mut inner: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for fld in [
            fields.title_idx,
            fields.task_idx,
            fields.tags_idx,
            fields.summary_idx,
            fields.body_idx,
        ] {
            inner.push((
                Occur::Should,
                Box::new(text_term(fld, &lt)) as Box<dyn Query>,
            ));
        }
        clauses.push((
            Occur::Must,
            Box::new(BooleanQuery::new(inner)) as Box<dyn Query>,
        ));
    }
    Box::new(BooleanQuery::new(clauses))
}

fn fetch_chunk_records(
    searcher: &Searcher,
    fields: &Fields,
    ids: &[i64],
) -> Result<Vec<engine::ChunkRecord>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut should_ids: Vec<(Occur, Box<dyn Query>)> = Vec::with_capacity(ids.len());
    for id in ids {
        should_ids.push((
            Occur::Should,
            Box::new(TermQuery::new(
                Term::from_field_u64(fields.chunk_id, *id as u64),
                IndexRecordOption::Basic,
            )) as Box<dyn Query>,
        ));
    }
    let q = BooleanQuery::new(vec![
        (
            Occur::Must,
            Box::new(engine::raw_term(fields.doc_type, "chunk")) as Box<dyn Query>,
        ),
        (
            Occur::Must,
            Box::new(BooleanQuery::new(should_ids)) as Box<dyn Query>,
        ),
    ]);
    let top = searcher.search(&q, &TopDocs::with_limit(ids.len()))?;
    let mut out = Vec::with_capacity(top.len());
    for (_score, addr) in top {
        let doc: TantivyDocument = searcher.doc(addr)?;
        if let Some(rec) = engine::decode_chunk(&doc, fields) {
            out.push(rec);
        }
    }
    Ok(out)
}

/// 删除某 file_id 关联的全部派生状态（chunks/usage/links/synapses/edges/file），并返回写锁下清理结果。
fn purge_file_locked(
    index: &tantivy::Index,
    fields: Fields,
    st: &mut engine::State,
    id: &str,
    delete_file_doc: bool,
) -> Result<()> {
    let w = engine::writer_slot(index, &mut st.writer)?;
    if delete_file_doc {
        w.delete_term(Term::from_field_text(fields.uniq, &format!("file:{id}")));
    }
    w.delete_term(Term::from_field_text(
        fields.group,
        &format!("chunks:{id}"),
    ));
    if st.mem.usage.remove(id).is_some() {
        w.delete_term(Term::from_field_text(
            fields.uniq,
            &format!("usage:{id}"),
        ));
    }
    let removed_links: Vec<(String, String)> = st
        .mem
        .links
        .iter()
        .filter(|(s, d)| s == id || d == id)
        .cloned()
        .collect();
    for (s, d) in &removed_links {
        st.mem.links.remove(&(s.clone(), d.clone()));
        w.delete_term(Term::from_field_text(fields.uniq, &engine::link_uniq(s, d)));
    }
    let removed_syn: Vec<(String, String)> = st
        .mem
        .synapses
        .keys()
        .filter(|(a, b)| a == id || b == id)
        .cloned()
        .collect();
    for key in &removed_syn {
        st.mem.synapses.remove(key);
        w.delete_term(Term::from_field_text(
            fields.uniq,
            &engine::syn_uniq(&key.0, &key.1),
        ));
    }
    let node = format!("file:{id}");
    let removed_edges: Vec<(String, String, String)> = st
        .mem
        .edges
        .keys()
        .filter(|(s, d, _)| s == &node || d == &node)
        .cloned()
        .collect();
    for key in &removed_edges {
        st.mem.edges.remove(key);
        w.delete_term(Term::from_field_text(
            fields.uniq,
            &engine::edge_uniq(&key.0, &key.1, &key.2),
        ));
    }
    if let Some(old) = st.mem.files.remove(id) {
        if st.mem.rel_index.get(&old.rel_path) == Some(&id.to_string()) {
            st.mem.rel_index.remove(&old.rel_path);
        }
    }
    st.mem.rel_index.retain(|_, v| v != id);
    st.mem.first_chunk.remove(id);
    Ok(())
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        let engine = Engine::open_shared(path)?;
        Ok(Index { engine })
    }

    /// 项目根目录：仅当索引位于标准 `<root>/.quillbox/index` 布局时返回 `<root>`，否则 None（不硬猜路径）。
    fn project_root_of(&self) -> Option<PathBuf> {
        let dir = self.engine.index_dir();
        let qb = dir.parent()?;
        if qb.file_name().and_then(|n| n.to_str()) != Some(".quillbox") {
            return None;
        }
        let root = qb.parent()?;
        if root.as_os_str().is_empty() {
            None
        } else {
            Some(root.to_path_buf())
        }
    }

    fn project_name_of(&self) -> String {
        self.project_root_of()
            .and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_default()
    }

    /// 当前索引文档计数（文件数、块数）——只读 Count 查询，供评估台报告语料规模。
    pub(crate) fn corpus_counts(&self) -> Result<(usize, usize)> {
        self.engine.sync_view()?;
        let searcher = self.engine.searcher();
        let fields = self.engine.fields;
        let docs = searcher.search(&engine::raw_term(fields.doc_type, "file"), &Count)?;
        let chunks = searcher.search(&engine::raw_term(fields.doc_type, "chunk"), &Count)?;
        Ok((docs, chunks))
    }

    /// 立即落盘未提交的写入（读入口与 Drop 也会自动触发）。
    pub fn flush(&self) -> Result<()> {
        self.engine.flush_all()
    }

    /// 读取索引清单（key → value）。
    pub fn manifest(&self) -> Result<std::collections::BTreeMap<String, String>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st.mem.manifest.clone().unwrap_or_default())
    }

    /// 写入当前版本的清单身份 + 构建时间（sync 完成时调用）。
    pub fn stamp_manifest(&self) -> Result<()> {
        let mut map = BTreeMap::new();
        for (k, v) in expected_manifest() {
            map.insert(k, v);
        }
        map.insert("app_version".into(), env!("CARGO_PKG_VERSION").into());
        map.insert("built_at".into(), now());
        let fields = self.engine.fields;
        let body = serde_json::to_string(&map)?;
        let mut st = self.engine.lock();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(fields.uniq, "meta:manifest"));
            w.add_document(engine::meta_doc(&fields, "manifest", &body))?;
        }
        st.mem.manifest = Some(map);
        self.engine.mark_dirty();
        Ok(())
    }

    /// 校验索引清单：缺失或不一致时 `ok=false`，调用方不得复用该缓存（fail-closed）。
    pub fn manifest_status(&self) -> Result<ManifestStatus> {
        let stored = self.manifest()?;
        let mut mismatches: Vec<String> = Vec::new();
        if stored.is_empty() {
            mismatches.push("manifest 缺失（索引由旧版本或未完成 sync 构建）".into());
        }
        for (k, want) in expected_manifest() {
            match stored.get(&k) {
                Some(got) if *got == want => {}
                Some(got) => mismatches.push(format!("{k}: {got} ≠ {want}")),
                None => mismatches.push(format!("{k}: 缺失")),
            }
        }
        Ok(ManifestStatus {
            ok: mismatches.is_empty(),
            built_at: stored.get("built_at").cloned().unwrap_or_default(),
            mismatches,
        })
    }

    pub fn upsert(&self, e: &Entry, body: &str) -> Result<()> {
        self.engine.refresh_if_external()?;
        let entry = normalize_entry(e.clone());
        let project_name = self.project_name_of();
        let chunks: Vec<(chunk::Chunk, String)> = chunk::split(&entry.rel_path, body)
            .into_iter()
            .map(|c| {
                let h = chunk_content_id(&c.heading_path, &c.text);
                (c, h)
            })
            .collect();
        let id = entry.meta.id.clone();
        let status = entry.meta.status.as_str().to_string();
        let fields = self.engine.fields;
        let mut st = self.engine.lock();
        let old_rel = st.mem.files.get(&id).map(|old| old.rel_path.clone());
        let other_id = st
            .mem
            .rel_index
            .get(&entry.rel_path)
            .cloned()
            .filter(|other| other != &id);
        if let Some(other) = other_id {
            purge_file_locked(&self.engine.index, fields, &mut st, &other, true)?;
        }
        let start_id = st.counters.chunk;
        let first_chunk = if chunks.is_empty() { 0 } else { start_id + 1 };
        st.counters.chunk += chunks.len() as u64;
        if !chunks.is_empty() {
            st.counters_dirty = true;
        }
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(
                fields.group,
                &format!("chunks:{id}"),
            ));
            w.delete_term(Term::from_field_text(
                fields.uniq,
                &format!("file:{id}"),
            ));
            for (j, (c, hash)) in chunks.iter().enumerate() {
                let cid = start_id + (j as u64) + 1;
                let ctx_text = context_prefix_for(&entry, &project_name, &c.heading_path);
                w.add_document(engine::chunk_doc(
                    &fields,
                    &id,
                    &status,
                    c.idx,
                    cid,
                    &c.heading_path,
                    &c.text,
                    hash,
                    c.line_start,
                    c.line_end,
                    &ctx_text,
                ))?;
            }
            w.add_document(engine::file_doc(&fields, &entry, body, first_chunk)?)?;
        }
        if let Some(old_rel) = old_rel {
            if old_rel != entry.rel_path && st.mem.rel_index.get(&old_rel) == Some(&id) {
                st.mem.rel_index.remove(&old_rel);
            }
        }
        st.mem.rel_index.insert(entry.rel_path.clone(), id.clone());
        st.mem.first_chunk.insert(id.clone(), first_chunk);
        st.mem.files.insert(id, entry);
        self.engine.mark_dirty();
        Ok(())
    }

    pub fn remove(&self, rel_path: &str) -> Result<()> {
        self.engine.refresh_if_external()?;
        let fields = self.engine.fields;
        let mut st = self.engine.lock();
        let Some(id) = st.mem.rel_index.get(rel_path).cloned() else {
            return Ok(());
        };
        purge_file_locked(&self.engine.index, fields, &mut st, &id, true)?;
        self.engine.mark_dirty();
        Ok(())
    }

    /// 只改状态与 updated，不改正文检索字段；块文档的 status 过滤字段同步刷新。
    pub fn set_status(&self, id: &str, status: Status, updated: &str) -> Result<()> {
        let fields = self.engine.fields;
        let mut st = self.engine.lock_flushed()?;
        let Some(mut entry) = st.mem.files.get(id).cloned() else {
            return Ok(());
        };
        let old_status = entry.meta.status;
        let searcher = self.engine.searcher();
        let file_doc = engine::fetch_by_uniq(&searcher, &fields, &format!("file:{id}"))?;
        let body = file_doc
            .as_ref()
            .and_then(|d| engine::get_text(d, fields.body))
            .unwrap_or("")
            .to_string();
        let mut first_chunk = st.mem.first_chunk.get(id).copied().unwrap_or(0);
        if first_chunk == 0 {
            first_chunk = file_doc
                .as_ref()
                .and_then(|d| engine::get_u64(d, fields.first_chunk))
                .unwrap_or(0);
        }
        let chunk_records: Vec<engine::ChunkRecord> = if old_status != status {
            let q = engine::raw_term(fields.group, &format!("chunks:{id}"));
            engine::fetch_all(&searcher, &q)?
                .iter()
                .filter_map(|d| engine::decode_chunk(d, &fields))
                .collect()
        } else {
            Vec::new()
        };
        entry.meta.status = status;
        entry.meta.updated = updated.to_string();
        normalize_days_left(&mut entry);
        let project_name = self.project_name_of();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(
                fields.uniq,
                &format!("file:{id}"),
            ));
            w.add_document(engine::file_doc(&fields, &entry, &body, first_chunk)?)?;
            if old_status != status {
                w.delete_term(Term::from_field_text(
                    fields.group,
                    &format!("chunks:{id}"),
                ));
                for c in &chunk_records {
                    let ctx_text = context_prefix_for(&entry, &project_name, &c.heading_path);
                    w.add_document(engine::chunk_doc(
                        &fields,
                        id,
                        status.as_str(),
                        c.idx as usize,
                        c.chunk_id,
                        &c.heading_path,
                        &c.text,
                        &c.content_hash,
                        c.line_start,
                        c.line_end,
                        &ctx_text,
                    ))?;
                }
            }
        }
        st.mem.files.insert(id.to_string(), entry);
        st.mem.first_chunk.insert(id.to_string(), first_chunk);
        self.engine.mark_dirty();
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<Entry>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st.mem.files.get(id).map(out_entry))
    }

    pub fn by_path(&self, rel: &str) -> Result<Option<Entry>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        let Some(id) = st.mem.rel_index.get(rel) else {
            return Ok(None);
        };
        Ok(st.mem.files.get(id).map(out_entry))
    }

    pub fn all(&self) -> Result<Vec<Entry>> {
        self.engine.sync_view()?;
        let mut entries: Vec<Entry> = {
            let st = self.engine.lock();
            st.mem.files.values().map(out_entry).collect()
        };
        entries.sort_by(|a, b| {
            b.meta
                .updated
                .cmp(&a.meta.updated)
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        Ok(entries)
    }

    pub fn list(&self, f: &Filter) -> Result<Vec<Entry>> {
        if let Some(q) = f.query.as_deref().filter(|q| !q.trim().is_empty()) {
            let mut hits = self.search(q, 500)?;
            if let Some(status) = &f.status {
                hits.retain(|e| e.meta.status.as_str() == status);
            }
            if let Some(kind) = &f.kind {
                hits.retain(|e| e.meta.kind_key() == kind);
            }
            if f.expired_only {
                hits.retain(|e| e.is_expired());
            }
            return Ok(hits);
        }
        let mut entries = self.all()?;
        if let Some(status) = &f.status {
            entries.retain(|e| e.meta.status.as_str() == status);
        }
        if let Some(kind) = &f.kind {
            entries.retain(|e| e.meta.kind_key() == kind);
        }
        if f.expired_only {
            entries.retain(|e| e.is_expired());
        }
        Ok(entries)
    }

    /// 全文检索：CJK 走「单字 + 二元组」分词，英文按 unicode61 口径小写切词。
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Entry>> {
        let terms = query_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.engine.sync_view()?;
        let fields = self.engine.fields;
        let searcher = self.engine.searcher();
        let q = file_search_query(&fields, &terms);
        let count = searcher.search(q.as_ref(), &Count)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let top = searcher.search(q.as_ref(), &TopDocs::with_limit(count))?;
        let mut ids: Vec<String> = Vec::with_capacity(top.len());
        for (_score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr)?;
            if let Some(fid) = engine::get_text(&doc, fields.file_id) {
                ids.push(fid.to_string());
            }
        }
        let st = self.engine.lock();
        let mut entries: Vec<Entry> = ids
            .iter()
            .filter_map(|id| st.mem.files.get(id).map(out_entry))
            .collect();
        drop(st);
        entries.sort_by(|a, b| {
            b.meta
                .updated
                .cmp(&a.meta.updated)
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        entries.truncate(limit);
        Ok(entries)
    }

    /// 整表替换引用边（sync 时调用）。
    pub fn replace_links(&self, edges: &[(String, String)]) -> Result<()> {
        self.engine.refresh_if_external()?;
        let fields = self.engine.fields;
        let set: std::collections::BTreeSet<(String, String)> =
            edges.iter().cloned().collect();
        let mut st = self.engine.lock();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(fields.group, "links"));
            for (src, dst) in &set {
                w.add_document(engine::link_doc(&fields, src, dst))?;
            }
        }
        st.mem.links = set;
        self.engine.mark_dirty();
        Ok(())
    }

    /// 通用派生边表（借鉴 HippoRAG 2 的带来源计数的图）：节点前缀 `file:` / `tag:`。
    /// kind ∈ mention（正文引用）| supersede（旧卡→新卡）| tag（文件→标签）| synonym（相似标签）| synapse（共召回）。
    pub fn rebuild_edges(&self) -> Result<usize> {
        self.engine.refresh_if_external()?;
        let entries = self.all()?;
        let links = self.link_edges()?;
        let synapses = {
            let st = self.engine.lock();
            st.mem.synapses.clone()
        };
        let mut rows: Vec<(String, String, String, f64, String)> = Vec::new();
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        {
            let mut push = |src: String, dst: String, kind: &str, weight: f64, counts: serde_json::Value| {
                if seen.insert((src.clone(), dst.clone(), kind.to_string())) {
                    rows.push((src, dst, kind.to_string(), weight, counts.to_string()));
                }
            };
            for l in &links {
                let key = format!("file:{}", l.src);
                push(
                    format!("file:{}", l.src),
                    format!("file:{}", l.dst),
                    "mention",
                    1.0,
                    json!({ key: 1 }),
                );
            }
            for e in &entries {
                let target = e.meta.supersedes.trim();
                if target.is_empty() {
                    continue;
                }
                if let Some(old) = entries.iter().find(|t| {
                    t.meta.id == target
                        || t.rel_path == target
                        || t.rel_path.rsplit('/').next() == Some(target)
                        || t.title == target
                }) {
                    if old.meta.id != e.meta.id {
                        let key = format!("file:{}", e.meta.id);
                        push(
                            format!("file:{}", old.meta.id),
                            format!("file:{}", e.meta.id),
                            "supersede",
                            1.0,
                            json!({ key: 1 }),
                        );
                    }
                }
            }
            let mut all_tags: Vec<String> = Vec::new();
            for e in &entries {
                let key = format!("file:{}", e.meta.id);
                for t in &e.meta.tags {
                    let norm = synonym::normalize_entity(t);
                    if norm.is_empty() {
                        continue;
                    }
                    push(
                        format!("file:{}", e.meta.id),
                        format!("tag:{norm}"),
                        "tag",
                        1.0,
                        json!({ key.clone(): 1 }),
                    );
                    all_tags.push(norm);
                }
            }
            for syn in synonym::synonym_pairs(&all_tags, synonym::SYNONYM_THRESHOLD, synonym::SYNONYM_MAX_NEIGHBORS) {
                let (a, b) = if syn.a <= syn.b { (syn.a, syn.b) } else { (syn.b, syn.a) };
                push(format!("tag:{a}"), format!("tag:{b}"), "synonym", syn.sim, json!({ "synonym": 1 }));
            }
            for ((a, b), row) in &synapses {
                if row.weight < SYNAPSE_MIN_WEIGHT {
                    continue;
                }
                let w = row.weight;
                let norm_w = (w / SYNAPSE_MAX_WEIGHT).clamp(0.0, 1.0);
                push(
                    format!("file:{a}"),
                    format!("file:{b}"),
                    "synapse",
                    norm_w,
                    json!({ "co_recall": (w * 100.0).round() / 100.0 }),
                );
            }
        }
        let fields = self.engine.fields;
        let mut st = self.engine.lock();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(fields.group, "edges"));
            for (src, dst, kind, weight, counts) in &rows {
                w.add_document(engine::edge_doc(&fields, src, dst, kind, *weight, counts))?;
            }
        }
        st.mem.edges = rows
            .iter()
            .map(|(src, dst, kind, weight, counts)| {
                (
                    (src.clone(), dst.clone(), kind.clone()),
                    GraphEdge {
                        src: src.clone(),
                        dst: dst.clone(),
                        kind: kind.clone(),
                        weight: *weight,
                        source_counts: counts.clone(),
                    },
                )
            })
            .collect();
        self.engine.mark_dirty();
        Ok(rows.len())
    }

    /// 全部通用边（按 src, dst, kind 排序）。
    pub fn edges(&self) -> Result<Vec<GraphEdge>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st.mem.edges.values().cloned().collect())
    }

    /// 边表为空但已有文件时惰性重建一次（旧库迁移 / 直接 upsert 的场景）。
    fn ensure_edges(&self) -> Result<()> {
        let need = {
            let st = self.engine.lock();
            st.mem.edges.is_empty() && !st.mem.files.is_empty()
        };
        if need {
            self.rebuild_edges()?;
        }
        Ok(())
    }

    /// 写入 / 更新一条提案。
    pub fn save_proposal(&self, pr: &Proposal) -> Result<()> {
        self.engine.refresh_if_external()?;
        let fields = self.engine.fields;
        let doc = engine::proposal_doc(&fields, pr)?;
        let mut st = self.engine.lock();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(
                fields.uniq,
                &format!("proposal:{}", pr.id),
            ));
            w.add_document(doc)?;
        }
        st.mem.proposals.insert(pr.id.clone(), pr.clone());
        self.engine.mark_dirty();
        Ok(())
    }

    /// 全部提案（新在前）。
    pub fn proposals(&self) -> Result<Vec<Proposal>> {
        self.engine.sync_view()?;
        let mut v: Vec<Proposal> = {
            let st = self.engine.lock();
            st.mem.proposals.values().cloned().collect()
        };
        v.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(v)
    }

    pub fn proposal(&self, id: &str) -> Result<Option<Proposal>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st.mem.proposals.get(id).cloned())
    }

    /// 待批准提案数。
    pub fn count_pending_proposals(&self) -> Result<usize> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st
            .mem
            .proposals
            .values()
            .filter(|p| p.status == "pending")
            .count())
    }

    /// 当前索引里的引用边。
    pub fn link_edges(&self) -> Result<Vec<LinkEdge>> {
        self.engine.sync_view()?;
        let st = self.engine.lock();
        Ok(st
            .mem
            .links
            .iter()
            .map(|(src, dst)| LinkEdge {
                src: src.clone(),
                dst: dst.clone(),
            })
            .collect())
    }

    /// 块级检索 v2：多路 RRF 融合 + 四因子加权（相关性 / 时效 / 重要度）。
    ///
    /// - 查询词：CJK 二字组 + ASCII 词，先滤虚词（全滤空则回退原词）；
    /// - 三路召回：A 正文+标题 BM25（8:1）、B 标题路径优先 BM25、C 文件元信息（title/task/tags/summary）BM25；
    /// - AND 先查，多词零命中退回 OR；
    /// - 融合：RRF(k=60) 加权（A 1.0 / B 0.6 / C 0.8）；最终分 =
    ///   0.70·norm(RRF) + 0.15·retention + 0.15·norm(importance)，
    ///   norm 为候选集内 min-max（全同分给 0.5）；同分按 rel_path、行号、file_id 稳定排序。
    ///
    /// 默认排除 `status = superseded` 的文件（旧结论不参与召回，借 agentmemory：召回旧事实比召回不到更糟）。
    /// 需要看被替代的旧卡时用 `search_chunks_including(.., true)`。查不到返回空 vec（absent）。
    pub fn search_chunks(&self, query: &str, limit: usize) -> Result<Vec<ChunkHit>> {
        self.search_chunks_filtered(query, limit, &SearchOptions::default())
            .map(|r| r.hits)
    }

    /// 带尺度鲁棒分布置信度的块级检索（`0.7·margin + 0.3·concentration`，CLI/MCP recall 沿用此口径）。
    /// 需要三档（high/medium/low）、强词覆盖率与结构化拒答建议时用 `search_chunks_full`。
    pub fn search_chunks_assessed(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<ChunkHit>, hopfield::Confidence)> {
        self.search_chunks_filtered(query, limit, &SearchOptions::default())
            .map(|r| (r.hits, r.base))
    }

    /// 同 `search_chunks`，`include_superseded = true` 时把被替代的旧卡也纳入召回。
    pub fn search_chunks_including(
        &self,
        query: &str,
        limit: usize,
        include_superseded: bool,
    ) -> Result<Vec<ChunkHit>> {
        let opts = SearchOptions {
            include_superseded,
            ..Default::default()
        };
        self.search_chunks_filtered(query, limit, &opts)
            .map(|r| r.hits)
    }

    /// 双时态近似检索：只返回在 `as_of`（RFC3339 UTC）时刻「可见」的块——
    /// `created <= as_of`；`status = superseded` 的文件仅在其被替代时间（`updated`）晚于 `as_of` 时可见。
    /// 近似口径：只用 created / updated 两个时间戳，不回溯 stale/archived 的历史状态。
    pub fn search_chunks_as_of(
        &self,
        query: &str,
        limit: usize,
        as_of: &str,
    ) -> Result<Vec<ChunkHit>> {
        let opts = SearchOptions {
            include_superseded: true,
            as_of: Some(as_of.to_string()),
            ..Default::default()
        };
        self.search_chunks_filtered(query, limit, &opts)
            .map(|r| r.hits)
    }

    /// 带解释的块级检索：每条命中附带 `explain`（各路名次与贡献、RRF、retention、importance、是否 OR 回退）。
    pub fn search_chunks_explained(&self, query: &str, limit: usize) -> Result<Vec<ChunkHit>> {
        let opts = SearchOptions {
            explain: true,
            ..Default::default()
        };
        self.search_chunks_filtered(query, limit, &opts)
            .map(|r| r.hits)
    }

    /// 完整块级检索：三档置信度 + 强词覆盖率 + 结构化拒答/提示 + 分段计时 + Contextual BM25/PPR 消融开关。
    /// 在 `limit` 截断前统一过滤 `never_inject`（及可选 `quarantine` / `kind` / `status`），保证返回条数足额有效。
    /// 纯只读：不触发 `record_recall`，不污染使用计数与 Hebbian 突触。
    pub fn search_chunks_full(
        &self,
        query: &str,
        limit: usize,
        opts: &SearchOptions,
    ) -> Result<SearchOutcome> {
        let r = self.search_chunks_filtered(query, limit, opts)?;
        Ok(SearchOutcome {
            hits: r.hits,
            confidence: r.feature,
            relaxed: r.relaxed,
            abstain: r.abstain,
            note: r.note,
            tried_queries: r.tried_queries,
            timing: r.timing,
            filtered_never_inject: r.filtered_never_inject,
            corpus_chunks: r.corpus_chunks,
        })
    }

    /// 联想邻居：从种子文件沿 Hebbian 突触边找「常一起被召回」的文件（对称边，按时间衰减）。
    fn synapse_neighbors(&self, seeds: &[String], limit: usize) -> Result<Vec<String>> {
        if seeds.is_empty() {
            return Ok(Vec::new());
        }
        let ts = now();
        let synapses = {
            let st = self.engine.lock();
            st.mem.synapses.clone()
        };
        let mut scores: HashMap<String, f64> = HashMap::new();
        for s in seeds {
            for ((a, b), row) in &synapses {
                if a != s && b != s {
                    continue;
                }
                let other = if a == s { b } else { a };
                if seeds.iter().any(|x| x == other) {
                    continue;
                }
                let w2 = decay_weight(row.weight, &row.updated_at, &ts);
                if w2 >= SYNAPSE_MIN_WEIGHT {
                    *scores.entry(other.clone()).or_insert(0.0) += w2;
                }
            }
        }
        let mut list: Vec<(String, f64)> = scores.into_iter().collect();
        list.sort_by(|x, y| y.1.total_cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        Ok(list.into_iter().take(limit).map(|(id, _)| id).collect())
    }

    fn first_chunk_of(&self, file_id: &str) -> Result<Option<i64>> {
        let st = self.engine.lock();
        Ok(st
            .mem
            .first_chunk
            .get(file_id)
            .copied()
            .filter(|v| *v > 0)
            .map(|v| v as i64))
    }

    fn chunk_file_id(
        &self,
        searcher: &Searcher,
        fields: &Fields,
        chunk_id: i64,
    ) -> Result<Option<String>> {
        let q = TermQuery::new(
            Term::from_field_u64(fields.chunk_id, chunk_id as u64),
            IndexRecordOption::Basic,
        );
        let top = searcher.search(&q, &TopDocs::with_limit(1))?;
        let Some((_, addr)) = top.first() else {
            return Ok(None);
        };
        let doc: TantivyDocument = searcher.doc(*addr)?;
        Ok(engine::get_text(&doc, fields.file_id).map(|s| s.to_string()))
    }

    #[allow(clippy::too_many_arguments)]
    fn chunk_route(
        &self,
        searcher: &Searcher,
        fields: &Fields,
        terms: &[String],
        or_mode: bool,
        w_heading: f32,
        w_text: f32,
        w_context: f32,
        include_superseded: bool,
    ) -> Result<Vec<i64>> {
        let q = chunk_query(
            fields,
            terms,
            or_mode,
            w_heading,
            w_text,
            w_context,
            include_superseded,
        );
        let top = searcher.search(q.as_ref(), &TopDocs::with_limit(ROUTE_TOP_K * 4))?;
        if top.is_empty() {
            return Ok(Vec::new());
        }
        let mut rows: Vec<(f32, i64)> = Vec::with_capacity(top.len());
        for (score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr)?;
            if let Some(cid) = engine::get_u64(&doc, fields.chunk_id) {
                rows.push((score, cid as i64));
            }
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        rows.truncate(ROUTE_TOP_K);
        Ok(rows.into_iter().map(|(_, id)| id).collect())
    }

    /// 路 C：仅文件元信息列（title/task/tags/summary）命中 → 该文件的首个块。
    fn meta_route(
        &self,
        searcher: &Searcher,
        fields: &Fields,
        terms: &[String],
        or_mode: bool,
        include_superseded: bool,
    ) -> Result<Vec<i64>> {
        let q = meta_query(fields, terms, or_mode, include_superseded);
        let top = searcher.search(q.as_ref(), &TopDocs::with_limit(META_ROUTE_TOP_K * 4))?;
        if top.is_empty() {
            return Ok(Vec::new());
        }
        let mut rows: Vec<(f32, String)> = Vec::with_capacity(top.len());
        for (score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr)?;
            if let Some(fid) = engine::get_text(&doc, fields.file_id) {
                rows.push((score, fid.to_string()));
            }
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        rows.truncate(META_ROUTE_TOP_K);
        let firsts: HashMap<String, u64> = {
            let st = self.engine.lock();
            rows.iter()
                .filter_map(|(_, fid)| {
                    st.mem
                        .first_chunk
                        .get(fid)
                        .copied()
                        .map(|v| (fid.clone(), v))
                })
                .collect()
        };
        let mut out = Vec::new();
        for (_, fid) in rows {
            if let Some(&fc) = firsts.get(&fid) {
                if fc > 0 {
                    out.push(fc as i64);
                }
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_lines)]
    fn search_chunks_filtered(
        &self,
        query: &str,
        limit: usize,
        opts: &SearchOptions,
    ) -> Result<InternalSearchResult> {
        let t_start = Instant::now();
        self.engine.sync_view()?;
        let fields = self.engine.fields;
        let searcher = self.engine.searcher();
        let corpus_chunks =
            searcher.search(&engine::raw_term(fields.doc_type, "chunk"), &Count)?;

        let mut timing = SearchTiming::default();
        let mut tried_queries = vec![query.to_string()];
        let mut relaxed = false;

        let tp = Instant::now();
        let raw_terms = query_terms(query);
        let filtered = filter_query_terms(&raw_terms);
        let terms = if filtered.is_empty() { raw_terms } else { filtered };
        let strong_terms = strong_query_terms(&terms);
        let id_tokens = query_identifier_tokens(query);
        timing.t_parse_us = tp.elapsed().as_micros() as u64;

        let include_superseded = opts.include_superseded;
        let stage = 'stage: {
            if terms.is_empty() {
                break 'stage StageOutcome {
                    cands: Vec::new(),
                    contribs: HashMap::new(),
                    lo_r: 0.0,
                    hi_r: 0.0,
                    lo_i: 0.0,
                    hi_i: 0.0,
                    filtered_never_inject: 0,
                };
            }

            // 1) 主 BM25 路（含 context_idx 上下文前缀子句 + OR 放宽）
            let tb = Instant::now();
            let w_ctx = if opts.with_context_route { W_CONTEXT } else { 0.0 };
            let mut primary = self.chunk_route(
                &searcher,
                &fields,
                &terms,
                false,
                8.0,
                1.0,
                w_ctx,
                include_superseded,
            )?;
            let mut or_mode = false;
            if primary.is_empty() && terms.len() > 1 {
                primary = self.chunk_route(
                    &searcher,
                    &fields,
                    &terms,
                    true,
                    8.0,
                    1.0,
                    w_ctx,
                    include_superseded,
                )?;
                relaxed = true;
                or_mode = true;
                tried_queries.push(format!("{query}（OR 放宽）"));
            }
            timing.t_bm25_us = tb.elapsed().as_micros() as u64;

            // 2) 其余召回路：heading / meta / assoc（Hebbian 联想）/ PPR 多跳扩散
            let tr = Instant::now();
            let mut heading = self.chunk_route(
                &searcher,
                &fields,
                &terms,
                or_mode,
                1.0,
                0.0,
                0.0,
                include_superseded,
            )?;
            let mut meta =
                self.meta_route(&searcher, &fields, &terms, or_mode, include_superseded)?;

            let mut assoc: Vec<i64> = Vec::new();
            if !primary.is_empty() {
                let mut seed_files: Vec<String> = Vec::new();
                for cid in primary.iter().take(3).copied() {
                    if let Some(fid) = self.chunk_file_id(&searcher, &fields, cid)? {
                        if !seed_files.contains(&fid) {
                            seed_files.push(fid);
                        }
                    }
                }
                for nb in self.synapse_neighbors(&seed_files, 5)? {
                    if let Some(cid) = self.first_chunk_of(&nb)? {
                        assoc.push(cid);
                    }
                }
            }

            let mut ppr_cands: Vec<i64> = Vec::new();
            if opts.with_ppr {
                let seed_chunks: Vec<i64> = if !primary.is_empty() {
                    primary.iter().take(5).copied().collect()
                } else if !heading.is_empty() {
                    heading.iter().take(5).copied().collect()
                } else {
                    meta.iter().take(5).copied().collect()
                };
                if !seed_chunks.is_empty() {
                    let mut seeds: HashMap<String, f64> = HashMap::new();
                    for (rank0, cid) in seed_chunks.iter().enumerate() {
                        if let Some(fid) = self.chunk_file_id(&searcher, &fields, *cid)? {
                            *seeds.entry(format!("file:{fid}")).or_insert(0.0) +=
                                1.0 / (RRF_K + (rank0 + 1) as f64);
                        }
                    }
                    self.ensure_edges()?;
                    if !seeds.is_empty() {
                        let edges: Vec<GraphEdge> = {
                            let st = self.engine.lock();
                            st.mem.edges.values().cloned().collect()
                        };
                        let mut nodes: Vec<String> = Vec::new();
                        let mut seen_nodes: HashSet<String> = HashSet::new();
                        for e in &edges {
                            for n in [&e.src, &e.dst] {
                                if seen_nodes.insert(n.clone()) {
                                    nodes.push(n.clone());
                                }
                            }
                        }
                        let triples: Vec<(String, String, f64)> = edges
                            .iter()
                            .map(|e| (e.src.clone(), e.dst.clone(), e.weight))
                            .collect();
                        let ranks = ppr::personalized_pagerank(
                            &nodes,
                            &triples,
                            &seeds,
                            ppr::PPR_DAMPING,
                            ppr::PPR_MAX_ITERS,
                            ppr::PPR_TOL,
                        );
                        let mut ranked: Vec<(String, f64)> = ranks
                            .into_iter()
                            .filter(|(n, v)| {
                                n.starts_with("file:")
                                    && *v >= PPR_MIN_MASS
                                    && !seeds.contains_key(n)
                            })
                            .map(|(n, v)| (n["file:".len()..].to_string(), v))
                            .collect();
                        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        for (fid, _) in ranked.into_iter().take(PPR_TOP_K) {
                            let status = {
                                let st = self.engine.lock();
                                st.mem.files.get(&fid).map(|e| e.meta.status)
                            };
                            if !include_superseded && status == Some(Status::Superseded) {
                                continue;
                            }
                            if let Some(cid) = self.first_chunk_of(&fid)? {
                                ppr_cands.push(cid);
                            }
                        }
                    }
                }
            }
            timing.t_routes_us = tr.elapsed().as_micros() as u64;

            // 3) 候选准入过滤（RRF 与 limit 截断前！）：never_inject 永不注入，quarantine/kind/status 按 opts
            let tf = Instant::now();
            let mut all_set: HashSet<i64> = HashSet::new();
            for route in [&primary, &heading, &meta, &assoc, &ppr_cands] {
                all_set.extend(route.iter().copied());
            }
            let mut all_ids: Vec<i64> = all_set.into_iter().collect();
            all_ids.sort_unstable();
            let records = fetch_chunk_records(&searcher, &fields, &all_ids)?;
            let need_files: HashSet<String> =
                records.iter().map(|r| r.file_id.clone()).collect();
            let (entries_map, usage_map) = {
                let st = self.engine.lock();
                let mut em: HashMap<String, Entry> = HashMap::new();
                let mut um: HashMap<String, u64> = HashMap::new();
                for fid in &need_files {
                    if let Some(e) = st.mem.files.get(fid) {
                        em.insert(fid.clone(), e.clone());
                    }
                    if let Some(u) = st.mem.usage.get(fid) {
                        um.insert(fid.clone(), u.hits);
                    }
                }
                (em, um)
            };

            let mut allowed_chunks: HashSet<i64> = HashSet::with_capacity(records.len());
            let mut ni_files: HashSet<String> = HashSet::new();
            for r in &records {
                let Some(entry) = entries_map.get(&r.file_id) else {
                    continue;
                };
                if entry.meta.never_inject {
                    ni_files.insert(r.file_id.clone());
                    continue;
                }
                if !opts.include_quarantine && entry.meta.quarantine {
                    continue;
                }
                if !include_superseded && entry.meta.status == Status::Superseded {
                    continue;
                }
                if let Some(k) = opts.kind.as_deref() {
                    if entry.meta.kind_key() != k {
                        continue;
                    }
                }
                if let Some(s) = opts.status.as_deref() {
                    if entry.meta.status.as_str() != s {
                        continue;
                    }
                }
                allowed_chunks.insert(r.chunk_id as i64);
            }
            primary.retain(|id| allowed_chunks.contains(id));
            heading.retain(|id| allowed_chunks.contains(id));
            meta.retain(|id| allowed_chunks.contains(id));
            assoc.retain(|id| allowed_chunks.contains(id));
            ppr_cands.retain(|id| allowed_chunks.contains(id));
            let filtered_never_inject = ni_files.len();

            // 4) RRF 融合（k=60；路权：正文 1.0 / 标题 0.6 / 元信息 0.8 / 联想 0.5 / 扩散 0.55）
            let mut rrf: HashMap<i64, f64> = HashMap::new();
            let mut contribs: HashMap<i64, Vec<RouteContrib>> = HashMap::new();
            let mut exempt_ids: HashSet<i64> = assoc.iter().copied().collect();
            exempt_ids.extend(ppr_cands.iter().copied());
            for (label, route, w) in [
                ("bm25", &primary, 1.0_f64),
                ("heading", &heading, 0.6),
                ("meta", &meta, 0.8),
                ("assoc", &assoc, 0.5),
                ("ppr", &ppr_cands, PPR_ROUTE_WEIGHT),
            ] {
                for (rank0, id) in route.iter().enumerate() {
                    let contrib = w / (RRF_K + (rank0 + 1) as f64);
                    *rrf.entry(*id).or_insert(0.0) += contrib;
                    contribs.entry(*id).or_default().push(RouteContrib {
                        route: label.into(),
                        rank: rank0 + 1,
                        weight: w,
                        contrib,
                    });
                }
            }

            let mut cands: Vec<Cand> = Vec::new();
            let mut seen_cids: HashSet<i64> = HashSet::new();
            for r in records {
                let chunk_id = r.chunk_id as i64;
                if !allowed_chunks.contains(&chunk_id) || !seen_cids.insert(chunk_id) {
                    continue;
                }
                if !rrf.contains_key(&chunk_id) {
                    continue;
                }
                let Some(entry) = entries_map.get(&r.file_id) else {
                    continue;
                };
                let kind = entry.meta.kind_key().to_string();
                let status = entry.meta.status.as_str().to_string();
                let tags_raw = entry.meta.tags.join("\u{1}");
                let hay = crate::t2s::fold_t2s(&format!(
                    "{} {} {} {} {}",
                    r.heading_path, r.text, entry.title, entry.summary, tags_raw
                ))
                .to_lowercase();
                let usage_hits = usage_map.get(&r.file_id).copied().unwrap_or(0) as u32;
                let rrf_val = *rrf.get(&chunk_id).unwrap_or(&0.0);
                cands.push(Cand {
                    chunk_id,
                    rrf: rrf_val,
                    retention: retention_factor(&entry.meta.updated, &kind),
                    importance: importance_raw(&kind, &status, entry.refs, usage_hits),
                    hay,
                    created: entry.meta.created.clone(),
                    updated_s: entry.meta.updated.clone(),
                    hit: ChunkHit {
                        file_id: r.file_id.clone(),
                        chunk_hash: r.content_hash.clone(),
                        rel_path: entry.rel_path.clone(),
                        title: entry.title.clone(),
                        kind,
                        status,
                        heading_path: r.heading_path.clone(),
                        line_start: r.line_start,
                        line_end: r.line_end,
                        snippet: textio::sanitize_surrogates(&make_snippet(&r.text, query, 70)),
                        score: 0.0,
                        text: r.text.clone(),
                        explain: None,
                        untrusted: entry.meta.untrusted(),
                        stale_source: false,
                        source_note: String::new(),
                    },
                });
            }

            // OR 回退的覆盖率闸门：至少一半强词字面出现；联想/扩散候选豁免
            if relaxed && !cands.is_empty() {
                let need = terms.len().div_ceil(2);
                let terms_l: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
                let strong: Vec<String> = terms
                    .iter()
                    .filter(|t| t.chars().count() >= 2)
                    .map(|t| t.to_lowercase())
                    .collect();
                let need_strong = strong.len().div_ceil(2).min(3);
                cands.retain(|c| {
                    if exempt_ids.contains(&c.chunk_id) {
                        return true;
                    }
                    if strong.is_empty() {
                        terms_l.iter().filter(|t| c.hay.contains(t.as_str())).count() >= need
                    } else {
                        strong.iter().filter(|t| c.hay.contains(t.as_str())).count() >= need_strong
                    }
                });
                let has_direct = cands.iter().any(|c| !exempt_ids.contains(&c.chunk_id));
                if cands.is_empty() || !has_direct {
                    cands.clear();
                }
            }

            // 双时态可见性过滤
            if let Some(at) = opts.as_of.as_deref() {
                cands.retain(|c| as_of_visible(&c.created, &c.updated_s, &c.hit.status, at));
            }

            // 候选集内 min-max 归一（全同分给 0.5）
            let (lo_r, hi_r) = min_max(cands.iter().map(|c| c.rrf));
            let (lo_i, hi_i) = min_max(cands.iter().map(|c| c.importance));
            for c in &mut cands {
                let nr = norm(c.rrf, lo_r, hi_r);
                let ni = norm(c.importance, lo_i, hi_i);
                c.hit.score = W_REL * nr + W_RECENCY * c.retention + W_IMPORTANCE * ni;
            }
            timing.t_fuse_us = tf.elapsed().as_micros() as u64;

            break 'stage StageOutcome {
                cands,
                contribs,
                lo_r,
                hi_r,
                lo_i,
                hi_i,
                filtered_never_inject,
            };
        };

        // 排序、源新鲜度（只对 top limit 的不同文件做文件 I/O 核对，不在锁内读盘）、三档置信度与 Explain
        let tk = Instant::now();
        let mut rrf_sorted: Vec<f64> = stage.cands.iter().map(|c| c.rrf).collect();
        rrf_sorted.sort_by(|a, b| b.total_cmp(a));
        let base = hopfield::assess(&rrf_sorted);

        let mut cands = stage.cands;
        cands.sort_by(|a, b| {
            b.hit
                .score
                .total_cmp(&a.hit.score)
                .then_with(|| a.hit.rel_path.cmp(&b.hit.rel_path))
                .then_with(|| a.hit.line_start.cmp(&b.hit.line_start))
                .then_with(|| a.hit.file_id.cmp(&b.hit.file_id))
        });
        let contribs = stage.contribs;
        let (lo_r, hi_r, lo_i, hi_i) = (stage.lo_r, stage.hi_r, stage.lo_i, stage.hi_i);
        let filtered_never_inject = stage.filtered_never_inject;
        let take_n = limit.max(1);

        // 收集 top 命中的 Meta 后在锁外调用 source_freshness
        let mut top_fids: Vec<String> = Vec::new();
        for c in cands.iter().take(take_n) {
            if !top_fids.contains(&c.hit.file_id) {
                top_fids.push(c.hit.file_id.clone());
            }
        }
        let metas: HashMap<String, Meta> = {
            let st = self.engine.lock();
            top_fids
                .iter()
                .filter_map(|fid| st.mem.files.get(fid).map(|e| (fid.clone(), e.meta.clone())))
                .collect()
        };
        let mut src_info: HashMap<String, (bool, String)> = HashMap::new();
        if let Some(root) = self.project_root_of() {
            for (fid, meta) in &metas {
                let sf = crate::meta_io::source_freshness(&root, meta);
                let stale = (sf.has_source || !meta.source_hash.trim().is_empty()) && !sf.fresh;
                let note = if stale {
                    if sf.reason.trim().is_empty() {
                        "上游源文件已缺失或哈希不匹配（stale_source）".to_string()
                    } else {
                        sf.reason.clone()
                    }
                } else if sf.checked && sf.fresh {
                    "源哈希已核对".to_string()
                } else {
                    String::new()
                };
                src_info.insert(fid.clone(), (stale, note));
            }
        }

        let feature = if let Some(top1) = cands.first() {
            let coverage = query_coverage_of(
                &top1.hit.title,
                &top1.hit.heading_path,
                &top1.hit.text,
                &strong_terms,
            );
            let route_hits = contribs
                .get(&top1.chunk_id)
                .map(|v| v.iter().map(|rc| rc.route.as_str()).collect::<HashSet<_>>().len())
                .unwrap_or(0);
            let exact_id_hit = if id_tokens.is_empty() {
                false
            } else {
                let text_l = crate::t2s::fold_t2s(&top1.hit.text).to_lowercase();
                let title_l = crate::t2s::fold_t2s(&top1.hit.title).to_lowercase();
                let rel_l = top1.hit.rel_path.to_lowercase();
                id_tokens.iter().any(|tok| {
                    let tl = tok.to_lowercase();
                    text_l.contains(tl.as_str())
                        || title_l.contains(tl.as_str())
                        || rel_l.contains(tl.as_str())
                })
            };
            let top1_stale = src_info
                .get(&top1.hit.file_id)
                .map(|(s, _)| *s)
                .unwrap_or(false);
            let mut f = hopfield::assess_features(
                &rrf_sorted,
                coverage,
                route_hits,
                exact_id_hit,
                top1_stale,
            );
            if top1.hit.untrusted {
                if f.tier == "high" {
                    f.tier = "medium".to_string();
                }
                f.reasons.push("来源处于外部隔离区（未核实资料）".to_string());
                f.low = f.tier == "low";
            }
            f
        } else {
            hopfield::assess_features(&rrf_sorted, 0.0, 0, false, false)
        };

        let mut hits: Vec<ChunkHit> = Vec::with_capacity(take_n.min(cands.len()));
        for c in cands.into_iter().take(take_n) {
            let explain = if opts.explain {
                let cand_cov = query_coverage_of(
                    &c.hit.title,
                    &c.hit.heading_path,
                    &c.hit.text,
                    &strong_terms,
                );
                Some(Explain {
                    routes: contribs.get(&c.chunk_id).cloned().unwrap_or_default(),
                    rrf: c.rrf,
                    rrf_norm: norm(c.rrf, lo_r, hi_r),
                    retention: c.retention,
                    importance_raw: c.importance,
                    importance_norm: norm(c.importance, lo_i, hi_i),
                    score: c.hit.score,
                    relaxed,
                    as_of: opts.as_of.clone(),
                    confidence: base.confidence,
                    low_confidence: base.low,
                    confidence_margin: base.margin,
                    confidence_concentration: base.concentration,
                    confidence_tier: feature.tier.clone(),
                    coverage: cand_cov,
                })
            } else {
                None
            };
            let (stale, source_note) =
                src_info.get(&c.hit.file_id).cloned().unwrap_or((false, String::new()));
            let mut h = c.hit;
            h.explain = explain;
            h.stale_source = stale;
            h.source_note = source_note;
            hits.push(h);
        }

        let abstain = feature.abstain || hits.is_empty();
        let kw_suggestion = strong_terms.iter().take(6).cloned().collect::<Vec<_>>().join(" ");
        let note = if hits.is_empty() || abstain {
            let mut s = String::from(
                "未找到足够可信的内容（not_found 建议）：请如实告知用户没有找到，不要编造；可换关键词/错误码或扩大范围重试。",
            );
            if !kw_suggestion.is_empty() {
                s.push_str(&format!(
                    " 可尝试精简为强关键词组合：{kw_suggestion}，或补充具体错误码/文件路径。"
                ));
            }
            s
        } else if feature.tier == "low" {
            let mut s = format!(
                "低置信度提示：检索置信度偏低（{}），不建议直接采信。请核对出处与原文行号、人工复核，或换个说法/补充错误码重试。",
                feature.reasons.join("；")
            );
            if !kw_suggestion.is_empty() {
                s.push_str(&format!(" 可尝试强关键词：{kw_suggestion}。"));
            }
            s
        } else if feature.tier == "medium" {
            String::from("中等置信度：引用时请附出处并核对原文")
        } else {
            String::from("高置信度：可直接引用，建议附带来源行号")
        };

        timing.t_rank_us = tk.elapsed().as_micros() as u64;
        timing.t_total_us = t_start.elapsed().as_micros() as u64;

        Ok(InternalSearchResult {
            hits,
            base,
            feature,
            timing,
            relaxed,
            filtered_never_inject,
            tried_queries,
            abstain,
            note,
            corpus_chunks,
        })
    }

    /// 记录一次召回（使用强化）：`usage` 计数 +1，并对同批命中的前 5 个文件做
    /// Hebbian 突触强化（两两 +1，带时间衰减，上限 8）。
    pub fn record_recall(&self, file_ids: &[String]) -> Result<()> {
        self.engine.refresh_if_external()?;
        let ts = now();
        let mut uniq: Vec<String> = Vec::new();
        for id in file_ids {
            if !id.is_empty() && !uniq.contains(id) {
                uniq.push(id.clone());
            }
        }
        if uniq.is_empty() {
            return Ok(());
        }
        let fields = self.engine.fields;
        let mut guard = self.engine.lock();
        let st: &mut engine::State = &mut guard;
        let top: Vec<String> = uniq.iter().take(5).cloned().collect();
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            for id in &uniq {
                let hits = st.mem.usage.get(id).map(|u| u.hits).unwrap_or(0) + 1;
                st.mem.usage.insert(
                    id.clone(),
                    engine::UsageStat {
                        hits,
                        last_hit_at: ts.clone(),
                    },
                );
                w.delete_term(Term::from_field_text(
                    fields.uniq,
                    &format!("usage:{id}"),
                ));
                w.add_document(engine::usage_doc(&fields, id, hits, &ts))?;
            }
            let has_edges = !st.mem.edges.is_empty();
            for i in 0..top.len() {
                for j in (i + 1)..top.len() {
                    let (a, b) = if top[i] <= top[j] {
                        (top[i].as_str(), top[j].as_str())
                    } else {
                        (top[j].as_str(), top[i].as_str())
                    };
                    let key = (a.to_string(), b.to_string());
                    let weight = match st.mem.synapses.get(&key) {
                        Some(old) => {
                            (decay_weight(old.weight, &old.updated_at, &ts) + 1.0)
                                .min(SYNAPSE_MAX_WEIGHT)
                        }
                        None => 1.0,
                    };
                    st.mem.synapses.insert(
                        key,
                        engine::SynapseRow {
                            weight,
                            updated_at: ts.clone(),
                        },
                    );
                    w.delete_term(Term::from_field_text(
                        fields.uniq,
                        &engine::syn_uniq(a, b),
                    ));
                    w.add_document(engine::syn_doc(&fields, a, b, weight, &ts))?;
                    if has_edges {
                        let norm_w = (weight / SYNAPSE_MAX_WEIGHT).clamp(0.0, 1.0);
                        let counts =
                            json!({ "co_recall": (weight * 100.0).round() / 100.0 }).to_string();
                        let src = format!("file:{a}");
                        let dst = format!("file:{b}");
                        st.mem.edges.insert(
                            (src.clone(), dst.clone(), "synapse".to_string()),
                            GraphEdge {
                                src: src.clone(),
                                dst: dst.clone(),
                                kind: "synapse".into(),
                                weight: norm_w,
                                source_counts: counts.clone(),
                            },
                        );
                        w.delete_term(Term::from_field_text(
                            fields.uniq,
                            &engine::edge_uniq(&src, &dst, "synapse"),
                        ));
                        w.add_document(engine::edge_doc(
                            &fields,
                            &src,
                            &dst,
                            "synapse",
                            norm_w,
                            &counts,
                        ))?;
                    }
                }
            }
        }
        self.engine.mark_soft_dirty();
        Ok(())
    }

    /// 内容完全相同的文件分组。
    pub fn duplicates(&self) -> Result<Vec<DuplicateGroup>> {
        let entries = self.all()?;
        let mut by_hash: HashMap<String, Vec<Entry>> = HashMap::new();
        for e in entries {
            if e.meta.hash.is_empty() {
                continue;
            }
            by_hash.entry(e.meta.hash.clone()).or_default().push(e);
        }
        let mut groups: Vec<DuplicateGroup> = by_hash
            .into_iter()
            .filter(|(_, v)| v.len() > 1)
            .map(|(hash, mut v)| {
                v.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
                DuplicateGroup {
                    hash,
                    bytes: v.iter().map(|e| e.size).sum(),
                    paths: v.into_iter().map(|e| e.rel_path).collect(),
                }
            })
            .collect();
        groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.hash.cmp(&b.hash)));
        Ok(groups)
    }

    pub fn count_by_status(&self) -> Result<Vec<(String, i64)>> {
        self.engine.sync_view()?;
        let mut counts: HashMap<String, i64> = HashMap::new();
        {
            let st = self.engine.lock();
            for e in st.mem.files.values() {
                *counts
                    .entry(e.meta.status.as_str().to_string())
                    .or_default() += 1;
            }
        }
        let mut v: Vec<(String, i64)> = counts.into_iter().collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(v)
    }

    pub fn log(&self, file_id: &str, action: &str, detail: &str) -> Result<()> {
        self.engine.refresh_if_external()?;
        let fields = self.engine.fields;
        let ev = Event {
            at: now(),
            file_id: file_id.to_string(),
            action: action.to_string(),
            detail: detail.to_string(),
        };
        let mut st = self.engine.lock();
        let seq = st.counters.event + 1;
        let doc = engine::event_doc(&fields, seq, &ev)?;
        {
            let w = engine::writer_slot(&self.engine.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(fields.uniq, &format!("event:{seq}")));
            w.add_document(doc)?;
        }
        st.counters.event = seq;
        st.counters_dirty = true;
        st.mem.events.push(ev);
        self.engine.mark_dirty();
        Ok(())
    }

    pub fn events(&self, file_id: Option<&str>, limit: usize) -> Result<Vec<Event>> {
        self.engine.sync_view()?;
        let mut out: Vec<Event> = {
            let st = self.engine.lock();
            st.mem
                .events
                .iter()
                .filter(|e| file_id.is_none_or(|f| e.file_id == f))
                .cloned()
                .collect()
        };
        out.reverse();
        out.truncate(limit);
        Ok(out)
    }
}

/// 命中片段：围绕首次命中位置取窗口，换行压成空格，两端截断加省略号。
fn make_snippet(text: &str, query: &str, radius: usize) -> String {
    let flat: Vec<char> = text.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
    let q: Vec<char> = query.trim().chars().collect();
    let mut at = find_seq(&flat, &q);
    if at.is_none() {
        for term in query_terms(query) {
            let tc: Vec<char> = term.chars().collect();
            if let Some(p) = find_seq(&flat, &tc) {
                at = Some(p);
                break;
            }
        }
    }
    let at = at.unwrap_or(0);
    let start = at.saturating_sub(radius);
    let end = (start + radius * 2 + q.len().max(1)).min(flat.len());
    let mut s = String::new();
    if start > 0 {
        s.push('…');
    }
    s.extend(&flat[start..end]);
    if end < flat.len() {
        s.push('…');
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 大小写不敏感的子序列查找，返回字符下标。
fn find_seq(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let norm = |c: char| c.to_lowercase().next().unwrap_or(c);
    let target: Vec<char> = needle.iter().map(|c| norm(*c)).collect();
    (0..=hay.len() - needle.len()).find(|&i| {
        hay[i..i + needle.len()]
            .iter()
            .enumerate()
            .all(|(j, c)| norm(*c) == target[j])
    })
}

// ── 检索 v2 常量与打分（借鉴 Marguerite：kb/fusion.rs 的 RRF k=60、memory/retrieval.rs 的四因子加权） ──

const RRF_K: f64 = 60.0;
const ROUTE_TOP_K: usize = 50;
const META_ROUTE_TOP_K: usize = 20;
/// 最终分权重：相关性 0.70 + 时效 0.15 + 重要度 0.15
const W_REL: f64 = 0.70;
const W_RECENCY: f64 = 0.15;
const W_IMPORTANCE: f64 = 0.15;

/// 查询虚词表（中英）：过滤后若为空则回退原词。
const STOP_WORDS: &[&str] = &[
    "the", "a", "an", "of", "to", "in", "on", "for", "and", "or", "is", "are", "was", "were",
    "be", "with", "by", "at", "from", "as", "it", "this", "that",
    "的", "了", "是", "在", "和", "与", "及", "或", "有", "就", "不", "也", "这", "那", "我",
    "你", "他", "它", "们", "吗", "呢", "啊", "吧", "被", "把", "让", "给", "对", "从", "到",
    "为", "以", "于", "之", "其", "而", "且", "但", "等", "个", "中", "上", "下",
    "什么", "怎么", "如何", "为什么", "哪些", "是否", "一下", "这个", "那个", "我们", "你们",
    "他们", "可以", "需要", "应该",
];

pub(crate) fn filter_query_terms(terms: &[String]) -> Vec<String> {
    terms
        .iter()
        .filter(|t| {
            let low = t.to_ascii_lowercase();
            !STOP_WORDS.contains(&low.as_str())
        })
        .cloned()
        .collect()
}

/// 候选块对查询强词的覆盖率：`title + heading_path + text`（繁简折叠 + 小写）中包含强词的比例。
fn query_coverage_of(title: &str, heading_path: &str, text: &str, strong_terms: &[String]) -> f64 {
    if strong_terms.is_empty() {
        return 1.0;
    }
    let hay = crate::t2s::fold_t2s(&format!("{title} {heading_path} {text}")).to_lowercase();
    let hit_cnt = strong_terms.iter().filter(|t| hay.contains(t.as_str())).count();
    hit_cnt as f64 / strong_terms.len() as f64
}

/// 强词列表：过滤虚词后的词项中取字符数 ≥2 的词（去重、小写），若全为单字则回退全部去重词项。
/// 与 OR 覆盖闸门同一强词哲学，供覆盖率特征、改写建议与 grep 基线关键词提取共用。
pub(crate) fn strong_query_terms(terms: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for t in terms {
        if t.chars().count() >= 2 {
            let low = t.to_lowercase();
            if seen.insert(low.clone()) {
                out.push(low);
            }
        }
    }
    if out.is_empty() {
        for t in terms {
            let low = t.to_lowercase();
            if seen.insert(low.clone()) {
                out.push(low);
            }
        }
    }
    out
}

/// 提取查询中的「精确标识符」token（已转小写）：
/// 路径（含 `/` 或 `\`）、常见源码/文档扩展名文件、全大写错误码（含数字/下划线或长度 ≥6，如 ERR_4091 / ECONNRESET），
/// 以及引号包裹的短语（`"..."` / `` `...` `` / `「...」`）。用于 exact_identifier_hit 特征。
pub(crate) fn query_identifier_tokens(query: &str) -> Vec<String> {
    const EXTS: [&str; 22] = [
        ".rs", ".py", ".md", ".js", ".ts", ".go", ".java", ".c", ".cpp", ".toml", ".json", ".yaml",
        ".yml", ".sh", ".ps1", ".sql", ".txt", ".mdx", ".tsx", ".jsx", ".kt", ".xml",
    ];
    const TRIM_CHARS: &[char] = &[
        '"', '\'', '`', '(', ')', '[', ']', '{', '}', ',', ';', ':', '：', '，', '。', '？', '?', '!', '！', '、',
    ];
    let mut out: Vec<String> = Vec::new();
    let mut push_uniq = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };

    for (open, close) in [('"', '"'), ('「', '」'), ('`', '`')] {
        let mut rest = query;
        while let Some(s) = rest.find(open) {
            let after = &rest[s + open.len_utf8()..];
            if let Some(e) = after.find(close) {
                let phrase = after[..e].trim();
                if phrase.chars().count() >= 2 {
                    push_uniq(phrase.to_lowercase());
                }
                rest = &after[e + close.len_utf8()..];
            } else {
                break;
            }
        }
    }

    for raw in query.split_whitespace() {
        let tok = raw.trim_matches(|c: char| TRIM_CHARS.contains(&c));
        if tok.is_empty() {
            continue;
        }
        let low = tok.to_ascii_lowercase();
        let is_path = (tok.contains('/') || tok.contains('\\')) && tok.chars().count() >= 3;
        let has_ext = EXTS.iter().any(|ext| low.ends_with(ext));
        let len_ok = tok.len() >= 4;
        let all_caps_code = len_ok
            && tok.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && tok.chars().any(|c| c.is_ascii_uppercase())
            && (tok.contains('_') || tok.chars().any(|c| c.is_ascii_digit()) || tok.len() >= 6);
        if is_path || has_ext || all_caps_code {
            push_uniq(low);
        }
    }
    out
}

// ── 联想记忆（Hebbian 突触）与检索解释 ──────────────────────────────────

/// Hebbian 突触权重上限；低于 `SYNAPSE_MIN_WEIGHT` 视为剪枝；每 6 小时按 ×0.9 衰减
const SYNAPSE_MAX_WEIGHT: f64 = 8.0;
const SYNAPSE_MIN_WEIGHT: f64 = 0.05;
const SYNAPSE_DECAY_INTERVAL_HOURS: f64 = 6.0;
const SYNAPSE_DECAY_FACTOR: f64 = 0.9;
/// 使用强化（usage.hits）到重要度的系数
const USAGE_IMPORTANCE_WEIGHT: f64 = 0.15;

fn decay_weight(w: f64, from_iso: &str, now_iso: &str) -> f64 {
    let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
    let (Some(a), Some(b)) = (parse(from_iso), parse(now_iso)) else {
        return w;
    };
    let hours = (b - a).num_seconds().max(0) as f64 / 3600.0;
    let intervals = (hours / SYNAPSE_DECAY_INTERVAL_HOURS).floor().min(64.0);
    w * SYNAPSE_DECAY_FACTOR.powf(intervals)
}

/// 单路贡献：哪条路、第几名、路权、`weight/(60+rank)`。
#[derive(Debug, Clone, Serialize)]
pub struct RouteContrib {
    pub route: String,
    pub rank: usize,
    pub weight: f64,
    pub contrib: f64,
}

/// 检索分数分解（`search_chunks_explained` / `qb recall --explain`）。
#[derive(Debug, Clone, Serialize, Default)]
pub struct Explain {
    pub routes: Vec<RouteContrib>,
    pub rrf: f64,
    pub rrf_norm: f64,
    pub retention: f64,
    pub importance_raw: f64,
    pub importance_norm: f64,
    pub score: f64,
    pub relaxed: bool,
    pub as_of: Option<String>,
    /// 查询级检索置信度（尺度鲁棒：0.7·优势间隔 + 0.3·质量集中度；评估前 8 个候选）
    pub confidence: f64,
    /// 置信度 < 0.35：命中分散，建议人工复核
    pub low_confidence: bool,
    /// top1 相对优势 (s1−s2)/s1
    #[serde(default)]
    pub confidence_margin: f64,
    /// 质量集中度（HHI 归一化）
    #[serde(default)]
    pub confidence_concentration: f64,
    /// 三档置信度标签（`high` / `medium` / `low`，查询级特征融合评估；上方 confidence/low_confidence 保持尺度鲁棒分布口径以兼容 CLI/MCP）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub confidence_tier: String,
    /// 该候选块对查询强词的覆盖率 [0,1]
    #[serde(default)]
    pub coverage: f64,
}

/// 扩散路（PPR 多跳）路权、取前 K 个非种子文件、最小质量阈值
const PPR_ROUTE_WEIGHT: f64 = 0.55;
const PPR_TOP_K: usize = 3;
const PPR_MIN_MASS: f64 = 0.01;

/// 双时态可见性近似：created <= as_of；被替代的旧卡在替代时间（updated）之后才不可见。
fn as_of_visible(created: &str, updated: &str, status: &str, as_of: &str) -> bool {
    if !created.is_empty() && created > as_of {
        return false;
    }
    if status == "superseded" && !updated.is_empty() && updated <= as_of {
        return false;
    }
    true
}

fn age_days_f(iso: &str) -> f64 {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(t) => {
            let secs = (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64;
            (secs / 86_400.0).max(0.0)
        }
        Err(_) => 0.0,
    }
}

/// 时效：半衰期衰减 `exp(-age / S)`，`S = 半衰期 / ln2`。
/// 半衰期：doc/card/script 90 天，report 14 天，log 7 天（借 memory/curve.rs 的 exp 衰减形式）。
fn retention_factor(updated_iso: &str, kind: &str) -> f64 {
    let half_life_days = match kind {
        "report" => 14.0,
        "log" => 7.0,
        "card" | "doc" | "script" => 90.0,
        _ => 30.0,
    };
    let s = half_life_days / std::f64::consts::LN_2;
    (-age_days_f(updated_iso) / s).exp()
}

/// 重要度原始分（候选集内再 min-max 归一）：引用度 + 类型权重 + 状态加成（借 memory/importance.rs 的可解释信号）。
fn importance_raw(kind: &str, status: &str, refs: u32, usage_hits: u32) -> f64 {
    let refs_part = 0.35 * (1.0 + refs as f64).ln();
    let usage_part = USAGE_IMPORTANCE_WEIGHT * (1.0 + usage_hits as f64).ln();
    let kind_part = match kind {
        "card" => 1.0,
        "doc" => 0.6,
        "script" => 0.5,
        "report" => 0.4,
        "log" => 0.2,
        _ => 0.3,
    };
    let status_part = match status {
        "active" => 0.3,
        "draft" => 0.0,
        "stale" => -0.2,
        "archived" => 0.0,
        "superseded" => -0.5,
        "trashed" => -1.0,
        _ => 0.0,
    };
    refs_part + usage_part + kind_part + status_part
}

fn min_max<I: Iterator<Item = f64>>(it: I) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in it {
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    if lo.is_infinite() {
        (0.0, 0.0)
    } else {
        (lo, hi)
    }
}

fn norm(v: f64, lo: f64, hi: f64) -> f64 {
    if hi - lo < 1e-12 {
        0.5
    } else {
        (v - lo) / (hi - lo)
    }
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn age_days(iso: &str) -> i64 {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(t) => (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_days(),
        Err(_) => 0,
    }
}

pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

/// 索引侧分词：CJK 连续段输出「单字 + 相邻二元组」，其余原样输出。
pub fn index_tokens(text: &str) -> String {
    let folded = crate::t2s::fold_t2s(text);
    let mut out = String::with_capacity(folded.len() * 2);
    let mut run: Vec<char> = Vec::new();

    for ch in folded.chars() {
        if is_cjk(ch) {
            run.push(ch);
            continue;
        }
        flush_index_run(&run, &mut out);
        run.clear();
        out.push(ch);
    }
    flush_index_run(&run, &mut out);
    out
}

fn flush_index_run(run: &[char], out: &mut String) {
    if run.is_empty() {
        return;
    }
    // CJK 段前必须与前面的非 CJK 字符（如紧挨着的数字/字母）隔开，
    // 否则 `据9存` 会被 FTS 当成一个 token `9存`，查询 `存`/`9` 都命中不了。
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
    for c in run {
        out.push(*c);
        out.push(' ');
    }
    for w in run.windows(2) {
        out.push(w[0]);
        out.push(w[1]);
        out.push(' ');
    }
}

/// 查询侧分词，与索引侧对齐。
pub fn query_terms(query: &str) -> Vec<String> {
    let folded = crate::t2s::fold_t2s(query);
    let mut terms = Vec::new();
    let mut cjk: Vec<char> = Vec::new();
    let mut word = String::new();

    for ch in folded.chars() {
        if is_cjk(ch) {
            flush_word(&mut word, &mut terms);
            cjk.push(ch);
        } else if ch.is_alphanumeric() {
            flush_cjk(&mut cjk, &mut terms);
            word.push(ch);
        } else {
            flush_cjk(&mut cjk, &mut terms);
            flush_word(&mut word, &mut terms);
        }
    }
    flush_cjk(&mut cjk, &mut terms);
    flush_word(&mut word, &mut terms);
    terms
}

fn flush_cjk(run: &mut Vec<char>, terms: &mut Vec<String>) {
    if run.is_empty() {
        return;
    }
    if run.len() == 1 {
        terms.push(run[0].to_string());
    } else {
        for w in run.windows(2) {
            terms.push(format!("{}{}", w[0], w[1]));
        }
    }
    run.clear();
}

fn flush_word(word: &mut String, terms: &mut Vec<String>) {
    if !word.is_empty() {
        terms.push(std::mem::take(word));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clear_path(path: &std::path::Path) {
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else if path.exists() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn fresh_index(name: &str) -> Index {
        let dir = std::env::temp_dir().join("quillbox-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        clear_path(&path);
        Index::open(&path).unwrap()
    }

    fn fresh_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("quillbox-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        clear_path(&path);
        path
    }

    #[test]
    fn cjk_indexing_emits_unigrams_and_bigrams() {
        let tokens = index_tokens("数据库迁移");
        assert!(tokens.contains("数 据 库 迁 移"));
        assert!(tokens.contains("数据 据库 库迁 迁移"));
    }

    #[test]
    fn query_terms_align_with_index() {
        assert_eq!(query_terms("数据库"), vec!["数据", "据库"]);
        assert_eq!(query_terms("缓存 cache"), vec!["缓存", "cache"]);
        assert_eq!(query_terms("a"), vec!["a"]);
    }

    #[test]
    fn property_document_exactly_equal_to_query_always_matches() {
        // 端到端性质：把随机串当正文索引后，用同一串检索必须命中（整文档 + 块级都要命中）
        // 覆盖 index_tokens（CJK 单字+二元组）、query_terms、FTS5 unicode61 标点切分的对齐。
        // 分批写入/查询/删除：每批只触发一次提交，保持 400 个随机样例全部校验的同时避免 400 次 fsync。
        let alphabet: Vec<char> = "数据库缓存雪崩abZ09 _-，。.x1".chars().collect();
        let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        let idx = fresh_index("index-property.db");

        let mut checked = 0;
        let mut i = 0usize;
        while i < 400 {
            let batch_end = (i + 25).min(400);
            let mut batch: Vec<(String, Entry)> = Vec::new();
            for j in i..batch_end {
                let len = 1 + next() % 14;
                let mut q = String::new();
                for _ in 0..len {
                    q.push(alphabet[next() % alphabet.len()]);
                }
                if query_terms(&q).is_empty() {
                    continue;
                }
                let entry = Entry {
                    rel_path: format!(".quillbox/docs/p{j}.md"),
                    title: "t".into(),
                    size: 1,
                    meta: Meta {
                        id: format!("qb-prop-{j}"),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                idx.upsert(&entry, &q).unwrap();
                batch.push((q, entry));
            }
            for (q, entry) in &batch {
                let hits = idx.search(q, 64).unwrap();
                assert!(
                    hits.iter().any(|h| h.rel_path == entry.rel_path),
                    "文档等于查询时必须命中: q={q:?}"
                );
                let chunks = idx.search_chunks(q, 64).unwrap();
                assert!(
                    chunks.iter().any(|h| h.rel_path == entry.rel_path),
                    "块级检索也应命中: q={q:?}"
                );
                checked += 1;
            }
            for (_, entry) in &batch {
                idx.remove(&entry.rel_path).unwrap();
            }
            i = batch_end;
        }
        assert!(idx.all().unwrap().is_empty());
        assert!(checked > 200, "有效样例过少: {checked}");
    }

    #[test]
    fn engine_restart_reads_committed_data_and_delete_consistency() {
        let path = fresh_path("index-restart.db");
        let e = Entry {
            rel_path: ".quillbox/docs/重启.md".into(),
            title: "重启".into(),
            size: 8,
            meta: Meta {
                id: "qb-restart".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        let proposal = Proposal {
            id: "pr-test".into(),
            kind: "gc".into(),
            status: "pending".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            ..Default::default()
        };
        let chunk_hash;
        {
            let idx = Index::open(&path).unwrap();
            idx.upsert(&e, "# 重启\n\n持久化内容。\n").unwrap();
            idx.stamp_manifest().unwrap();
            idx.record_recall(&["qb-restart".into()]).unwrap();
            idx.save_proposal(&proposal).unwrap();
            idx.log("qb-restart", "created", "x").unwrap();
            idx.replace_links(&[("qb-restart".into(), "qb-other".into())]).unwrap();
            let hits = idx.search_chunks("持久化", 5).unwrap();
            assert_eq!(hits.len(), 1);
            chunk_hash = hits[0].chunk_hash.clone();
            idx.set_status("qb-restart", Status::Active, "2026-01-02T00:00:00Z")
                .unwrap();
            assert_eq!(
                idx.get("qb-restart").unwrap().unwrap().meta.status,
                Status::Active
            );
            assert!(idx.by_path(&e.rel_path).unwrap().is_some());
        }
        {
            let idx = Index::open(&path).unwrap();
            let got = idx.get("qb-restart").unwrap().unwrap();
            assert_eq!(got.title, "重启");
            assert!(idx.by_path(&e.rel_path).unwrap().is_some());
            let hits = idx.search_chunks("持久化", 5).unwrap();
            assert_eq!(hits[0].chunk_hash, chunk_hash);
            assert!(idx.manifest_status().unwrap().ok);
            assert_eq!(idx.proposal("pr-test").unwrap().unwrap().kind, "gc");
            assert_eq!(idx.count_pending_proposals().unwrap(), 1);
            assert_eq!(idx.events(Some("qb-restart"), 10).unwrap().len(), 1);
            assert_eq!(idx.link_edges().unwrap().len(), 1);
            // set_status → superseded 后默认检索不可见、include 可见，重启后一致
            idx.set_status("qb-restart", Status::Superseded, "2026-01-03T00:00:00Z")
                .unwrap();
            assert!(idx.search_chunks("持久化", 5).unwrap().is_empty());
            assert_eq!(
                idx.search_chunks_including("持久化", 5, true).unwrap().len(),
                1
            );
            idx.remove(&e.rel_path).unwrap();
            assert!(idx.get("qb-restart").unwrap().is_none());
            assert!(idx.by_path(&e.rel_path).unwrap().is_none());
            assert!(idx.search_chunks_including("持久化", 5, true).unwrap().is_empty());
            assert!(idx.search("持久化", 5).unwrap().is_empty());
        }
        {
            let idx = Index::open(&path).unwrap();
            assert!(idx.all().unwrap().is_empty());
            assert!(idx.search_chunks_including("持久化", 5, true).unwrap().is_empty());
            assert_eq!(idx.events(None, 10).unwrap().len(), 1, "remove 不清 events");
            assert_eq!(idx.proposal("pr-test").unwrap().unwrap().kind, "gc");
            assert!(idx.link_edges().unwrap().is_empty());
        }
    }

    #[test]
    fn search_finds_chinese_content() {
        let idx = fresh_index("index-search.db");

        let entry = Entry {
            rel_path: ".quillbox/docs/a.md".into(),
            size: 10,
            title: "登录模块".into(),
            summary: String::new(),
            ..Default::default()
        };
        idx.upsert(&entry, "这里记录了数据库迁移的坑").unwrap();

        let hits = idx.search("数据库", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, ".quillbox/docs/a.md");

        let hits = idx.search("迁移", 10).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn chunk_search_returns_heading_path_lines_and_snippet() {
        let idx = fresh_index("index-chunks.db");

        let entry = Entry {
            rel_path: ".quillbox/docs/ops.md".into(),
            title: "运维手册".into(),
            size: 10,
            ..Default::default()
        };
        let body = "# 缓存\n\n## 雪崩处理\n\nTTL 同时过期会导致缓存雪崩，需要加随机抖动。\n";
        idx.upsert(&entry, body).unwrap();

        let hits = idx.search_chunks("缓存雪崩", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].heading_path, "缓存 > 雪崩处理");
        assert_eq!((hits[0].line_start, hits[0].line_end), (3, 5));
        assert!(hits[0].snippet.contains("雪崩"), "snippet = {}", hits[0].snippet);
        assert_eq!(hits[0].rel_path, ".quillbox/docs/ops.md");

        // 标题路径同样可检索
        let by_heading = idx.search_chunks("雪崩处理", 5).unwrap();
        assert!(!by_heading.is_empty());

        // 查不到就是空（absent），不是报错
        assert!(idx.search_chunks("完全不存在的词汇组合", 5).unwrap().is_empty());

        // remove 后块一并清掉
        idx.remove(".quillbox/docs/ops.md").unwrap();
        assert!(idx.search_chunks("缓存雪崩", 5).unwrap().is_empty());
    }

    #[test]
    fn search_chunks_v2_relaxes_and_matches_metadata_route() {
        let idx = fresh_index("index-v2.db");

        let a = Entry {
            rel_path: ".quillbox/docs/压测结论.md".into(),
            title: "压测结论".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&a, "# 压测结论\n\n缓存雪崩排查记录：TTL 同时过期。\n").unwrap();

        // 1) AND 零命中 → OR 回退（缓存 命中，冰川 不命中）
        let hits = idx.search_chunks("缓存 冰川", 5).unwrap();
        assert!(hits.iter().any(|h| h.rel_path == ".quillbox/docs/压测结论.md"), "OR 回退应命中: {hits:?}");

        // 2) 虚词过滤：加「的」不影响命中
        let hits2 = idx.search_chunks("的 缓存雪崩", 5).unwrap();
        assert!(hits2.iter().any(|h| h.rel_path == ".quillbox/docs/压测结论.md"));

        // 3) 元信息路：词只出现在 tags 里也能召回（取该文件首块）
        let b = Entry {
            rel_path: ".quillbox/docs/无关键词正文.md".into(),
            title: "无关标题".into(),
            size: 1,
            meta: Meta {
                tags: vec!["熔断".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&b, "# 无关标题\n\n正文没有那个词。\n").unwrap();
        let hits = idx.search_chunks("熔断", 5).unwrap();
        let hit = hits
            .iter()
            .find(|h| h.rel_path == ".quillbox/docs/无关键词正文.md")
            .expect("tags 命中应召回");
        assert_eq!(hit.heading_path, "无关标题");
    }

    #[test]
    fn search_chunks_v2_weights_active_referenced_docs_higher() {
        let idx = fresh_index("index-v2-weight.db");

        let active = Entry {
            rel_path: ".quillbox/docs/a.md".into(),
            title: "A".into(),
            size: 1,
            refs: 2,
            meta: Meta {
                id: "qb-active-a".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        let draft = Entry {
            rel_path: ".quillbox/docs/b.md".into(),
            title: "B".into(),
            size: 1,
            refs: 0,
            meta: Meta {
                id: "qb-draft-b".into(),
                status: Status::Draft,
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&active, "# A\n\n缓存策略说明。\n").unwrap();
        idx.upsert(&draft, "# A\n\n缓存策略说明。\n").unwrap();

        let hits = idx.search_chunks("缓存策略", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].rel_path, ".quillbox/docs/a.md", "active + 被引用 应排前");
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn search_chunks_excludes_superseded_by_default() {
        let idx = fresh_index("index-v2-superseded.db");

        let old = Entry {
            rel_path: ".quillbox/cards/旧卡.md".into(),
            title: "旧卡".into(),
            size: 1,
            meta: Meta {
                id: "qb-old-card".into(),
                kind: Kind::Card,
                status: Status::Superseded,
                ..Default::default()
            },
            ..Default::default()
        };
        let new = Entry {
            rel_path: ".quillbox/cards/新卡.md".into(),
            title: "新卡".into(),
            size: 1,
            meta: Meta {
                id: "qb-new-card".into(),
                kind: Kind::Card,
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&old, "# 旧卡\n\n## 结论\n\n- 随机抖动（证据：a.md）\n").unwrap();
        idx.upsert(&new, "# 新卡\n\n## 结论\n\n- 随机抖动 + 预热（证据：a.md）\n").unwrap();

        let hits = idx.search_chunks("随机抖动", 10).unwrap();
        assert_eq!(hits.len(), 1, "被替代的旧卡默认不参与召回: {hits:?}");
        assert_eq!(hits[0].rel_path, ".quillbox/cards/新卡.md");

        let all = idx.search_chunks_including("随机抖动", 10, true).unwrap();
        assert_eq!(all.len(), 2, "显式 include_superseded 时旧卡可见");
    }

    #[test]
    fn search_chunks_as_of_filters_by_visibility() {
        let idx = fresh_index("index-asof.db");
        let old = Entry {
            rel_path: ".quillbox/cards/旧卡.md".into(),
            title: "旧卡".into(),
            size: 1,
            meta: Meta {
                id: "qb-old".into(),
                kind: Kind::Card,
                status: Status::Superseded,
                created: "2026-01-01T00:00:00Z".into(),
                updated: "2026-06-01T00:00:00Z".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let new = Entry {
            rel_path: ".quillbox/cards/新卡.md".into(),
            title: "新卡".into(),
            size: 1,
            meta: Meta {
                id: "qb-new".into(),
                kind: Kind::Card,
                status: Status::Active,
                created: "2026-06-01T00:00:00Z".into(),
                updated: "2026-06-01T00:00:00Z".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&old, "# 旧卡\n\n## 结论\n\n- 随机抖动 20%（证据：a.md）\n").unwrap();
        idx.upsert(&new, "# 新卡\n\n## 结论\n\n- 随机抖动 25%（证据：a.md）\n").unwrap();

        let at = |t: &str| -> Vec<String> {
            idx.search_chunks_as_of("随机抖动", 10, t)
                .unwrap()
                .into_iter()
                .map(|h| h.rel_path)
                .collect()
        };
        assert_eq!(at("2026-03-01T00:00:00Z"), vec![".quillbox/cards/旧卡.md"], "3 月：新卡未写，旧卡仍有效");
        assert_eq!(at("2026-07-01T00:00:00Z"), vec![".quillbox/cards/新卡.md"], "7 月：旧卡已被替代");
        assert_eq!(at("2026-12-31T00:00:00Z"), vec![".quillbox/cards/新卡.md"]);
        assert_eq!(idx.search_chunks("随机抖动", 10).unwrap().len(), 1, "当下只看得到新卡");
    }

    #[test]
    fn traditional_and_simplified_match_each_other() {
        let idx = fresh_index("index-t2s.db");
        let trad = Entry {
            rel_path: ".quillbox/docs/舊文檔.md".into(),
            title: "舊文檔".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&trad, "# 舊文檔\n\n數據庫緩存雪崩時要加隨機抖動。\n").unwrap();
        // 简体查询命中文档（索引侧已折叠）
        assert!(!idx.search_chunks("缓存雪崩", 5).unwrap().is_empty());
        // 繁体查询（查询侧折叠）同样命中
        assert!(!idx.search_chunks("緩存雪崩", 5).unwrap().is_empty());
        // 简体文档 + 繁体查询
        let simp = Entry {
            rel_path: ".quillbox/docs/新文档.md".into(),
            title: "新文档".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&simp, "# 新文档\n\n数据库缓存策略说明。\n").unwrap();
        assert!(idx
            .search_chunks("數據庫緩存", 5)
            .unwrap()
            .iter()
            .any(|h| h.rel_path == ".quillbox/docs/新文档.md"));
    }

    #[test]
    fn explain_breaks_down_score_and_reports_routes() {
        let idx = fresh_index("index-explain.db");
        let e = Entry {
            rel_path: ".quillbox/docs/ops.md".into(),
            title: "运维手册".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&e, "# 缓存\n\n## 雪崩处理\n\nTTL 同时过期会导致缓存雪崩，需要加随机抖动。\n").unwrap();

        let hits = idx.search_chunks_explained("缓存雪崩", 5).unwrap();
        assert_eq!(hits.len(), 1);
        let ex = hits[0].explain.as_ref().expect("explain 应被填充");
        assert!(ex.routes.iter().any(|r| r.route == "bm25"), "{:?}", ex.routes);
        assert!(ex.rrf > 0.0);
        assert!(
            (ex.score - (ex.rrf_norm * 0.70 + ex.retention * 0.15 + ex.importance_norm * 0.15)).abs() < 1e-9
        );
        // 默认检索不填 explain
        assert!(idx.search_chunks("缓存雪崩", 5).unwrap()[0].explain.is_none());
    }

    #[test]
    fn hebbian_synapse_recall_and_usage_boost() {
        let idx = fresh_index("index-synapse.db");
        let a = Entry {
            rel_path: ".quillbox/docs/a.md".into(),
            title: "编码规范".into(),
            size: 1,
            meta: Meta {
                id: "qb-a".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        let b = Entry {
            rel_path: ".quillbox/docs/b.md".into(),
            title: "部署手册".into(),
            size: 1,
            meta: Meta {
                id: "qb-b".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&a, "# 编码规范\n\n缩进使用四个空格，变量命名用 snake_case。\n").unwrap();
        idx.upsert(&b, "# 部署手册\n\n发布前先打标签，再执行灰度发布流程。\n").unwrap();

        // 未建立联想时：查“缩进 命名”只有 a
        let hits = idx.search_chunks("缩进 命名", 10).unwrap();
        assert!(hits.iter().any(|h| h.file_id == "qb-a"));
        assert!(hits.iter().all(|h| h.file_id != "qb-b"));

        // 模拟多次一起被召回（Hebbian：fire together, wire together）
        for _ in 0..5 {
            idx.record_recall(&["qb-a".into(), "qb-b".into()]).unwrap();
        }

        // 再查：b 通过联想路被带出（与查询零字面重合）
        let hits = idx.search_chunks_explained("缩进 命名", 10).unwrap();
        let nb = hits.iter().find(|h| h.file_id == "qb-b").expect("联想路应带出 b");
        let ex = nb.explain.as_ref().unwrap();
        assert!(ex.routes.iter().any(|r| r.route == "assoc"), "{:?}", ex.routes);
        // usage：5 次命中进入了重要度
        assert!(ex.importance_raw > importance_raw("doc", "active", 0, 0));
    }

    #[test]
    fn ppr_multi_hop_reaches_tag_linked_document_and_edges_carry_source_counts() {
        let idx = fresh_index("index-ppr.db");
        let mk = |id: &str, rel: &str, title: &str, tags: Vec<String>| Entry {
            rel_path: rel.into(),
            title: title.into(),
            size: 1,
            meta: Meta {
                id: id.into(),
                status: Status::Active,
                tags,
                ..Default::default()
            },
            ..Default::default()
        };
        let a = mk("qb-a", ".quillbox/docs/a.md", "缓存排查", vec!["缓存雪崩".into()]);
        let b = mk("qb-b", ".quillbox/docs/b.md", "缓存预热", vec!["缓存雪崩".into()]);
        let c = mk("qb-c", ".quillbox/docs/c.md", "应急预案", vec!["缓存雪崩处理".into()]);
        let d = mk("qb-d", ".quillbox/docs/d.md", "发布流程", vec!["灰度发布".into()]);
        idx.upsert(&a, "# 缓存排查\n\nTTL 集中过期引发雪崩，需要给过期时间加随机抖动。\n").unwrap();
        idx.upsert(&b, "# 缓存预热\n\n启动时批量加载热点 key，避免冷启动打穿数据库。\n").unwrap();
        idx.upsert(&c, "# 应急预案\n\n故障发生后切流降级并回滚最近一次变更。\n").unwrap();
        idx.upsert(&d, "# 发布流程\n\n灰度发布先切百分之五流量观察十分钟。\n").unwrap();
        let n = idx.rebuild_edges().unwrap();
        assert!(n >= 5, "应有 tag/synonym 等边: {n}");

        let edges = idx.edges().unwrap();
        let has = |kind: &str, s: &str, d: &str| {
            edges.iter().any(|e| e.kind == kind && e.src == s && e.dst == d)
        };
        assert!(has("tag", "file:qb-a", "tag:缓存雪崩"));
        assert!(has("tag", "file:qb-b", "tag:缓存雪崩"));
        assert!(
            edges.iter().any(|e| e.kind == "synonym"
                && e.src == "tag:缓存雪崩"
                && e.dst == "tag:缓存雪崩处理"),
            "{:?}",
            edges.iter().map(|e| (&e.kind, &e.src, &e.dst)).collect::<Vec<_>>()
        );
        assert!(edges.iter().all(|e| e.source_counts.starts_with('{') && e.source_counts.contains(':')));

        // 查询只字面命中 a；b（共享标签 1 跳）与 c（同义标签 2 跳）经 PPR 扩散路被带出；d 无关不出现
        let hits = idx.search_chunks_explained("雪崩 抖动", 10).unwrap();
        assert_eq!(hits[0].file_id, "qb-a");
        let c_hit = hits.iter().find(|h| h.file_id == "qb-c").expect("c 应由同义标签多跳召回");
        assert!(
            c_hit.explain.as_ref().unwrap().routes.iter().any(|r| r.route == "ppr"),
            "{:?}",
            c_hit.explain.as_ref().unwrap().routes
        );
        assert!(hits.iter().any(|h| h.file_id == "qb-b"));
        assert!(hits.iter().all(|h| h.file_id != "qb-d"), "无关文档不应被扩散带出");
    }

    #[test]
    fn confidence_is_low_for_dispersed_hits_and_high_for_clear_winner() {
        let idx = fresh_index("index-conf.db");
        let mk = |id: &str, rel: &str, title: &str| Entry {
            rel_path: rel.into(),
            title: title.into(),
            size: 1,
            meta: Meta {
                id: id.into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        for (i, name) in ["方案一", "方案二", "方案三"].iter().enumerate() {
            let rel = format!(".quillbox/docs/{name}.md");
            let e = mk(&format!("qb-{}", i + 1), &rel, name);
            let body = format!("# {name}\n\n灰度发布流程说明：先切百分之五流量，观察十分钟再放量。\n");
            idx.upsert(&e, &body).unwrap();
        }
        // 分散：三篇几乎同分的命中 → 低置信度
        let (hits, conf) = idx.search_chunks_assessed("灰度发布 流程", 10).unwrap();
        assert!(hits.len() >= 3, "{hits:?}");
        assert!(conf.candidates >= 3);
        assert!(conf.low, "同分多候选应判低置信度: {conf:?}");
        assert!(conf.confidence < 0.35, "{conf:?}");

        // 明确赢家：加入只此一篇命中的独特词文档 → 高置信度
        let e = mk("qb-4", ".quillbox/docs/雪崩.md", "雪崩预案");
        idx.upsert(&e, "# 雪崩预案\n\n熔断器降级时返回兜底数据，并告警值班。\n").unwrap();
        let (hits, conf) = idx.search_chunks_assessed("熔断器 兜底", 10).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(!conf.low && conf.confidence > 0.9, "{conf:?}");
    }

    #[test]
    fn content_addressed_chunk_hash_is_stable_across_rebuild_and_manifest_detects_drift() {
        let db1 = fresh_path("index-manifest-1.db");
        let db2 = fresh_path("index-manifest-2.db");
        let idx = Index::open(&db1).unwrap();
        let e = Entry {
            rel_path: ".quillbox/docs/m.md".into(),
            title: "清单".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&e, "# 缓存\n\nTTL 加随机抖动可以避免雪崩。\n").unwrap();
        let h1 = idx.search_chunks("随机抖动", 5).unwrap()[0].chunk_hash.clone();
        assert!(h1.starts_with("chk-") && h1.len() == 4 + 16, "{h1}");
        // 重建同一内容 → 同 hash
        idx.upsert(&e, "# 缓存\n\nTTL 加随机抖动可以避免雪崩。\n").unwrap();
        let h2 = idx.search_chunks("随机抖动", 5).unwrap()[0].chunk_hash.clone();
        assert_eq!(h1, h2);
        // 另一个索引/项目内同内容 → 同 hash（内容寻址，不依赖库位置与顺序）
        let idx2 = Index::open(&db2).unwrap();
        idx2.upsert(&e, "# 缓存\n\nTTL 加随机抖动可以避免雪崩。\n").unwrap();
        assert_eq!(idx2.search_chunks("随机抖动", 5).unwrap()[0].chunk_hash, h1);
        // 改一个字符 → hash 变化
        idx.upsert(&e, "# 缓存\n\nTTL 加随机抖动可以避免缓存雪崩。\n").unwrap();
        let h3 = idx.search_chunks("随机抖动", 5).unwrap()[0].chunk_hash.clone();
        assert_ne!(h1, h3);

        // manifest：缺失 → 不通过；stamp 后通过；任一身份变化 → 不通过（fail-closed）
        let st = idx.manifest_status().unwrap();
        assert!(!st.ok && st.mismatches.iter().any(|m| m.contains("缺失")));
        idx.stamp_manifest().unwrap();
        let st = idx.manifest_status().unwrap();
        assert!(st.ok && !st.built_at.is_empty(), "{st:?}");
        {
            let mut st = idx.engine.lock();
            st.mem
                .manifest
                .as_mut()
                .unwrap()
                .insert("scoring".into(), "v0".into());
        }
        let st = idx.manifest_status().unwrap();
        assert!(!st.ok && st.mismatches.iter().any(|m| m.contains("scoring")), "{st:?}");
    }

    #[test]
    fn or_fallback_requires_strong_terms_so_long_cjk_queries_stay_absent() {
        let idx = fresh_index("index-strong-gate.db");
        // 文档包含查询的所有单字（被空格隔开，不构成二元组），旧闸门会误判为命中
        let e = Entry {
            rel_path: ".quillbox/docs/噪音.md".into(),
            title: "噪音".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&e, "# 噪音\n\n量 子 纠 缠 火 箭 回 收 推 进 剂 的 一 些 说 明 文 字。\n").unwrap();
        let hits = idx.search_chunks("量子纠缠与火箭回收推进剂", 5).unwrap();
        assert!(hits.is_empty(), "强词覆盖率不足应保持 absent: {hits:?}");

        // 正常 OR 回退仍工作（命中一半强词）
        let b = Entry {
            rel_path: ".quillbox/docs/缓存.md".into(),
            title: "缓存".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&b, "# 缓存\n\nTTL 过期引发缓存问题。\n").unwrap();
        let hits = idx.search_chunks("缓存 冰川", 5).unwrap();
        assert!(hits.iter().any(|h| h.rel_path == ".quillbox/docs/缓存.md"), "OR 回退应命中: {hits:?}");

        // 长自然语言问句：只要命中 ≥2 个强词（如「商业模式」「定价策略」）即可经 OR 回退召回
        let c = Entry {
            rel_path: ".quillbox/docs/商业计划.md".into(),
            title: "商业计划".into(),
            size: 1,
            ..Default::default()
        };
        idx.upsert(&c, "# 商业计划\n\n本产品采用订阅制订阅与增值服务相结合的定价策略，面向教师与学校提供商业化方案。\n").unwrap();
        let hits = idx.search_chunks("这个产品的商业模式和定价策略是什么，如何赚钱", 5).unwrap();
        assert!(hits.iter().any(|h| h.rel_path == ".quillbox/docs/商业计划.md"), "长问句应能召回: {hits:?}");
    }

    #[test]
    fn confidence_large_corpus_clear_leader_and_tie_plateau() {
        let idx = fresh_index("index-conf-large.db");
        let mk = |id: &str, rel: &str, title: &str, tags: Vec<String>| Entry {
            rel_path: rel.into(),
            title: title.into(),
            size: 1,
            meta: Meta { id: id.into(), status: Status::Active, tags, ..Default::default() },
            ..Default::default()
        };
        // 40 篇背景噪音：每篇只含一次查询词「雪崩」，正文较长
        for i in 0..40 {
            let rel = format!(".quillbox/docs/noise{i:02}.md");
            let e = mk(&format!("qb-n{i}"), &rel, &format!("日志{i:02}"), vec![]);
            // 首段（摘要来源）不含查询词，让噪音文档只走 bm25 一路、不触发 meta/heading 多路加权
            let body = format!(
                "# 日志{i:02}\n\n{}本次仅简单记录一次雪崩相关现象，其余内容为常规巡检信息。\n",
                "例行巡检记录，设备状态正常，网络连通性良好，未发现异常。".repeat(8)
            );
            idx.upsert(&e, &body).unwrap();
        }
        // 1 篇明确赢家：标题/标签/正文/标题路径多路命中「雪崩」
        let target = mk("qb-win", ".quillbox/docs/雪崩预案.md", "雪崩预案", vec!["雪崩".into()]);
        idx.upsert(&target, "# 雪崩预案\n\n雪崩 雪崩 雪崩：缓存雪崩应急预案与抖动方案，故障时切流降级。\n").unwrap();
        let (hits, conf) = idx.search_chunks_assessed("雪崩", 10).unwrap();
        assert_eq!(hits[0].file_id, "qb-win", "明确赢家应排第一");
        assert!(!conf.low, "大语料多路命中的明确赢家不应判低置信: {conf:?}");
        assert!(conf.confidence > 0.2 && conf.margin > 0.3, "优势间隔应明显: {conf:?}");

        // 再建 5 篇同分并列文档（仅 bm25 一路且内容几乎一致）→ 查询「并列词」判低置信
        for i in 0..5 {
            let rel = format!(".quillbox/docs/tie{i}.md");
            let e = mk(&format!("qb-t{i}"), &rel, &format!("并列{i}"), vec![]);
            let body = format!("# 并列{i}\n\n并列词 并列词 并列词 并列词 并列词 并列词 并列词 并列词 并列词 {i}\n");
            idx.upsert(&e, &body).unwrap();
        }
        let (hits, conf) = idx.search_chunks_assessed("并列词", 10).unwrap();
        assert!(hits.len() >= 5);
        assert!(conf.low, "同分并列应判低置信: {conf:?}");
        assert!(conf.confidence < 0.2, "{conf:?}");
    }
}

#[cfg(test)]
mod wave1_tests {
    use super::*;
    use crate::project::Project;

    fn project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-wave1-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn contextual_bm25_ranks_path_context_and_ablation_disables_it() {
        assert_eq!(MANIFEST_SCHEMA, "3");
        assert!(SCORING_ID.ends_with(";ctx"));

        let (_root, p) = project("ctx-bm25");
        let idx = p.index().unwrap();
        assert!(idx.manifest_status().unwrap().ok);

        let a = Entry {
            rel_path: ".quillbox/docs/db-migration/rollback-runbook.md".into(),
            title: "注意事项".into(),
            size: 80,
            meta: Meta {
                id: "qb-ctx-a".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        let b = Entry {
            rel_path: ".quillbox/docs/general/ops-notes.md".into(),
            title: "日常说明".into(),
            size: 80,
            meta: Meta {
                id: "qb-ctx-b".into(),
                status: Status::Active,
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&a, "## 注意事项\n\n它必须在低峰期执行，否则锁表会阻塞写入。\n")
            .unwrap();
        idx.upsert(&b, "## 日常记录\n\n它必须在低峰期执行，锁表现象曾在压测里被记录。\n")
            .unwrap();

        // 查询含文件/目录上下文词 rollback / runbook 与正文词「锁表」：A 因 context_idx 排到第一
        let on = idx
            .search_chunks_full("rollback runbook 锁表", 10, &SearchOptions::default())
            .unwrap();
        assert!(!on.hits.is_empty());
        assert_eq!(on.hits[0].rel_path, a.rel_path, "上下文前缀应让 A 排第一: {on:?}");
        assert!(on.hits[0].text.contains("它必须在低峰期执行"));
        assert!(!on.hits[0].text.contains("rollback"), "context_idx 不得混入展示正文");
        assert!(
            !on.hits[0].snippet.to_lowercase().contains("rollback"),
            "snippet 不得包含上下文前缀词: {}",
            on.hits[0].snippet
        );

        // 纯上下文查询（正文完全不含 rollback/runbook）也能召回，但关闭 context_route 后消失
        let pure_on = idx
            .search_chunks_full("rollback runbook", 10, &SearchOptions::default())
            .unwrap();
        assert_eq!(
            pure_on.hits.first().map(|h| h.rel_path.as_str()),
            Some(a.rel_path.as_str()),
            "{pure_on:?}"
        );
        let pure_off = idx
            .search_chunks_full(
                "rollback runbook",
                10,
                &SearchOptions {
                    with_context_route: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            pure_off.hits.iter().all(|h| h.rel_path != a.rel_path),
            "关闭上下文路后纯路径词查询不应再靠 context_idx 命中 A: {pure_off:?}"
        );

        // 父目录名 token（db-migration → db / migration）同样进入上下文前缀
        let dir_q = idx
            .search_chunks_full("db migration 锁表", 5, &SearchOptions::default())
            .unwrap();
        assert_eq!(
            dir_q.hits.first().map(|h| h.rel_path.as_str()),
            Some(a.rel_path.as_str())
        );
        assert!(dir_q.timing.t_total_us >= dir_q.timing.t_parse_us);
        assert!(dir_q.corpus_chunks >= 2);
    }

    #[test]
    fn never_inject_excluded_before_limit_across_all_chunk_searches() {
        let (_root, p) = project("never-inject");
        let idx = p.index().unwrap();

        for i in 0..4 {
            let e = Entry {
                rel_path: format!(".quillbox/docs/secret-{i}.md"),
                title: format!("内部草稿{i}"),
                size: 50,
                meta: Meta {
                    id: format!("qb-ni-{i}"),
                    status: Status::Active,
                    created: "2026-01-01T00:00:00Z".into(),
                    updated: "2026-01-01T00:00:00Z".into(),
                    never_inject: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            idx.upsert(&e, "紫罗兰密钥轮换暗号 紫罗兰密钥轮换暗号 紫罗兰密钥轮换暗号")
                .unwrap();
        }
        let visible = Entry {
            rel_path: ".quillbox/docs/visible.md".into(),
            title: "公开手册".into(),
            size: 50,
            meta: Meta {
                id: "qb-normal".into(),
                status: Status::Active,
                created: "2026-01-01T00:00:00Z".into(),
                updated: "2026-01-01T00:00:00Z".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&visible, "紫罗兰密钥轮换暗号 的正常公开操作说明。")
            .unwrap();

        let hits = idx.search_chunks("紫罗兰密钥轮换暗号", 10).unwrap();
        assert_eq!(hits.len(), 1, "never_inject 即使 BM25 更高也永不注入: {hits:?}");
        assert_eq!(hits[0].file_id, "qb-normal");

        assert!(idx
            .search_chunks_including("紫罗兰密钥轮换暗号", 10, true)
            .unwrap()
            .iter()
            .all(|h| h.file_id == "qb-normal"));
        assert!(idx
            .search_chunks_as_of("紫罗兰密钥轮换暗号", 10, "2026-12-31T00:00:00Z")
            .unwrap()
            .iter()
            .all(|h| h.file_id == "qb-normal"));
        let full = idx
            .search_chunks_full("紫罗兰密钥轮换暗号", 10, &SearchOptions::default())
            .unwrap();
        assert_eq!(full.hits.len(), 1);
        assert!(full.filtered_never_inject >= 1, "{full:?}");

        // kind / status / explain 过滤在 limit 前生效
        let script = Entry {
            rel_path: ".quillbox/scripts/rotate.py".into(),
            title: "轮换脚本".into(),
            size: 50,
            meta: Meta {
                id: "qb-script".into(),
                kind: Kind::Script,
                status: Status::Draft,
                created: "2026-01-01T00:00:00Z".into(),
                updated: "2026-01-01T00:00:00Z".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&script, "紫罗兰密钥轮换暗号 脚本实现").unwrap();
        let by_kind = idx
            .search_chunks_full(
                "紫罗兰密钥轮换暗号",
                5,
                &SearchOptions {
                    kind: Some("script".into()),
                    explain: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!by_kind.hits.is_empty());
        assert!(by_kind.hits.iter().all(|h| h.kind == "script"));
        assert!(by_kind.hits.iter().all(|h| h.explain.is_some()));
        assert!(!by_kind.hits[0]
            .explain
            .as_ref()
            .unwrap()
            .confidence_tier
            .is_empty());

        let by_status = idx
            .search_chunks_full(
                "紫罗兰密钥轮换暗号",
                5,
                &SearchOptions {
                    status: Some("active".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!by_status.hits.is_empty());
        assert!(by_status.hits.iter().all(|h| h.status == "active"));
    }

    #[test]
    fn stale_source_quarantine_and_abstain_notes_are_honest() {
        let (root, p) = project("freshness");
        std::fs::write(root.join("upstream.txt"), "上游版本一").unwrap();
        let idx = p.index().unwrap();

        let s = Entry {
            rel_path: ".quillbox/docs/stale-doc.md".into(),
            title: "配额冻结开关".into(),
            size: 60,
            meta: Meta {
                id: "qb-stale".into(),
                status: Status::Active,
                source_path: "upstream.txt".into(),
                source_hash: "0000000000000000000000000000000000000000000000000000000000000000".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&s, "# 配额冻结开关\n\n配额冻结开关必须在低峰期打开并记录审计日志。\n")
            .unwrap();

        let out = idx
            .search_chunks_full("配额冻结开关", 5, &SearchOptions::default())
            .unwrap();
        assert_eq!(out.hits.first().map(|h| h.file_id.as_str()), Some("qb-stale"));
        assert!(out.hits[0].stale_source, "源哈希不一致应标 stale_source: {out:?}");
        assert!(!out.hits[0].source_note.is_empty());
        assert_ne!(out.confidence.tier, "high", "stale top1 不得给 high 置信");
        assert!(out.confidence.reasons.iter().any(|r| r.contains("stale_source")));
        assert!(!out.note.is_empty());
        assert!(out.timing.t_total_us >= out.timing.t_rank_us);
        assert!(!out.tried_queries.is_empty());

        let ex = idx.search_chunks_explained("配额冻结开关", 5).unwrap();
        assert!(ex[0].explain.as_ref().unwrap().coverage > 0.5);
        assert!(!ex[0].explain.as_ref().unwrap().confidence_tier.is_empty());

        // 隔离区来源标 untrusted 且 high 封顶 medium，可用 include_quarantine=false 排除
        let q = Entry {
            rel_path: ".quillbox/docs/quarantine.md".into(),
            title: "外部摘录".into(),
            size: 50,
            meta: Meta {
                id: "qb-quar".into(),
                status: Status::Active,
                quarantine: true,
                ..Default::default()
            },
            ..Default::default()
        };
        idx.upsert(&q, "翡翠熔断阈值 是 翡翠熔断阈值 外部摘录中唯一提到的规则。")
            .unwrap();
        let qo = idx
            .search_chunks_full("翡翠熔断阈值", 5, &SearchOptions::default())
            .unwrap();
        assert_eq!(qo.hits.first().map(|h| h.file_id.as_str()), Some("qb-quar"));
        assert!(qo.hits[0].untrusted);
        assert_ne!(qo.confidence.tier, "high");
        assert!(qo.confidence.reasons.iter().any(|r| r.contains("隔离区")));

        let qo_excl = idx
            .search_chunks_full(
                "翡翠熔断阈值",
                5,
                &SearchOptions {
                    include_quarantine: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(qo_excl.hits.iter().all(|h| h.file_id != "qb-quar"));

        // 空白查询 → 无候选 → abstain=true 且 note 必含不编造建议
        let empty_q = idx
            .search_chunks_full("   ", 5, &SearchOptions::default())
            .unwrap();
        assert!(empty_q.hits.is_empty() && empty_q.abstain);
        assert!(empty_q.confidence.low && empty_q.confidence.tier == "low");
        assert!(empty_q.note.contains("不要编造"));

        // SearchOptions Default 契约
        let def = SearchOptions::default();
        assert!(def.include_quarantine && def.with_context_route && def.with_ppr);
        assert!(!def.include_superseded && !def.explain);
        assert!(def.kind.is_none() && def.status.is_none() && def.as_of.is_none());

        // 标识符提取单元断言
        let ids = query_identifier_tokens("ERR_4091 与 src/main.rs 以及 \"回滚步骤\"");
        assert!(ids.contains(&"err_4091".to_string()), "{ids:?}");
        assert!(ids.contains(&"src/main.rs".to_string()), "{ids:?}");
        assert!(ids.contains(&"回滚步骤".to_string()), "{ids:?}");
    }
}
