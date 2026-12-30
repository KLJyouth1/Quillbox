//! 跨项目全局库：把可复用的知识卡 / 脚本 / 文档沉淀到项目之外。
//!
//! 位置：`QB_GLOBAL_HOME` 环境变量，或 `~/.quillbox/global`。
//! 它本身就是一个标准 Quillbox 项目（同样的 `.quillbox/` 布局与索引），
//! 因此 `qb ls --global` / `qb recall --global` / `qb lint --global` 等命令全部直接可用。
//! 写入走 `promote`：把当前项目的受管文件复制进来（新 id，正文与编码原样）。

use std::path::PathBuf;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::index::{now, Index};
use crate::meta_io;
use crate::model::Meta;
use crate::project::Project;

pub const ENV: &str = "QB_GLOBAL_HOME";

/// 全局库根目录：优先 `QB_GLOBAL_HOME`，否则 `~/.quillbox/global`。
pub fn home() -> PathBuf {
    if let Some(v) = std::env::var_os(ENV) {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let base = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".quillbox").join("global")
}

/// 打开全局库；还没初始化就自动初始化并同步一次。
pub fn open_or_init() -> Result<Project> {
    let root = home();
    std::fs::create_dir_all(&root)?;
    if root.join(".quillbox").is_dir() {
        Project::open(&root)
    } else {
        let p = Project::init(&root)?;
        p.sync()?;
        Ok(p)
    }
}

/// 只在全局库已存在时打开（不创建任何目录，适合只读查询）。
pub fn open_if_exists() -> Option<Project> {
    let root = home();
    if root.join(".quillbox").is_dir() {
        Project::open(&root).ok()
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PromoteItem {
    pub from: String,
    pub to: String,
    pub id: String,
    /// false 表示全局库里已有同内容文件（幂等，不重复复制）
    pub created: bool,
}

/// 把 src 项目里的一个受管文件复制到全局库 dst。
///
/// - 新副本分配新 id（避免两个项目同 id 冲突），保留 kind / status / task / tags / 正文；
/// - `supersedes` 若指向 src 里某个文件，改写为那个**文件的名字**（跨项目稳定可解析）；
/// - 目标位置已有同内容 → 幂等返回 created=false，沿用全局库里的 id；
/// - 目标位置已有不同内容 → 覆盖正文与身份，保留全局库里的 id。
pub fn promote(
    src: &Project,
    src_idx: &Index,
    r: &str,
    dst: &Project,
    redact: bool,
) -> Result<PromoteItem> {
    let entry = resolve(src_idx, r)?;
    let dst_idx = dst.index()?;
    let rel_in_dst = entry.rel_path.clone();
    let target = dst.abs(&rel_in_dst);
    let existing = dst_idx.by_path(&rel_in_dst)?;

    if let Some(ex) = &existing {
        if ex.meta.hash == entry.meta.hash && ex.meta.kind == entry.meta.kind {
            return Ok(PromoteItem {
                from: entry.rel_path,
                to: rel_in_dst,
                id: ex.meta.id.clone(),
                created: false,
            });
        }
    }

    let mut meta: Meta = match existing {
        Some(ex) => {
            let mut m = ex.meta;
            m.updated = now();
            m
        }
        None => {
            let mut m = entry.meta.clone();
            m.id = format!("qb-{}", uuid::Uuid::new_v4().simple());
            m.updated = now();
            m.origin = String::new();
            let sup = m.supersedes.trim().to_string();
            if !sup.is_empty() {
                m.supersedes = match src_idx.get(&sup)? {
                    Some(t) => base_name(&t.rel_path).to_string(),
                    None => base_name(&sup).to_string(),
                };
            }
            m
        }
    };
    meta.hash = entry.meta.hash.clone();

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if redact {
        // 共享前脱敏（fail-closed）：凭据 → [REDACTED]，邮箱/IP/手机 → 占位符
        let loaded = meta_io::load(&src.abs(&entry.rel_path))?;
        let body = crate::privacy::redact(&loaded.body).map_err(Error::Invalid)?;
        meta_io::save(&target, &meta, &body)?;
    } else {
        // transplant 保留原 frontmatter 中的非 Quillbox 键；正文与编码原样
        meta_io::transplant(&src.abs(&entry.rel_path), &target, &meta)?;
    }
    dst.sync()?;

    let idx2 = dst.index()?;
    let id = idx2
        .by_path(&rel_in_dst)?
        .map(|e| e.meta.id)
        .unwrap_or(meta.id.clone());

    Ok(PromoteItem {
        from: entry.rel_path,
        to: rel_in_dst,
        id,
        created: true,
    })
}

fn base_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn resolve(idx: &Index, r: &str) -> Result<crate::Entry> {
    if let Some(e) = idx.get(r)? {
        return Ok(e);
    }
    if let Some(e) = idx.by_path(r)? {
        return Ok(e);
    }
    let suffix = format!("/{r}");
    if let Some(e) = idx
        .all()?
        .into_iter()
        .find(|e| e.rel_path.ends_with(&suffix) || e.title == r)
    {
        return Ok(e);
    }
    Err(Error::NotFound(r.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Kind, Status};
    use std::fs;

    fn temp_project(name: &str) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-global-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn promote_copies_with_new_id_and_translates_supersedes() {
        let (root, src) = temp_project("src");
        let (droot, dst) = temp_project("dst");

        // 两张卡：v2 supersedes v1
        fs::write(
            root.join(".quillbox/cards/结论.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 结论\n\n## 结论\n\n- 旧（证据：a.md）\n",
        )
        .unwrap();
        fs::write(root.join(".quillbox/docs/a.md"), "# A\n\n数据。\n").unwrap();
        src.sync().unwrap();
        let idx = src.index().unwrap();
        let v1 = idx.by_path(".quillbox/cards/结论.md").unwrap().unwrap();

        fs::write(
            root.join(".quillbox/cards/结论-v2.md"),
            format!("---\nqb_kind: card\nqb_status: active\nqb_supersedes: {}\n---\n\n# 结论 v2\n\n## 结论\n\n- 新（证据：a.md）\n", v1.meta.id),
        )
        .unwrap();
        src.sync().unwrap();
        let idx = src.index().unwrap();
        let v1 = idx.by_path(".quillbox/cards/结论.md").unwrap().unwrap();
        assert_eq!(v1.meta.status, Status::Superseded);

        // 只共享 v2 → supersedes 由 id 改写为旧卡文件名
        let item = promote(&src, &idx, "结论-v2.md", &dst, false).unwrap();
        assert!(item.created);
        assert_eq!(item.to, ".quillbox/cards/结论-v2.md");
        let dst_text = fs::read_to_string(droot.join(".quillbox/cards/结论-v2.md")).unwrap();
        assert!(dst_text.contains("qb_supersedes: 结论.md"), "应改写为文件名: {dst_text}");
        assert!(dst_text.contains("qb_kind: card"));

        // 新 id 与源不同，且再次 promote 幂等
        assert_ne!(item.id, idx.by_path(".quillbox/cards/结论-v2.md").unwrap().unwrap().meta.id);
        let again = promote(&src, &idx, "结论-v2.md", &dst, false).unwrap();
        assert!(!again.created);
        assert_eq!(again.id, item.id);

        // 再共享 v1（源里是 superseded，原样带过去）
        let item1 = promote(&src, &idx, "结论.md", &dst, false).unwrap();
        assert!(item1.created);
        let dst_idx = dst.index().unwrap();
        let g1 = dst_idx.by_path(".quillbox/cards/结论.md").unwrap().unwrap();
        assert_eq!(g1.meta.kind, Kind::Card);
        assert_eq!(g1.meta.status, Status::Superseded);

        // 全局库 lint：supersedes 可解析，无 broken-supersede
        let lint = crate::lint::lint(&dst, &dst_idx).unwrap();
        assert!(
            lint.issues.iter().all(|i| i.rule != "broken-supersede"),
            "{:?}",
            lint.issues
        );
    }

    #[test]
    fn promote_overwrites_changed_content_but_keeps_global_id() {
        let (root, src) = temp_project("b-src");
        let (droot, dst) = temp_project("b-dst");
        fs::write(root.join(".quillbox/scripts/warmup.sh"), "# 预热\n\necho a\n").unwrap();
        src.sync().unwrap();
        let idx = src.index().unwrap();
        let first = promote(&src, &idx, "warmup.sh", &dst, false).unwrap();
        assert!(first.created);

        // 源里改了内容 → 再 promote 覆盖正文，但全局 id 不变
        fs::write(root.join(".quillbox/scripts/warmup.sh"), "# 预热\n\necho b\n").unwrap();
        src.sync().unwrap();
        let idx = src.index().unwrap();
        let second = promote(&src, &idx, "warmup.sh", &dst, false).unwrap();
        assert!(second.created);
        assert_eq!(second.id, first.id);
        let text = fs::read_to_string(droot.join(".quillbox/scripts/warmup.sh")).unwrap();
        assert!(text.contains("echo b"));
    }

    #[test]
    fn promote_with_redact_scrubs_secrets_and_pii() {
        let (root, src) = temp_project("redact-src");
        let (droot, dst) = temp_project("redact-dst");
        fs::write(
            root.join(".quillbox/docs/接入说明.md"),
            "# 接入说明\n\n测试账号 alice@example.com，手机 13812345678，密钥 sk-proj-abcdefghijklmnop1234。\n",
        )
        .unwrap();
        src.sync().unwrap();
        let idx = src.index().unwrap();
        let item = promote(&src, &idx, "接入说明.md", &dst, true).unwrap();
        assert!(item.created);
        let text = fs::read_to_string(droot.join(".quillbox/docs/接入说明.md")).unwrap();
        for bad in ["alice@", "13812345678", "sk-proj-"] {
            assert!(!text.contains(bad), "未脱敏: {bad} in {text}");
        }
        assert!(text.contains("<EMAIL_ADDRESS>") && text.contains("<PHONE_NUMBER>") && text.contains("[REDACTED]"));
        assert!(text.contains("qb_kind: doc"), "身份块应保留: {text}");
    }
}
