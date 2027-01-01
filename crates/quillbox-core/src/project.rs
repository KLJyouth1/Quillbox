//! 项目：把布局、配置、索引串起来。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use crate::agents_md;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::index::{now, Index};
use crate::layout::{abs_path, rel_path, Layout, ARCHIVE, INDEXED};
use crate::meta_io;
use crate::model::{Entry, Kind, Meta, Status};

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub layout: Layout,
    pub config: Config,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SyncReport {
    pub indexed: usize,
    /// 被补齐身份字段的文件数。
    pub injected: usize,
    /// 检测到内容变更并刷新 updated 的文件数。
    pub refreshed: usize,
    /// 索引中已不存在于磁盘的条目数。
    pub removed: usize,
    pub duplicate_groups: usize,
}

impl Project {
    pub fn init(root: &Path) -> Result<Project> {
        let root = canonical(root);
        let layout = Layout::new(&root);
        if layout.exists() {
            return Err(Error::AlreadyInitialized(root));
        }
        layout.create()?;

        let config = Config::default();
        config.save(&layout.config())?;
        Index::open(&layout.db())?;

        agents_md::ensure_block(&root)?;
        Ok(Project {
            root,
            layout,
            config,
        })
    }

    pub fn open(root: &Path) -> Result<Project> {
        let root = canonical(root);
        let layout = Layout::new(&root);
        if !layout.exists() {
            return Err(Error::NotInitialized(root));
        }
        let config = Config::load(&layout.config())?;
        Ok(Project {
            root,
            layout,
            config,
        })
    }

    /// 从任意路径向上查找最近的 Quillbox 项目。
    pub fn discover(start: &Path) -> Option<PathBuf> {
        let mut dir = canonical(start);
        loop {
            if dir.join(crate::layout::DIR).is_dir() {
                return Some(dir);
            }
            if !dir.pop() {
                return None;
            }
        }
    }

    /// 打开索引并校验清单：清单缺失/身份变化（代码升级）时 fail-closed 不复用旧缓存，
    /// 自动从磁盘全量重建一次（索引是派生物，文件仍是唯一事实源）。
    pub fn index(&self) -> Result<Index> {
        let idx = Index::open(&self.layout.db())?;
        let st = idx.manifest_status()?;
        if !st.ok {
            self.sync_with(&idx)?;
        }
        Ok(idx)
    }

    /// 不校验清单直接打开（仅供 sync 内部使用，避免自愈递归）。
    fn open_index(&self) -> Result<Index> {
        Index::open(&self.layout.db())
    }

    pub fn abs(&self, rel: &str) -> PathBuf {
        abs_path(&self.root, rel)
    }

    pub fn rel(&self, path: &Path) -> String {
        rel_path(&self.root, path)
    }

    pub fn ttl_for(&self, kind: Kind) -> Option<i64> {
        self.config.ttl_for(kind)
    }

    /// 生成一份新身份。
    pub fn new_meta(&self, kind: Kind, source: &str, task: &str) -> Meta {
        let ts = now();
        Meta {
            id: format!("qb-{}", uuid::Uuid::new_v4().simple()),
            kind,
            kind_name: String::new(),
            status: Status::Draft,
            source: source.to_string(),
            session: String::new(),
            task: task.to_string(),
            created: ts.clone(),
            updated: ts,
            ttl_days: self.ttl_for(kind),
            hash: String::new(),
            tags: Vec::new(),
            origin: String::new(),
            supersedes: String::new(),
            ..Default::default()
        }
    }

    /// 从磁盘重建索引。这是 Quillbox 唯一的「真相同步」入口：
    /// 补齐缺失身份、刷新内容哈希、计算引用、剔除已消失文件。
    pub fn sync(&self) -> Result<SyncReport> {
        let idx = self.open_index()?;
        self.sync_with(&idx)
    }

    fn sync_with(&self, idx: &Index) -> Result<SyncReport> {
        let mut report = SyncReport::default();

        struct Raw {
            path: PathBuf,
            rel: String,
            loaded: meta_io::Loaded,
            size: u64,
        }

        let mut raws: Vec<Raw> = Vec::new();
        for dir_name in INDEXED {
            let dir = self.layout.dir(dir_name);
            if !dir.is_dir() {
                continue;
            }
            for entry in WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
                if !entry.file_type().is_file() || is_ignored_file(entry.path()) {
                    continue;
                }
                let path = entry.path().to_path_buf();
                // 单个文件读不了（二进制/权限）不该让整轮索引失败，跳过即可。
                let Ok(loaded) = meta_io::load(&path) else {
                    continue;
                };
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let rel = self.rel(&path);
                raws.push(Raw {
                    path,
                    rel,
                    loaded,
                    size,
                });
            }
        }

        // 引用语料：受管文档正文 + 项目根的 AGENTS.md / README.md
        let mut corpus: Vec<(String, String)> = raws
            .iter()
            .map(|r| (r.rel.clone(), r.loaded.body.clone()))
            .collect();
        for name in ["AGENTS.md", "README.md", "readme.md"] {
            let p = self.root.join(name);
            if let Ok(text) = fs::read_to_string(&p) {
                corpus.push((name.to_string(), text));
            }
        }

        let mut seen: Vec<String> = Vec::new();
        let mut ids: Vec<String> = Vec::with_capacity(raws.len());

        // 文件身份块可能被外部程序整体覆写而丢失：按 rel_path 沿用已索引的 id，
        // 否则会给同一路径分配新 id 并触发 rel_path 唯一约束冲突。
        let id_by_rel: std::collections::HashMap<String, String> = idx
            .all()?
            .into_iter()
            .map(|e| (e.rel_path.clone(), e.meta.id.clone()))
            .collect();

        for raw in &raws {
            let hash = meta_io::content_hash(&raw.loaded.body);
            let (kind, kind_ttl) = if raw.loaded.kind_declared {
                self.config.resolve_kind(raw.loaded.meta.kind_key())
            } else {
                let k = guess_kind(&raw.path, &self.layout);
                (k, self.ttl_for(k))
            };
            let mtime = mtime_iso(&raw.path);

            let defaults = Meta {
                id: id_by_rel
                    .get(&raw.rel)
                    .cloned()
                    .unwrap_or_else(|| format!("qb-{}", uuid::Uuid::new_v4().simple())),
                kind,
                kind_name: String::new(),
                status: if raw.rel.starts_with(&format!(".quillbox/{ARCHIVE}/")) {
                    Status::Archived
                } else {
                    Status::Draft
                },
                source: "agent".to_string(),
                session: String::new(),
                task: String::new(),
                created: mtime.clone(),
                updated: mtime,
                ttl_days: kind_ttl,
                hash: hash.clone(),
                tags: Vec::new(),
                origin: String::new(),
                supersedes: String::new(),
                ..Default::default()
            };

            let (mut meta, mut changed) =
                meta_io::ensure_identity_loaded(&raw.path, &raw.loaded, defaults)?;
            if meta.kind != kind {
                // 自定义 kind 的 base 与 Kind::parse 回退值不同（如 base=script），以注册表为准
                meta.kind = kind;
                meta_io::update_meta(&raw.path, &meta)?;
                changed = true;
            }
            if changed {
                report.injected += 1;
            }

            // 内容哈希与文件里记录的不一致，说明正文被外部改过（Agent 重写）。
            if meta.hash != hash {
                meta.hash = hash.clone();
                meta.updated = now();
                meta_io::update_meta(&raw.path, &meta)?;
                report.refreshed += 1;
            }

            let refs = corpus
                .iter()
                .filter(|(src, text)| {
                    src != &raw.rel && (text.contains(&raw.rel) || text.contains(file_name(&raw.rel)))
                })
                .count() as u32;

            // 身份补全/哈希刷新可能改写了文件，size 必须在写盘之后重新测量
            let size = fs::metadata(&raw.path).map(|m| m.len()).unwrap_or(raw.size);
            let entry = Entry {
                title: extract_title(&raw.loaded.body, &raw.rel),
                summary: extract_summary(&raw.loaded.body),
                refs,
                days_left: meta.ttl_days.map(|t| t - crate::index::age_days(&meta.updated)),
                meta,
                rel_path: raw.rel.clone(),
                size,
            };
            idx.upsert(&entry, &raw.loaded.body)?;
            ids.push(entry.meta.id.clone());
            seen.push(raw.rel.clone());
            report.indexed += 1;
        }

        for entry in idx.all()? {
            if !seen.contains(&entry.rel_path) {
                idx.remove(&entry.rel_path)?;
                report.removed += 1;
            }
        }

        report.duplicate_groups = idx.duplicates()?.len();

        // 引用边：一篇文档的正文提到另一篇受管文档的相对路径或文件名。
        // 只记录受管文档之间的边；AGENTS.md / README.md 的提及只计入 refs，不作为节点。
        let mut edges: Vec<(String, String)> = Vec::new();
        for (i, src) in raws.iter().enumerate() {
            let body = &src.loaded.body;
            for (j, dst) in raws.iter().enumerate() {
                if i == j {
                    continue;
                }
                if body.contains(&dst.rel) || body.contains(file_name(&dst.rel)) {
                    edges.push((ids[i].clone(), ids[j].clone()));
                }
            }
        }
        idx.replace_links(&edges)?;

        // 显式 supersede：新卡在 frontmatter 里写 `qb_supersedes: <旧卡>`，旧卡状态置为
        // superseded——只改状态，不改写旧卡内容（决策史保留）。
        apply_supersedes(self, idx)?;

        // 通用派生边（mention / supersede / tag / synonym / synapse）随 sync 重建
        idx.rebuild_edges()?;
        // 索引清单身份 + 构建时间（manifest 校验依据）
        idx.stamp_manifest()?;
        // 立即提交并释放写锁（sync 原子可见 + 允许其它进程随后写入）
        idx.flush()?;

        Ok(report)
    }
}

fn apply_supersedes(p: &Project, idx: &Index) -> Result<()> {
    let all = idx.all()?;
    for card in &all {
        if card.meta.kind != Kind::Card {
            continue;
        }
        let target_ref = card.meta.supersedes.trim();
        if target_ref.is_empty() {
            continue;
        }
        let Some(target) = all.iter().find(|t| {
            t.meta.id == target_ref
                || t.rel_path == target_ref
                || file_name(&t.rel_path) == target_ref
                || t.title == target_ref
        }) else {
            continue;
        };
        if target.meta.id == card.meta.id || target.meta.status == Status::Superseded {
            continue;
        }
        let ts = now();
        let mut meta = target.meta.clone();
        meta.status = Status::Superseded;
        meta.updated = ts.clone();
        meta_io::update_meta(&p.abs(&target.rel_path), &meta)?;
        idx.set_status(&meta.id, Status::Superseded, &ts)?;
        idx.log(&meta.id, "superseded", &format!("by {}", card.rel_path))?;
    }
    Ok(())
}

pub fn canonical(path: &Path) -> PathBuf {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = abs.to_string_lossy().to_string();
    // Windows 的 canonicalize 会返回 \\?\ 逐字路径，剥掉前缀便于显示与比较。
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    abs
}

pub fn is_ignored_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.starts_with('.') || name.ends_with(".qbtmp") || name == "Thumbs.db"
}

pub fn mtime_iso(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|_| now())
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn guess_kind(path: &Path, layout: &Layout) -> Kind {
    if path.starts_with(layout.cards()) {
        return Kind::Card;
    }
    if let Some(kind) = kind_from_name(path) {
        return kind;
    }
    if path.starts_with(layout.scripts()) {
        return Kind::Script;
    }
    kind_from_ext(path)
}

/// 文件名里的过程性线索：这类产物通常是临时的，不该长期占用受管空间。
pub fn kind_from_name(path: &Path) -> Option<Kind> {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();
    const REPORT: [&str; 6] = ["report", "报告", "排查", "复盘", "总结", "调研"];
    const LOG: [&str; 6] = ["log", "日志", "debug", "调试", "tmp", "临时"];
    if REPORT.iter().any(|h| stem.contains(h)) {
        return Some(Kind::Report);
    }
    if LOG.iter().any(|h| stem.contains(h)) {
        return Some(Kind::Log);
    }
    None
}

pub fn kind_from_ext(path: &Path) -> Kind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "mdx" | "txt" => Kind::Doc,
        _ => Kind::Script,
    }
}

pub fn extract_title(body: &str, rel: &str) -> String {
    for line in body.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("# ") {
            let title = rest.trim();
            if !title.is_empty() {
                return truncate(title, 120);
            }
        }
    }
    let stem = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(rel);
    stem.to_string()
}

pub fn extract_summary(body: &str) -> String {
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with('#')
            || t.starts_with('>')
            || t.starts_with('|')
            || t.starts_with("```")
            || t.starts_with("- ")
            || t.starts_with("* ")
            || t.starts_with("<!--")
        {
            continue;
        }
        return truncate(t, 160);
    }
    String::new()
}

pub fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// 供扫描与收编判断扩展名是否属于「产物」。
pub fn has_adopt_ext(path: &Path, exts: &[String]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// 把标题变成安全的文件名主干：空白与路径分隔符换成 `-`，去掉控制字符，最多 60 字符。
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for ch in title.trim().chars() {
        if ch.is_whitespace() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('-');
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    let s: String = out.trim_matches('-').chars().take(60).collect();
    if s.is_empty() {
        "untitled".to_string()
    } else {
        s
    }
}

/// 净化用户给的文件名：只保留最后一段，拒绝 `..` 与非法字符；无扩展名时按类型补默认扩展名。
pub fn sanitize_filename(f: &str, kind: Kind) -> std::result::Result<String, String> {
    let normalized = f.replace('\\', "/");
    let last = normalized.rsplit('/').next().unwrap_or("").trim();
    if last.is_empty() || last.contains("..") {
        return Err(format!("非法文件名：{f}"));
    }
    if last
        .chars()
        .any(|c| matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    {
        return Err(format!("文件名含非法字符：{f}"));
    }
    let mut name = last.to_string();
    if !name.contains('.') {
        name.push_str(match kind {
            Kind::Script | Kind::Log => ".sh",
            _ => ".md",
        });
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn index_auto_rebuilds_when_manifest_is_missing_or_tampered() {
        let root = std::env::temp_dir().join(format!("qb-manifest-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        fs::write(
            root.join(".quillbox/docs/笔记.md"),
            "# 缓存\n\nTTL 加随机抖动可以避免雪崩。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        assert!(idx.manifest_status().unwrap().ok);
        let hit = idx.search_chunks("随机抖动", 5).unwrap().remove(0);
        assert!(hit.chunk_hash.starts_with("chk-"));
        drop(idx);

        // 模拟索引缓存丢失/清单漂移：删除目录型索引 → 下次 index() 自动重建并重新打戳，chunk_hash 不变
        fs::remove_dir_all(p.layout.db()).unwrap();
        let idx = p.index().unwrap();
        assert!(idx.manifest_status().unwrap().ok, "应已自动重建并写入清单");
        let again = idx.search_chunks("随机抖动", 5).unwrap().remove(0);
        assert_eq!(again.chunk_hash, hit.chunk_hash, "内容寻址 ID 跨重建稳定");
    }
}
