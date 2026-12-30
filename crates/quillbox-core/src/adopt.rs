//! 收编：把游离产物移入受管目录并赋予身份。
//!
//! 先完整写入新位置，再删除原文件——中途失败不会丢内容。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::Result;
use crate::meta_io;
use crate::project::{kind_from_ext, kind_from_name, mtime_iso, Project, SyncReport};

#[derive(Debug, Clone, Serialize)]
pub struct AdoptItem {
    pub from: String,
    pub to: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct AdoptReport {
    pub moved: Vec<AdoptItem>,
    pub skipped: Vec<(String, String)>,
    pub sync: Option<SyncReport>,
    pub dry_run: bool,
}

pub fn adopt(p: &Project, rels: &[String], dry_run: bool) -> Result<AdoptReport> {
    let mut report = AdoptReport {
        dry_run,
        ..Default::default()
    };

    let git_tracked = if rels.is_empty() {
        None
    } else {
        crate::scan::git_tracked_rel_set(&p.root)
    };

    for rel in rels {
        let src = p.abs(rel);
        if !src.is_file() {
            report.skipped.push((rel.clone(), "文件不存在".to_string()));
            continue;
        }
        if p.layout.is_inside(&src) {
            report
                .skipped
                .push((rel.clone(), "已在受管目录内".to_string()));
            continue;
        }
        if git_tracked
            .as_ref()
            .is_some_and(|set| set.contains(&crate::scan::normalize_git_rel(rel)))
        {
            report.skipped.push((
                rel.clone(),
                "git 受跟踪文件，禁止移动（保护仓库工作区与索引）".to_string(),
            ));
            continue;
        }

        let loaded = meta_io::load(&src)?;
        let (kind, kind_ttl) = if loaded.kind_declared {
            p.config.resolve_kind(loaded.meta.kind_key())
        } else {
            let k = kind_from_name(&src).unwrap_or_else(|| kind_from_ext(&src));
            (k, p.ttl_for(k))
        };
        let target_dir = p.layout.dir(kind.dir());
        let target = unique_target(&target_dir, &src);

        // 已声明的字段一律保留，只补空缺——Agent 写好的状态与任务不该被收编覆盖。
        let mtime = mtime_iso(&src);
        let mut meta = loaded.meta.clone();
        if meta.id.trim().is_empty() {
            meta.id = format!("qb-{}", uuid::Uuid::new_v4().simple());
        }
        if meta.source.trim().is_empty() {
            meta.source = "adopted".to_string();
        }
        if meta.created.trim().is_empty() {
            meta.created = mtime.clone();
        }
        if meta.updated.trim().is_empty() {
            meta.updated = mtime;
        }
        meta.kind = kind;
        if meta.ttl_days.is_none() {
            meta.ttl_days = kind_ttl;
        }
        meta.hash = meta_io::content_hash(&loaded.body);
        if meta.origin.trim().is_empty() {
            meta.origin = rel.clone();
        }

        let to_rel = p.rel(&target);
        if dry_run {
            report.moved.push(AdoptItem {
                from: rel.clone(),
                to: to_rel,
                id: meta.id,
            });
            continue;
        }

        fs::create_dir_all(&target_dir)?;
        meta_io::transplant(&src, &target, &meta)?;
        fs::remove_file(&src)?;

        report.moved.push(AdoptItem {
            from: rel.clone(),
            to: to_rel,
            id: meta.id,
        });
    }

    if !dry_run && !report.moved.is_empty() {
        report.sync = Some(p.sync()?);
        let idx = p.index()?;
        for item in &report.moved {
            idx.log(
                &item.id,
                "adopted",
                &format!("{} -> {}", item.from, item.to),
            )?;
        }
    }

    Ok(report)
}

/// 目标目录里不重名：name.md → name-2.md → name-3.md
fn unique_target(dir: &Path, src: &Path) -> PathBuf {
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("untitled")
        .to_string();
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("md");

    let mut candidate = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta_io;
    use crate::scan::scan_strays;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root =
            std::env::temp_dir().join(format!("qb-adopt-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn property_adopt_conserves_body_content() {
        let (root, p) = temp_project("prop");
        let alphabet: Vec<char> = "#标题 正文，。abcXYZ0123\n-列表*强调`代码`>引用 "
            .chars()
            .collect();
        let mut seed: u64 = 0xA11CE;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        let mut originals = Vec::new();
        for i in 0..20 {
            let len = 30 + next() % 200;
            let mut text = String::new();
            for _ in 0..len {
                text.push(alphabet[next() % alphabet.len()]);
            }
            // 首行固定为标题，避免随机出 "---" 被当作 frontmatter
            let text = format!("# 文档{i}\n\n{text}\n");
            let name = format!("游离产物-{i}.md");
            std::fs::write(root.join(&name), &text).unwrap();
            originals.push((name, text));
        }
        let strays: Vec<String> = scan_strays(&p)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        assert_eq!(strays.len(), 20);
        let rep = adopt(&p, &strays, false).unwrap();
        assert_eq!(rep.moved.len(), 20);
        for (name, text) in &originals {
            assert!(!root.join(name).exists(), "原位置应删除: {name}");
            let rel = format!(".quillbox/docs/{name}");
            let loaded = meta_io::load(&p.abs(&rel)).unwrap();
            assert_eq!(&loaded.body, text, "正文必须逐字节守恒: {name}");
            assert_eq!(loaded.meta.origin, *name);
            assert!(loaded.meta.id.starts_with("qb-"));
        }
    }

    #[test]
    fn git_tracked_files_are_never_scanned_or_moved_by_adopt() {
        use std::process::Command;

        let (root, p) = temp_project("git-protect");
        let init = Command::new("git")
            .arg("-c")
            .arg("init.defaultBranch=main")
            .arg("init")
            .current_dir(&root)
            .output()
            .expect("git binary must be available");
        assert!(init.status.success(), "git init failed: {:?}", init);

        let tracked_md = "# README zh-Hans\n\n原始受跟踪正文，不能被改写或搬走。\n";
        let tracked_notice = "# Notices\n\nThird party notices body.\n";
        let untracked_md = "# 草稿\n\n这是真正未被 git 跟踪的根目录草稿。\n";
        fs::write(root.join("README.zh-Hans.md"), tracked_md).unwrap();
        fs::write(root.join("THIRD_PARTY_NOTICES.md"), tracked_notice).unwrap();
        fs::write(root.join("draft_note.md"), untracked_md).unwrap();

        let add = Command::new("git")
            .arg("-c")
            .arg("safe.directory=*")
            .arg("-C")
            .arg(&root)
            .args(["add", "README.zh-Hans.md", "THIRD_PARTY_NOTICES.md"])
            .output()
            .unwrap();
        assert!(add.status.success(), "git add failed: {:?}", add);

        let strays: Vec<String> = scan_strays(&p)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        assert!(strays.contains(&"draft_note.md".to_string()), "{strays:?}");
        assert!(
            !strays.contains(&"README.zh-Hans.md".to_string()),
            "{strays:?}"
        );
        assert!(
            !strays.contains(&"THIRD_PARTY_NOTICES.md".to_string()),
            "{strays:?}"
        );

        let rels = vec![
            "README.zh-Hans.md".to_string(),
            "THIRD_PARTY_NOTICES.md".to_string(),
            "draft_note.md".to_string(),
        ];
        let dry = adopt(&p, &rels, true).unwrap();
        assert_eq!(dry.moved.len(), 1, "{dry:?}");
        assert_eq!(dry.moved[0].from, "draft_note.md");
        assert_eq!(dry.skipped.len(), 2, "{dry:?}");
        assert_eq!(
            fs::read_to_string(root.join("README.zh-Hans.md")).unwrap(),
            tracked_md
        );
        assert_eq!(
            fs::read_to_string(root.join("draft_note.md")).unwrap(),
            untracked_md
        );

        let real = adopt(&p, &rels, false).unwrap();
        assert_eq!(real.moved.len(), 1, "{real:?}");
        assert_eq!(real.skipped.len(), 2, "{real:?}");
        assert!(root.join("README.zh-Hans.md").is_file());
        assert!(root.join("THIRD_PARTY_NOTICES.md").is_file());
        assert_eq!(
            fs::read_to_string(root.join("README.zh-Hans.md")).unwrap(),
            tracked_md
        );
        assert_eq!(
            fs::read_to_string(root.join("THIRD_PARTY_NOTICES.md")).unwrap(),
            tracked_notice
        );
        assert!(!root.join("draft_note.md").exists());
        assert!(root.join(".quillbox/docs/draft_note.md").is_file());

        let _ = fs::remove_dir_all(&root);
    }
}
