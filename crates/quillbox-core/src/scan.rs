//! 巡检：找出散落在项目里的「无主产物」。
//!
//! 默认只认项目根目录（Agent 最常乱放的位置）以及配置里显式声明的巡检目录，
//! 避免误伤仓库自带的 `docs/`、`src/` 等正常结构。
//!
//! git 受跟踪文件（`git ls-files --cached`）属于仓库本身，不算游离产物，也禁止收编搬走。

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;
use walkdir::{DirEntry, WalkDir};

use crate::error::Result;
use crate::model::Kind;
use crate::project::{has_adopt_ext, kind_from_ext, kind_from_name, Project};

#[derive(Debug, Clone, Serialize)]
pub struct Stray {
    pub rel_path: String,
    pub size: u64,
    pub kind: Kind,
    pub has_identity: bool,
    pub reason: String,
}

pub(crate) fn normalize_git_rel(rel: &str) -> String {
    let mut s = rel.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    s.trim_start_matches('/').to_lowercase()
}

pub(crate) fn git_tracked_rel_set(root: &Path) -> Option<HashSet<String>> {
    if !root.join(".git").exists() {
        return None;
    }
    let out = Command::new("git")
        .arg("-c")
        .arg("safe.directory=*")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--cached", "-z"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(
        text.split('\0')
            .filter(|s| !s.trim().is_empty())
            .map(normalize_git_rel)
            .collect(),
    )
}

pub fn scan_strays(p: &Project) -> Result<Vec<Stray>> {
    let cfg = &p.config.scan;
    let git_tracked = git_tracked_rel_set(&p.root);
    let mut out: Vec<Stray> = Vec::new();

    let mut targets = vec![(p.root.clone(), true)];
    for dir in &cfg.watch_dirs {
        targets.push((p.abs(dir), false));
    }

    for (base, root_only) in targets {
        if !base.is_dir() {
            continue;
        }
        let walker = WalkDir::new(&base)
            .into_iter()
            .filter_entry(|e| !skip_dir(e, cfg))
            .filter_map(|e| e.ok());

        for entry in walker {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            // walkdir 的根自身是 depth 0，根目录下的直接子项是 depth 1。
            if root_only && entry.depth() > 1 {
                continue;
            }
            if !has_adopt_ext(path, &cfg.adopt_exts) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if root_only && cfg.protected.iter().any(|x| x.eq_ignore_ascii_case(name)) {
                continue;
            }

            let rel = p.rel(path);
            if git_tracked
                .as_ref()
                .is_some_and(|set| set.contains(&normalize_git_rel(&rel)))
            {
                continue;
            }
            let text = fs::read_to_string(path).unwrap_or_default();
            let has_identity = text.contains("qb_id:") || text.contains("qb-meta:");
            let reason = if has_identity {
                "带 Quillbox 身份却写在受管目录外".to_string()
            } else if root_only {
                "项目根目录游离产物".to_string()
            } else {
                "巡检目录产物".to_string()
            };

            out.push(Stray {
                size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
                kind: kind_from_name(path).unwrap_or_else(|| kind_from_ext(path)),
                has_identity,
                rel_path: rel,
                reason,
            });
        }
    }

    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(out)
}

fn skip_dir(entry: &DirEntry, cfg: &crate::config::Scan) -> bool {
    if !entry.file_type().is_dir() || entry.depth() == 0 {
        return false;
    }
    let name = entry.file_name().to_string_lossy();
    cfg.ignore_dirs.iter().any(|d| name.eq_ignore_ascii_case(d))
}
