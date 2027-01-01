//! 元数据的读写。md 用 YAML frontmatter，脚本用首行注释 JSON。
//!
//! 两种形式都是纯文本，文件被复制到别处身份也不丢。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::frontmatter::Frontmatter;
use crate::model::{Kind, Meta, Status};
use crate::textio::{self, Encoding};

const MARK: &str = "qb-meta:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Frontmatter,
    Comment,
}

pub fn style_for(path: &Path) -> Style {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "mdx" | "txt" => Style::Frontmatter,
        _ => Style::Comment,
    }
}

pub fn comment_prefix(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "js" | "ts" | "jsx" | "tsx" | "java" | "go" | "rs" | "c" | "h" | "cs" | "swift" => "//",
        "bat" | "cmd" => "REM",
        "ps1" | "psm1" => "#",
        "sql" | "lua" | "vb" => "--",
        "html" | "xml" | "css" => "",
        _ => "#",
    }
}

pub struct Loaded {
    pub meta: Meta,
    /// 去掉元数据块后的正文。
    pub body: String,
    /// 文件原始全文（含元数据块）。
    pub raw: String,
    pub style: Style,
    /// 文件是否显式声明了 qb_kind / qb_status；未声明时由调用方推断。
    pub kind_declared: bool,
    pub status_declared: bool,
    /// 源文件的编码；写回时按它落盘，保证未编辑内容无损。
    pub encoding: Encoding,
}

pub fn load(path: &Path) -> Result<Loaded> {
    let (raw, encoding) = textio::read_text(path)?;
    let style = style_for(path);
    let (meta, body, kind_declared, status_declared) = match style {
        Style::Frontmatter => {
            let (fm, body) = Frontmatter::parse(&raw);
            (
                meta_from_frontmatter(&fm),
                body,
                fm.get("qb_kind").is_some(),
                fm.get("qb_status").is_some(),
            )
        }
        Style::Comment => split_comment_meta(&raw),
    };
    Ok(Loaded {
        meta,
        body,
        raw,
        style,
        kind_declared,
        status_declared,
        encoding,
    })
}

/// 用给定正文 + 元数据重写整个文件。
pub fn save(path: &Path, meta: &Meta, body: &str) -> Result<()> {
    let style = style_for(path);
    let (existing, encoding) = match textio::read_text(path) {
        Ok((text, enc)) => (text, enc),
        Err(_) => (String::new(), Encoding::Utf8),
    };
    let content = match style {
        Style::Frontmatter => {
            let (mut fm, _) = Frontmatter::parse(&existing);
            if fm.fields.is_empty() {
                fm = Frontmatter::default();
            }
            write_meta_into(&mut fm, meta);
            fm.render(body)
        }
        Style::Comment => {
            let prefix = comment_prefix(path);
            let json = serde_json::to_string(meta)?;
            let mut out = String::new();
            if !prefix.is_empty() {
                out.push_str(prefix);
                out.push(' ');
            }
            out.push_str(MARK);
            out.push(' ');
            out.push_str(&json);
            out.push('\n');
            out.push_str(body);
            out
        }
    };
    textio::write_text(path, &content, encoding)
}

/// 把 src 的内容搬到 dst，保留原有 frontmatter 中的非 Quillbox 键，
/// 并用 meta 覆盖身份字段。dst 尚不存在。
pub fn transplant(src: &Path, dst: &Path, meta: &Meta) -> Result<()> {
    let (raw, encoding) = textio::read_text(src)?;
    let content = match style_for(src) {
        Style::Frontmatter => {
            let (mut fm, body) = Frontmatter::parse(&raw);
            write_meta_into(&mut fm, meta);
            fm.render(&body)
        }
        Style::Comment => {
            let (_, body, _, _) = split_comment_meta(&raw);
            let prefix = comment_prefix(dst);
            let mut out = String::new();
            if !prefix.is_empty() {
                out.push_str(prefix);
                out.push(' ');
            }
            out.push_str(MARK);
            out.push(' ');
            out.push_str(&serde_json::to_string(meta)?);
            out.push('\n');
            out.push_str(&body);
            out
        }
    };
    textio::write_text(dst, &content, encoding)
}

/// 只更新元数据块，正文原样保留。
pub fn update_meta(path: &Path, meta: &Meta) -> Result<()> {
    let loaded = load(path)?;
    save(path, meta, &loaded.body)
}

/// 补齐缺失的身份字段；已存在的字段保持不变。返回 (最终元数据, 是否写盘)。
pub fn ensure_identity(path: &Path, defaults: Meta) -> Result<(Meta, bool)> {
    let loaded = load(path)?;
    ensure_identity_loaded(path, &loaded, defaults)
}

/// 同上，但复用已读取的内容，避免重复读盘。
pub fn ensure_identity_loaded(
    path: &Path,
    loaded: &Loaded,
    defaults: Meta,
) -> Result<(Meta, bool)> {
    let mut meta = loaded.meta.clone();
    let mut changed = false;

    for (slot, fallback) in [
        (&mut meta.id, defaults.id.clone()),
        (&mut meta.source, defaults.source.clone()),
        (&mut meta.created, defaults.created.clone()),
        (&mut meta.updated, defaults.updated.clone()),
        (&mut meta.hash, defaults.hash.clone()),
    ] {
        if slot.trim().is_empty() && !fallback.trim().is_empty() {
            *slot = fallback;
            changed = true;
        }
    }
    if meta.task.trim().is_empty() && !defaults.task.trim().is_empty() {
        meta.task = defaults.task;
        changed = true;
    }
    if meta.origin.trim().is_empty() && !defaults.origin.trim().is_empty() {
        meta.origin = defaults.origin;
        changed = true;
    }
    if meta.ttl_days.is_none() && defaults.ttl_days.is_some() {
        meta.ttl_days = defaults.ttl_days;
        changed = true;
    }
    if meta.tags.is_empty() && !defaults.tags.is_empty() {
        meta.tags = defaults.tags;
        changed = true;
    }
    if !loaded.kind_declared && meta.kind != defaults.kind {
        meta.kind = defaults.kind;
        changed = true;
    }
    if !loaded.status_declared && meta.status != defaults.status {
        meta.status = defaults.status;
        changed = true;
    }

    if changed {
        save(path, &meta, &loaded.body)?;
    }
    Ok((meta, changed))
}

/// 正文内容哈希：归一化换行后取 sha256，用于跨文件去重。
pub fn content_hash(body: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalized = body.replace("\r\n", "\n");
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension(format!(
        "{}.qbtmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn meta_from_frontmatter(fm: &Frontmatter) -> Meta {
    let raw_kind = fm.get_text("qb_kind").unwrap_or_default();
    let kind = Kind::parse(&raw_kind);
    let kind_name = if raw_kind.trim().is_empty() || raw_kind.trim().eq_ignore_ascii_case(kind.as_str())
    {
        String::new()
    } else {
        raw_kind.trim().to_string()
    };
    Meta {
        id: fm.get_text("qb_id").unwrap_or_default(),
        kind,
        kind_name,
        status: Status::parse(&fm.get_text("qb_status").unwrap_or_default()),
        source: fm.get_text("qb_source").unwrap_or_default(),
        session: fm.get_text("qb_session").unwrap_or_default(),
        task: fm.get_text("qb_task").unwrap_or_default(),
        created: fm.get_text("qb_created").unwrap_or_default(),
        updated: fm.get_text("qb_updated").unwrap_or_default(),
        ttl_days: fm
            .get_text("qb_ttl_days")
            .and_then(|v| v.trim().parse::<i64>().ok()),
        hash: fm.get_text("qb_hash").unwrap_or_default(),
        tags: fm.get_list("qb_tags"),
        origin: fm.get_text("qb_origin").unwrap_or_default(),
        supersedes: fm.get_text("qb_supersedes").unwrap_or_default(),
        never_inject: fm
            .get_text("qb_never_inject")
            .map(|s| s == "true" || s == "1")
            .unwrap_or(false),
        quarantine: fm
            .get_text("qb_quarantine")
            .map(|s| s == "true" || s == "1")
            .unwrap_or(false),
        provenance: fm.get_text("qb_provenance").unwrap_or_default(),
        source_path: fm.get_text("qb_source_path").unwrap_or_default(),
        source_hash: fm.get_text("qb_source_hash").unwrap_or_default(),
        verified_at: fm.get_text("qb_verified_at").unwrap_or_default(),
    }
}

fn write_meta_into(fm: &mut Frontmatter, meta: &Meta) {
    fm.set("qb_id", &meta.id);
    fm.set("qb_kind", meta.kind_key());
    fm.set("qb_status", meta.status.as_str());
    fm.set("qb_source", &meta.source);
    if !meta.session.is_empty() {
        fm.set("qb_session", &meta.session);
    }
    if !meta.task.is_empty() {
        fm.set("qb_task", &meta.task);
    }
    fm.set("qb_created", &meta.created);
    fm.set("qb_updated", &meta.updated);
    match meta.ttl_days {
        Some(days) => fm.set_int("qb_ttl_days", days),
        None => fm.remove("qb_ttl_days"),
    }
    fm.set("qb_hash", &meta.hash);
    if !meta.tags.is_empty() {
        fm.set_list("qb_tags", &meta.tags);
    }
    if !meta.origin.is_empty() {
        fm.set("qb_origin", &meta.origin);
    }
    if !meta.supersedes.is_empty() {
        fm.set("qb_supersedes", &meta.supersedes);
    } else {
        fm.remove("qb_supersedes");
    }
    if meta.never_inject {
        fm.set("qb_never_inject", "true");
    } else {
        fm.remove("qb_never_inject");
    }
    if meta.quarantine {
        fm.set("qb_quarantine", "true");
    } else {
        fm.remove("qb_quarantine");
    }
    if !meta.provenance.is_empty() {
        fm.set("qb_provenance", &meta.provenance);
    } else {
        fm.remove("qb_provenance");
    }
    if !meta.source_path.is_empty() {
        fm.set("qb_source_path", &meta.source_path);
    } else {
        fm.remove("qb_source_path");
    }
    if !meta.source_hash.is_empty() {
        fm.set("qb_source_hash", &meta.source_hash);
    } else {
        fm.remove("qb_source_hash");
    }
    if !meta.verified_at.is_empty() {
        fm.set("qb_verified_at", &meta.verified_at);
    } else {
        fm.remove("qb_verified_at");
    }
}

fn resolve_source_path(root: &Path, source_path: &str) -> PathBuf {
    let sp = Path::new(source_path.trim());
    if sp.is_absolute() {
        sp.to_path_buf()
    } else {
        root.join(sp)
    }
}

/// 上游源文件新鲜度核对结果。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SourceFreshness {
    /// 是否绑定了非空 `source_path`。
    pub has_source: bool,
    /// 绑定的源文件路径（`has_source=false` 时为空串）。
    pub source_path: String,
    /// 是否真正执行了源内容哈希比对。
    pub checked: bool,
    /// 未过期为 true；源文件缺失/不可读或哈希不一致时为 false。
    pub fresh: bool,
    /// 人类可读的判定原因。
    pub reason: String,
}

/// 只读核对条目绑定的上游源文件是否仍然新鲜。
///
/// 不变量：未绑定源文件是良性状态（`fresh=true`）；源文件缺失/不可读一律判为不新鲜（`fresh=false`），
/// 但未记录哈希基准（`source_hash` 为空）时不误报旧文档为过期（`fresh=true, checked=false`）。
pub fn source_freshness(root: &Path, meta: &Meta) -> SourceFreshness {
    let sp = meta.source_path.trim();
    if sp.is_empty() {
        return SourceFreshness {
            has_source: false,
            source_path: String::new(),
            checked: false,
            fresh: true,
            reason: "未绑定上游源文件".to_string(),
        };
    }
    let abs = resolve_source_path(root, sp);
    let readable = abs.is_file()
        .then(|| textio::read_text(&abs).ok())
        .flatten();
    let Some((text, _)) = readable else {
        return SourceFreshness {
            has_source: true,
            source_path: sp.to_string(),
            checked: false,
            fresh: false,
            reason: "源文件不存在、不可读或已被移动".to_string(),
        };
    };
    if meta.source_hash.trim().is_empty() {
        return SourceFreshness {
            has_source: true,
            source_path: sp.to_string(),
            checked: false,
            fresh: true,
            reason: "源文件存在但未记录哈希基准（建议人工核对后 verify）".to_string(),
        };
    }
    let actual = content_hash(&text);
    if actual == meta.source_hash.trim() {
        SourceFreshness {
            has_source: true,
            source_path: sp.to_string(),
            checked: true,
            fresh: true,
            reason: "源哈希一致".to_string(),
        }
    } else {
        SourceFreshness {
            has_source: true,
            source_path: sp.to_string(),
            checked: true,
            fresh: false,
            reason: "源文件内容自条目核对后已变更".to_string(),
        }
    }
}

/// 人工核对上游源的辅助动作（仅限人类 CLI/GUI 显式触发后调用，随后由调用方 `update_meta` 落盘）。
///
/// 会写入 `verified_at`；当 `extend_ttl_from_now` 为真时同步刷新 `updated` 以重算 TTL；
/// 源文件可读时刷新 `source_hash` 基准；`clear_quarantine` 为真时解除隔离。
/// 永不修改 `never_inject`。
pub fn human_verify_source(
    root: &Path,
    meta: &mut Meta,
    clear_quarantine: bool,
    extend_ttl_from_now: bool,
) {
    meta.verified_at = crate::index::now();
    if extend_ttl_from_now {
        meta.updated = meta.verified_at.clone();
    }
    let sp = meta.source_path.trim();
    if !sp.is_empty() {
        let abs = resolve_source_path(root, sp);
        if abs.is_file() {
            if let Ok((text, _)) = textio::read_text(&abs) {
                meta.source_hash = content_hash(&text);
            }
        }
    }
    if clear_quarantine {
        meta.quarantine = false;
    }
}

fn split_comment_meta(raw: &str) -> (Meta, String, bool, bool) {
    let Some(idx) = raw.find(MARK) else {
        return (Meta::default(), raw.to_string(), false, false);
    };
    // 只认首行的元数据标记，正文里提到 qb-meta: 不算。
    if raw[..idx].contains('\n') {
        return (Meta::default(), raw.to_string(), false, false);
    }
    let line_end = raw[idx..]
        .find('\n')
        .map(|i| idx + i + 1)
        .unwrap_or(raw.len());
    let json = raw[idx + MARK.len()..line_end].trim();
    match serde_json::from_str::<Meta>(json) {
        Ok(meta) => (
            meta,
            raw[line_end..].to_string(),
            json.contains("\"kind\""),
            json.contains("\"status\""),
        ),
        Err(_) => (Meta::default(), raw.to_string(), false, false),
    }
}

/// 读取文件并强制要求存在，否则报错。
pub fn read_required(path: &Path) -> Result<Loaded> {
    if !path.exists() {
        return Err(Error::NotFound(path.display().to_string()));
    }
    load(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("quillbox-tests");
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn roundtrip_frontmatter() {
        let p = tmp("meta-md.md");
        fs::write(&p, "# 标题\n正文内容").unwrap();

        let meta = Meta {
            id: "id-1".into(),
            kind: Kind::Report,
            status: Status::Active,
            source: "agent".into(),
            task: "排查登录失败".into(),
            created: "2026-12-29T00:00:00Z".into(),
            updated: "2026-12-29T00:00:00Z".into(),
            ttl_days: Some(14),
            hash: "abc".into(),
            tags: vec!["登录".into()],
            ..Default::default()
        };
        save(&p, &meta, "# 标题\n正文内容").unwrap();

        let loaded = load(&p).unwrap();
        assert_eq!(loaded.meta.id, "id-1");
        assert_eq!(loaded.meta.kind, Kind::Report);
        assert_eq!(loaded.meta.ttl_days, Some(14));
        assert_eq!(loaded.meta.tags, vec!["登录".to_string()]);
        assert_eq!(loaded.body, "# 标题\n正文内容");
    }

    #[test]
    fn roundtrip_comment_header() {
        let p = tmp("meta-script.ps1");
        fs::write(&p, "Write-Host 'hi'\n").unwrap();

        let meta = Meta {
            id: "id-2".into(),
            kind: Kind::Script,
            status: Status::Active,
            source: "adopted".into(),
            created: "2026-12-29T00:00:00Z".into(),
            updated: "2026-12-29T00:00:00Z".into(),
            hash: "def".into(),
            ..Default::default()
        };
        save(&p, &meta, "Write-Host 'hi'\n").unwrap();

        let raw = fs::read_to_string(&p).unwrap();
        assert!(raw.starts_with("# qb-meta: {"));

        let loaded = load(&p).unwrap();
        assert_eq!(loaded.meta.id, "id-2");
        assert_eq!(loaded.meta.kind, Kind::Script);
        assert_eq!(loaded.body, "Write-Host 'hi'\n");
    }

    #[test]
    fn ensure_identity_keeps_existing() {
        let p = tmp("ensure.md");
        fs::write(
            &p,
            "---\nqb_id: keep-me\nqb_task: 原任务\n---\n正文",
        )
        .unwrap();

        let defaults = Meta {
            id: "new-id".into(),
            task: "新任务".into(),
            source: "agent".into(),
            created: "2026-12-29T00:00:00Z".into(),
            updated: "2026-12-29T00:00:00Z".into(),
            hash: "h".into(),
            ..Default::default()
        };
        let (meta, changed) = ensure_identity(&p, defaults).unwrap();
        assert!(changed);
        assert_eq!(meta.id, "keep-me");
        assert_eq!(meta.task, "原任务");
        assert_eq!(meta.source, "agent");

        let (_, changed_again) = ensure_identity(&p, Meta::default()).unwrap();
        assert!(!changed_again);
    }

    #[test]
    fn hash_ignores_line_endings() {
        assert_eq!(content_hash("a\r\nb"), content_hash("a\nb"));
        assert_ne!(content_hash("a\nb"), content_hash("a\nc"));
    }

    #[test]
    fn new_fields_roundtrip_frontmatter_and_comment() {
        let md = tmp("meta-gov-fields.md");
        fs::write(&md, "---\ncustom_key: 保留我\n---\n# 标题\n正文\n").unwrap();
        let meta = Meta {
            id: "gov-1".into(),
            source: "adopted".into(),
            created: "2027-01-01T00:00:00Z".into(),
            updated: "2027-01-01T00:00:00Z".into(),
            never_inject: true,
            quarantine: true,
            provenance: "external".into(),
            source_path: "upstream/原文.md".into(),
            source_hash: content_hash("源内容"),
            verified_at: "2027-01-01T01:00:00Z".into(),
            ..Default::default()
        };
        save(&md, &meta, "# 标题\n正文\n").unwrap();
        let raw = fs::read_to_string(&md).unwrap();
        assert!(raw.contains("custom_key: 保留我"), "未知键须保留: {raw}");
        assert!(raw.contains("qb_never_inject: true"), "{raw}");
        assert!(raw.contains("qb_quarantine: true"), "{raw}");
        let loaded = load(&md).unwrap();
        assert_eq!(loaded.meta, meta);
        assert!(loaded.meta.untrusted());
        assert_eq!(loaded.meta.effective_provenance(), "external");

        // update_meta 也走 write_meta_into：解除隔离后 frontmatter 移除键而非残留 true
        let mut released = loaded.meta.clone();
        released.quarantine = false;
        released.never_inject = false;
        update_meta(&md, &released).unwrap();
        let raw2 = fs::read_to_string(&md).unwrap();
        assert!(!raw2.contains("qb_quarantine"), "false 时不写 qb_quarantine: {raw2}");
        assert!(!raw2.contains("qb_never_inject"), "false 时不写 qb_never_inject: {raw2}");
        assert!(raw2.contains("custom_key: 保留我"));
        assert_eq!(load(&md).unwrap().meta, released);

        // 注释 JSON 风格同样无损往返
        let script = tmp("meta-gov-fields.py");
        fs::write(&script, "print('ok')\n").unwrap();
        save(&script, &meta, "print('ok')\n").unwrap();
        let l2 = load(&script).unwrap();
        assert_eq!(l2.meta, meta);
        assert_eq!(l2.body, "print('ok')\n");
    }

    #[test]
    fn new_fields_defaults_and_provenance_fallbacks() {
        let md = tmp("meta-gov-default.md");
        fs::write(&md, "# 纯默认\n").unwrap();
        let m = Meta {
            source: "human".into(),
            ..Default::default()
        };
        save(&md, &m, "# 纯默认\n").unwrap();
        let raw = fs::read_to_string(&md).unwrap();
        for k in [
            "qb_never_inject",
            "qb_quarantine",
            "qb_provenance",
            "qb_source_path",
            "qb_source_hash",
            "qb_verified_at",
        ] {
            assert!(!raw.contains(k), "默认值不应写入 {k}: {raw}");
        }
        let loaded = load(&md).unwrap();
        assert!(!loaded.meta.untrusted());
        assert_eq!(loaded.meta.effective_provenance(), "human");

        let mut agent_m = Meta {
            source: "adopted".into(),
            provenance: "  agent  ".into(),
            ..Default::default()
        };
        assert_eq!(agent_m.effective_provenance(), "agent");
        agent_m.provenance.clear();
        assert_eq!(agent_m.effective_provenance(), "agent");

        // 手工写 1 也解析为 true
        fs::write(&md, "---\nqb_quarantine: 1\nqb_never_inject: 1\n---\nx\n").unwrap();
        let parsed = load(&md).unwrap().meta;
        assert!(parsed.quarantine && parsed.never_inject);
    }

    #[test]
    fn source_freshness_lifecycle_and_human_verify() {
        let root = std::env::temp_dir().join(format!(
            "qb-meta-fresh-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let mut m = Meta::default();

        let f0 = source_freshness(&root, &m);
        assert_eq!(
            f0,
            SourceFreshness {
                has_source: false,
                source_path: String::new(),
                checked: false,
                fresh: true,
                reason: "未绑定上游源文件".to_string(),
            }
        );

        m.source_path = "up.txt".into();
        let f1 = source_freshness(&root, &m);
        assert!(f1.has_source && !f1.checked && !f1.fresh);

        fs::write(root.join("up.txt"), "第一版").unwrap();
        let f2 = source_freshness(&root, &m);
        assert!(f2.has_source && !f2.checked && f2.fresh);

        m.quarantine = true;
        m.never_inject = true;
        m.ttl_days = Some(7);
        m.updated = "2026-01-01T00:00:00Z".into();
        human_verify_source(&root, &mut m, true, true);
        assert!(!m.quarantine, "clear_quarantine=true 解除隔离");
        assert!(m.never_inject, "never_inject 不受核对动作影响");
        assert_eq!(m.updated, m.verified_at);
        assert_eq!(m.source_hash, content_hash("第一版"));
        let f3 = source_freshness(&root, &m);
        assert!(f3.checked && f3.fresh);

        fs::write(root.join("up.txt"), "第二版被修改").unwrap();
        let f4 = source_freshness(&root, &m);
        assert!(f4.has_source && f4.checked && !f4.fresh);
        assert_eq!(f4.reason, "源文件内容自条目核对后已变更");

        // 相对路径以外，绝对路径同样支持
        let abs_sp = root.join("up.txt");
        m.source_path = abs_sp.to_string_lossy().to_string();
        assert!(!source_freshness(&root, &m).fresh);
        fs::remove_file(&abs_sp).unwrap();
        assert!(!source_freshness(&root, &m).fresh);

        let _ = fs::remove_dir_all(&root);
    }
}
