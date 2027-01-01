//! Quillbox 核心库。
//!
//! 设计原则：
//! - **纯文本是唯一事实来源**。元数据写在文件自身（md 用 YAML frontmatter，
//!   脚本用首行注释 JSON），Tantivy 倒排/文档索引可随时用 `sync` 重建。
//! - **Quillbox 只动自己管的文件**。任何删除都只发生在 `.quillbox/` 内，
//!   且一律先进回收站，可恢复。
//! - **不做隐式破坏**。过期只标记，不自动删；真删必须显式命令 + 确认。

pub mod adopt;
pub mod agents_md;
pub mod audit;
pub mod bundle;
pub mod chunk;
pub mod config;
pub mod context;
mod engine;
pub mod error;
pub mod eval;
pub mod frontmatter;
pub mod global;
pub mod guard;
pub mod handoff;
pub mod hookcheck;
pub mod hopfield;
pub mod doctor;
pub mod diskledger;
pub mod index;
pub mod layout;
pub mod lifecycle;
pub mod lint;
pub mod meta_io;
pub mod model;
pub mod ppr;
pub mod preflight;
pub mod privacy;
pub mod proposals;
pub mod project;
pub mod reuse;
pub mod ruleaudit;
pub mod scan;
pub mod shell_assoc;
pub mod similar;
pub mod synonym;
pub mod t2s;
pub mod textio;
pub mod trash;

pub use error::{Error, Result};
pub use model::{Entry, Kind, Meta, Status};
pub use project::Project;
