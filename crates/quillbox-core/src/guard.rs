//! 存储守卫：报告占用与水位，给出可回收量。
//!
//! 守卫只读，唯一的写操作是清空 `.quillbox/cache/`——
//! 那是 Quillbox 自己划定的临时产物区，清空不会碰到任何用户文件。

use std::fs;

use serde::Serialize;
use walkdir::WalkDir;

use crate::error::Result;
use crate::index::Index;
use crate::layout::ALL;
use crate::project::Project;
use crate::trash;

#[derive(Debug, Clone, Serialize)]
pub struct DirStat {
    pub name: String,
    pub bytes: u64,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuardReport {
    pub disk_total: u64,
    pub disk_free: u64,
    pub free_pct: f64,
    /// ok / warn / critical
    pub level: String,
    pub managed_bytes: u64,
    pub dirs: Vec<DirStat>,
    pub reclaimable: u64,
    pub duplicate_groups: usize,
    pub duplicate_bytes: u64,
    pub trash_files: usize,
    pub advice: Vec<String>,
}

pub fn report(p: &Project, idx: &Index) -> Result<GuardReport> {
    let disk_total = fs2::total_space(&p.root).unwrap_or(0);
    let disk_free = fs2::free_space(&p.root).unwrap_or(0);
    let free_pct = if disk_total > 0 {
        disk_free as f64 * 100.0 / disk_total as f64
    } else {
        100.0
    };

    let mut dirs = Vec::new();
    let mut managed_bytes = 0u64;
    for name in ALL {
        let dir = p.layout.dir(name);
        let (bytes, files) = stat_dir(&dir);
        managed_bytes += bytes;
        dirs.push(DirStat {
            name: name.to_string(),
            bytes,
            files,
        });
    }

    let duplicates = idx.duplicates()?;
    let duplicate_bytes: u64 = duplicates.iter().map(|d| d.bytes).sum();
    let trash_files = trash::list(p)?.len();

    let cache_bytes = dirs
        .iter()
        .find(|d| d.name == crate::layout::CACHE)
        .map(|d| d.bytes)
        .unwrap_or(0);
    let trash_bytes = dirs
        .iter()
        .find(|d| d.name == crate::layout::TRASH)
        .map(|d| d.bytes)
        .unwrap_or(0);

    let mut advice = Vec::new();
    if free_pct < p.config.guard.critical_free_pct {
        advice.push(format!(
            "磁盘剩余仅 {free_pct:.1}%，已低于严重阈值 {}%。先清缓存与回收站，不要靠删项目文件腾空间。",
            p.config.guard.critical_free_pct
        ));
    } else if free_pct < p.config.guard.warn_free_pct {
        advice.push(format!(
            "磁盘剩余 {free_pct:.1}%，低于告警阈值 {}%。",
            p.config.guard.warn_free_pct
        ));
    }
    if cache_bytes > 0 {
        advice.push(format!(
            "缓存占用 {}，执行 `qb cache clean` 可立即回收。",
            human(cache_bytes)
        ));
    }
    if trash_files > 0 {
        advice.push(format!(
            "回收站有 {trash_files} 个文件（{}），确认无误后执行 `qb trash purge` 彻底删除。",
            human(trash_bytes)
        ));
    }
    if !duplicates.is_empty() {
        advice.push(format!(
            "发现 {} 组内容完全相同的文件（共 {}），建议合并后只留一份。",
            duplicates.len(),
            human(duplicate_bytes)
        ));
    }
    if advice.is_empty() {
        advice.push("一切正常。".to_string());
    }

    let level = if free_pct < p.config.guard.critical_free_pct {
        "critical"
    } else if free_pct < p.config.guard.warn_free_pct {
        "warn"
    } else {
        "ok"
    };

    Ok(GuardReport {
        disk_total,
        disk_free,
        free_pct,
        level: level.to_string(),
        managed_bytes,
        dirs,
        reclaimable: cache_bytes + trash_bytes,
        duplicate_groups: duplicates.len(),
        duplicate_bytes,
        trash_files,
        advice,
    })
}

pub fn clean_cache(p: &Project, dry_run: bool) -> Result<u64> {
    let cache = p.layout.cache();
    if !cache.is_dir() {
        return Ok(0);
    }
    let freed = trash::dir_size(&cache);
    if !dry_run {
        for entry in fs::read_dir(&cache)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(freed)
}

fn stat_dir(dir: &std::path::Path) -> (u64, usize) {
    if !dir.is_dir() {
        return (0, 0);
    }
    let mut bytes = 0u64;
    let mut files = 0usize;
    for entry in WalkDir::new(dir).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                bytes += m.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}
