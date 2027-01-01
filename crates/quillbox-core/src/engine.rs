//! Tantivy 检索引擎层：单索引文档 schema、共享实例注册表、写入缓冲与元数据镜像缓存。
//!
//! 设计要点：
//! - 一个目录型 Tantivy 索引承载 files / chunks / usage / synapses / links / edges /
//!   proposals / events / meta 全部实体（`doc_type` 区分，`uniq` 为删除键，`group` 批量删除键）；
//! - 同一路径在进程内共享一个 `Engine`（`Arc`，注册表持 `Weak`），读者走 mmap 无锁快照；
//! - 写操作只追加/删除文档并更新元数据镜像缓存，标记 `dirty`；任意读入口先 `commit` + `reload`，
//!   因此批量 `upsert` 只产生一次提交；`Engine` 销毁时兜底提交，避免丢失已写入但未刷盘的数据。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use serde::{Deserialize, Serialize};
use tantivy::collector::{Count, TopDocs};
use tantivy::query::{Query, TermQuery};
use tantivy::schema::{
    Field, IndexRecordOption, NumericOptions, OwnedValue, Schema, TantivyDocument,
    TextFieldIndexing, TextOptions,
};
use tantivy::{IndexReader, IndexWriter, ReloadPolicy, Searcher, Term};

use crate::error::{Error, Result};
use crate::index::GraphEdge;
use crate::model::{Entry, Event, Proposal};

const TOKEN_FILE: &str = ".qb-engine-token";
const COMMIT_FILE: &str = ".qb-engine-commit";
const WRITER_HEAP: usize = 128_000_000;

/// 索引字段句柄（创建/打开时按名字解析一次，之后复用）。
#[derive(Clone, Copy)]
pub(crate) struct Fields {
    pub doc_type: Field,
    pub uniq: Field,
    pub group: Field,
    pub file_id: Field,
    pub rel_path: Field,
    pub status: Field,
    pub chunk_id: Field,
    pub idx: Field,
    pub first_chunk: Field,
    pub line_start: Field,
    pub line_end: Field,
    pub heading_path: Field,
    pub text: Field,
    pub content_hash: Field,
    pub body: Field,
    pub data: Field,
    pub value: Field,
    pub weight: Field,
    pub updated_at: Field,
    pub syn_a: Field,
    pub syn_b: Field,
    pub hits: Field,
    pub last_hit_at: Field,
    pub node_src: Field,
    pub node_dst: Field,
    pub kind: Field,
    pub source_counts: Field,
    pub seq: Field,
    pub heading_idx: Field,
    pub text_idx: Field,
    pub title_idx: Field,
    pub task_idx: Field,
    pub tags_idx: Field,
    pub summary_idx: Field,
    pub body_idx: Field,
    /// Contextual BM25 专用上下文前缀索引列（不存储，展示正文保持纯块文本）
    pub context_idx: Field,
}

fn raw_opts(stored: bool) -> TextOptions {
    let o = TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer("raw")
            .set_index_option(IndexRecordOption::Basic)
            .set_fieldnorms(false),
    );
    if stored {
        o.set_stored()
    } else {
        o
    }
}

fn token_opts() -> TextOptions {
    TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer("whitespace")
            .set_index_option(IndexRecordOption::WithFreqs)
            .set_fieldnorms(true),
    )
}

fn stored_text_opts() -> TextOptions {
    TextOptions::default().set_stored()
}

fn u64_stored() -> NumericOptions {
    NumericOptions::default().set_stored()
}

fn u64_indexed_stored() -> NumericOptions {
    NumericOptions::default().set_stored().set_indexed()
}

fn f64_stored() -> NumericOptions {
    NumericOptions::default().set_stored()
}

fn build_schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let f = Fields {
        doc_type: b.add_text_field("doc_type", raw_opts(false)),
        uniq: b.add_text_field("uniq", raw_opts(false)),
        group: b.add_text_field("group", raw_opts(false)),
        file_id: b.add_text_field("file_id", raw_opts(true)),
        rel_path: b.add_text_field("rel_path", raw_opts(false)),
        status: b.add_text_field("status", raw_opts(false)),
        chunk_id: b.add_u64_field("chunk_id", u64_indexed_stored()),
        idx: b.add_u64_field("idx", u64_stored()),
        first_chunk: b.add_u64_field("first_chunk", u64_stored()),
        line_start: b.add_u64_field("line_start", u64_stored()),
        line_end: b.add_u64_field("line_end", u64_stored()),
        heading_path: b.add_text_field("heading_path", stored_text_opts()),
        text: b.add_text_field("text", stored_text_opts()),
        content_hash: b.add_text_field("content_hash", stored_text_opts()),
        body: b.add_text_field("body", stored_text_opts()),
        data: b.add_text_field("data", stored_text_opts()),
        value: b.add_text_field("value", stored_text_opts()),
        weight: b.add_f64_field("weight", f64_stored()),
        updated_at: b.add_text_field("updated_at", stored_text_opts()),
        syn_a: b.add_text_field("syn_a", raw_opts(true)),
        syn_b: b.add_text_field("syn_b", raw_opts(true)),
        hits: b.add_u64_field("hits", u64_stored()),
        last_hit_at: b.add_text_field("last_hit_at", stored_text_opts()),
        node_src: b.add_text_field("node_src", raw_opts(true)),
        node_dst: b.add_text_field("node_dst", raw_opts(true)),
        kind: b.add_text_field("kind", raw_opts(true)),
        source_counts: b.add_text_field("source_counts", stored_text_opts()),
        seq: b.add_u64_field("seq", u64_stored()),
        heading_idx: b.add_text_field("heading_idx", token_opts()),
        text_idx: b.add_text_field("text_idx", token_opts()),
        title_idx: b.add_text_field("title_idx", token_opts()),
        task_idx: b.add_text_field("task_idx", token_opts()),
        tags_idx: b.add_text_field("tags_idx", token_opts()),
        summary_idx: b.add_text_field("summary_idx", token_opts()),
        body_idx: b.add_text_field("body_idx", token_opts()),
        context_idx: b.add_text_field("context_idx", token_opts()),
    };
    (b.build(), f)
}

fn fields_from_schema(schema: &Schema) -> Result<Fields> {
    let gf = |name: &str| -> Result<Field> {
        schema
            .get_field(name)
            .map_err(|_| Error::Engine(format!("索引 schema 缺少字段：{name}")))
    };
    Ok(Fields {
        doc_type: gf("doc_type")?,
        uniq: gf("uniq")?,
        group: gf("group")?,
        file_id: gf("file_id")?,
        rel_path: gf("rel_path")?,
        status: gf("status")?,
        chunk_id: gf("chunk_id")?,
        idx: gf("idx")?,
        first_chunk: gf("first_chunk")?,
        line_start: gf("line_start")?,
        line_end: gf("line_end")?,
        heading_path: gf("heading_path")?,
        text: gf("text")?,
        content_hash: gf("content_hash")?,
        body: gf("body")?,
        data: gf("data")?,
        value: gf("value")?,
        weight: gf("weight")?,
        updated_at: gf("updated_at")?,
        syn_a: gf("syn_a")?,
        syn_b: gf("syn_b")?,
        hits: gf("hits")?,
        last_hit_at: gf("last_hit_at")?,
        node_src: gf("node_src")?,
        node_dst: gf("node_dst")?,
        kind: gf("kind")?,
        source_counts: gf("source_counts")?,
        seq: gf("seq")?,
        heading_idx: gf("heading_idx")?,
        text_idx: gf("text_idx")?,
        title_idx: gf("title_idx")?,
        task_idx: gf("task_idx")?,
        tags_idx: gf("tags_idx")?,
        summary_idx: gf("summary_idx")?,
        body_idx: gf("body_idx")?,
        context_idx: gf("context_idx")?,
    })
}

/// 检索用词归一化：与 `index_tokens` 对齐（CJK 单字+二元组），再按 FTS unicode61 口径
/// 以非字母数字切分并小写化，最终输出空格分隔的 token 串（whitespace tokenizer 直接索引）。
pub(crate) fn engine_tokens(text: &str) -> String {
    let raw = crate::index::index_tokens(text);
    let mut out = String::with_capacity(raw.len());
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut String| {
        if cur.is_empty() {
            return;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        for ch in cur.chars().flat_map(|c| c.to_lowercase()) {
            out.push(ch);
        }
        cur.clear();
    };
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

pub(crate) fn get_text(doc: &TantivyDocument, field: Field) -> Option<&str> {
    match doc.get_first(field) {
        Some(OwnedValue::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

pub(crate) fn get_u64(doc: &TantivyDocument, field: Field) -> Option<u64> {
    match doc.get_first(field) {
        Some(OwnedValue::U64(v)) => Some(*v),
        Some(OwnedValue::I64(v)) => u64::try_from(*v).ok(),
        _ => None,
    }
}

pub(crate) fn get_f64(doc: &TantivyDocument, field: Field) -> Option<f64> {
    match doc.get_first(field) {
        Some(OwnedValue::F64(v)) => Some(*v),
        Some(OwnedValue::U64(v)) => Some(*v as f64),
        Some(OwnedValue::I64(v)) => Some(*v as f64),
        _ => None,
    }
}

pub(crate) fn raw_term(field: Field, value: &str) -> TermQuery {
    TermQuery::new(
        Term::from_field_text(field, value),
        IndexRecordOption::Basic,
    )
}

pub(crate) fn fetch_all(searcher: &Searcher, query: &dyn Query) -> Result<Vec<TantivyDocument>> {
    let count = searcher.search(query, &Count)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let top = searcher.search(query, &TopDocs::with_limit(count))?;
    let mut docs = Vec::with_capacity(top.len());
    for (_score, addr) in top {
        let doc: TantivyDocument = searcher.doc(addr)?;
        docs.push(doc);
    }
    Ok(docs)
}

pub(crate) fn fetch_by_uniq(
    searcher: &Searcher,
    fields: &Fields,
    uniq: &str,
) -> Result<Option<TantivyDocument>> {
    let q = raw_term(fields.uniq, uniq);
    let top = searcher.search(&q, &TopDocs::with_limit(1))?;
    let Some((_, addr)) = top.first() else {
        return Ok(None);
    };
    let doc: TantivyDocument = searcher.doc(*addr)?;
    Ok(Some(doc))
}

pub(crate) fn syn_uniq(a: &str, b: &str) -> String {
    format!("syn:{a}\x1f{b}")
}

pub(crate) fn edge_uniq(src: &str, dst: &str, kind: &str) -> String {
    format!("edge:{src}\x1f{dst}\x1f{kind}")
}

pub(crate) fn link_uniq(src: &str, dst: &str) -> String {
    format!("link:{src}\x1f{dst}")
}

pub(crate) fn file_doc(
    f: &Fields,
    e: &Entry,
    body: &str,
    first_chunk: u64,
) -> Result<TantivyDocument> {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "file");
    d.add_text(f.uniq, format!("file:{}", e.meta.id));
    d.add_text(f.file_id, e.meta.id.as_str());
    d.add_text(f.rel_path, e.rel_path.as_str());
    d.add_text(f.status, e.meta.status.as_str());
    d.add_u64(f.first_chunk, first_chunk);
    d.add_text(f.body, body);
    d.add_text(f.data, serde_json::to_string(e)?);
    d.add_text(f.title_idx, engine_tokens(&e.title));
    d.add_text(f.task_idx, engine_tokens(&e.meta.task));
    d.add_text(f.tags_idx, engine_tokens(&e.meta.tags.join(" ")));
    d.add_text(f.summary_idx, engine_tokens(&e.summary));
    d.add_text(f.body_idx, engine_tokens(body));
    Ok(d)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn chunk_doc(
    f: &Fields,
    file_id: &str,
    status: &str,
    idx: usize,
    chunk_id: u64,
    heading_path: &str,
    text: &str,
    content_hash: &str,
    line_start: usize,
    line_end: usize,
    context_text: &str,
) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "chunk");
    d.add_text(f.uniq, format!("chunk:{file_id}:{idx}"));
    d.add_text(f.group, format!("chunks:{file_id}"));
    d.add_text(f.file_id, file_id);
    d.add_text(f.status, status);
    d.add_u64(f.chunk_id, chunk_id);
    d.add_u64(f.idx, idx as u64);
    d.add_text(f.heading_path, heading_path);
    d.add_text(f.text, text);
    d.add_text(f.content_hash, content_hash);
    d.add_u64(f.line_start, line_start as u64);
    d.add_u64(f.line_end, line_end as u64);
    d.add_text(f.heading_idx, engine_tokens(heading_path));
    d.add_text(f.text_idx, engine_tokens(text));
    d.add_text(f.context_idx, engine_tokens(context_text));
    d
}

pub(crate) fn usage_doc(
    f: &Fields,
    file_id: &str,
    hits: u64,
    last_hit_at: &str,
) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "usage");
    d.add_text(f.uniq, format!("usage:{file_id}"));
    d.add_text(f.file_id, file_id);
    d.add_u64(f.hits, hits);
    d.add_text(f.last_hit_at, last_hit_at);
    d
}

pub(crate) fn syn_doc(
    f: &Fields,
    a: &str,
    b: &str,
    weight: f64,
    updated_at: &str,
) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "syn");
    d.add_text(f.uniq, syn_uniq(a, b));
    d.add_text(f.syn_a, a);
    d.add_text(f.syn_b, b);
    d.add_f64(f.weight, weight);
    d.add_text(f.updated_at, updated_at);
    d
}

pub(crate) fn proposal_doc(f: &Fields, pr: &Proposal) -> Result<TantivyDocument> {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "proposal");
    d.add_text(f.uniq, format!("proposal:{}", pr.id));
    d.add_text(f.data, serde_json::to_string(pr)?);
    Ok(d)
}

pub(crate) fn event_doc(f: &Fields, seq: u64, ev: &Event) -> Result<TantivyDocument> {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "event");
    d.add_text(f.uniq, format!("event:{seq}"));
    d.add_u64(f.seq, seq);
    d.add_text(f.data, serde_json::to_string(ev)?);
    Ok(d)
}

pub(crate) fn link_doc(f: &Fields, src: &str, dst: &str) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "link");
    d.add_text(f.uniq, link_uniq(src, dst));
    d.add_text(f.group, "links");
    d.add_text(f.node_src, src);
    d.add_text(f.node_dst, dst);
    d
}

pub(crate) fn edge_doc(
    f: &Fields,
    src: &str,
    dst: &str,
    kind: &str,
    weight: f64,
    source_counts: &str,
) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "edge");
    d.add_text(f.uniq, edge_uniq(src, dst, kind));
    d.add_text(f.group, "edges");
    d.add_text(f.node_src, src);
    d.add_text(f.node_dst, dst);
    d.add_text(f.kind, kind);
    d.add_f64(f.weight, weight);
    d.add_text(f.source_counts, source_counts);
    d
}

pub(crate) fn meta_doc(f: &Fields, key: &str, value: &str) -> TantivyDocument {
    let mut d = TantivyDocument::new();
    d.add_text(f.doc_type, "meta");
    d.add_text(f.uniq, format!("meta:{key}"));
    d.add_text(f.value, value);
    d
}

#[derive(Debug, Clone)]
pub(crate) struct ChunkRecord {
    pub chunk_id: u64,
    pub file_id: String,
    pub idx: u64,
    pub heading_path: String,
    pub text: String,
    pub content_hash: String,
    pub line_start: usize,
    pub line_end: usize,
}

pub(crate) fn decode_chunk(doc: &TantivyDocument, f: &Fields) -> Option<ChunkRecord> {
    Some(ChunkRecord {
        chunk_id: get_u64(doc, f.chunk_id)?,
        file_id: get_text(doc, f.file_id)?.to_string(),
        idx: get_u64(doc, f.idx).unwrap_or(0),
        heading_path: get_text(doc, f.heading_path).unwrap_or("").to_string(),
        text: get_text(doc, f.text).unwrap_or("").to_string(),
        content_hash: get_text(doc, f.content_hash).unwrap_or("").to_string(),
        line_start: get_u64(doc, f.line_start).unwrap_or(0) as usize,
        line_end: get_u64(doc, f.line_end).unwrap_or(0) as usize,
    })
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UsageStat {
    pub hits: u64,
    #[allow(dead_code)]
    pub last_hit_at: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SynapseRow {
    pub weight: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Counters {
    pub chunk: u64,
    pub event: u64,
}

#[derive(Default)]
pub(crate) struct Mem {
    pub files: HashMap<String, Entry>,
    pub rel_index: HashMap<String, String>,
    pub first_chunk: HashMap<String, u64>,
    pub usage: HashMap<String, UsageStat>,
    pub synapses: BTreeMap<(String, String), SynapseRow>,
    pub links: BTreeSet<(String, String)>,
    pub edges: BTreeMap<(String, String, String), GraphEdge>,
    pub proposals: HashMap<String, Proposal>,
    pub events: Vec<Event>,
    pub manifest: Option<BTreeMap<String, String>>,
}

pub(crate) struct State {
    pub writer: Option<IndexWriter>,
    pub mem: Mem,
    pub counters: Counters,
    pub counters_dirty: bool,
}

pub(crate) struct Engine {
    pub dir: PathBuf,
    pub token: String,
    pub index: tantivy::Index,
    pub reader: IndexReader,
    pub fields: Fields,
    pub state: Mutex<State>,
    pub dirty: AtomicBool,
    /// 软写入（usage/synapse 等不影响检索可见性的信号）：内存立即生效，写入随下一次提交/显式 flush/Drop 落盘，
    /// 不因每次读检索触发 commit（避免高频召回记录拖慢并发读）。
    pub soft_dirty: AtomicBool,
    /// 最近一次已知提交的令牌（文件 `.qb-engine-commit`）；用于检测其它进程的提交
    pub last_commit: Mutex<String>,
}

impl Engine {
    pub(crate) fn open_shared(path: &Path) -> Result<Arc<Engine>> {
        let norm = normalize_index_path(path);
        let reg = registry();
        let mut guard = reg.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(weak) = guard.get(&norm) {
            if let Some(engine) = weak.upgrade() {
                if engine.is_valid_dir(&norm) {
                    return Ok(engine);
                }
            }
        }
        let engine = Arc::new(Engine::create_or_open(&norm)?);
        guard.insert(norm, Arc::downgrade(&engine));
        Ok(engine)
    }

    fn is_valid_dir(&self, dir: &Path) -> bool {
        if !dir.join("meta.json").is_file() {
            return false;
        }
        fs::read_to_string(dir.join(TOKEN_FILE))
            .map(|s| s == self.token)
            .unwrap_or(false)
    }

    fn create_or_open(dir: &Path) -> Result<Engine> {
        fs::create_dir_all(dir)?;
        let meta = dir.join("meta.json");
        let index = if meta.is_file() {
            match tantivy::Index::open_in_dir(dir) {
                Ok(idx) if fields_from_schema(&idx.schema()).is_ok() => idx,
                Ok(idx) => {
                    drop(idx);
                    reset_dir(dir)?;
                    let (schema, _) = build_schema();
                    tantivy::Index::create_in_dir(dir, schema)?
                }
                Err(_) => {
                    reset_dir(dir)?;
                    let (schema, _) = build_schema();
                    tantivy::Index::create_in_dir(dir, schema)?
                }
            }
        } else {
            let (schema, _) = build_schema();
            match tantivy::Index::create_in_dir(dir, schema) {
                Ok(idx) => idx,
                Err(_) => {
                    reset_dir(dir)?;
                    let (schema, _) = build_schema();
                    tantivy::Index::create_in_dir(dir, schema)?
                }
            }
        };
        let fields = fields_from_schema(&index.schema())?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let _ = fs::write(dir.join(TOKEN_FILE), &token);
        let (mem, counters) = load_mem(&reader, &fields)?;
        let last_token = fs::read_to_string(dir.join(COMMIT_FILE)).unwrap_or_default();
        Ok(Engine {
            dir: dir.to_path_buf(),
            token,
            index,
            reader,
            fields,
            state: Mutex::new(State {
                writer: None,
                mem,
                counters,
                counters_dirty: false,
            }),
            dirty: AtomicBool::new(false),
            soft_dirty: AtomicBool::new(false),
            last_commit: Mutex::new(last_token),
        })
    }

    /// 索引目录（通常为 `<项目根>/.quillbox/index`）。
    pub(crate) fn index_dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn searcher(&self) -> Searcher {
        self.reader.searcher()
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn mark_soft_dirty(&self) {
        self.soft_dirty.store(true, Ordering::Release);
    }

    /// 显式落盘（含软写入）；用于 sync 结束、`Index::flush` 与 Drop。
    pub(crate) fn flush_all(&self) -> Result<()> {
        if !self.dirty.load(Ordering::Acquire) && !self.soft_dirty.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut st = self.lock();
        if !self.dirty.load(Ordering::Acquire) && !self.soft_dirty.load(Ordering::Acquire) {
            return Ok(());
        }
        self.commit_locked(&mut st)
    }

    pub(crate) fn flush_if_dirty(&self) -> Result<()> {
        if !self.dirty.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut st = self.lock();
        if !self.dirty.load(Ordering::Acquire) {
            return Ok(());
        }
        self.commit_locked(&mut st)
    }

    pub(crate) fn lock_flushed(&self) -> Result<MutexGuard<'_, State>> {
        self.flush_if_dirty()?;
        self.refresh_if_external()?;
        Ok(self.lock())
    }

    /// 读取入口的统一同步：先提交本进程未落盘的写入，再检查其它进程是否已提交新版本；
    /// 若 `.qb-engine-commit` 令牌变化则 reload reader 并从磁盘重建内存镜像缓存。
    pub(crate) fn sync_view(&self) -> Result<()> {
        self.flush_if_dirty()?;
        self.refresh_if_external()
    }

    pub(crate) fn refresh_if_external(&self) -> Result<()> {
        let cur = match fs::read_to_string(self.dir.join(COMMIT_FILE)) {
            Ok(t) if !t.is_empty() => t,
            _ => return Ok(()),
        };
        {
            let last = self.last_commit.lock().unwrap_or_else(|e| e.into_inner());
            if *last == cur {
                return Ok(());
            }
        }
        // 先确保本进程没有未提交写入（如果有，先提交，避免被外部快照覆盖）
        self.flush_if_dirty()?;
        self.refresh_if_dirty_only()
    }

    /// 在已 flush 的前提下，按磁盘最新提交重建 mem 镜像（调用方保证当前无未提交 dirty）。
    pub(crate) fn refresh_if_dirty_only(&self) -> Result<()> {
        let cur = match fs::read_to_string(self.dir.join(COMMIT_FILE)) {
            Ok(t) if !t.is_empty() => t,
            _ => return Ok(()),
        };
        {
            let last = self.last_commit.lock().unwrap_or_else(|e| e.into_inner());
            if *last == cur {
                return Ok(());
            }
        }
        let mut st = self.lock();
        // 若此时仍有未提交写入（例如并发写入线程），先提交并释放 writer
        if self.dirty.load(Ordering::Acquire) {
            self.commit_locked(&mut st)?;
        }
        // 外部进程只有在我们不持有 writer 锁时才能提交；若我们 writer 仍存在（例如有未落盘的
        // 软写入），则外部不可能已提交，直接返回，保留内存镜像。
        if st.writer.is_some() {
            return Ok(());
        }
        drop(st);
        self.reader.reload()?;
        let (mem, counters) = load_mem(&self.reader, &self.fields)?;
        let mut st = self.lock();
        st.mem = mem;
        st.counters = counters;
        st.counters_dirty = false;
        *self.last_commit.lock().unwrap_or_else(|e| e.into_inner()) = cur;
        Ok(())
    }

    fn commit_locked(&self, st: &mut State) -> Result<()> {
        let counters = st.counters;
        let counters_dirty = st.counters_dirty;
        if counters_dirty {
            let body = serde_json::to_string(&counters)?;
            let w = writer_slot(&self.index, &mut st.writer)?;
            w.delete_term(Term::from_field_text(self.fields.uniq, "meta:seq"));
            w.add_document(meta_doc(&self.fields, "seq", &body))?;
        }
        if let Some(w) = st.writer.as_mut() {
            w.commit()?;
        }
        // 提交后立刻释放 Tantivy 写锁：使 MCP 与 CLI 等多进程可先后写入（否则常驻 writer 会阻塞其它进程）
        st.writer = None;
        self.reader.reload()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let _ = fs::write(self.dir.join(COMMIT_FILE), &token);
        *self.last_commit.lock().unwrap_or_else(|e| e.into_inner()) = token;
        st.counters_dirty = false;
        self.dirty.store(false, Ordering::Release);
        self.soft_dirty.store(false, Ordering::Release);
        Ok(())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if !self.dirty.load(Ordering::Acquire) && !self.soft_dirty.load(Ordering::Acquire) {
            return;
        }
        let mut st = self.lock();
        if self.dirty.load(Ordering::Acquire) || self.soft_dirty.load(Ordering::Acquire) {
            let _ = self.commit_locked(&mut st);
        }
    }
}

/// 懒创建共享 IndexWriter；只借用 `Option<IndexWriter>` 槽位，便于与 `State` 其它字段解耦。
pub(crate) fn writer_slot<'a>(
    index: &tantivy::Index,
    slot: &'a mut Option<IndexWriter>,
) -> Result<&'a IndexWriter> {
    if slot.is_none() {
        let w: IndexWriter = index.writer_with_num_threads(1, WRITER_HEAP)?;
        *slot = Some(w);
    }
    Ok(slot.as_ref().expect("writer just created"))
}

fn load_mem(reader: &IndexReader, fields: &Fields) -> Result<(Mem, Counters)> {
    let searcher = reader.searcher();
    let mut mem = Mem::default();
    let by_type = |kind: &str| -> Result<Vec<TantivyDocument>> {
        let q = raw_term(fields.doc_type, kind);
        fetch_all(&searcher, &q)
    };

    for doc in by_type("file")? {
        let Some(data) = get_text(&doc, fields.data) else {
            continue;
        };
        let Ok(mut entry) = serde_json::from_str::<Entry>(data) else {
            continue;
        };
        crate::index::normalize_days_left(&mut entry);
        let id = entry.meta.id.clone();
        let first = get_u64(&doc, fields.first_chunk).unwrap_or(0);
        mem.rel_index.insert(entry.rel_path.clone(), id.clone());
        mem.first_chunk.insert(id.clone(), first);
        mem.files.insert(id, entry);
    }
    for doc in by_type("usage")? {
        let Some(fid) = get_text(&doc, fields.file_id) else {
            continue;
        };
        mem.usage.insert(
            fid.to_string(),
            UsageStat {
                hits: get_u64(&doc, fields.hits).unwrap_or(0),
                last_hit_at: get_text(&doc, fields.last_hit_at)
                    .unwrap_or("")
                    .to_string(),
            },
        );
    }
    for doc in by_type("syn")? {
        let (Some(a), Some(b)) = (get_text(&doc, fields.syn_a), get_text(&doc, fields.syn_b))
        else {
            continue;
        };
        mem.synapses.insert(
            (a.to_string(), b.to_string()),
            SynapseRow {
                weight: get_f64(&doc, fields.weight).unwrap_or(0.0),
                updated_at: get_text(&doc, fields.updated_at)
                    .unwrap_or("")
                    .to_string(),
            },
        );
    }
    for doc in by_type("proposal")? {
        let Some(data) = get_text(&doc, fields.data) else {
            continue;
        };
        if let Ok(pr) = serde_json::from_str::<Proposal>(data) {
            mem.proposals.insert(pr.id.clone(), pr);
        }
    }
    let mut events: Vec<(u64, Event)> = Vec::new();
    for doc in by_type("event")? {
        let Some(data) = get_text(&doc, fields.data) else {
            continue;
        };
        let Ok(ev) = serde_json::from_str::<Event>(data) else {
            continue;
        };
        let seq = get_u64(&doc, fields.seq).unwrap_or(0);
        events.push((seq, ev));
    }
    events.sort_by_key(|(seq, _)| *seq);
    let max_event_seq = events.iter().map(|(seq, _)| *seq).max().unwrap_or(0);
    mem.events = events.into_iter().map(|(_, ev)| ev).collect();

    for doc in by_type("link")? {
        if let (Some(src), Some(dst)) = (
            get_text(&doc, fields.node_src),
            get_text(&doc, fields.node_dst),
        ) {
            mem.links.insert((src.to_string(), dst.to_string()));
        }
    }
    for doc in by_type("edge")? {
        let (Some(src), Some(dst), Some(kind)) = (
            get_text(&doc, fields.node_src),
            get_text(&doc, fields.node_dst),
            get_text(&doc, fields.kind),
        ) else {
            continue;
        };
        let src = src.to_string();
        let dst = dst.to_string();
        let kind = kind.to_string();
        let weight = get_f64(&doc, fields.weight).unwrap_or(1.0);
        let source_counts = get_text(&doc, fields.source_counts)
            .unwrap_or("{}")
            .to_string();
        mem.edges.insert(
            (src.clone(), dst.clone(), kind.clone()),
            GraphEdge {
                src,
                dst,
                kind,
                weight,
                source_counts,
            },
        );
    }

    if let Some(doc) = fetch_by_uniq(&searcher, fields, "meta:manifest")? {
        if let Some(v) = get_text(&doc, fields.value) {
            mem.manifest = serde_json::from_str::<BTreeMap<String, String>>(v).ok();
        }
    }
    let mut counters = Counters::default();
    if let Some(doc) = fetch_by_uniq(&searcher, fields, "meta:seq")? {
        if let Some(v) = get_text(&doc, fields.value) {
            if let Ok(c) = serde_json::from_str::<Counters>(v) {
                counters = c;
            }
        }
    }
    counters.event = counters.event.max(max_event_seq);
    Ok((mem, counters))
}

fn reset_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    Ok(())
}

fn normalize_index_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if abs.exists() {
        return strip_verbatim(fs::canonicalize(&abs).unwrap_or(abs));
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = abs.as_path();
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }
    let mut base = strip_verbatim(fs::canonicalize(cur).unwrap_or_else(|_| cur.to_path_buf()));
    for seg in tail.iter().rev() {
        base.push(seg);
    }
    base
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    let text = p.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p
}

fn registry() -> &'static Mutex<HashMap<PathBuf, Weak<Engine>>> {
    static REG: OnceLock<Mutex<HashMap<PathBuf, Weak<Engine>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}
