//! 生态磁盘账本与可逆清理（三档分级、生态保护名单、隔离区批次恢复、清理回执）。
//!
//! 设计原则与不变量：
//! - **永不移出项目根**：`clean_dirs` 只处理项目根内部的普通子目录；全局缓存/工具链/模型目录
//!   只做有界只读探测（`tier="protected", cleanable=false`），绝不进入清理提案。
//! - **三档分级**：`safe`（可再生纯缓存，闲置 ≥1 天且非活跃才默认勾选）、`confirm`（依赖/构建目录，
//!   永不默认勾选，隔离区可恢复）、`protected`（只展示，`cleanable=false`）。
//! - **防重复计字节**：已识别为候选目录后不再下钻；绝不进入 `.git` / `.quillbox`；junction / 符号链接 /
//!   Windows Reparse Point 一律不跟随、不移动；含 `.git` 或 git 跟踪文件的目录强制保护。
//! - **活跃硬保护**：最近 20 分钟（`ACTIVE_WINDOW_SECS`）内有写入的目录即使 `safe` 也在 `plan_clean`
//!   中被硬跳过；`execute_clean` 每次重新走 `plan_clean` 做 TOCTOU 复核，不信任调用方传入的字节/档位。
//! - **可逆移动**：只做同卷 `fs::rename` 到 `.quillbox/trash/<batch_id>/` 并写 UTF-8（无 BOM）`manifest.json`；
//!   rename 失败（含跨盘）绝不降级为递归删除或复制后删除。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::index::Index;
use crate::layout;
use crate::project::Project;

/// 活跃写保护窗口：20 分钟。
pub const ACTIVE_WINDOW_SECS: u64 = 20 * 60;
/// 项目内单个候选目录体积统计的文件数上限（超出后记 `scan_capped=true`）。
pub const PROJECT_SCAN_MAX_FILES: usize = 100_000;
/// 项目外全局目录只读探测的文件数上限（防大缓存卡死账本）。
pub const GLOBAL_SCAN_MAX_FILES: usize = 20_000;

/// 磁盘账本中的单个目录条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskItem {
    /// 项目内为相对路径（正斜杠，如 `web/node_modules`）；项目外全局探测为绝对路径字符串。
    pub path: String,
    /// 展示用绝对路径字符串。
    pub abs_path: String,
    pub name: String,
    /// `deps` | `cache` | `build` | `toolchain` | `quillbox_index` | `quillbox_trash` | `quillbox_cache`
    pub category: String,
    /// `safe` | `confirm` | `protected`
    pub tier: String,
    /// 是否允许通过 `clean_dirs` 移动；protected、项目外与 `.quillbox` 内部项恒为 false。
    pub cleanable: bool,
    pub bytes: u64,
    pub files: usize,
    /// 最近修改时间（RFC3339），未知为空串。
    pub last_modified: String,
    pub age_days: f64,
    pub default_selected: bool,
    /// 最近 `ACTIVE_WINDOW_SECS` 秒内有写入。
    pub active: bool,
    /// 体积统计是否因达到文件数上限而提前截断（bytes 为下限估算）。
    pub scan_capped: bool,
    /// 分类与保护理由（中文）。
    pub reason: String,
}

/// 生态磁盘账本报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskLedgerReport {
    pub generated_at: String,
    pub disk_total: u64,
    pub disk_free: u64,
    pub free_pct: f64,
    pub level: String,
    /// `.quillbox` 目录总占用。
    pub managed_bytes: u64,
    /// `.quillbox/index` 占用（可重建派生物）。
    pub index_bytes: u64,
    /// `docs` + `scripts` + `cards` + `archive` 真源文档占用。
    pub docs_bytes: u64,
    /// `index_bytes / docs_bytes`（四舍五入到两位小数；`docs_bytes=0` 时为 0）。
    pub index_ratio: f64,
    /// 项目内 `cleanable` 项字节 + `.quillbox` 内 index/cache/trash 字节（两者互不相交，无重复计数）。
    pub total_bytes: u64,
    /// 项目内 `safe` 项合计字节。
    pub safe_bytes: u64,
    /// 项目内 `confirm` 项合计字节。
    pub confirm_bytes: u64,
    /// 项目内 `protected` 项合计字节（不含 `.quillbox` 内部项与全局外部项）。
    pub protected_bytes: u64,
    pub items: Vec<DiskItem>,
    pub notes: Vec<String>,
}

/// 清理计划：实际将移动的项与逐项拒绝原因。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanPlan {
    pub items: Vec<DiskItem>,
    pub skipped: Vec<CleanSkip>,
    pub bytes: u64,
    pub min_idle_days: f64,
    pub active_window_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanSkip {
    pub path: String,
    pub reason: String,
}

// ── 基础工具 ──────────────────────────────────────────────────────────

fn sys_to_rfc3339(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()
}

#[cfg(windows)]
fn is_reparse_point(md: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_REPARSE_POINT = 0x400（覆盖 junction / mount point / symlink 等）
    md.file_type().is_symlink() || (md.file_attributes() & 0x400) != 0
}

#[cfg(not(windows))]
fn is_reparse_point(md: &fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

fn is_reparse_point_path(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(md) => is_reparse_point(&md),
        Err(_) => true,
    }
}

fn is_link_walk_entry(e: &walkdir::DirEntry) -> bool {
    e.depth() > 0 && (e.path_is_symlink() || is_reparse_point_path(e.path()))
}

struct TreeStat {
    bytes: u64,
    files: usize,
    newest: Option<SystemTime>,
    scan_capped: bool,
}

fn stat_tree(dir: &Path, max_files: usize) -> TreeStat {
    let mut st = TreeStat {
        bytes: 0,
        files: 0,
        newest: None,
        scan_capped: false,
    };
    if let Ok(md) = fs::symlink_metadata(dir) {
        st.newest = md.modified().ok();
    }
    if !dir.is_dir() {
        return st;
    }
    let walker = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_link_walk_entry(e));
    for entry in walker {
        let Ok(e) = entry else { continue };
        let Ok(md) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if let Ok(mt) = md.modified() {
            if st.newest.map(|cur| mt > cur).unwrap_or(true) {
                st.newest = Some(mt);
            }
        }
        if md.is_file() {
            st.bytes = st.bytes.saturating_add(md.len());
            st.files += 1;
            if st.files >= max_files {
                st.scan_capped = true;
                break;
            }
        }
    }
    st
}

fn is_active(newest: Option<SystemTime>) -> bool {
    let Some(t) = newest else { return false };
    match SystemTime::now().duration_since(t) {
        Ok(d) => d.as_secs() < ACTIVE_WINDOW_SECS,
        // 未来 mtime（时钟偏移/刚 touch 未来时间）保守按活跃处理
        Err(_) => true,
    }
}

fn idle_age_days(newest: Option<SystemTime>) -> f64 {
    let Some(t) = newest else { return 0.0 };
    let secs = match SystemTime::now().duration_since(t) {
        Ok(d) => d.as_secs_f64(),
        Err(_) => 0.0,
    };
    (secs / 86_400.0 * 100.0).round() / 100.0
}

/// 收集所有「包含至少一个 git 跟踪文件的目录」的小写正斜杠相对路径集合，供 O(1) 祖先判定。
fn git_tracked_dir_set(root: &Path) -> HashSet<String> {
    let mut dirs = HashSet::new();
    if let Some(files) = crate::scan::git_tracked_rel_set(root) {
        for f in files {
            let mut cur = f.as_str();
            while let Some((parent, _)) = cur.rsplit_once('/') {
                if parent.is_empty() {
                    break;
                }
                dirs.insert(parent.to_string());
                cur = parent;
            }
        }
    }
    dirs
}

// ── 分类规则 ──────────────────────────────────────────────────────────

struct ClassRule {
    category: &'static str,
    tier: &'static str,
    reason: &'static str,
}

fn classify_dir(name: &str, rel_lower: &str, path: &Path) -> Option<ClassRule> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        // ── safe：纯可再生缓存 ──
        "__pycache__" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "Python 字节码缓存，可自动再生",
            })
        }
        ".pytest_cache" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "pytest 测试缓存，可自动再生",
            })
        }
        ".mypy_cache" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "mypy 类型检查缓存，可自动再生",
            })
        }
        ".ruff_cache" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "ruff 检查缓存，可自动再生",
            })
        }
        ".parcel-cache" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "Parcel 构建缓存，可自动再生",
            })
        }
        ".turbo" => {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "Turborepo 任务缓存，可自动再生",
            })
        }
        "_cacache"
            if path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.eq_ignore_ascii_case(".npm"))
                .unwrap_or(false) =>
        {
            return Some(ClassRule {
                category: "cache",
                tier: "safe",
                reason: "npm 下载内容缓存（_cacache），可自动再生",
            });
        }
        // ── confirm：依赖与构建目录（永不默认勾选） ──
        "node_modules"
            if !rel_lower.contains("/node_modules/") && !rel_lower.contains("/.pnpm/") =>
        {
            return Some(ClassRule {
                category: "deps",
                tier: "confirm",
                reason: "Node.js 依赖目录，清理后需重新安装（npm/pnpm install）",
            });
        }
        ".venv" | "venv" => {
            return Some(ClassRule {
                category: "deps",
                tier: "confirm",
                reason: "Python 虚拟环境，清理后需重建并安装依赖",
            })
        }
        "env" if path.join("pyvenv.cfg").is_file() => {
            return Some(ClassRule {
                category: "deps",
                tier: "confirm",
                reason: "Python 虚拟环境（含 pyvenv.cfg 标识），清理后需重建",
            });
        }
        ".tox" => {
            return Some(ClassRule {
                category: "deps",
                tier: "confirm",
                reason: "tox 测试虚拟环境目录，重建需安装依赖",
            })
        }
        ".nox" => {
            return Some(ClassRule {
                category: "deps",
                tier: "confirm",
                reason: "nox 测试虚拟环境目录，重建需安装依赖",
            })
        }
        ".next" => {
            return Some(ClassRule {
                category: "build",
                tier: "confirm",
                reason: "Next.js 构建目录（含产物与内部缓存，合并为一项避免重复统计），清理后需重新构建",
            })
        }
        "target"
            if path
                .parent()
                .map(|p| p.join("Cargo.toml").is_file())
                .unwrap_or(false) =>
        {
            return Some(ClassRule {
                category: "build",
                tier: "confirm",
                reason: "Rust Cargo 构建目录（上级含 Cargo.toml），清理后需重新编译",
            });
        }
        // ── protected：像缓存实为工具链/分发产物 ──
        "_npx" => {
            return Some(ClassRule {
                category: "toolchain",
                tier: "protected",
                reason: "npm exec _npx 缓存内含已安装 CLI/MCP，删除会破坏工具链",
            })
        }
        ".pnpm-store" | "pnpm-store" => {
            return Some(ClassRule {
                category: "toolchain",
                tier: "protected",
                reason: "pnpm 共享包存储属工具链底座（硬链接源），删除会破坏全局依赖",
            })
        }
        ".ollama" => {
            return Some(ClassRule {
                category: "toolchain",
                tier: "protected",
                reason: "模型权重与运行时数据属工具链资产，禁止自动清理",
            })
        }
        "build" | "dist" => {
            return Some(ClassRule {
                category: "build",
                tier: "protected",
                reason: "构建产物目录可能被直接引用/分发，请手动确认",
            })
        }
        _ => {}
    }

    // 仅在显式指定该路径（而非发现阶段下钻）时可达的子缓存规则：
    if rel_lower == ".next/cache" || rel_lower.ends_with("/.next/cache") {
        return Some(ClassRule {
            category: "cache",
            tier: "safe",
            reason: "Next.js 内部缓存，可自动再生",
        });
    }
    if rel_lower == "node_modules/.cache" || rel_lower.ends_with("/node_modules/.cache") {
        return Some(ClassRule {
            category: "cache",
            tier: "safe",
            reason: "node_modules 内构建工具缓存，可自动再生",
        });
    }
    None
}

fn build_project_item(abs: &Path, rel: &str, tracked_dirs: &HashSet<String>) -> DiskItem {
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| rel.to_string());
    let st = stat_tree(abs, PROJECT_SCAN_MAX_FILES);
    let age_days = idle_age_days(st.newest);
    let last_modified = st.newest.map(sys_to_rfc3339).unwrap_or_default();
    let active = is_active(st.newest);
    let rel_lower = crate::scan::normalize_git_rel(rel);

    let (category, mut tier, mut cleanable, mut reason) = match classify_dir(&name, &rel_lower, abs) {
        Some(c) => (
            c.category.to_string(),
            c.tier.to_string(),
            c.tier != "protected",
            c.reason.to_string(),
        ),
        None => (
            "cache".to_string(),
            "protected".to_string(),
            false,
            "未识别为账本已知可清理目录（未知目录默认保护，需人工处理）".to_string(),
        ),
    };

    if is_reparse_point_path(abs) {
        tier = "protected".to_string();
        cleanable = false;
        reason = "符号链接 / Junction / Reparse Point 目录禁止移动清理".to_string();
    } else if rel_lower == layout::DIR.to_ascii_lowercase()
        || rel_lower.starts_with(&format!("{}/", layout::DIR))
    {
        tier = "protected".to_string();
        cleanable = false;
        reason = "Quillbox 内部受管目录，请用专用治理提案处理".to_string();
    } else if fs::symlink_metadata(abs.join(".git")).is_ok() {
        tier = "protected".to_string();
        cleanable = false;
        reason = "包含嵌套 .git（独立仓库 / worktree / submodule），移动会破坏 gitdir 链接".to_string();
    } else if tracked_dirs.contains(&rel_lower) {
        tier = "protected".to_string();
        cleanable = false;
        reason = "包含 git 跟踪文件，受版本库保护（跳过防误删）".to_string();
    }
    if tier == "protected" {
        cleanable = false;
    }

    let default_selected = cleanable && tier == "safe" && !active && age_days >= 1.0;
    DiskItem {
        path: rel.replace('\\', "/"),
        abs_path: abs.to_string_lossy().to_string(),
        name,
        category,
        tier: tier.to_string(),
        cleanable,
        bytes: st.bytes,
        files: st.files,
        last_modified,
        age_days,
        default_selected,
        active,
        scan_capped: st.scan_capped,
        reason,
    }
}

fn make_qb_item(abs: &Path, rel: &str, category: &str, tier: &str, reason: &str) -> DiskItem {
    let st = stat_tree(abs, PROJECT_SCAN_MAX_FILES);
    DiskItem {
        path: rel.to_string(),
        abs_path: abs.to_string_lossy().to_string(),
        name: abs
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| rel.to_string()),
        category: category.to_string(),
        tier: tier.to_string(),
        cleanable: false,
        bytes: st.bytes,
        files: st.files,
        last_modified: st.newest.map(sys_to_rfc3339).unwrap_or_default(),
        age_days: idle_age_days(st.newest),
        default_selected: false,
        active: is_active(st.newest),
        scan_capped: st.scan_capped,
        reason: reason.to_string(),
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn probe_global_items(project_root: &Path) -> Vec<DiskItem> {
    let mut raw: Vec<(PathBuf, &str, &str)> = Vec::new();
    let mut push = |p: Option<PathBuf>, cat: &'static str, reason: &'static str| {
        if let Some(p) = p {
            raw.push((p, cat, reason));
        }
    };
    let home = home_dir();
    let local_app = env_dir("LOCALAPPDATA");
    let roaming_app = env_dir("APPDATA");

    if let Some(h) = &home {
        push(
            Some(h.join(".npm/_npx")),
            "toolchain",
            "npm exec _npx 缓存内含已安装 CLI/MCP 工具，删除会破坏工具链",
        );
        for base in [Some(h.join(".pnpm-store")), Some(h.join(".local/share/pnpm/store")), Some(h.join("Library/pnpm/store"))] {
            push(
                base,
                "toolchain",
                "pnpm 全局共享包存储（硬链接源），删除会破坏依赖链接，请用 pnpm store prune",
            );
        }
        push(
            Some(h.join(".cache/pip")),
            "cache",
            "pip 全局缓存（项目外只读展示，如需清理由人执行 pip cache purge）",
        );
        push(
            Some(h.join(".cache/uv")),
            "cache",
            "uv 全局缓存（项目外只读展示，如需清理由人执行 uv cache clean）",
        );
        push(
            Some(h.join("Library/Caches/pip")),
            "cache",
            "pip 全局缓存（macOS，项目外只读展示）",
        );
        push(
            Some(h.join("Library/Caches/uv")),
            "cache",
            "uv 全局缓存（macOS，项目外只读展示）",
        );
        push(
            Some(h.join(".cache/ms-playwright")),
            "toolchain",
            "Playwright 浏览器二进制属测试工具链运行时，删除会破坏浏览器自动化/E2E",
        );
        push(
            Some(h.join("Library/Caches/ms-playwright")),
            "toolchain",
            "Playwright 浏览器二进制（macOS）属测试工具链运行时",
        );
        let hf = env_dir("HF_HOME").unwrap_or_else(|| h.join(".cache/huggingface"));
        push(
            Some(hf),
            "toolchain",
            "HuggingFace 模型权重与数据集存储下载成本高，属共享工具链资产，禁止清理",
        );
        let ollama = env_dir("OLLAMA_MODELS").unwrap_or_else(|| h.join(".ollama/models"));
        push(
            Some(ollama),
            "toolchain",
            "Ollama 本地大模型权重存储属工具链资产，禁止清理",
        );
    }

    push(
        local_app.as_ref().map(|p| p.join("npm-cache/_npx")),
        "toolchain",
        "Windows npm _npx 缓存内含已安装 CLI/MCP 工具链，删除会破坏全局命令",
    );
    push(
        roaming_app.as_ref().map(|p| p.join("npm-cache/_npx")),
        "toolchain",
        "Windows npm _npx 缓存内含已安装 CLI/MCP 工具链，删除会破坏全局命令",
    );
    push(
        local_app.as_ref().map(|p| p.join("pnpm/store")),
        "toolchain",
        "pnpm 全局包存储属工具链底座，禁止清理",
    );
    push(
        local_app.as_ref().map(|p| p.join("pip/cache")),
        "cache",
        "pip 全局缓存（Windows 项目外只读展示）",
    );
    push(
        local_app.as_ref().map(|p| p.join("uv/cache")),
        "cache",
        "uv 全局缓存（Windows 项目外只读展示）",
    );
    push(
        roaming_app.as_ref().map(|p| p.join("uv/cache")),
        "cache",
        "uv 全局缓存（Windows 项目外只读展示）",
    );
    push(
        local_app.as_ref().map(|p| p.join("ms-playwright")),
        "toolchain",
        "Playwright 浏览器二进制属测试工具链运行时，删除会破坏浏览器自动化/E2E",
    );

    let canon_root = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut seen = HashSet::new();
    let mut out: Vec<DiskItem> = Vec::new();
    for (path, cat, reason) in raw {
        let key = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if !path.is_dir() || is_reparse_point_path(&path) {
            continue;
        }
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if canon.starts_with(&canon_root) {
            continue;
        }
        let st = stat_tree(&canon, GLOBAL_SCAN_MAX_FILES);
        let full_reason = if st.scan_capped {
            format!("{reason}（达 {} 文件扫描上限，体积为估算）", GLOBAL_SCAN_MAX_FILES)
        } else {
            reason.to_string()
        };
        out.push(DiskItem {
            path: path.to_string_lossy().to_string(),
            abs_path: canon.to_string_lossy().to_string(),
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string()),
            category: cat.to_string(),
            tier: "protected".to_string(),
            cleanable: false,
            bytes: st.bytes,
            files: st.files,
            last_modified: st.newest.map(sys_to_rfc3339).unwrap_or_default(),
            age_days: idle_age_days(st.newest),
            default_selected: false,
            active: is_active(st.newest),
            scan_capped: st.scan_capped,
            reason: full_reason,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

// ── 账本生成 ──────────────────────────────────────────────────────────

/// 生成生态磁盘账本（只读，不写盘、不移动任何目录）。
pub fn ledger(p: &Project, _idx: &Index) -> Result<DiskLedgerReport> {
    let tracked_dirs = git_tracked_dir_set(&p.root);

    // 1) 项目内候选发现：显式栈遍历，遇到候选目录即收为一项且不再下钻；绝不进入 .git/.quillbox/链接。
    let mut seeds: Vec<(PathBuf, String)> = Vec::new();
    let mut stack = vec![p.root.clone()];
    while let Some(dir) = stack.pop() {
        let rel_depth = dir
            .strip_prefix(&p.root)
            .map(|r| r.components().count())
            .unwrap_or(0);
        if rel_depth >= 12 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.filter_map(|e| e.ok()) {
            let path = entry.path();
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !md.is_dir() || is_reparse_point(&md) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if matches!(lower.as_str(), ".git" | ".hg" | ".svn" | layout::DIR) {
                continue;
            }
            let rel = p.rel(&path);
            let rel_lower = rel.to_ascii_lowercase();
            if rel_lower.contains("/node_modules/") || rel_lower.contains("/.pnpm/") {
                continue;
            }
            if classify_dir(&name, &rel_lower, &path).is_some() {
                seeds.push((path, rel));
            } else {
                stack.push(path);
            }
        }
    }
    seeds.sort_by(|a, b| a.1.cmp(&b.1));

    let mut proj_items: Vec<DiskItem> = seeds
        .iter()
        .map(|(abs, rel)| build_project_item(abs, rel, &tracked_dirs))
        .collect();

    // `.quillbox` 内部三类分账项（不进 clean_dirs，但计入 total_bytes 的 quillbox 部分）。
    let qb_index_item = make_qb_item(
        &p.layout.index_dir(),
        ".quillbox/index",
        "quillbox_index",
        "safe",
        ".quillbox 检索索引（纯派生物，可全量重建）；请用索引重建而非 clean_dirs 移动",
    );
    let index_bytes = qb_index_item.bytes;
    let qb_cache_item = make_qb_item(
        &p.layout.cache(),
        ".quillbox/cache",
        "quillbox_cache",
        "safe",
        ".quillbox 临时缓存区；请用 cache_clean 提案清空内容（不移动目录本身）",
    );
    let qb_trash_item = make_qb_item(
        &p.layout.trash(),
        ".quillbox/trash",
        "quillbox_trash",
        "confirm",
        ".quillbox 回收站与 env-* 环境目录隔离批次；普通回收项用 trash_purge，env-* 批次用恢复命令还原",
    );
    let qb_total = qb_index_item.bytes + qb_cache_item.bytes + qb_trash_item.bytes;

    let global_items = probe_global_items(&p.root);

    let safe_bytes: u64 = proj_items
        .iter()
        .filter(|i| i.tier == "safe" && i.cleanable)
        .map(|i| i.bytes)
        .sum();
    let confirm_bytes: u64 = proj_items
        .iter()
        .filter(|i| i.tier == "confirm" && i.cleanable)
        .map(|i| i.bytes)
        .sum();
    let protected_bytes: u64 = proj_items
        .iter()
        .filter(|i| i.tier == "protected")
        .map(|i| i.bytes)
        .sum();
    let total_bytes = safe_bytes + confirm_bytes + qb_total;

    let managed_bytes = stat_tree(&p.layout.base(), PROJECT_SCAN_MAX_FILES).bytes;
    let mut docs_bytes = 0u64;
    for name in [layout::DOCS, layout::CARDS, layout::SCRIPTS, layout::ARCHIVE] {
        docs_bytes += stat_tree(&p.layout.dir(name), PROJECT_SCAN_MAX_FILES).bytes;
    }
    let index_ratio = if docs_bytes > 0 {
        (index_bytes as f64 / docs_bytes as f64 * 100.0).round() / 100.0
    } else {
        0.0
    };

    let disk_total = fs2::total_space(&p.root).unwrap_or(0);
    let disk_free = fs2::free_space(&p.root).unwrap_or(0);
    let free_pct = if disk_total > 0 {
        (disk_free as f64 * 1000.0 / disk_total as f64).round() / 10.0
    } else {
        100.0
    };
    let level = if free_pct < p.config.guard.critical_free_pct {
        "critical"
    } else if free_pct < p.config.guard.warn_free_pct {
        "warn"
    } else {
        "ok"
    }
    .to_string();

    let mut notes = vec![
        "分账口径：total_bytes = 项目内可清理项（safe_bytes + confirm_bytes） + .quillbox 内 index/cache/trash 字节；候选扫描不进入 .quillbox 且识别后不向下嵌套下钻，因此各部分目录互不相交、绝不重复计数。".to_string(),
        "safe_bytes / confirm_bytes / protected_bytes 仅统计项目内三档目录；protected_bytes 不含 .quillbox 内部项与全局外部探测项，也不计入 total_bytes。".to_string(),
        "项目外全局缓存、pnpm store、npm _npx、Playwright 浏览器、HuggingFace/Ollama 模型目录仅只读探测展示（tier=protected、cleanable=false，path 为绝对路径），不进入任何 clean_dirs 提案；scan_capped=true 表示体积达扫描上限为估算下限。".to_string(),
        "活跃保护：最近 20 分钟内有写入（含未来 mtime）的目录强制 active=true、default_selected=false，plan_clean 与 execute_clean 均硬跳过。".to_string(),
        ".quillbox/index、.quillbox/cache、.quillbox/trash 的 cleanable=false：请分别用索引重建、cache_clean、trash_purge 提案治理；clean_dirs 清理的目录隔离在 .quillbox/trash/env-* 批次中，可用 restore_batch 整批原样恢复。".to_string(),
    ];
    if proj_items.iter().any(|i| i.scan_capped) {
        notes.push("部分项目内目录文件数超过单项目扫描上限，对应 DiskItem.scan_capped=true，bytes 为已扫描部分的下限估算。".to_string());
    }

    let mut items = Vec::new();
    items.append(&mut proj_items);
    items.push(qb_index_item);
    items.push(qb_cache_item);
    items.push(qb_trash_item);
    items.extend(global_items);

    Ok(DiskLedgerReport {
        generated_at: crate::index::now(),
        disk_total,
        disk_free,
        free_pct,
        level,
        managed_bytes,
        index_bytes,
        docs_bytes,
        index_ratio,
        total_bytes,
        safe_bytes,
        confirm_bytes,
        protected_bytes,
        items,
        notes,
    })
}

// ── 清理计划与 TOCTOU 校验 ────────────────────────────────────────────

/// 词法规范化项目内相对路径：拒绝空、绝对路径、盘符、`:` 与 `..`；把分隔符统一为 `/`。
fn normalize_rel_input(raw: &str) -> std::result::Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("路径为空".to_string());
    }
    if trimmed.contains('\0') {
        return Err("路径含非法 NUL 字符".to_string());
    }
    let unified = trimmed.replace('\\', "/");
    if unified.starts_with('/') || Path::new(trimmed).is_absolute() {
        return Err("拒绝绝对路径（只接受项目内相对路径）".to_string());
    }
    let mut segs: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("路径包含 .. 父目录跳转，拒绝越界访问".to_string());
        }
        if seg.contains(':') {
            return Err("路径包含非法冒号（疑似盘符或 NTFS 流）".to_string());
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        return Err("不能清理项目根目录本身（必须指定项目内子目录）".to_string());
    }
    Ok(segs.join("/"))
}

fn is_qb_internal_rel(rel_norm: &str) -> bool {
    rel_norm
        .split('/')
        .next()
        .map(|first| first.eq_ignore_ascii_case(layout::DIR))
        .unwrap_or(false)
}

fn has_reparse_ancestor_under(root: &Path, target: &Path) -> bool {
    let Ok(rest) = target.strip_prefix(root) else {
        return true;
    };
    let mut cur = root.to_path_buf();
    for c in rest.components() {
        cur.push(c.as_os_str());
        if is_reparse_point_path(&cur) {
            return true;
        }
    }
    false
}

fn canonical_roots(p: &Project) -> (PathBuf, Option<PathBuf>) {
    let cr = fs::canonicalize(&p.root).unwrap_or_else(|_| p.root.clone());
    let qb = fs::canonicalize(p.layout.base()).ok();
    (cr, qb)
}

fn inside_project_not_qb(canon_target: &Path, canon_root: &Path, canon_qb: &Option<PathBuf>) -> bool {
    canon_target.starts_with(canon_root)
        && canon_target != canon_root
        && !canon_qb
            .as_ref()
            .map(|q| canon_target.starts_with(q))
            .unwrap_or(false)
}

/// 评估单个规范化项目内相对路径是否可进入 clean_dirs（实时读盘，TOCTOU 安全）。
fn evaluate_clean_candidate(
    p: &Project,
    rel: &str,
    min_idle_days: f64,
    tracked_dirs: &HashSet<String>,
    canon_root: &Path,
    canon_qb: &Option<PathBuf>,
) -> std::result::Result<DiskItem, String> {
    if is_qb_internal_rel(rel) {
        return Err(
            "属于 .quillbox 内部目录：请用 gc / trash_purge / cache_clean 提案或索引重建治理，不走 clean_dirs"
                .to_string(),
        );
    }
    let abs = p.abs(rel);
    let md = fs::symlink_metadata(&abs).map_err(|_| "目录不存在或不可访问".to_string())?;
    if is_reparse_point(&md) || has_reparse_ancestor_under(&p.root, &abs) {
        return Err("符号链接 / Junction / Reparse Point 路径禁止移动清理".to_string());
    }
    if !md.is_dir() {
        return Err("目标不是目录（clean_dirs 只处理目录）".to_string());
    }
    let canon_abs = fs::canonicalize(&abs).map_err(|_| "无法解析目录真实路径".to_string())?;
    if !inside_project_not_qb(&canon_abs, canon_root, canon_qb) {
        return Err("路径解析后不在项目根目录内或指向 .quillbox/项目根，拒绝越界清理".to_string());
    }
    if fs::symlink_metadata(abs.join(".git")).is_ok() {
        return Err("目录内含 .git（嵌套 git 仓库 / worktree / submodule），移动会破坏 gitdir 链接".to_string());
    }
    let rel_lower = crate::scan::normalize_git_rel(rel);
    if tracked_dirs.contains(&rel_lower) {
        return Err("包含 git 跟踪文件，禁止移动（保护仓库工作区与索引）".to_string());
    }

    let item = build_project_item(&abs, rel, tracked_dirs);
    if item.tier == "protected" || !item.cleanable {
        return Err(format!("受保护或不可清理目录（{}）", item.reason));
    }
    if min_idle_days > 0.0 && item.age_days < min_idle_days {
        return Err(format!(
            "闲置不足 {min_idle_days} 天（当前 {:.1} 天）",
            item.age_days
        ));
    }
    if item.active {
        return Err("最近 20 分钟内有写入（活跃保护，跳过防误删）".to_string());
    }
    Ok(item)
}

/// 生成清理计划（只读预演）。
///
/// 单个路径不合法只写入 `skipped`，绝不让整批报错；所有保留项都经过实时文件系统复核。
pub fn plan_clean(p: &Project, paths: &[String], min_idle_days: f64) -> Result<CleanPlan> {
    let tracked_dirs = git_tracked_dir_set(&p.root);
    let (canon_root, canon_qb) = canonical_roots(p);

    // 先做词法规范化与去重，再合并父子重叠选择（保留祖先，子路径记入 skipped）。
    let mut norm_unique: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut skipped: Vec<CleanSkip> = Vec::new();
    for raw in paths {
        match normalize_rel_input(raw) {
            Ok(n) => {
                if seen.insert(n.clone()) {
                    norm_unique.push(n);
                }
            }
            Err(reason) => skipped.push(CleanSkip {
                path: raw.clone(),
                reason,
            }),
        }
    }

    let mut to_evaluate: Vec<String> = Vec::new();
    for rel in &norm_unique {
        let ancestor = norm_unique
            .iter()
            .filter(|other| other.as_str() != rel.as_str() && rel.starts_with(&format!("{other}/")))
            .min_by_key(|s| s.len());
        if let Some(anc) = ancestor {
            skipped.push(CleanSkip {
                path: rel.clone(),
                reason: format!("已包含在所选父目录中（{anc}）"),
            });
        } else {
            to_evaluate.push(rel.clone());
        }
    }

    let mut items = Vec::new();
    for rel in to_evaluate {
        match evaluate_clean_candidate(p, &rel, min_idle_days, &tracked_dirs, &canon_root, &canon_qb) {
            Ok(item) => items.push(item),
            Err(reason) => skipped.push(CleanSkip { path: rel, reason }),
        }
    }

    items.sort_by(|a, b| a.path.cmp(&b.path));
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes = items.iter().map(|i| i.bytes).sum();

    Ok(CleanPlan {
        items,
        skipped,
        bytes,
        min_idle_days,
        active_window_secs: ACTIVE_WINDOW_SECS,
    })
}

// ── 执行清理（隔离区批次移动） ────────────────────────────────────────

fn sanitize_segment(s: &str) -> String {
    let raw: String = s
        .chars()
        .take(60)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = raw.trim_matches('.');
    if trimmed.is_empty() {
        "dir".to_string()
    } else {
        trimmed.to_string()
    }
}

fn empty_clean_receipt(skipped: Vec<Value>) -> Value {
    json!({
        "batch_id": "",
        "reversible": true,
        "bytes": 0,
        "moved_count": 0,
        "moved": [],
        "skipped": skipped,
        "manifest_rel_path": "",
        "restore_hint": "",
        "note": "没有可移动的目录",
    })
}

fn execute_fresh_plan(p: &Project, fresh: &CleanPlan) -> Result<Value> {
    let mut skipped_json: Vec<Value> = fresh
        .skipped
        .iter()
        .map(|s| json!({"path": s.path, "reason": s.reason}))
        .collect();
    if fresh.items.is_empty() {
        return Ok(empty_clean_receipt(skipped_json));
    }

    let batch_id = format!(
        "env-{}-{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let trash_root = p.layout.trash();
    let batch_dir = trash_root.join(&batch_id);
    fs::create_dir_all(&batch_dir)?;

    let mut manifest_items: Vec<Value> = Vec::new();
    let mut moved_json: Vec<Value> = Vec::new();
    let mut moved_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut moved_bytes = 0u64;

    for (i, item) in fresh.items.iter().enumerate() {
        let src = p.abs(&item.path);
        // 移动前最后一道防线：拒绝任何链接与越界路径
        if is_reparse_point_path(&src) || has_reparse_ancestor_under(&p.root, &src) {
            skipped_json.push(json!({
                "path": item.path,
                "reason": "移动前复核发现路径为链接/Reparse Point，已跳过",
            }));
            continue;
        }
        let qname = format!("item-{:02}-{}", i + 1, sanitize_segment(&item.name));
        let dst = batch_dir.join(&qname);
        match fs::rename(&src, &dst) {
            Ok(()) => {
                let q_rel = format!(".quillbox/{}/{}/{}", layout::TRASH, batch_id, qname);
                manifest_items.push(json!({
                    "original_rel_path": item.path,
                    "original_abs_path": src.to_string_lossy(),
                    "quarantine_name": qname,
                    "bytes": item.bytes,
                    "files": item.files,
                    "moved_at": crate::index::now(),
                }));
                moved_json.push(json!({
                    "from": item.path,
                    "to": q_rel,
                    "bytes": item.bytes,
                }));
                moved_pairs.push((src, dst));
                moved_bytes += item.bytes;
            }
            Err(e) => {
                // 同盘 rename 失败（权限/占用/跨设备等）绝不 fallback 到删除或复制删除
                skipped_json.push(json!({
                    "path": item.path,
                    "reason": format!("移入隔离区失败（原目录保留，未删除未复制）：{e}"),
                }));
            }
        }
    }

    if moved_json.is_empty() {
        let _ = fs::remove_dir(&batch_dir);
        return Ok(empty_clean_receipt(skipped_json));
    }

    let manifest = json!({
        "batch_id": batch_id,
        "created_at": crate::index::now(),
        "items": manifest_items,
    });
    let manifest_path = batch_dir.join("manifest.json");
    match serde_json::to_vec_pretty(&manifest)
        .map_err(Error::from)
        .and_then(|bytes| fs::write(&manifest_path, bytes).map_err(Error::from))
    {
        Ok(()) => {}
        Err(err) => {
            // 清单写失败则回滚本次已 rename 的目录，避免留下无清单不可恢复的批次
            for (src, dst) in moved_pairs.iter().rev() {
                let _ = fs::rename(dst, src);
            }
            let _ = fs::remove_file(&manifest_path);
            let _ = fs::remove_dir(&batch_dir);
            return Err(err);
        }
    }

    let moved_count = moved_json.len();
    if let Ok(idx) = p.index() {
        let _ = idx.log(
            "*",
            "env_clean",
            &format!("批次 {batch_id} 隔离 {moved_count} 个目录，释放 {moved_bytes} 字节"),
        );
    }

    Ok(json!({
        "batch_id": batch_id,
        "reversible": true,
        "bytes": moved_bytes,
        "moved_count": moved_count,
        "moved": moved_json,
        "skipped": skipped_json,
        "manifest_rel_path": format!(".quillbox/{}/{}/manifest.json", layout::TRASH, batch_id),
        "restore_hint": format!("qb disk restore {batch_id} --yes"),
        "note": "已移入 .quillbox/trash 隔离区（非永久删除，同一磁盘 rename 秒级完成）；可用批次号一键恢复",
    }))
}

/// 从给定路径列表实时生成计划并执行隔离移动（非 dry-run 执行入口）。
pub fn execute_paths(p: &Project, paths: &[String], min_idle_days: f64) -> Result<Value> {
    let fresh = plan_clean(p, paths, min_idle_days)?;
    execute_fresh_plan(p, &fresh)
}

/// 执行清理计划（非 dry-run）。
///
/// 不直接信任传入的 `plan.items` 的字节/档位：提取其中的路径与 `min_idle_days` 重新跑 `plan_clean`
/// 做 TOCTOU 复核，只有通过实时安全校验的目录才会被 `rename` 进 `.quillbox/trash`。
pub fn execute_clean(p: &Project, plan: &CleanPlan) -> Result<Value> {
    let paths: Vec<String> = plan.items.iter().map(|i| i.path.clone()).collect();
    let fresh = plan_clean(p, &paths, plan.min_idle_days)?;
    execute_fresh_plan(p, &fresh)
}

// ── 批次恢复 ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct BatchManifest {
    items: Vec<BatchManifestItem>,
}

#[derive(Debug, Deserialize)]
struct BatchManifestItem {
    original_rel_path: String,
    quarantine_name: String,
    #[serde(default)]
    bytes: u64,
}

fn valid_quarantine_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
}

/// 校验 `target`（尚不存在）最近的现存祖先 canonical 仍在项目根内且不在 `.quillbox` 内。
fn canon_inside_root_not_qb(c: &Path, canon_root: &Path, canon_qb: &Option<PathBuf>) -> bool {
    c.starts_with(canon_root)
        && !canon_qb
            .as_ref()
            .map(|q| c.starts_with(q))
            .unwrap_or(false)
}

fn target_parent_safe(canon_root: &Path, canon_qb: &Option<PathBuf>, target: &Path) -> bool {
    let mut cur = target.parent();
    while let Some(dir) = cur {
        if dir.exists() {
            return fs::canonicalize(dir)
                .map(|c| canon_inside_root_not_qb(&c, canon_root, canon_qb))
                .unwrap_or(false);
        }
        cur = dir.parent();
    }
    false
}

/// 按批次号从 `.quillbox/trash/<batch_id>` 恢复目录。
///
/// 铁律：绝不覆盖/合并原位置已存在的目录；目标解析后必须在项目根内且不在 `.quillbox` 内。
pub fn restore_batch(p: &Project, batch_id: &str, dry_run: bool) -> Result<Value> {
    if batch_id.is_empty()
        || batch_id.len() > 128
        || !batch_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(Error::Invalid(
            "非法的隔离批次号：必须非空且只包含字母、数字与连字符（-）".into(),
        ));
    }

    let batch_dir = p.layout.trash().join(batch_id);
    if is_reparse_point_path(&batch_dir) {
        return Err(Error::Invalid("隔离批次目录是链接或不存在，拒绝访问".into()));
    }
    let manifest_path = batch_dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err(Error::NotFound(format!(
            "找不到批次 {batch_id} 的隔离清单 manifest.json（可能已全部恢复或批次号有误）"
        )));
    }
    let raw = fs::read(&manifest_path)?;
    let manifest: BatchManifest = serde_json::from_slice(&raw)?;

    let (canon_root, canon_qb) = canonical_roots(p);
    let mut candidates: Vec<(String, PathBuf, PathBuf, u64)> = Vec::new();
    let mut skipped_json: Vec<Value> = Vec::new();

    for entry in &manifest.items {
        let rel = match normalize_rel_input(&entry.original_rel_path) {
            Ok(r) if !is_qb_internal_rel(&r) => r,
            Ok(_) => {
                skipped_json.push(json!({
                    "path": entry.original_rel_path,
                    "reason": "原路径指向 .quillbox 内部目录，拒绝恢复到受管目录内",
                }));
                continue;
            }
            Err(why) => {
                skipped_json.push(json!({
                    "path": entry.original_rel_path,
                    "reason": format!("原相对路径非法，已拒绝恢复：{why}"),
                }));
                continue;
            }
        };
        if !valid_quarantine_name(&entry.quarantine_name) {
            skipped_json.push(json!({
                "path": rel,
                "reason": "隔离清单中的目录名非法，已拒绝恢复",
            }));
            continue;
        }

        let source = batch_dir.join(&entry.quarantine_name);
        let target = p.abs(&rel);
        let src_md = fs::symlink_metadata(&source).ok();
        match &src_md {
            None => {
                skipped_json.push(json!({
                    "path": rel,
                    "reason": "隔离区源目录不存在（可能已被清空）",
                }));
                continue;
            }
            Some(md) if is_reparse_point(md) => {
                skipped_json.push(json!({
                    "path": rel,
                    "reason": "隔离区源是链接而非普通目录，已拒绝恢复",
                }));
                continue;
            }
            _ => {}
        }

        if fs::symlink_metadata(&target).is_ok() {
            skipped_json.push(json!({
                "path": rel,
                "reason": "原位置已存在同名目录，未覆盖（请先手动移开或改名）",
            }));
            continue;
        }
        if !target_parent_safe(&canon_root, &canon_qb, &target) {
            skipped_json.push(json!({
                "path": rel,
                "reason": "目标位置解析后不在项目安全范围内，已拒绝恢复",
            }));
            continue;
        }
        candidates.push((rel, source, target, entry.bytes));
    }

    if dry_run {
        let will: Vec<Value> = candidates
            .iter()
            .map(|(r, _, _, b)| json!({"path": r, "bytes": b}))
            .collect();
        return Ok(json!({
            "batch_id": batch_id,
            "dry_run": true,
            "will_restore": will,
            "restored": [],
            "restored_count": 0,
            "bytes": 0,
            "skipped": skipped_json,
        }));
    }

    let mut restored_json: Vec<Value> = Vec::new();
    let mut restored_bytes = 0u64;
    for (rel, src, dst, bytes) in &candidates {
        if fs::symlink_metadata(dst).is_ok() {
            skipped_json.push(json!({
                "path": rel,
                "reason": "原位置已存在同名目录，未覆盖（请先手动移开或改名）",
            }));
            continue;
        }
        let parent_ok = match dst.parent() {
            Some(parent) => {
                if !target_parent_safe(&canon_root, &canon_qb, dst) {
                    false
                } else {
                    fs::create_dir_all(parent).is_ok()
                        && fs::canonicalize(parent)
                            .map(|c| canon_inside_root_not_qb(&c, &canon_root, &canon_qb))
                            .unwrap_or(false)
                }
            }
            None => false,
        };
        if !parent_ok {
            skipped_json.push(json!({
                "path": rel,
                "reason": "创建原父目录失败或父目录不在安全范围内，未恢复",
            }));
            continue;
        }
        match fs::rename(src, dst) {
            Ok(()) => {
                restored_bytes += *bytes;
                restored_json.push(json!({"path": rel, "bytes": bytes}));
            }
            Err(e) => {
                skipped_json.push(json!({
                    "path": rel,
                    "reason": format!("恢复原位置失败：{e}"),
                }));
            }
        }
    }

    // 隔离批次目录内除 manifest.json 外无其它残留时，清理空批次目录与清单
    let leftover = fs::read_dir(&batch_dir)
        .ok()
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.file_name() != "manifest.json")
                .count()
        })
        .unwrap_or(1);
    if leftover == 0 {
        let _ = fs::remove_file(&manifest_path);
        let _ = fs::remove_dir(&batch_dir);
    }

    let restored_count = restored_json.len();
    if let Ok(idx) = p.index() {
        let _ = idx.log(
            "*",
            "env_restore",
            &format!("批次 {batch_id} 恢复 {restored_count} 个目录，{restored_bytes} 字节"),
        );
    }

    Ok(json!({
        "batch_id": batch_id,
        "dry_run": false,
        "restored": restored_json,
        "restored_count": restored_count,
        "bytes": restored_bytes,
        "skipped": skipped_json,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use std::time::Duration;

    fn temp_project(name: &str) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-diskledger-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    fn set_mtime(path: &Path, t: SystemTime) {
        let times = fs::FileTimes::new().set_accessed(t).set_modified(t);
        let md = fs::symlink_metadata(path).unwrap();
        if md.is_dir() {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // FILE_WRITE_ATTRIBUTES = 0x0100；FILE_FLAG_BACKUP_SEMANTICS = 0x02000000（打开目录句柄）
                fs::OpenOptions::new()
                    .access_mode(0x0100)
                    .custom_flags(0x0200_0000)
                    .open(path)
                    .expect("打开目录句柄改 mtime")
                    .set_times(times)
                    .expect("设置目录 mtime");
            }
            #[cfg(not(windows))]
            {
                fs::File::open(path).unwrap().set_times(times).unwrap();
            }
        } else {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                fs::OpenOptions::new()
                    .access_mode(0x0100)
                    .open(path)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            }
            #[cfg(not(windows))]
            {
                fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            }
        }
    }

    /// 递归回拨文件与目录 mtime（先子后父，避免写文件刷新父目录 mtime）。
    fn backdate_dir(dir: &Path, secs_ago: u64) {
        let t = SystemTime::now() - Duration::from_secs(secs_ago);
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.filter_map(|x| x.ok()) {
                let p = e.path();
                if fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
                    backdate_dir(&p, secs_ago);
                } else {
                    set_mtime(&p, t);
                }
            }
        }
        set_mtime(dir, t);
    }

    #[test]
    fn ledger_three_tiers_no_double_count_and_guards() {
        let (root, p) = temp_project("ledger");
        // node_modules 内含嵌套 .cache：只应出现 node_modules 一项 confirm
        fs::create_dir_all(root.join("web/node_modules/.cache/pkg")).unwrap();
        fs::write(root.join("web/node_modules/.cache/pkg/a.js"), "x".repeat(100)).unwrap();
        fs::write(root.join("web/node_modules/index.js"), "y".repeat(50)).unwrap();
        backdate_dir(&root.join("web/node_modules"), 5 * 86_400);

        // 闲置 safe 缓存默认勾选；活跃 safe 缓存不勾
        fs::create_dir_all(root.join("__pycache__")).unwrap();
        fs::write(root.join("__pycache__/a.pyc"), "abc").unwrap();
        backdate_dir(&root.join("__pycache__"), 3 * 86_400);

        fs::create_dir_all(root.join(".pytest_cache")).unwrap();
        fs::write(root.join(".pytest_cache/v"), "abc").unwrap();

        // target 需上级有 Cargo.toml；env 需含 pyvenv.cfg
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/dummy.bin"), "12345").unwrap();
        fs::create_dir_all(root.join("docs/target")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname='x'\nversion='0.1.0'\n").unwrap();
        fs::write(root.join(".quillbox/docs/正文.md"), "# 文档\n正文。\n").unwrap();
        fs::create_dir_all(root.join("cfg/env")).unwrap();
        fs::write(root.join("cfg/env/settings.toml"), "a=1").unwrap();
        fs::create_dir_all(root.join(".venv")).unwrap();
        fs::write(root.join(".venv/pyvenv.cfg"), "home = x").unwrap();

        // 项目内 _npx 与 dist 必须 protected
        fs::create_dir_all(root.join("_npx/abc/node_modules")).unwrap();
        fs::write(root.join("_npx/abc/tool.js"), "tool").unwrap();
        fs::create_dir_all(root.join("dist")).unwrap();
        fs::write(root.join("dist/app.js"), "bundle").unwrap();

        let idx = p.index().unwrap();
        let rep = ledger(&p, &idx).unwrap();

        let nm: Vec<&DiskItem> = rep.items.iter().filter(|i| i.path == "web/node_modules").collect();
        assert_eq!(nm.len(), 1, "node_modules 只出现一次: {:#?}", nm);
        assert_eq!(nm[0].tier, "confirm");
        assert!(!nm[0].default_selected && nm[0].cleanable);
        assert!(!rep.items.iter().any(|i| i.path.contains("node_modules/")), "不得下钻统计嵌套候选");
        assert!(!rep.items.iter().any(|i| i.path.contains("_npx/")), "protected _npx 也不下钻");

        let pyc = rep.items.iter().find(|i| i.path == "__pycache__").unwrap();
        assert_eq!(pyc.tier, "safe");
        assert!(pyc.default_selected, "闲置 ≥1 天 safe 缓存默认勾选");

        let pytest = rep.items.iter().find(|i| i.path == ".pytest_cache").unwrap();
        assert_eq!(pytest.tier, "safe");
        assert!(pytest.active && !pytest.default_selected, "近期活跃缓存不默认勾选");

        assert!(rep.items.iter().any(|i| i.path == "target" && i.tier == "confirm"));
        assert!(!rep.items.iter().any(|i| i.path == "docs/target"), "无 Cargo.toml 的 target 不算构建目录");
        assert!(!rep.items.iter().any(|i| i.path == "cfg/env"), "无 pyvenv.cfg 的 env 不算虚拟环境");
        assert!(rep.items.iter().any(|i| i.path == ".venv" && i.tier == "confirm"));

        for protected_path in ["_npx", "dist"] {
            let it = rep.items.iter().find(|i| i.path == protected_path).unwrap();
            assert_eq!(it.tier, "protected");
            assert!(!it.cleanable && !it.default_selected);
        }

        for qb in ["quillbox_index", "quillbox_cache", "quillbox_trash"] {
            let it = rep.items.iter().find(|i| i.category == qb).unwrap();
            assert!(!it.cleanable && !it.default_selected);
        }
        assert!(rep.docs_bytes > 0);
        assert!(rep.total_bytes >= rep.safe_bytes + rep.confirm_bytes);
        assert!(rep.index_ratio > 0.0, "index_ratio={} index_bytes={} docs_bytes={}", rep.index_ratio, rep.index_bytes, rep.docs_bytes);
        assert!(rep.notes.iter().any(|n| n.contains("互不相交") || n.contains("分账")));
        assert!(!rep.items.iter().any(|i| i.path.starts_with(".quillbox/index/")), "不进入 .quillbox 内部下钻");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_clean_rejects_outside_qb_protected_git_active_and_merges_overlap() {
        let (root, p) = temp_project("planclean");
        fs::write(root.join("Cargo.toml"), "[package]\nname='demo'\nversion='0.1.0'\n").unwrap();

        // safe 闲置目录 node_cache
        fs::create_dir_all(root.join("pkg/.ruff_cache")).unwrap();
        fs::write(root.join("pkg/.ruff_cache/a.bin"), "data").unwrap();
        backdate_dir(&root.join("pkg/.ruff_cache"), 2 * 86_400);

        // 活跃 node_modules（刚写入）
        fs::create_dir_all(root.join("node_modules")).unwrap();
        fs::write(root.join("node_modules/pkg.js"), "x").unwrap();

        // _npx protected
        fs::create_dir_all(root.join("_npx")).unwrap();
        fs::write(root.join("_npx/cli.js"), "x").unwrap();

        // 含 .git 的目录
        fs::create_dir_all(root.join("nested_repo/node_modules")).unwrap();
        fs::create_dir_all(root.join("nested_repo/.git")).unwrap();

        let paths = vec![
            "../outside".to_string(),
            root.join("pkg/.ruff_cache").to_string_lossy().to_string(),
            "".to_string(),
            ".quillbox/cache".to_string(),
            "pkg/../Cargo.toml".to_string(),
            "node_modules".to_string(),
            "_npx".to_string(),
            "nested_repo".to_string(),
            "不存在的目录".to_string(),
            "Cargo.toml".to_string(),
            // 重叠：pkg 未识别为候选（protected），所以另造一对重叠可清理目录来测合并
        ];
        let plan = plan_clean(&p, &paths, 0.0).unwrap();
        assert!(plan.items.is_empty(), "全部应被跳过: {:?}", plan.items);
        assert!(plan.skipped.len() >= paths.len());
        let reason_for = |p: &str| plan.skipped.iter().find(|s| s.path == p).map(|s| s.reason.as_str()).unwrap_or("");
        assert!(reason_for("../outside").contains(".."), "{}", reason_for("../outside"));
        assert!(reason_for(".quillbox/cache").contains(".quillbox"), "{}", reason_for(".quillbox/cache"));
        assert!(reason_for("node_modules").contains("20 分钟"), "{}", reason_for("node_modules"));
        assert!(reason_for("_npx").contains("工具链") || reason_for("_npx").contains("protected"), "{}", reason_for("_npx"));
        assert!(reason_for("nested_repo").contains(".git"), "{}", reason_for("nested_repo"));
        assert!(reason_for("Cargo.toml").contains("不是目录"));

        // 单独测闲置 safe 可入选 + min_idle_days 过滤 + 父子重叠合并
        fs::create_dir_all(root.join("__pycache__/sub")).unwrap();
        fs::write(root.join("__pycache__/sub/a.pyc"), "123456").unwrap();
        backdate_dir(&root.join("__pycache__"), 3 * 86_400);
        let sel = vec!["__pycache__".to_string(), "__pycache__/sub".to_string()];
        let ok_plan = plan_clean(&p, &sel, 1.0).unwrap();
        assert_eq!(ok_plan.items.len(), 1, "{ok_plan:?}");
        assert_eq!(ok_plan.items[0].path, "__pycache__");
        assert!(ok_plan.skipped.iter().any(|s| s.path == "__pycache__/sub" && s.reason.contains("已包含在所选父目录中")), "{ok_plan:?}");

        // 闲置天数阈值高于实际闲置天数 → 跳过
        let strict = plan_clean(&p, &["__pycache__".to_string()], 30.0).unwrap();
        assert!(strict.items.is_empty());
        assert!(strict.skipped[0].reason.contains("闲置不足 30 天"), "{}", strict.skipped[0].reason);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn execute_and_restore_batch_preserves_content_and_never_overwrites() {
        let (root, p) = temp_project("exec-restore");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn keep() {}").unwrap();

        fs::create_dir_all(root.join("mod_a/__pycache__")).unwrap();
        fs::write(root.join("mod_a/__pycache__/x.pyc"), b"\x00\x01\xffbinary").unwrap();
        fs::write(root.join("mod_a/__pycache__/y.pyc"), "中文内容缓存").unwrap();
        backdate_dir(&root.join("mod_a/__pycache__"), 4 * 86_400);

        let paths = vec!["mod_a/__pycache__".to_string(), "_npx".to_string(), "../escape".to_string()];
        let plan = plan_clean(&p, &paths, 0.0).unwrap();
        assert_eq!(plan.items.len(), 1);

        // execute_clean 复核 TOCTOU 后移动
        let receipt = execute_clean(&p, &plan).unwrap();
        assert_eq!(receipt["moved_count"], 1, "{receipt}");
        let batch_id = receipt["batch_id"].as_str().unwrap().to_string();
        assert!(batch_id.starts_with("env-") && batch_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert_eq!(receipt["reversible"], true);
        assert!(receipt["restore_hint"].as_str().unwrap().contains(&batch_id));
        assert!(!root.join("mod_a/__pycache__").exists(), "原目录已移走");
        assert!(root.join("src/lib.rs").is_file(), "无关代码文件不受影响");

        let manifest_rel = receipt["manifest_rel_path"].as_str().unwrap();
        let manifest_bytes = fs::read(root.join(manifest_rel)).unwrap();
        assert!(!manifest_bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "manifest 不得带 BOM");
        let manifest_text = String::from_utf8(manifest_bytes).unwrap();
        assert!(manifest_text.contains("mod_a/__pycache__"));

        // dry_run 恢复不写盘
        let prev = restore_batch(&p, &batch_id, true).unwrap();
        assert_eq!(prev["dry_run"], true);
        assert_eq!(prev["will_restore"].as_array().unwrap().len(), 1);
        assert!(!root.join("mod_a/__pycache__").exists());

        // 原位置先放一个同名目录 → 绝不覆盖
        fs::create_dir_all(root.join("mod_a/__pycache__")).unwrap();
        fs::write(root.join("mod_a/__pycache__/keep.txt"), "local").unwrap();
        let conflict = restore_batch(&p, &batch_id, false).unwrap();
        assert_eq!(conflict["restored_count"], 0, "{conflict}");
        assert!(conflict["skipped"][0]["reason"].as_str().unwrap().contains("未覆盖"));
        assert_eq!(fs::read_to_string(root.join("mod_a/__pycache__/keep.txt")).unwrap(), "local");

        // 移开冲突项后恢复成功且逐字节一致
        fs::remove_dir_all(root.join("mod_a/__pycache__")).unwrap();
        let ok = restore_batch(&p, &batch_id, false).unwrap();
        assert_eq!(ok["restored_count"], 1, "{ok}");
        assert_eq!(
            fs::read(root.join("mod_a/__pycache__/x.pyc")).unwrap(),
            b"\x00\x01\xffbinary".to_vec()
        );
        assert_eq!(
            fs::read_to_string(root.join("mod_a/__pycache__/y.pyc")).unwrap(),
            "中文内容缓存"
        );
        assert!(!root.join(format!(".quillbox/trash/{batch_id}")).exists(), "全部恢复后空批次目录清理");

        // 恢复不存在的批次 / 非法批次号
        assert!(restore_batch(&p, "../evil", false).is_err());
        assert!(restore_batch(&p, "env-不存在的", false).is_err());

        // 全部不可移动时 execute_paths 不留下空批次
        let zero = execute_paths(&p, &["_npx".to_string()], 0.0).unwrap();
        assert_eq!(zero["moved_count"], 0);
        assert_eq!(zero["batch_id"], "");
        assert_eq!(zero["note"], "没有可移动的目录");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_tracked_candidate_is_protected() {
        use std::process::Command;
        let (root, p) = temp_project("git-tracked");
        let init = Command::new("git")
            .arg("-c")
            .arg("init.defaultBranch=main")
            .arg("init")
            .current_dir(&root)
            .output();
        let Ok(out) = init else { return };
        if !out.status.success() {
            return;
        }
        fs::create_dir_all(root.join("tracked_cache/__pycache__")).unwrap();
        fs::write(root.join("tracked_cache/__pycache__/keep.pyc"), "tracked").unwrap();
        let add = Command::new("git")
            .arg("-c")
            .arg("safe.directory=*")
            .arg("-C")
            .arg(&root)
            .args(["add", "-f", "tracked_cache/__pycache__/keep.pyc"])
            .output();
        if !add.map(|o| o.status.success()).unwrap_or(false) {
            return;
        }
        backdate_dir(&root.join("tracked_cache/__pycache__"), 3 * 86_400);
        let plan = plan_clean(&p, &["tracked_cache/__pycache__".to_string()], 0.0).unwrap();
        assert!(plan.items.is_empty());
        assert!(plan.skipped[0].reason.contains("git 跟踪"), "{}", plan.skipped[0].reason);

        let idx = p.index().unwrap();
        let rep = ledger(&p, &idx).unwrap();
        let item = rep.items.iter().find(|i| i.path == "tracked_cache/__pycache__").unwrap();
        assert_eq!(item.tier, "protected");
        assert!(!item.cleanable);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn symlink_or_junction_never_followed_or_moved() {
        let (root, p) = temp_project("junction");
        let outside = std::env::temp_dir().join(format!("qb-junc-target-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(outside.join("__pycache__")).unwrap();
        fs::write(outside.join("__pycache__/outside.pyc"), "outside-secret").unwrap();

        let link_path = root.join("linked_cache");
        let made = {
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_dir(&outside, &link_path).is_ok()
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&outside, &link_path).is_ok()
            }
            #[cfg(not(any(windows, unix)))]
            {
                false
            }
        };
        if made {
            backdate_dir(&outside.join("__pycache__"), 5 * 86_400);
            let idx = p.index().unwrap();
            let rep = ledger(&p, &idx).unwrap();
            assert!(!rep.items.iter().any(|i| i.path.starts_with("linked_cache")));
            let plan = plan_clean(&p, &["linked_cache".to_string(), "linked_cache/__pycache__".to_string()], 0.0).unwrap();
            assert!(plan.items.is_empty(), "链接目录不得清理: {plan:?}");
            assert!(plan.skipped.iter().any(|s| s.reason.contains("链接") || s.reason.contains("Reparse")));
            assert!(outside.join("__pycache__/outside.pyc").is_file(), "外部目标未被触动");
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
