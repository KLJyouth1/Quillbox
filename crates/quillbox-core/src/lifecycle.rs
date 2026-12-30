//! 生命周期：到期只标记，不删除；删除必须走回收站。

use serde::Serialize;

use crate::error::Result;
use crate::index::{age_days, now, Index};
use crate::meta_io;
use crate::model::{Meta, Status};
use crate::project::Project;
use crate::trash;

#[derive(Debug, Clone, Serialize, Default)]
pub struct TickReport {
    pub checked: usize,
    pub marked: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkippedItem {
    pub rel_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct GcReport {
    pub trashed: Vec<String>,
    pub skipped: Vec<SkippedItem>,
    pub dry_run: bool,
}

/// 推进生命周期：超过存活期的 draft / active 标记为 stale。
pub fn tick(p: &Project, idx: &Index) -> Result<TickReport> {
    let mut report = TickReport::default();

    for entry in idx.all()? {
        let Some(ttl) = entry.meta.ttl_days else {
            continue;
        };
        if !matches!(entry.meta.status, Status::Draft | Status::Active) {
            continue;
        }
        report.checked += 1;

        if age_days(&entry.meta.updated) < ttl {
            continue;
        }

        let ts = now();
        let mut meta: Meta = entry.meta.clone();
        meta.status = Status::Stale;
        meta.updated = ts.clone();
        meta_io::update_meta(&p.abs(&entry.rel_path), &meta)?;
        idx.set_status(&meta.id, Status::Stale, &ts)?;
        idx.log(&meta.id, "stale", &format!("超过存活期 {ttl} 天"))?;
        report.marked.push(entry.rel_path);
    }

    Ok(report)
}

/// 把已经 stale 足够久的文件移入回收站。被引用的文件默认跳过。
pub fn gc(p: &Project, idx: &Index, dry_run: bool, force: bool) -> Result<GcReport> {
    let mut report = GcReport {
        dry_run,
        ..Default::default()
    };
    let wait = p.config.policy.stale_gc_days;

    for entry in idx.all()? {
        if entry.meta.status != Status::Stale {
            continue;
        }
        if age_days(&entry.meta.updated) < wait {
            report.skipped.push(SkippedItem {
                rel_path: entry.rel_path,
                reason: format!("标记 stale 未满 {wait} 天"),
            });
            continue;
        }
        if entry.refs > 0 && !force {
            report.skipped.push(SkippedItem {
                rel_path: entry.rel_path,
                reason: format!("被 {} 处引用，需 --force 才清理", entry.refs),
            });
            continue;
        }
        if dry_run {
            report.trashed.push(entry.rel_path);
            continue;
        }
        trash::move_to_trash(p, idx, &entry)?;
        report.trashed.push(entry.rel_path);
    }

    Ok(report)
}

/// 手动归档：移入 `.quillbox/archive/` 并把状态置为 archived。
pub fn archive(p: &Project, idx: &Index, id: &str) -> Result<String> {
    let entry = idx
        .get(id)?
        .ok_or_else(|| crate::error::Error::NotFound(id.to_string()))?;
    let src = p.abs(&entry.rel_path);
    let dir = p.layout.archive();
    std::fs::create_dir_all(&dir)?;

    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| crate::error::Error::Invalid("文件名无效".into()))?
        .to_string();
    let dst = if dir.join(&name).exists() {
        let (stem, ext) = name.split_once('.').unwrap_or((&name, ""));
        let suffix: String = entry.meta.id.chars().take(6).collect();
        dir.join(if ext.is_empty() {
            format!("{stem}-{suffix}")
        } else {
            format!("{stem}-{suffix}.{ext}")
        })
    } else {
        dir.join(&name)
    };

    let ts = now();
    let mut meta = entry.meta.clone();
    meta.status = Status::Archived;
    meta.updated = ts.clone();
    meta_io::transplant(&src, &dst, &meta)?;
    std::fs::remove_file(&src)?;

    idx.remove(&entry.rel_path)?;
    idx.log(id, "archived", &p.rel(&dst))?;
    Ok(p.rel(&dst))
}
