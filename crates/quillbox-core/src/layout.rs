//! 受管目录布局。Quillbox 只在 `.quillbox/` 内创建、修改、删除文件。

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::Result;

pub const DIR: &str = ".quillbox";
pub const DOCS: &str = "docs";
pub const SCRIPTS: &str = "scripts";
pub const CARDS: &str = "cards";
pub const ARCHIVE: &str = "archive";
pub const TRASH: &str = "trash";
pub const CACHE: &str = "cache";
pub const INDEX: &str = "index";
/// 兼容旧名：索引已从单文件 SQLite 迁为 Tantivy 目录型索引。
pub const DB: &str = INDEX;
pub const CONFIG: &str = "config.toml";

/// 参与索引的目录（回收站与缓存不索引）。
pub const INDEXED: [&str; 4] = [DOCS, SCRIPTS, CARDS, ARCHIVE];

/// 全部受管子目录。
pub const ALL: [&str; 6] = [DOCS, SCRIPTS, CARDS, ARCHIVE, TRASH, CACHE];

#[derive(Debug, Clone)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Layout { root: root.into() }
    }

    pub fn project_root(&self) -> &Path {
        &self.root
    }

    pub fn base(&self) -> PathBuf {
        self.root.join(DIR)
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        self.base().join(name)
    }

    pub fn docs(&self) -> PathBuf {
        self.dir(DOCS)
    }

    pub fn scripts(&self) -> PathBuf {
        self.dir(SCRIPTS)
    }

    pub fn cards(&self) -> PathBuf {
        self.dir(CARDS)
    }

    pub fn archive(&self) -> PathBuf {
        self.dir(ARCHIVE)
    }

    pub fn trash(&self) -> PathBuf {
        self.dir(TRASH)
    }

    pub fn cache(&self) -> PathBuf {
        self.dir(CACHE)
    }

    pub fn db(&self) -> PathBuf {
        self.base().join(INDEX)
    }

    /// 目录型检索引擎（Tantivy）的索引目录。
    pub fn index_dir(&self) -> PathBuf {
        self.db()
    }

    pub fn config(&self) -> PathBuf {
        self.base().join(CONFIG)
    }

    pub fn exists(&self) -> bool {
        self.base().is_dir()
    }

    pub fn create(&self) -> Result<()> {
        for name in ALL {
            fs::create_dir_all(self.dir(name))?;
        }
        Ok(())
    }

    /// 路径是否位于受管目录内。
    pub fn is_inside(&self, path: &Path) -> bool {
        path.starts_with(self.base())
    }
}

/// 相对项目根的路径，统一用 `/` 分隔，便于跨平台与写入元数据。
pub fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn abs_path(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(seg);
    }
    p
}
