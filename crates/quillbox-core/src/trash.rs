//! 回收站：删除的唯一通道。
//!
//! 任何文件都先移进 `.quillbox/trash/<时间戳>-<短id>/`，连同 `.meta.json`
//! 记录原位置与身份，恢复时原样还原。真正删除只在显式 `purge` 时发生。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::{Error, Result};
use crate::index::{age_days, now, Index};
use crate::meta_io;
use crate::model::{Entry, Meta, Status};
use crate::project::Project;

const META_FILE: &str = ".meta.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashItem {
    pub id: String,
    pub rel_path: String,
    pub trashed_at: String,
    pub size: u64,
    pub meta: Meta,
    #[serde(skip)]
    pub dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct PurgeReport {
    pub purged: Vec<(String, u64)>,
    pub kept: usize,
    pub freed: u64,
    pub dry_run: bool,
}

pub fn move_to_trash(p: &Project, idx: &Index, entry: &Entry) -> Result<TrashItem> {
    let src = p.abs(&entry.rel_path);
    if !src.is_file() {
        return Err(Error::NotFound(entry.rel_path.clone()));
    }

    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let short: String = entry.meta.id.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
    let dir = p.layout.trash().join(format!("{stamp}-{short}"));
    fs::create_dir_all(&dir)?;

    let file_name = src
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "file".into());
    let dst = dir.join(&file_name);
    move_file(&src, &dst)?;

    let mut meta = entry.meta.clone();
    meta.status = Status::Trashed;
    let item = TrashItem {
        id: entry.meta.id.clone(),
        rel_path: entry.rel_path.clone(),
        trashed_at: now(),
        size: entry.size,
        meta,
        dir: dir.clone(),
    };
    fs::write(dir.join(META_FILE), serde_json::to_string_pretty(&item)?)?;

    idx.remove(&entry.rel_path)?;
    idx.log(&item.id, "trashed", &entry.rel_path)?;
    Ok(item)
}

pub fn list(p: &Project) -> Result<Vec<TrashItem>> {
    let mut items = Vec::new();
    let trash = p.layout.trash();
    if !trash.is_dir() {
        return Ok(items);
    }

    for entry in fs::read_dir(&trash)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let meta_path = entry.path().join(META_FILE);
        if !meta_path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&meta_path)?;
        let mut item: TrashItem = serde_json::from_str(&text)?;
        item.dir = entry.path();
        items.push(item);
    }

    items.sort_by(|a, b| b.trashed_at.cmp(&a.trashed_at));
    Ok(items)
}

/// 恢复文件。`to_origin` 为真时回到收编前的原始位置，否则回到受管目录原位置。
pub fn restore(p: &Project, id: &str, to_origin: bool) -> Result<String> {
    let item = list(p)?
        .into_iter()
        .find(|i| i.id == id || i.dir.file_name().map(|n| n.to_string_lossy().contains(id)).unwrap_or(false))
        .ok_or_else(|| Error::NotFound(format!("回收站中没有 {id}")))?;

    let target_rel = if to_origin && !item.meta.origin.trim().is_empty() {
        item.meta.origin.clone()
    } else {
        item.rel_path.clone()
    };
    let target = unique(p.abs(&target_rel));
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    let file = find_payload(&item.dir)?;
    move_file(&file, &target)?;
    fs::remove_file(item.dir.join(META_FILE))?;
    let _ = fs::remove_dir(&item.dir);

    // 恢复后重置为草稿并重新计时，避免刚恢复就被再次判定过期清走。
    if let Ok(loaded) = meta_io::load(&target) {
        let mut meta = loaded.meta;
        meta.status = Status::Draft;
        meta.updated = now();
        meta_io::save(&target, &meta, &loaded.body)?;
    }

    Ok(p.rel(&target))
}

pub fn purge(p: &Project, older_than_days: i64, dry_run: bool) -> Result<PurgeReport> {
    let mut report = PurgeReport {
        dry_run,
        ..Default::default()
    };

    for item in list(p)? {
        if age_days(&item.trashed_at) < older_than_days {
            report.kept += 1;
            continue;
        }
        let bytes = dir_size(&item.dir);
        report.purged.push((item.rel_path.clone(), bytes));
        report.freed += bytes;
        if !dry_run {
            fs::remove_dir_all(&item.dir)?;
        }
    }

    Ok(report)
}

fn find_payload(dir: &Path) -> Result<PathBuf> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name != META_FILE {
            return Ok(entry.path());
        }
    }
    Err(Error::NotFound(format!("回收站目录为空：{}", dir.display())))
}

fn move_file(src: &Path, dst: &Path) -> Result<()> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    // 跨卷时退化为复制 + 删除，复制成功才删源文件。
    fs::copy(src, dst)?;
    fs::remove_file(src)?;
    Ok(())
}

fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("restored")
        .to_string();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();

    let mut n = 2;
    loop {
        let candidate = if ext.is_empty() {
            dir.join(format!("{stem}-{n}"))
        } else {
            dir.join(format!("{stem}-{n}.{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

pub fn dir_size(dir: &Path) -> u64 {
    WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}
