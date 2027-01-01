//! Quillbox 桌面端：把核心库的能力暴露给前端。
//!
//! 前端只做展示与交互，所有文件操作都走核心库，
//! 因此「只动 .quillbox/ 内文件、删除先进回收站、破坏性操作默认预演」
//! 这三条约束在 GUI 里同样成立。

mod tray;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

use quillbox_core::index::{ChunkHit, Filter, GraphEdge, Index, SearchOptions};
use quillbox_core::meta_io::Style;
use quillbox_core::model::Event;
use quillbox_core::{
    adopt, context, diskledger, doctor, guard, hookcheck, index, layout, lifecycle, meta_io, preflight,
    proposals, ruleaudit, scan, trash,
};
use quillbox_core::{Entry, Project, Status};

type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Default)]
pub struct AppState {
    project: Mutex<Option<Project>>,
    /// 启动参数里带的文件（相对项目根），前端首次就绪后取走并打开
    initial_file: Mutex<Option<String>>,
    /// 启动参数（或第二实例）传入的、不属于任何 Quillbox 项目的独立 Markdown 文件（如双击 .md）
    standalone_file: Mutex<Option<PathBuf>>,
}

/// 实际注册成功的全局快捷键（被占用时自动降级到备用键）。
#[derive(Default)]
pub struct Hotkey(Mutex<String>);

impl AppState {
    pub(crate) fn project(&self) -> CmdResult<Project> {
        self.project
            .lock()
            .map_err(err)?
            .clone()
            .ok_or_else(|| "尚未打开项目".to_string())
    }

    fn set(&self, p: Option<Project>) -> CmdResult<()> {
        *self.project.lock().map_err(err)? = p;
        Ok(())
    }
}

#[derive(Serialize)]
pub struct ProjectInfo {
    root: String,
    name: String,
    counts: Vec<(String, i64)>,
}

#[derive(Serialize)]
pub struct FileContent {
    entry: Entry,
    raw: String,
    body: String,
    style: String,
}

fn info(p: &Project) -> CmdResult<ProjectInfo> {
    let idx = p.index().map_err(err)?;
    Ok(ProjectInfo {
        root: p.root.to_string_lossy().to_string(),
        name: p
            .root
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        counts: idx.count_by_status().map_err(err)?,
    })
}

fn resolve(idx: &Index, id: &str) -> CmdResult<Entry> {
    if let Some(e) = idx.get(id).map_err(err)? {
        return Ok(e);
    }
    if let Some(e) = idx.by_path(id).map_err(err)? {
        return Ok(e);
    }
    Err(format!("找不到文件：{id}"))
}

/// `.qbpkg` 知识包：导入到跨项目全局库，返回全局库的根目录。
fn import_bundle_arg(path: &Path) -> Option<PathBuf> {
    let is_bundle = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("qbpkg"))
        .unwrap_or(false);
    if !is_bundle || !path.is_file() {
        return None;
    }
    let global = quillbox_core::global::open_or_init().ok()?;
    match quillbox_core::bundle::import(&global, path, false, false) {
        Ok(rep) => {
            eprintln!(
                "已导入知识包 {}：导入 {}，覆盖 {}，跳过 {}",
                path.display(),
                rep.imported.len(),
                rep.overwritten.len(),
                rep.skipped.len()
            );
            Some(global.root)
        }
        Err(e) => {
            eprintln!("导入知识包失败：{e}");
            None
        }
    }
}

enum Target {
    /// 打开某个 Quillbox 项目（可选：项目内文件相对路径）
    Project(PathBuf, Option<String>),
    /// 不属于任何项目、但可独立预览/编辑的 Markdown 文件（默认打开 .md 的场景）
    Standalone(PathBuf),
}

fn is_markdown_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdown" | "mkd" | "mdx"))
        .unwrap_or(false)
}

/// 把命令行参数（或第二实例传来的路径）解析成打开目标。
/// 目录 → 找它所在的项目；文件 → 优先找所属项目并给出相对路径；
/// 不在任何项目中的 .md / .markdown → 独立文件模式；`.qbpkg` → 导入全局库。
fn resolve_target(arg: &str) -> Option<Target> {
    let path = PathBuf::from(arg);
    if !path.exists() {
        return None;
    }
    if let Some(root) = import_bundle_arg(&path) {
        return Some(Target::Project(root, None));
    }
    if path.is_file() {
        let parent = path.parent()?.to_path_buf();
        if let Some(root) = Project::discover(&parent) {
            let rel = Project::open(&root)
                .ok()
                .map(|p| p.rel(&quillbox_core::project::canonical(&path)));
            return Some(Target::Project(root, rel));
        }
        if is_markdown_path(&path) {
            return Some(Target::Standalone(quillbox_core::project::canonical(&path)));
        }
        return None;
    }
    Project::discover(&path).map(|root| Target::Project(root, None))
}

fn startup_target() -> Option<Target> {
    let arg = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    match arg {
        Some(a) => resolve_target(&a),
        None => {
            let cwd = std::env::current_dir().ok()?;
            Project::discover(&cwd).map(|root| Target::Project(root, None))
        }
    }
}

/// 第二个实例启动时：唤起已有窗口；参数是路径就切换项目 / 打开对应文档 / 打开独立 md。
fn on_second_instance(app: &AppHandle, argv: Vec<String>, _cwd: String) {
    tray::show_main(app);
    let Some(arg) = argv.iter().skip(1).find(|a| !a.starts_with('-')) else {
        return;
    };
    let Some(target) = resolve_target(arg) else {
        return;
    };
    let state = app.state::<AppState>();
    match target {
        Target::Project(root, rel) => {
            let root = quillbox_core::project::canonical(&root);
            let switched = state.project().map(|p| p.root != root).unwrap_or(true);
            if switched {
                if let Ok(p) = Project::open(&root) {
                    let _ = state.set(Some(p));
                }
            }
            let _ = app.emit("open-ref", serde_json::json!({ "rel": rel, "switched": switched }));
        }
        Target::Standalone(path) => {
            if let Ok(mut slot) = state.standalone_file.lock() {
                *slot = Some(path);
            }
            let _ = app.emit("open-standalone", serde_json::json!({}));
        }
    }
}

// ── 项目 ────────────────────────────────────────────────────────────────

#[tauri::command]
fn take_initial_file(state: State<AppState>) -> Option<String> {
    state.initial_file.lock().ok().and_then(|mut g| g.take())
}

#[tauri::command]
fn hotkey(state: State<Hotkey>) -> String {
    state.0.lock().map(|s| s.clone()).unwrap_or_default()
}

#[tauri::command]
fn project_state(state: State<AppState>) -> CmdResult<Option<ProjectInfo>> {
    match state.project() {
        Ok(p) => Ok(Some(info(&p)?)),
        Err(_) => Ok(None),
    }
}

#[tauri::command]
fn open_project(state: State<AppState>, path: String) -> CmdResult<ProjectInfo> {
    let p = Project::open(Path::new(&path)).map_err(err)?;
    let i = info(&p)?;
    state.set(Some(p))?;
    Ok(i)
}

#[tauri::command]
fn init_project(state: State<AppState>, path: String) -> CmdResult<ProjectInfo> {
    let p = Project::init(Path::new(&path)).map_err(err)?;
    p.sync().map_err(err)?;
    let i = info(&p)?;
    state.set(Some(p))?;
    Ok(i)
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle) -> CmdResult<Option<String>> {
    let picked = app.dialog().file().blocking_pick_folder();
    Ok(picked.map(|p| p.to_string()))
}

// ── 索引与文件 ──────────────────────────────────────────────────────────

#[tauri::command]
fn sync(state: State<AppState>) -> CmdResult<quillbox_core::project::SyncReport> {
    let p = state.project()?;
    p.sync().map_err(err)
}

#[tauri::command]
fn files(
    state: State<AppState>,
    status: Option<String>,
    kind: Option<String>,
    query: Option<String>,
    expired_only: bool,
) -> CmdResult<Vec<Entry>> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    idx.list(&Filter {
        status,
        kind,
        query,
        expired_only,
    })
    .map_err(err)
}

#[tauri::command]
fn read_file(state: State<AppState>, id: String) -> CmdResult<FileContent> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    let entry = resolve(&idx, &id)?;
    let loaded = meta_io::load(&p.abs(&entry.rel_path)).map_err(err)?;
    Ok(FileContent {
        entry,
        raw: loaded.raw,
        body: loaded.body,
        style: match loaded.style {
            Style::Frontmatter => "frontmatter".into(),
            Style::Comment => "comment".into(),
        },
    })
}

#[derive(Serialize)]
struct StandaloneDoc {
    path: String,
    name: String,
    title: String,
    raw: String,
    body: String,
    style: String,
}

fn standalone_doc(path: &Path) -> CmdResult<StandaloneDoc> {
    let loaded = meta_io::load(path).map_err(err)?;
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.md".into());
    let title = name
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| name.clone());
    Ok(StandaloneDoc {
        path: path.to_string_lossy().to_string(),
        name,
        title,
        raw: loaded.raw,
        body: loaded.body,
        style: match loaded.style {
            Style::Frontmatter => "frontmatter".into(),
            Style::Comment => "comment".into(),
        },
    })
}

#[tauri::command]
fn take_standalone_doc(state: State<AppState>) -> CmdResult<Option<StandaloneDoc>> {
    let path = state.standalone_file.lock().map_err(err)?.clone();
    match path {
        Some(p) => Ok(Some(standalone_doc(&p)?)),
        None => Ok(None),
    }
}

#[tauri::command]
fn save_standalone_doc(state: State<AppState>, raw: String) -> CmdResult<StandaloneDoc> {
    let path = state
        .standalone_file
        .lock()
        .map_err(err)?
        .clone()
        .ok_or_else(|| "当前没有打开独立文件".to_string())?;
    let enc = quillbox_core::textio::encoding_of(&path);
    quillbox_core::textio::write_text(&path, &raw, enc).map_err(err)?;
    standalone_doc(&path)
}

#[tauri::command]
fn close_standalone(state: State<AppState>) -> CmdResult<()> {
    *state.standalone_file.lock().map_err(err)? = None;
    Ok(())
}

#[tauri::command]
fn write_file(state: State<AppState>, id: String, content: String) -> CmdResult<Entry> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    let entry = resolve(&idx, &id)?;
    let path = p.abs(&entry.rel_path);
    let enc = quillbox_core::textio::encoding_of(&path);
    quillbox_core::textio::write_text(&path, &content, enc).map_err(err)?;
    p.sync().map_err(err)?;
    let idx = p.index().map_err(err)?;
    idx.by_path(&entry.rel_path)
        .map_err(err)?
        .ok_or_else(|| "写入后找不到文件".to_string())
}

#[tauri::command]
fn set_status(state: State<AppState>, id: String, status: String) -> CmdResult<Entry> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    let entry = resolve(&idx, &id)?;
    let new = Status::parse(&status);
    if new == Status::Trashed {
        return Err("删除请走回收站，不要直接把状态设为 trashed".into());
    }
    let ts = index::now();
    let mut meta = entry.meta.clone();
    meta.status = new;
    meta.updated = ts.clone();
    meta_io::update_meta(&p.abs(&entry.rel_path), &meta).map_err(err)?;
    idx.set_status(&meta.id, new, &ts).map_err(err)?;
    idx.log(&meta.id, "status", new.as_str()).map_err(err)?;
    idx.get(&meta.id)
        .map_err(err)?
        .ok_or_else(|| "更新后找不到文件".to_string())
}

#[tauri::command]
fn links(state: State<AppState>) -> CmdResult<Vec<quillbox_core::index::LinkEdge>> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    idx.link_edges().map_err(err)
}

#[tauri::command]
fn proposals(state: State<AppState>) -> CmdResult<Vec<quillbox_core::model::Proposal>> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    idx.proposals().map_err(err)
}

/// 人工裁决提案：批准（执行并写审计）或拒绝（记录理由）。桌面端的「缰绳」入口。
#[tauri::command]
fn proposal_decide(
    state: State<AppState>,
    id: String,
    approve: bool,
    reason: Option<String>,
) -> CmdResult<quillbox_core::model::Proposal> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    if approve {
        quillbox_core::proposals::approve(&p, &idx, &id, "desktop").map_err(err)
    } else {
        quillbox_core::proposals::reject(&idx, &id, "desktop", reason.as_deref().unwrap_or("")).map_err(err)
    }
}

#[tauri::command]
fn events(state: State<AppState>, file_id: Option<String>, limit: usize) -> CmdResult<Vec<Event>> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    idx.events(file_id.as_deref(), limit).map_err(err)
}

// ── 收容 ────────────────────────────────────────────────────────────────

#[tauri::command]
fn strays(state: State<AppState>) -> CmdResult<Vec<scan::Stray>> {
    let p = state.project()?;
    scan::scan_strays(&p).map_err(err)
}

#[tauri::command]
fn adopt_strays(
    state: State<AppState>,
    paths: Vec<String>,
    dry_run: bool,
) -> CmdResult<adopt::AdoptReport> {
    let p = state.project()?;
    adopt::adopt(&p, &paths, dry_run).map_err(err)
}

// ── 生命周期 ────────────────────────────────────────────────────────────

#[tauri::command]
fn tick(state: State<AppState>) -> CmdResult<lifecycle::TickReport> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    lifecycle::tick(&p, &idx).map_err(err)
}

#[tauri::command]
fn gc_run(state: State<AppState>, yes: bool, force: bool) -> CmdResult<lifecycle::GcReport> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    lifecycle::gc(&p, &idx, !yes, force).map_err(err)
}

#[tauri::command]
fn archive_file(state: State<AppState>, id: String) -> CmdResult<String> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    lifecycle::archive(&p, &idx, &id).map_err(err)
}

// ── 回收站 ──────────────────────────────────────────────────────────────

#[tauri::command]
fn trash_list(state: State<AppState>) -> CmdResult<Vec<trash::TrashItem>> {
    let p = state.project()?;
    trash::list(&p).map_err(err)
}

#[tauri::command]
fn trash_file(state: State<AppState>, id: String) -> CmdResult<trash::TrashItem> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    let entry = resolve(&idx, &id)?;
    trash::move_to_trash(&p, &idx, &entry).map_err(err)
}

#[tauri::command]
fn trash_restore(state: State<AppState>, id: String, to_origin: bool) -> CmdResult<String> {
    let p = state.project()?;
    trash::restore(&p, &id, to_origin).map_err(err)
}

#[tauri::command]
fn trash_purge(
    state: State<AppState>,
    older_than_days: i64,
    yes: bool,
) -> CmdResult<trash::PurgeReport> {
    let p = state.project()?;
    trash::purge(&p, older_than_days, !yes).map_err(err)
}

// ── 磁盘守卫 ────────────────────────────────────────────────────────────

#[tauri::command]
fn guard_report(state: State<AppState>) -> CmdResult<guard::GuardReport> {
    let p = state.project()?;
    let idx = p.index().map_err(err)?;
    guard::report(&p, &idx).map_err(err)
}

#[tauri::command]
fn cache_clean(state: State<AppState>, yes: bool) -> CmdResult<u64> {
    let p = state.project()?;
    guard::clean_cache(&p, !yes).map_err(err)
}

// ── Wave 2：治理、检索解释、磁盘账本与时间线 IPC ──────────────────────────

fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

fn format_rfc3339_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

fn two_digits(b: &[u8], at: usize) -> Option<i64> {
    let a = *b.get(at)?;
    let c = *b.get(at + 1)?;
    if !a.is_ascii_digit() || !c.is_ascii_digit() {
        return None;
    }
    Some((a - b'0') as i64 * 10 + (c - b'0') as i64)
}

fn parse_rfc3339_unix(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 20 {
        return None;
    }
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    if !b.get(10).is_some_and(|c| matches!(*c, b'T' | b't' | b' ')) {
        return None;
    }
    if b.get(13) != Some(&b':') || b.get(16) != Some(&b':') {
        return None;
    }
    let y = two_digits(b, 0)? * 100 + two_digits(b, 2)?;
    let mo = two_digits(b, 5)?;
    let d = two_digits(b, 8)?;
    let hh = two_digits(b, 11)?;
    let mm = two_digits(b, 14)?;
    let ss = two_digits(b, 17)?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut pos = 19;
    if b.get(pos) == Some(&b'.') {
        pos += 1;
        let start = pos;
        while b.get(pos).is_some_and(|c| c.is_ascii_digit()) {
            pos += 1;
        }
        if pos == start {
            return None;
        }
    }
    let tz: &[u8] = b.get(pos..)?;
    let offset_secs: i64 = if tz.is_empty() || tz == b"Z" || tz == b"z" {
        0
    } else {
        let sign = match tz.first().copied() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        if tz.len() < 5 {
            return None;
        }
        let th = two_digits(tz, 1)?;
        let tm = if tz.get(3) == Some(&b':') {
            two_digits(tz, 4)?
        } else {
            two_digits(tz, 3)?
        };
        sign * (th * 3600 + tm * 60)
    };
    let days = days_from_civil(y, mo, d);
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset_secs)
}

fn normalize_as_of(s: &str) -> String {
    let t = s.trim();
    if t.len() == 10 && t.as_bytes().get(4) == Some(&b'-') {
        format!("{t}T23:59:59Z")
    } else {
        t.to_string()
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn clean_filter_opt(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v != "all")
}

fn mcp_profile_stats() -> Value {
    json!({
        "core": quillbox_mcp::schema::schema_stats("core"),
        "readonly": quillbox_mcp::schema::schema_stats("readonly"),
        "full": quillbox_mcp::schema::schema_stats("full"),
    })
}

fn dir_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.filter_map(|e| e.ok()) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(md) = entry.metadata() {
                    total += md.len();
                }
            }
        }
    }
    total
}

fn status_overview_impl(p: &Project, hotkey: String) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let all = idx.all().map_err(err)?;
    let rows = idx.count_by_status().map_err(err)?;
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for st in Status::all() {
        counts.insert(st.as_str().to_string(), 0);
    }
    for (k, v) in rows {
        counts.insert(k, v);
    }
    let doc_count: i64 = ["draft", "active", "stale", "superseded"]
        .iter()
        .map(|k| counts.get(*k).copied().unwrap_or(0))
        .sum();
    let pending_proposals = idx.count_pending_proposals().map_err(err)?;
    let strays_count = scan::scan_strays(p).map_err(err)?.len();

    let mut quarantine_count = 0usize;
    let mut never_inject_count = 0usize;
    let mut stale_source_count = 0usize;
    let mut expired_count = 0usize;
    for e in &all {
        if e.meta.quarantine {
            quarantine_count += 1;
        }
        if e.meta.never_inject {
            never_inject_count += 1;
        }
        if e.is_expired() {
            expired_count += 1;
        }
        if !e.meta.source_path.trim().is_empty() {
            let fresh = meta_io::source_freshness(&p.root, &e.meta);
            if fresh.has_source && !fresh.fresh {
                stale_source_count += 1;
            }
        }
    }

    let gr = guard::report(p, &idx).map_err(err)?;
    let docs_bytes: u64 = gr
        .dirs
        .iter()
        .filter(|d| matches!(d.name.as_str(), "docs" | "cards" | "scripts" | "archive"))
        .map(|d| d.bytes)
        .sum();
    let index_bytes = dir_size(&p.layout.index_dir());
    let manifest_ok = idx.manifest_status().map_err(err)?.ok;
    let mcp_profiles = mcp_profile_stats();
    let mcp_annotations_complete = mcp_profiles
        .get("core")
        .and_then(|v| v.get("annotations_complete"))
        .cloned()
        .unwrap_or(Value::Bool(false));
    let name = p
        .root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(json!({
        "root": p.root.to_string_lossy().to_string(),
        "name": name,
        "doc_count": doc_count,
        "status_counts": counts,
        "pending_proposals": pending_proposals,
        "strays": strays_count,
        "quarantine_count": quarantine_count,
        "never_inject_count": never_inject_count,
        "stale_source_count": stale_source_count,
        "expired_count": expired_count,
        "disk_free_pct": gr.free_pct,
        "disk_level": gr.level,
        "managed_bytes": gr.managed_bytes,
        "reclaimable_bytes": gr.reclaimable,
        "index_bytes": index_bytes,
        "docs_bytes": docs_bytes,
        "manifest_ok": manifest_ok,
        "mcp_profiles": mcp_profiles,
        "mcp_annotations_complete": mcp_annotations_complete,
        "quillbox_version": env!("CARGO_PKG_VERSION"),
        "hotkey": hotkey,
    }))
}

#[tauri::command]
fn status_overview(state: State<AppState>, hotkey_state: State<'_, Hotkey>) -> CmdResult<Value> {
    let hk = hotkey_state.0.lock().map(|s| s.clone()).unwrap_or_default();
    status_overview_impl(&state.project()?, hk)
}

fn route_names(hit: &ChunkHit) -> Vec<String> {
    hit.explain
        .as_ref()
        .map(|ex| ex.routes.iter().map(|r| r.route.clone()).collect())
        .unwrap_or_default()
}

fn build_why_ranked(hit: &ChunkHit) -> String {
    match &hit.explain {
        Some(ex) if !ex.routes.is_empty() => {
            let parts: Vec<String> = ex
                .routes
                .iter()
                .map(|r| {
                    format!(
                        "{} #{} 贡献 {:.4}（路权 {:.2}）",
                        r.route, r.rank, r.contrib, r.weight
                    )
                })
                .collect();
            let mut s = format!(
                "命中 {} 路（{}），RRF 基础分 {:.4}（归一 {:.3}）；综合分 {:.4} = 0.70×RRF归一({:.3}) + 0.15×时近({:.3}) + 0.15×重要度({:.3})",
                ex.routes.len(),
                parts.join(" + "),
                ex.rrf,
                ex.rrf_norm,
                hit.score,
                ex.rrf_norm,
                ex.retention,
                ex.importance_norm,
            );
            if ex.relaxed {
                s.push_str("；触发 OR 放宽召回");
            }
            if let Some(at) = &ex.as_of {
                s.push_str(&format!("；按 {at} 历史可见性过滤"));
            }
            s
        }
        _ => format!("按相关度评分排序（得分 {:.4}）", hit.score),
    }
}

#[allow(clippy::too_many_arguments)]
fn recall_search_impl(
    p: &Project,
    query: String,
    limit: Option<usize>,
    kind: Option<String>,
    status: Option<String>,
    as_of: Option<String>,
    explain: Option<bool>,
    include_superseded: Option<bool>,
) -> CmdResult<Value> {
    let _want_explain = explain.unwrap_or(true);
    let as_of_norm = as_of
        .as_deref()
        .map(normalize_as_of)
        .filter(|s| !s.trim().is_empty());
    let include_superseded_flag = include_superseded.unwrap_or(false) || as_of_norm.is_some();
    let opts = SearchOptions {
        kind: clean_filter_opt(kind),
        status: clean_filter_opt(status),
        as_of: as_of_norm,
        include_superseded: include_superseded_flag,
        include_quarantine: true,
        explain: true,
        with_context_route: true,
        with_ppr: true,
    };
    let lim = limit.unwrap_or(20).clamp(1, 50);
    let idx = p.index().map_err(err)?;
    let outcome = idx
        .search_chunks_full(&query, lim, &opts)
        .map_err(err)?;

    let mut hits_json: Vec<Value> = Vec::with_capacity(outcome.hits.len());
    for hit in &outcome.hits {
        let mut v = serde_json::to_value(hit).map_err(err)?;
        if let Some(obj) = v.as_object_mut() {
            obj.entry("explain").or_insert(Value::Null);
            obj.entry("source_note").or_insert_with(|| json!(""));
            if let Some(e) = idx.get(&hit.file_id).map_err(err)? {
                obj.insert("tags".into(), json!(e.meta.tags));
                obj.insert("updated".into(), json!(e.meta.updated));
                obj.insert("refs".into(), json!(e.refs));
                obj.insert("size".into(), json!(e.size));
                obj.insert("quarantine".into(), json!(e.meta.quarantine));
                obj.insert("provenance".into(), json!(e.meta.effective_provenance()));
                obj.insert("summary".into(), json!(e.summary));
            } else {
                obj.entry("tags").or_insert_with(|| json!([]));
                obj.entry("updated").or_insert_with(|| json!(""));
                obj.entry("refs").or_insert_with(|| json!(0));
                obj.entry("size").or_insert_with(|| json!(0));
                obj.entry("quarantine").or_insert_with(|| json!(false));
                obj.entry("provenance").or_insert_with(|| json!(""));
                obj.entry("summary").or_insert_with(|| json!(""));
            }
            obj.insert("why_ranked".into(), json!(build_why_ranked(hit)));
            obj.insert("route_names".into(), json!(route_names(hit)));
        }
        hits_json.push(v);
    }

    let c = &outcome.confidence;
    let timing_ms = round2(outcome.timing.t_total_us as f64 / 1000.0);
    let timing_us = serde_json::to_value(&outcome.timing).map_err(err)?;
    Ok(json!({
        "query": query,
        "found": !hits_json.is_empty(),
        "abstain": outcome.abstain,
        "note": outcome.note,
        "tried_queries": outcome.tried_queries,
        "filtered_never_inject": outcome.filtered_never_inject,
        "timing_ms": timing_ms,
        "timing_us": timing_us,
        "confidence": {
            "score": c.confidence,
            "tier": c.tier,
            "margin": c.margin,
            "concentration": c.concentration,
            "coverage": c.coverage,
            "low": c.low,
            "abstain": c.abstain,
            "reasons": c.reasons,
        },
        "hits": hits_json,
    }))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn recall_search(
    state: State<AppState>,
    query: String,
    limit: Option<usize>,
    kind: Option<String>,
    status: Option<String>,
    as_of: Option<String>,
    explain: Option<bool>,
    include_superseded: Option<bool>,
) -> CmdResult<Value> {
    recall_search_impl(
        &state.project()?,
        query,
        limit,
        kind,
        status,
        as_of,
        explain,
        include_superseded,
    )
}

fn context_compile_impl(
    p: &Project,
    query: String,
    budget: Option<usize>,
    limit: Option<usize>,
) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let pack = context::build(p, &idx, &query, budget.unwrap_or(1200), limit.unwrap_or(8))
        .map_err(err)?;
    let mut v = serde_json::to_value(&pack).map_err(err)?;
    if let Some(obj) = v.as_object_mut() {
        obj.entry("log_path").or_insert_with(|| json!(""));
    }
    Ok(v)
}

#[tauri::command]
fn context_compile(
    state: State<AppState>,
    query: String,
    budget: Option<usize>,
    limit: Option<usize>,
) -> CmdResult<Value> {
    context_compile_impl(&state.project()?, query, budget, limit)
}

fn compile_logs_impl(p: &Project, limit: Option<usize>) -> CmdResult<Value> {
    let logs = context::read_compile_logs(p, limit.unwrap_or(50).clamp(1, 500)).map_err(err)?;
    Ok(json!({ "logs": logs }))
}

#[tauri::command]
fn compile_logs(state: State<AppState>, limit: Option<usize>) -> CmdResult<Value> {
    compile_logs_impl(&state.project()?, limit)
}

fn doctor_run_impl(p: &Project, scope: Option<String>) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let mut report =
        doctor::run(p, &idx, scope.as_deref().unwrap_or("all")).map_err(err)?;
    report.mcp_self = Some(json!({ "profiles": mcp_profile_stats() }));
    serde_json::to_value(&report).map_err(err)
}

#[tauri::command]
fn doctor_run(state: State<AppState>, scope: Option<String>) -> CmdResult<Value> {
    doctor_run_impl(&state.project()?, scope)
}

fn rule_matrix_impl(p: &Project) -> CmdResult<Value> {
    serde_json::to_value(ruleaudit::audit_rules(p).map_err(err)?).map_err(err)
}

#[tauri::command]
fn rule_matrix(state: State<AppState>) -> CmdResult<Value> {
    rule_matrix_impl(&state.project()?)
}

fn hook_audit_run_impl(
    p: &Project,
    execute: Option<bool>,
    config_path: Option<String>,
) -> CmdResult<Value> {
    let extra = config_path
        .filter(|s| !s.trim().is_empty())
        .map(|s| vec![PathBuf::from(s)]);
    let report = hookcheck::audit_configs(p, extra.as_deref(), execute.unwrap_or(false))
        .map_err(err)?;
    serde_json::to_value(&report).map_err(err)
}

#[tauri::command]
fn hook_audit_run(
    state: State<AppState>,
    execute: Option<bool>,
    config_path: Option<String>,
) -> CmdResult<Value> {
    hook_audit_run_impl(&state.project()?, execute, config_path)
}

#[allow(clippy::too_many_arguments)]
fn hook_test_run_impl(
    command: String,
    event: Option<String>,
    matcher: Option<String>,
    input_json: Option<String>,
    on_failure: Option<String>,
    timeout_ms: Option<u64>,
    execute: Option<bool>,
) -> CmdResult<Value> {
    let spec = hookcheck::HookTestSpec {
        command,
        event: event
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "PreToolUse".into()),
        matcher: matcher.unwrap_or_default(),
        input_json: input_json.unwrap_or_default(),
        timeout_ms: timeout_ms.unwrap_or(5000).clamp(200, 60000),
        execute: execute.unwrap_or(false),
        on_failure: on_failure.unwrap_or_default(),
    };
    let report = hookcheck::test_hook(&spec).map_err(err)?;
    serde_json::to_value(&report).map_err(err)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn hook_test_run(
    state: State<AppState>,
    command: String,
    event: Option<String>,
    matcher: Option<String>,
    input_json: Option<String>,
    on_failure: Option<String>,
    timeout_ms: Option<u64>,
    execute: Option<bool>,
) -> CmdResult<Value> {
    let _ = &state;
    hook_test_run_impl(
        command, event, matcher, input_json, on_failure, timeout_ms, execute,
    )
}

fn review_queue_impl(p: &Project, filter: Option<String>) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    quillbox_mcp::review_queue_value(p, &idx, filter.as_deref()).map_err(err)
}

#[tauri::command]
fn review_queue(state: State<AppState>, filter: Option<String>) -> CmdResult<Value> {
    review_queue_impl(&state.project()?, filter)
}

#[allow(clippy::too_many_arguments)]
fn review_release_impl(
    p: &Project,
    id: String,
    clear_quarantine: Option<bool>,
    verify_source: Option<bool>,
    extend_ttl: Option<bool>,
    ttl_days: Option<i64>,
    clear_ttl: Option<bool>,
    never_inject: Option<bool>,
) -> CmdResult<Entry> {
    let idx = p.index().map_err(err)?;
    let entry = resolve(&idx, &id)?;
    let path = p.abs(&entry.rel_path);
    let mut meta = meta_io::load(&path).map_err(err)?.meta;
    if meta.id.trim().is_empty() {
        meta.id = entry.meta.id.clone();
    }
    if verify_source.unwrap_or(true) {
        meta_io::human_verify_source(
            &p.root,
            &mut meta,
            clear_quarantine.unwrap_or(false),
            extend_ttl.unwrap_or(true),
        );
    } else if clear_quarantine.unwrap_or(false) {
        meta.quarantine = false;
    }
    // TTL 顺序：先 clear 再 set（同时传 clearTtl=true 与 ttlDays 时以显式 ttlDays 为准）
    if clear_ttl.unwrap_or(false) {
        meta.ttl_days = None;
    }
    if let Some(t) = ttl_days {
        meta.ttl_days = Some(t);
    }
    // human_verify_source 刻意不改 never_inject，故放在其后覆盖
    if let Some(ni) = never_inject {
        meta.never_inject = ni;
    }
    meta_io::update_meta(&path, &meta).map_err(err)?;
    p.sync().map_err(err)?;
    let idx2 = p.index().map_err(err)?;
    idx2.log(
        &meta.id,
        "human_verify",
        &format!(
            "人工核对（quarantine={} never_inject={} verified_at={}）",
            meta.quarantine, meta.never_inject, meta.verified_at
        ),
    )
    .map_err(err)?;
    idx2.get(&meta.id)
        .map_err(err)?
        .or(idx2.by_path(&entry.rel_path).map_err(err)?)
        .ok_or_else(|| "更新后找不到文件".to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn review_release(
    state: State<AppState>,
    id: String,
    clear_quarantine: Option<bool>,
    verify_source: Option<bool>,
    extend_ttl: Option<bool>,
    ttl_days: Option<i64>,
    clear_ttl: Option<bool>,
    never_inject: Option<bool>,
) -> CmdResult<Entry> {
    review_release_impl(
        &state.project()?,
        id,
        clear_quarantine,
        verify_source,
        extend_ttl,
        ttl_days,
        clear_ttl,
        never_inject,
    )
}

fn disk_ledger_impl(p: &Project) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    serde_json::to_value(diskledger::ledger(p, &idx).map_err(err)?).map_err(err)
}

#[tauri::command]
fn disk_ledger(state: State<AppState>) -> CmdResult<Value> {
    disk_ledger_impl(&state.project()?)
}

fn disk_propose_cleanup_impl(
    p: &Project,
    paths: Vec<String>,
    min_idle_days: Option<f64>,
    reason: Option<String>,
) -> CmdResult<Value> {
    if paths.is_empty() {
        return Err("请至少选择一个待清理目录".to_string());
    }
    let idx = p.index().map_err(err)?;
    let args = json!({
        "paths": paths,
        "min_idle_days": min_idle_days.unwrap_or(0.0),
    })
    .to_string();
    let reason = reason.unwrap_or_else(|| "磁盘账本目录隔离清理（桌面端发起）".into());
    let (pr, summary) =
        proposals::create(p, &idx, "clean_dirs", &args, &reason).map_err(err)?;
    let pv = proposals::preview_value(p, &idx, "clean_dirs", &pr.args).ok();
    Ok(json!({
        "proposal": pr,
        "preview_summary": summary,
        "preview": pv.map(|x| x["preview"].clone()).unwrap_or(Value::Null),
    }))
}

#[tauri::command]
fn disk_propose_cleanup(
    state: State<AppState>,
    paths: Vec<String>,
    min_idle_days: Option<f64>,
    reason: Option<String>,
) -> CmdResult<Value> {
    disk_propose_cleanup_impl(&state.project()?, paths, min_idle_days, reason)
}

fn disk_env_batches_impl(p: &Project) -> CmdResult<Value> {
    let trash_dir = p.layout.dir(layout::TRASH);
    let mut rows: Vec<(i64, String, Value)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&trash_dir) {
        for entry in rd.filter_map(|e| e.ok()) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().to_string();
            if !dir_name.starts_with("env-") {
                continue;
            }
            let dir_mtime_iso = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format_rfc3339_utc(d.as_secs() as i64))
                .unwrap_or_else(index::now);
            let manifest_raw = fs::read_to_string(entry.path().join("manifest.json")).ok();
            let manifest: Option<Value> = manifest_raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let manifest_ok = manifest.is_some();
            let batch_id = manifest
                .as_ref()
                .and_then(|m| m.get("batch_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dir_name)
                .to_string();
            let created_at = manifest
                .as_ref()
                .and_then(|m| m.get("created_at"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dir_mtime_iso)
                .to_string();
            let items_arr = manifest
                .as_ref()
                .and_then(|m| m.get("items"))
                .and_then(Value::as_array);
            let items_count = items_arr.map(|a| a.len()).unwrap_or(0);
            let bytes: u64 = items_arr
                .map(|a| {
                    a.iter()
                        .filter_map(|it| it.get("bytes").and_then(Value::as_u64))
                        .sum()
                })
                .unwrap_or(0);
            let sort_ts = parse_rfc3339_unix(&created_at).unwrap_or(i64::MIN);
            rows.push((
                sort_ts,
                created_at.clone(),
                json!({
                    "batch_id": batch_id,
                    "created_at": created_at,
                    "items_count": items_count,
                    "bytes": bytes,
                    "manifest_ok": manifest_ok,
                }),
            ));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let batches: Vec<Value> = rows.into_iter().map(|(_, _, v)| v).collect();
    Ok(json!({ "batches": batches }))
}

#[tauri::command]
fn disk_env_batches(state: State<AppState>) -> CmdResult<Value> {
    disk_env_batches_impl(&state.project()?)
}

fn disk_restore_env_impl(p: &Project, batch_id: String, yes: bool) -> CmdResult<Value> {
    diskledger::restore_batch(p, &batch_id, !yes).map_err(err)
}

#[tauri::command]
fn disk_restore_env(state: State<AppState>, batch_id: String, yes: bool) -> CmdResult<Value> {
    disk_restore_env_impl(&state.project()?, batch_id, yes)
}

fn propose_action_impl(
    p: &Project,
    kind: String,
    args: Option<Value>,
    reason: Option<String>,
) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let args_json = serde_json::to_string(&args.unwrap_or_else(|| json!({}))).map_err(err)?;
    let (pr, summary) = proposals::create(
        p,
        &idx,
        &kind,
        &args_json,
        reason.as_deref().unwrap_or("桌面端发起的治理提案"),
    )
    .map_err(err)?;
    Ok(json!({ "proposal": pr, "preview_summary": summary }))
}

#[tauri::command]
fn propose_action(
    state: State<AppState>,
    kind: String,
    args: Option<Value>,
    reason: Option<String>,
) -> CmdResult<Value> {
    propose_action_impl(&state.project()?, kind, args, reason)
}

fn fallback_risk_level(kind: &str) -> &'static str {
    match kind {
        "trash_purge" => "high",
        "adopt_all" | "clean_dirs" => "medium",
        _ => "low",
    }
}

fn proposal_detail_impl(p: &Project, id: String) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let pr = idx
        .proposal(&id)
        .map_err(err)?
        .ok_or_else(|| format!("提案不存在：{id}"))?;
    let args_ok =
        pr.args_sha256.is_empty() || meta_io::content_hash(&pr.args) == pr.args_sha256;

    let (preview_inner, preview_summary, risk_level, pv_ok, full_pv, preview_err_detail) =
        match proposals::preview_value(p, &idx, &pr.kind, &pr.args) {
            Ok(pv) => {
                let summary = pv
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let risk = pv
                    .get("risk_level")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| fallback_risk_level(&pr.kind))
                    .to_string();
                let inner = pv.get("preview").cloned().unwrap_or(Value::Null);
                (inner, summary.clone(), risk, true, pv, summary)
            }
            Err(e) => {
                let err_detail = format!("预演失败：{e}");
                let summary = format!("预演生成失败（参数可能不完整）：{e}");
                let risk = fallback_risk_level(&pr.kind).to_string();
                let inner = json!({ "summary": err_detail, "error": e.to_string() });
                let full = json!({
                    "kind": pr.kind,
                    "summary": summary,
                    "preview": inner,
                    "risk_level": risk,
                    "error": e.to_string(),
                });
                (inner, summary, risk, false, full, err_detail)
            }
        };

    let pf_opt = preflight::run(p, &idx, false, false).ok();
    let preflight_ok = pf_opt.as_ref().map(|r| r.ok);

    let mut readiness: Vec<Value> = Vec::with_capacity(4);
    if args_ok {
        readiness.push(json!({
            "label": "参数完整性",
            "status": "pass",
            "detail": "参数哈希与创建时一致",
        }));
    } else {
        readiness.push(json!({
            "label": "参数完整性",
            "status": "fail",
            "detail": "参数哈希不一致（疑似篡改），已禁止批准执行",
        }));
    }

    let (risk_status, risk_detail) = match risk_level.as_str() {
        "low" => ("pass", "低风险（回收站/预演可恢复）".to_string()),
        "medium" => (
            "warn",
            "中风险（移动文件到受管区/隔离区，可恢复）".to_string(),
        ),
        "high" => (
            "warn",
            "高风险：永久删除不可恢复，需勾选 Viewed 并二次确认".to_string(),
        ),
        other => ("warn", format!("未知风险等级：{other}")),
    };
    readiness.push(json!({
        "label": "风险等级",
        "status": risk_status,
        "detail": risk_detail,
    }));

    if pv_ok {
        readiness.push(json!({
            "label": "预演可执行性",
            "status": "pass",
            "detail": preview_summary,
        }));
    } else {
        readiness.push(json!({
            "label": "预演可执行性",
            "status": "fail",
            "detail": preview_err_detail,
        }));
    }

    match &pf_opt {
        Some(pf) if pf.ok => readiness.push(json!({
            "label": "项目预检 preflight",
            "status": "pass",
            "detail": "preflight 通过（errors=0, warns=0 或符合门禁）",
        })),
        Some(pf) => readiness.push(json!({
            "label": "项目预检 preflight",
            "status": "warn",
            "detail": format!(
                "preflight 未全过（errors={} warns={} strays={}）",
                pf.errors, pf.warns, pf.strays
            ),
        })),
        None => readiness.push(json!({
            "label": "项目预检 preflight",
            "status": "unchecked",
            "detail": "preflight 暂未运行/不可用",
        })),
    }

    Ok(json!({
        "proposal": pr,
        "preview_summary": preview_summary,
        "risk_level": risk_level,
        "preview": preview_inner,
        "preview_full": full_pv,
        "args_integrity_ok": args_ok,
        "readiness": readiness,
        "preflight_ok": preflight_ok,
    }))
}

#[tauri::command]
fn proposal_detail(state: State<AppState>, id: String) -> CmdResult<Value> {
    proposal_detail_impl(&state.project()?, id)
}

fn snooze_path(p: &Project) -> PathBuf {
    p.layout.dir(layout::CACHE).join("proposal-snooze.json")
}

fn read_snoozes(p: &Project) -> BTreeMap<String, String> {
    fs::read_to_string(snooze_path(p))
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, String>>(&s).ok())
        .unwrap_or_default()
}

fn write_snoozes(p: &Project, map: &BTreeMap<String, String>) -> CmdResult<()> {
    let path = snooze_path(p);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(err)?;
    }
    let bytes = serde_json::to_vec_pretty(map).map_err(err)?;
    fs::write(&path, bytes).map_err(err)
}

fn prune_snoozes_at(map: &mut BTreeMap<String, String>, now_unix: i64) {
    map.retain(|_, v| parse_rfc3339_unix(v).is_some_and(|ts| ts > now_unix));
}

fn snooze_map_update(
    map: &mut BTreeMap<String, String>,
    ids: &[String],
    hours: i64,
    now_unix: i64,
) {
    for id in ids {
        if hours <= 0 {
            map.remove(id);
        } else {
            let until = now_unix.saturating_add(hours.saturating_mul(3600));
            map.insert(id.clone(), format_rfc3339_utc(until));
        }
    }
    prune_snoozes_at(map, now_unix);
}

fn proposal_snoozed_impl(p: &Project) -> CmdResult<Value> {
    let mut map = read_snoozes(p);
    let before = map.len();
    prune_snoozes_at(&mut map, now_unix_secs());
    if map.len() != before {
        write_snoozes(p, &map)?;
    }
    Ok(json!({ "snoozed": map }))
}

#[tauri::command]
fn proposal_snoozed(state: State<AppState>) -> CmdResult<Value> {
    proposal_snoozed_impl(&state.project()?)
}

fn proposal_snooze_impl(
    p: &Project,
    ids: Vec<String>,
    hours: Option<i64>,
) -> CmdResult<Value> {
    let mut map = read_snoozes(p);
    snooze_map_update(&mut map, &ids, hours.unwrap_or(24), now_unix_secs());
    write_snoozes(p, &map)?;
    Ok(json!({ "snoozed": map }))
}

#[tauri::command]
fn proposal_snooze(
    state: State<AppState>,
    ids: Vec<String>,
    hours: Option<i64>,
) -> CmdResult<Value> {
    proposal_snooze_impl(&state.project()?, ids, hours)
}

fn proposal_merge_impl(
    p: &Project,
    keep_id: String,
    drop_ids: Vec<String>,
) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    idx.proposal(&keep_id)
        .map_err(err)?
        .ok_or_else(|| format!("保留提案不存在：{keep_id}"))?;
    let mut merged = Vec::new();
    let mut skipped = Vec::new();
    for drop_id in drop_ids {
        if drop_id == keep_id {
            skipped.push(drop_id);
            continue;
        }
        match idx.proposal(&drop_id).map_err(err)? {
            Some(pr) if pr.status == "pending" => {
                proposals::reject(
                    &idx,
                    &drop_id,
                    "desktop",
                    &format!("合并至提案 {keep_id}（重复提案合并，由桌面端人操作）"),
                )
                .map_err(err)?;
                merged.push(drop_id);
            }
            _ => skipped.push(drop_id),
        }
    }
    Ok(json!({
        "keep_id": keep_id,
        "merged": merged,
        "skipped": skipped,
    }))
}

#[tauri::command]
fn proposal_merge(
    state: State<AppState>,
    keep_id: String,
    drop_ids: Vec<String>,
) -> CmdResult<Value> {
    proposal_merge_impl(&state.project()?, keep_id, drop_ids)
}

fn event_lane(e: &Event, by_id: &HashMap<String, Entry>) -> (String, String) {
    let lane_id = if e.file_id == "*" || !by_id.contains_key(&e.file_id) {
        if e.file_id == "*" {
            "system".to_string()
        } else {
            "other".to_string()
        }
    } else {
        let src = by_id[&e.file_id].meta.source.trim();
        if src.is_empty() {
            "agent".to_string()
        } else {
            src.to_string()
        }
    };
    let lane_label = match lane_id.as_str() {
        "agent" => "Agent 会话".to_string(),
        "human" => "人工操作".to_string(),
        "adopted" => "收编导入".to_string(),
        "desktop" => "桌面端".to_string(),
        "system" => "治理 / 系统".to_string(),
        other => other.to_string(),
    };
    (lane_id, lane_label)
}

fn timeline_events_impl(
    p: &Project,
    limit: Option<usize>,
    action: Option<String>,
    lane: Option<String>,
) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let events = idx.events(None, 2000).map_err(err)?;
    let all = idx.all().map_err(err)?;
    let by_id: HashMap<String, Entry> = all
        .iter()
        .map(|e| (e.meta.id.clone(), e.clone()))
        .collect();

    let mut lane_counts: HashMap<String, (String, usize)> = HashMap::new();
    let mut action_counts_map: HashMap<String, usize> = HashMap::new();
    let mut annotated: Vec<(String, String)> = Vec::with_capacity(events.len());
    for e in &events {
        let (lid, ll) = event_lane(e, &by_id);
        lane_counts
            .entry(lid.clone())
            .and_modify(|v| v.1 += 1)
            .or_insert((ll.clone(), 1));
        *action_counts_map.entry(e.action.clone()).or_insert(0) += 1;
        annotated.push((lid, ll));
    }

    let mut lanes: Vec<(String, String, usize)> = lane_counts
        .into_iter()
        .map(|(id, (label, count))| (id, label, count))
        .collect();
    lanes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    let lanes_json: Vec<Value> = lanes
        .into_iter()
        .map(|(id, label, count)| json!({ "id": id, "label": label, "count": count }))
        .collect();

    let mut action_rows: Vec<(String, usize)> = action_counts_map.into_iter().collect();
    action_rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let action_counts: Vec<Value> = action_rows
        .into_iter()
        .map(|(action, count)| json!({ "action": action, "count": count }))
        .collect();

    let action_filter = action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");
    let lane_filter = lane
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");
    let lim = limit.unwrap_or(200).clamp(1, 2000);

    let mut out_events: Vec<Value> = Vec::new();
    for (e, (lid, ll)) in events.iter().zip(annotated.iter()) {
        if let Some(want) = action_filter {
            if e.action != want {
                continue;
            }
        }
        if let Some(want) = lane_filter {
            if lid != want {
                continue;
            }
        }
        let entry = by_id.get(&e.file_id);
        let rel_path = entry
            .map(|en| en.rel_path.clone())
            .unwrap_or_else(|| e.file_id.clone());
        let title = entry
            .map(|en| en.title.clone())
            .unwrap_or_else(|| "—".to_string());
        out_events.push(json!({
            "at": e.at,
            "file_id": e.file_id,
            "action": e.action,
            "detail": e.detail,
            "rel_path": rel_path,
            "title": title,
            "lane": lid,
            "lane_label": ll,
        }));
        if out_events.len() >= lim {
            break;
        }
    }

    let mut dormant_rows: Vec<(i64, &Entry)> = all
        .iter()
        .filter(|e| matches!(e.meta.status, Status::Active | Status::Draft))
        .map(|e| (index::age_days(&e.meta.updated), e))
        .filter(|(days, _)| *days >= 30)
        .collect();
    dormant_rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.rel_path.cmp(&b.1.rel_path)));
    let dormant: Vec<Value> = dormant_rows
        .into_iter()
        .take(30)
        .map(|(days, e)| {
            json!({
                "id": e.meta.id,
                "rel_path": e.rel_path,
                "title": e.title,
                "updated": e.meta.updated,
                "days_idle": days,
                "refs": e.refs,
                "status": e.meta.status.as_str(),
            })
        })
        .collect();

    Ok(json!({
        "events": out_events,
        "lanes": lanes_json,
        "action_counts": action_counts,
        "dormant": dormant,
    }))
}

#[tauri::command]
fn timeline_events(
    state: State<AppState>,
    limit: Option<usize>,
    action: Option<String>,
    lane: Option<String>,
) -> CmdResult<Value> {
    timeline_events_impl(&state.project()?, limit, action, lane)
}

const PER_NODE_FANOUT: usize = 40;

fn normalize_graph_node_key(s: &str) -> String {
    s.strip_prefix("file:")
        .map(str::to_string)
        .unwrap_or_else(|| s.to_string())
}

fn short_label(title: &str) -> String {
    let mut chars = title.chars();
    let head: String = chars.by_ref().take(18).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else if head.is_empty() {
        "—".to_string()
    } else {
        head
    }
}

fn build_local_graph_value(
    center_id: &str,
    all: &[Entry],
    raw_edges: &[GraphEdge],
    hops: usize,
    max_nodes: usize,
    include_synonyms: bool,
) -> Value {
    let by_id: HashMap<String, &Entry> = all.iter().map(|e| (e.meta.id.clone(), e)).collect();

    let mut linked_file_ids: HashSet<String> = HashSet::new();
    for e in raw_edges {
        if e.kind == "mention" || e.kind == "supersede" {
            linked_file_ids.insert(normalize_graph_node_key(&e.src));
            linked_file_ids.insert(normalize_graph_node_key(&e.dst));
        }
    }

    let kept_edges: Vec<&GraphEdge> = raw_edges
        .iter()
        .filter(|e| include_synonyms || e.kind != "synonym")
        .collect();

    let mut adj: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    for e in &kept_edges {
        let s = normalize_graph_node_key(&e.src);
        let d = normalize_graph_node_key(&e.dst);
        if s == d {
            continue;
        }
        adj.entry(s.clone())
            .or_default()
            .push((d.clone(), e.weight));
        adj.entry(d)
            .or_default()
            .push((s, e.weight));
    }

    let mut node_hop: HashMap<String, usize> = HashMap::new();
    node_hop.insert(center_id.to_string(), 0);
    let mut frontier: Vec<String> = vec![center_id.to_string()];
    for hop in 1..=hops.clamp(1, 2) {
        if node_hop.len() >= max_nodes || frontier.is_empty() {
            break;
        }
        let mut next_frontier: Vec<String> = Vec::new();
        for cur in &frontier {
            let mut nbrs = adj.get(cur).cloned().unwrap_or_default();
            nbrs.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut seen_nbr: HashSet<String> = HashSet::new();
            nbrs.retain(|(id, _)| seen_nbr.insert(id.clone()));
            nbrs.truncate(PER_NODE_FANOUT);
            for (nb, _) in nbrs {
                if node_hop.contains_key(&nb) {
                    continue;
                }
                if node_hop.len() >= max_nodes {
                    break;
                }
                node_hop.insert(nb.clone(), hop);
                next_frontier.push(nb);
            }
            if node_hop.len() >= max_nodes {
                break;
            }
        }
        frontier = next_frontier;
    }

    let mut node_rows: Vec<(usize, String, String, Value)> = Vec::with_capacity(node_hop.len());
    for (nid, hop) in &node_hop {
        let (title, rel_path, kind, status, group, is_orphan) = if let Some(tag) = nid.strip_prefix("tag:") {
            (
                format!("#{tag}"),
                String::new(),
                "tag".to_string(),
                String::new(),
                "tag".to_string(),
                false,
            )
        } else if let Some(e) = by_id.get(nid.as_str()) {
            (
                e.title.clone(),
                e.rel_path.clone(),
                e.meta.kind_key().to_string(),
                e.meta.status.as_str().to_string(),
                if *hop == 0 { "center" } else { "file" }.to_string(),
                e.refs == 0 && !linked_file_ids.contains(nid.as_str()),
            )
        } else {
            (
                nid.clone(),
                String::new(),
                "file".to_string(),
                String::new(),
                if *hop == 0 { "center" } else { "file" }.to_string(),
                false,
            )
        };
        let label = short_label(&title);
        node_rows.push((
            *hop,
            label.clone(),
            nid.clone(),
            json!({
                "id": nid,
                "title": title,
                "label": label,
                "rel_path": rel_path,
                "kind": kind,
                "status": status,
                "group": group,
                "is_orphan": is_orphan,
                "hop": hop,
            }),
        ));
    }
    node_rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let nodes: Vec<Value> = node_rows.into_iter().map(|(_, _, _, v)| v).collect();

    let mut edge_map: BTreeMap<(String, String, String), f64> = BTreeMap::new();
    for e in &kept_edges {
        let s = normalize_graph_node_key(&e.src);
        let d = normalize_graph_node_key(&e.dst);
        if !node_hop.contains_key(&s) || !node_hop.contains_key(&d) {
            continue;
        }
        edge_map
            .entry((s, d, e.kind.clone()))
            .and_modify(|w| *w = w.max(e.weight))
            .or_insert(e.weight);
    }
    let edges: Vec<Value> = edge_map
        .into_iter()
        .map(|((src, dst, kind), weight)| {
            json!({ "src": src, "dst": dst, "kind": kind, "weight": weight })
        })
        .collect();

    let mut orphan_all: Vec<&Entry> = all
        .iter()
        .filter(|e| {
            !matches!(e.meta.status, Status::Archived | Status::Trashed)
                && e.refs == 0
                && !linked_file_ids.contains(&e.meta.id)
        })
        .collect();
    orphan_all.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let total_orphans = orphan_all.len();
    let orphan_files: Vec<Value> = orphan_all
        .into_iter()
        .take(40)
        .map(|e| {
            json!({
                "id": e.meta.id,
                "rel_path": e.rel_path,
                "title": e.title,
                "status": e.meta.status.as_str(),
                "updated": e.meta.updated,
            })
        })
        .collect();

    json!({
        "center": center_id,
        "nodes": nodes,
        "edges": edges,
        "orphan_files": orphan_files,
        "orphan_count": total_orphans,
        "stats": {
            "total_nodes": all.len(),
            "shown_nodes": nodes.len(),
            "shown_edges": edges.len(),
            "orphan_count": total_orphans,
        },
    })
}

fn local_graph_impl(
    p: &Project,
    id: String,
    hops: Option<usize>,
    max_nodes: Option<usize>,
    include_synonyms: Option<bool>,
) -> CmdResult<Value> {
    let idx = p.index().map_err(err)?;
    let center = resolve(&idx, &id)?;
    let all = idx.all().map_err(err)?;
    let edges = idx.edges().map_err(err)?;
    Ok(build_local_graph_value(
        &center.meta.id,
        &all,
        &edges,
        hops.unwrap_or(1).clamp(1, 2),
        max_nodes.unwrap_or(60).clamp(4, 200),
        include_synonyms.unwrap_or(false),
    ))
}

#[tauri::command]
fn local_graph(
    state: State<AppState>,
    id: String,
    hops: Option<usize>,
    max_nodes: Option<usize>,
    include_synonyms: Option<bool>,
) -> CmdResult<Value> {
    local_graph_impl(&state.project()?, id, hops, max_nodes, include_synonyms)
}

pub fn run() {
    // 命令行安装/修复文件关联：quillbox.exe --register-md [--set-default] [--picker-sample <md>]
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--register-md") {
        let exe = std::env::current_exe().unwrap_or_default();
        let set_default = args.iter().any(|a| a == "--set-default");
        let picker = args
            .windows(2)
            .find(|w| w[0] == "--picker-sample")
            .map(|w| PathBuf::from(&w[1]));
        let res = quillbox_core::shell_assoc::register_markdown(&exe, set_default, picker.as_deref());
        if let Some(dir) = exe.parent() {
            let txt = match &res {
                Ok(r) => serde_json::to_string_pretty(r).unwrap_or_default(),
                Err(e) => format!("ERR: {e}"),
            };
            let _ = std::fs::write(dir.join("register-md.log"), txt);
        }
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(on_second_instance))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState::default())
        .manage(Hotkey::default())
        .setup(|app| {
            match startup_target() {
                Some(Target::Project(root, rel)) => {
                    if let Ok(p) = Project::open(&root) {
                        app.state::<AppState>().set(Some(p))?;
                    }
                    if let Some(rel) = rel {
                        if let Ok(mut slot) = app.state::<AppState>().initial_file.lock() {
                            *slot = Some(rel);
                        }
                    }
                }
                Some(Target::Standalone(path)) => {
                    if let Ok(mut slot) = app.state::<AppState>().standalone_file.lock() {
                        *slot = Some(path);
                    }
                }
                None => {}
            }
            let handle = app.handle().clone();
            let candidates: [(&str, Modifiers, Code); 3] = [
                ("Ctrl+Shift+Space", Modifiers::CONTROL | Modifiers::SHIFT, Code::Space),
                ("Ctrl+Alt+Q", Modifiers::CONTROL | Modifiers::ALT, Code::KeyQ),
                ("Alt+Shift+Q", Modifiers::ALT | Modifiers::SHIFT, Code::KeyQ),
            ];
            for (label, mods, code) in candidates {
                let h = handle.clone();
                let res = app.global_shortcut().on_shortcut(
                    Shortcut::new(Some(mods), code),
                    move |_app, _shortcut, _event| {
                        if let Some(w) = h.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.unminimize();
                            let _ = w.set_focus();
                        }
                    },
                );
                if res.is_ok() {
                    if let Ok(mut slot) = app.state::<Hotkey>().0.lock() {
                        *slot = label.to_string();
                    }
                    break;
                }
            }

            // 托盘常驻 + 关闭主窗口时收起到托盘（点 X 不退出，托盘菜单「退出」才退出）
            tray::setup(app)?;
            tray::spawn_monitor(app.handle().clone());
            if let Some(win) = app.get_webview_window("main") {
                let w = win.clone();
                win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            hotkey,
            take_initial_file,
            project_state,
            open_project,
            init_project,
            pick_folder,
            sync,
            files,
            read_file,
            write_file,
            take_standalone_doc,
            save_standalone_doc,
            close_standalone,
            set_status,
            events,
            links,
            proposals,
            proposal_decide,
            strays,
            adopt_strays,
            tick,
            gc_run,
            archive_file,
            trash_list,
            trash_file,
            trash_restore,
            trash_purge,
            guard_report,
            cache_clean,
            status_overview,
            recall_search,
            context_compile,
            compile_logs,
            doctor_run,
            rule_matrix,
            hook_audit_run,
            hook_test_run,
            review_queue,
            review_release,
            disk_ledger,
            disk_propose_cleanup,
            disk_env_batches,
            disk_restore_env,
            propose_action,
            proposal_detail,
            proposal_snoozed,
            proposal_snooze,
            proposal_merge,
            timeline_events,
            local_graph,
        ])
        .run(tauri::generate_context!())
        .expect("Quillbox 启动失败");
}

#[cfg(test)]
mod wave2_tests {
    use super::*;
    use quillbox_core::model::Proposal;
    use quillbox_core::Kind;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime};

    struct TempRoot(PathBuf);

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_project(tag: &str) -> (TempRoot, Project) {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "qb-w2-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let guard = TempRoot(root.clone());
        let p = Project::init(&root).unwrap();
        p.sync().unwrap();
        (guard, p)
    }

    fn add_doc(p: &Project, name: &str, kind: Kind, source: &str, title: &str, body: &str) -> Entry {
        let mut meta = p.new_meta(kind, source, "wave2-test");
        meta.status = Status::Active;
        let dir = p.layout.dir(kind.dir());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        meta_io::save(&path, &meta, &format!("# {title}\n\n{body}\n")).unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        idx.by_path(&p.rel(&path)).unwrap().unwrap()
    }

    fn update_entry_meta(p: &Project, id: &str, f: impl FnOnce(&mut quillbox_core::Meta)) -> Entry {
        let idx = p.index().unwrap();
        let e = idx.get(id).unwrap().unwrap();
        let path = p.abs(&e.rel_path);
        let mut meta = meta_io::load(&path).unwrap().meta;
        f(&mut meta);
        meta_io::update_meta(&path, &meta).unwrap();
        p.sync().unwrap();
        p.index().unwrap().get(&meta.id).unwrap().unwrap()
    }

    fn set_mtime(path: &Path, t: SystemTime) {
        let times = fs::FileTimes::new().set_accessed(t).set_modified(t);
        let md = fs::symlink_metadata(path).unwrap();
        if md.is_dir() {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                fs::OpenOptions::new()
                    .access_mode(0x0100)
                    .custom_flags(0x0200_0000)
                    .open(path)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            }
            #[cfg(not(windows))]
            {
                fs::File::open(path).unwrap().set_times(times).unwrap();
            }
        } else if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
            let _ = f.set_times(times);
        }
    }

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

    fn make_entry(id: &str, title: &str, status: Status, refs: u32) -> Entry {
        Entry {
            meta: quillbox_core::Meta {
                id: id.to_string(),
                status,
                tags: Vec::new(),
                ..Default::default()
            },
            rel_path: format!(".quillbox/docs/{title}.md"),
            size: 100,
            title: title.to_string(),
            summary: String::new(),
            refs,
            days_left: None,
        }
    }

    fn make_edge(src: &str, dst: &str, kind: &str, weight: f64) -> GraphEdge {
        GraphEdge {
            src: src.to_string(),
            dst: dst.to_string(),
            kind: kind.to_string(),
            weight,
            source_counts: "{}".to_string(),
        }
    }

    #[test]
    fn wave2_time_snooze_and_as_of_pure_helpers() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        let leap = "2024-02-29T12:34:56Z";
        let leap_ts = parse_rfc3339_unix(leap).unwrap();
        assert_eq!(format_rfc3339_utc(leap_ts), leap);
        assert_eq!(
            parse_rfc3339_unix("2024-02-29T20:34:56+08:00").unwrap(),
            leap_ts
        );
        assert_eq!(
            parse_rfc3339_unix("2024-02-29T04:34:56-08:00").unwrap(),
            leap_ts
        );
        assert_eq!(
            parse_rfc3339_unix("2024-02-29T12:34:56.789Z").unwrap(),
            leap_ts
        );
        assert!(parse_rfc3339_unix("not a date").is_none());
        assert!(parse_rfc3339_unix("2027-99-99T99:99:99Z").is_none());
        assert!(parse_rfc3339_unix("").is_none());
        assert_eq!(normalize_as_of("2027-01-01"), "2027-01-01T23:59:59Z");
        assert_eq!(
            normalize_as_of(" 2027-01-01T01:02:03Z "),
            "2027-01-01T01:02:03Z"
        );

        let now = parse_rfc3339_unix("2027-01-01T00:00:00Z").unwrap();
        let mut map = BTreeMap::new();
        snooze_map_update(&mut map, &["a".into(), "b".into()], 2, now);
        assert_eq!(map.get("a").map(String::as_str), Some("2027-01-01T02:00:00Z"));
        assert_eq!(map.get("b").map(String::as_str), Some("2027-01-01T02:00:00Z"));

        snooze_map_update(&mut map, &["b".into()], 24, now);
        assert_eq!(map.get("b").map(String::as_str), Some("2027-01-02T00:00:00Z"));

        // hours <= 0 解除休眠
        snooze_map_update(&mut map, &["a".into()], 0, now);
        assert!(!map.contains_key("a"));
        assert!(map.contains_key("b"));

        // prune 清除过期与无法解析的项，保留未来项
        map.insert("expired".into(), "2026-12-31T23:59:59Z".into());
        map.insert("garbage".into(), "not-a-time".into());
        prune_snoozes_at(&mut map, now);
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("b"));
    }

    #[test]
    fn wave2_status_overview_doctor_hooks_and_review_queue() {
        let (_g, p) = temp_project("overview");
        let d1 = add_doc(&p, "a.md", Kind::Doc, "agent", "普通文档甲", "普通正文内容，没有特殊标记。");
        let d2 = add_doc(&p, "b.md", Kind::Doc, "agent", "隔离文档乙", "外部资料正文内容待核对。");
        update_entry_meta(&p, &d2.meta.id, |m| {
            m.quarantine = true;
            m.never_inject = true;
        });
        let pr = propose_action_impl(&p, "cache_clean".into(), None, None).unwrap();
        assert_eq!(pr["proposal"]["status"], "pending");

        let ov = status_overview_impl(&p, "Ctrl+Shift+Space".into()).unwrap();
        assert_eq!(ov["root"], p.root.to_string_lossy().to_string());
        assert_eq!(ov["doc_count"], 2);
        assert_eq!(ov["status_counts"]["active"], 2);
        assert_eq!(ov["pending_proposals"], 1);
        assert_eq!(ov["quarantine_count"], 1);
        assert_eq!(ov["never_inject_count"], 1);
        assert!(ov["index_bytes"].as_u64().unwrap() > 0);
        assert!(ov["docs_bytes"].as_u64().unwrap() > 0);
        assert_eq!(ov["manifest_ok"], true);
        assert_eq!(ov["hotkey"], "Ctrl+Shift+Space");
        assert_eq!(ov["quillbox_version"], env!("CARGO_PKG_VERSION"));
        assert!(ov["mcp_profiles"]["core"].is_object());
        assert!(ov["mcp_profiles"]["readonly"].is_object());
        assert!(ov["mcp_profiles"]["full"].is_object());
        assert!(ov["mcp_annotations_complete"].is_boolean());
        assert!(ov["disk_free_pct"].is_number());
        assert!(ov["disk_level"].is_string());
        assert!(ov["managed_bytes"].is_number());
        assert!(ov["reclaimable_bytes"].is_number());

        let rq = review_queue_impl(&p, Some("quarantine".into())).unwrap();
        assert_eq!(rq["counts"]["quarantine"], 1);
        assert_eq!(rq["items"].as_array().unwrap().len(), 1);
        assert_eq!(rq["items"][0]["id"], d2.meta.id);

        let doc = doctor_run_impl(&p, Some("mcp".into())).unwrap();
        assert!(doc["checks"].is_array());
        assert!(doc["mcp_self"]["profiles"]["core"]["tool_count"].is_number());
        assert!(doc["mcp_self"]["profiles"]["full"].is_object());

        assert!(rule_matrix_impl(&p).unwrap().is_object());
        assert!(disk_ledger_impl(&p).unwrap()["level"].is_string());

        let ha = hook_audit_run_impl(&p, Some(false), None).unwrap();
        assert_eq!(ha["executed_samples"], false);
        assert!(ha["groups"].is_array());

        let ht = hook_test_run_impl(
            "exit 0".into(),
            None,
            None,
            None,
            None,
            Some(100),
            Some(false),
        )
        .unwrap();
        assert_eq!(ht["event"], "PreToolUse");
        assert_eq!(ht["executed"], false);
        assert!(ht["runs"].is_array());

        let _ = d1;
    }

    #[test]
    fn wave2_recall_search_explain_filters_and_never_inject() {
        let (_g, p) = temp_project("recall");
        let mut ma = p.new_meta(Kind::Doc, "agent", "wave2-test");
        ma.status = Status::Active;
        ma.tags = vec!["缓存".into()];
        ma.provenance = "human".into();
        let pa = p.layout.docs().join("caching-guide.md");
        meta_io::save(&pa, &ma, "# 缓存雪崩防护指南\n\n紫罗兰令牌轮换策略详解：令牌过期与随机抖动、互斥重建。\n").unwrap();
        let nb = add_doc(&p, "deploy-notes.md", Kind::Doc, "agent", "部署记录", "常规发布部署步骤说明。");
        let mut mc = p.new_meta(Kind::Doc, "agent", "wave2-test");
        mc.status = Status::Active;
        mc.never_inject = true;
        let pc = p.layout.docs().join("secret-note.md");
        meta_io::save(&pc, &mc, "# 秘密笔记\n\n紫罗兰令牌轮换内部暗号，永不注入。\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let ea = idx.by_path(".quillbox/docs/caching-guide.md").unwrap().unwrap();
        let ec = idx.by_path(".quillbox/docs/secret-note.md").unwrap().unwrap();

        let out = recall_search_impl(
            &p,
            "紫罗兰令牌轮换".into(),
            None,
            None,
            None,
            None,
            Some(true),
            None,
        )
        .unwrap();
        assert_eq!(out["found"], true);
        assert!(out["filtered_never_inject"].as_u64().unwrap() >= 1);
        let hits = out["hits"].as_array().unwrap();
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|h| h["file_id"] != ec.meta.id));

        let ha = hits
            .iter()
            .find(|h| h["file_id"] == ea.meta.id)
            .expect("应召回文档 A");
        for key in [
            "tags",
            "updated",
            "refs",
            "size",
            "quarantine",
            "provenance",
            "summary",
            "why_ranked",
            "route_names",
            "explain",
        ] {
            assert!(ha.get(key).is_some(), "hit 缺少字段 {key}");
        }
        assert!(ha["tags"].as_array().unwrap().contains(&json!("缓存")));
        assert_eq!(ha["provenance"], "human");
        assert!(ha["explain"].is_object());
        assert!(!ha["route_names"].as_array().unwrap().is_empty());
        let why = ha["why_ranked"].as_str().unwrap();
        assert!(why.contains("命中") || why.contains("按相关度"), "why_ranked 非预期：{why}");

        for key in [
            "score",
            "tier",
            "margin",
            "concentration",
            "coverage",
            "low",
            "abstain",
            "reasons",
        ] {
            assert!(out["confidence"].get(key).is_some(), "confidence 缺少 {key}");
        }
        assert!(out["timing_ms"].is_number());
        assert!(out["timing_us"]["t_total_us"].is_number());
        assert!(out["tried_queries"].is_array());
        assert!(out["note"].is_string());

        // kind 过滤与 limit 截断
        let only_script = recall_search_impl(
            &p,
            "紫罗兰令牌轮换".into(),
            Some(1),
            Some("script".into()),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(only_script["found"], false);

        // as_of YYYY-MM-DD 规范化 + 历史可见性过滤
        let past = recall_search_impl(
            &p,
            "紫罗兰令牌轮换".into(),
            None,
            None,
            None,
            Some("2020-01-01".into()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(past["found"], false);
        assert_eq!(past["hits"].as_array().unwrap().len(), 0);

        // 默认排除 superseded，显式 include_superseded=true 可见
        update_entry_meta(&p, &ea.meta.id, |m| {
            m.status = Status::Superseded;
        });
        let default_sup = recall_search_impl(
            &p,
            "紫罗兰令牌轮换".into(),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(default_sup["hits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["file_id"] != ea.meta.id));
        let with_sup = recall_search_impl(
            &p,
            "紫罗兰令牌轮换".into(),
            None,
            None,
            None,
            None,
            None,
            Some(true),
        )
        .unwrap();
        assert!(with_sup["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["file_id"] == ea.meta.id));
        assert_ne!(nb.meta.id, ea.meta.id);
    }

    #[test]
    fn wave2_context_compile_and_logs_shape() {
        let (_g, p) = temp_project("ctx");
        add_doc(
            &p,
            "stardust.md",
            Kind::Doc,
            "agent",
            "星尘索引压缩算法",
            "星尘索引压缩算法使用字典编码与前缀压缩来降低倒排索引体积，适合冷数据归档。",
        );
        let pack = context_compile_impl(&p, "星尘索引压缩算法".into(), Some(1200), Some(5)).unwrap();
        for key in [
            "query",
            "budget",
            "tokens_used",
            "truncated",
            "items",
            "excluded",
            "text",
            "dropped",
            "timing",
            "log_path",
        ] {
            assert!(pack.get(key).is_some(), "ContextPack JSON 缺少 {key}");
        }
        assert_eq!(pack["budget"], 1200);
        let logs = compile_logs_impl(&p, Some(10)).unwrap();
        assert!(logs["logs"].is_array());
    }

    #[test]
    fn wave2_proposal_detail_tamper_broken_preview_and_merge() {
        let (_g, p) = temp_project("prop");
        let created = propose_action_impl(
            &p,
            "trash_purge".into(),
            Some(json!({ "days": 30 })),
            Some("测试高危提案".into()),
        )
        .unwrap();
        let id = created["proposal"]["id"].as_str().unwrap().to_string();
        assert!(created["proposal"]["args_sha256"].is_string());

        let detail = proposal_detail_impl(&p, id.clone()).unwrap();
        assert_eq!(detail["args_integrity_ok"], true);
        assert_eq!(detail["risk_level"], "high");
        assert_eq!(detail["proposal"]["id"], id);
        assert!(detail["preview"].is_object());
        assert!(detail["preview_full"]["kind"].is_string());
        assert!(detail["preview_full"]["summary"].is_string());
        assert!(detail["preview_full"]["risk_level"].is_string());
        assert!(detail["preflight_ok"].is_boolean() || detail["preflight_ok"].is_null());
        let readiness = detail["readiness"].as_array().unwrap();
        assert_eq!(readiness.len(), 4);
        for item in readiness {
            assert!(item["label"].is_string());
            assert!(item["detail"].is_string());
            let st = item["status"].as_str().unwrap();
            assert!(matches!(st, "pass" | "warn" | "fail" | "unchecked"));
        }
        assert_eq!(readiness[0]["label"], "参数完整性");
        assert_eq!(readiness[0]["status"], "pass");
        assert_eq!(readiness[1]["label"], "风险等级");
        assert_eq!(readiness[1]["status"], "warn");

        // 篡改 args（保持 args_sha256 不变）→ args_integrity_ok=false，批准被核心拒绝，仍可拒绝提案
        let idx = p.index().unwrap();
        let mut pr = idx.proposal(&id).unwrap().unwrap();
        pr.args = r#"{"days":0}"#.to_string();
        idx.save_proposal(&pr).unwrap();
        idx.flush().unwrap();

        let tampered = proposal_detail_impl(&p, id.clone()).unwrap();
        assert_eq!(tampered["args_integrity_ok"], false);
        assert_eq!(tampered["readiness"][0]["status"], "fail");
        assert!(proposals::approve(&p, &idx, &id, "desktop").is_err());

        // 预演失败的破损提案：详情仍返回且可被拒绝/合并
        let broken_args = r#"{"paths":[]}"#.to_string();
        let broken = Proposal {
            id: "pr-broken1".into(),
            kind: "clean_dirs".into(),
            args_sha256: meta_io::content_hash(&broken_args),
            args: broken_args,
            reason: "测试破损提案".into(),
            status: "pending".into(),
            created_at: index::now(),
            decided_at: String::new(),
            decided_by: String::new(),
            result: String::new(),
        };
        idx.save_proposal(&broken).unwrap();
        idx.flush().unwrap();
        let bd = proposal_detail_impl(&p, "pr-broken1".into()).unwrap();
        assert_eq!(bd["proposal"]["id"], "pr-broken1");
        assert_eq!(bd["args_integrity_ok"], true);
        let b_readiness = bd["readiness"].as_array().unwrap();
        assert_eq!(b_readiness[2]["label"], "预演可执行性");
        assert_eq!(b_readiness[2]["status"], "fail");

        // 休眠持久化 + hours=0 解除
        let sn = proposal_snooze_impl(&p, vec![id.clone(), "pr-broken1".into()], Some(12)).unwrap();
        assert!(sn["snoozed"].get(&id).is_some());
        let on_disk = fs::read_to_string(p.layout.dir(layout::CACHE).join("proposal-snooze.json")).unwrap();
        assert!(!on_disk.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]));
        let loaded_sn = proposal_snoozed_impl(&p).unwrap();
        assert_eq!(loaded_sn["snoozed"].get(&id), sn["snoozed"].get(&id));
        let un_sn = proposal_snooze_impl(&p, vec![id.clone()], Some(0)).unwrap();
        assert!(un_sn["snoozed"].get(&id).is_none());
        assert!(un_sn["snoozed"].get("pr-broken1").is_some());

        // 合并：保留 id 不重复拒绝，pending 的 drop 被真实裁决为 rejected
        let keep = propose_action_impl(&p, "cache_clean".into(), None, None).unwrap();
        let keep_id = keep["proposal"]["id"].as_str().unwrap().to_string();
        let merged = proposal_merge_impl(
            &p,
            keep_id.clone(),
            vec![keep_id.clone(), id.clone(), "pr-broken1".into(), "pr-missing".into()],
        )
        .unwrap();
        assert_eq!(merged["keep_id"], keep_id);
        assert_eq!(merged["merged"].as_array().unwrap().len(), 2);
        assert_eq!(merged["skipped"].as_array().unwrap().len(), 2);
        let idx_after = p.index().unwrap();
        assert_eq!(idx_after.proposal(&id).unwrap().unwrap().status, "rejected");
        assert_eq!(idx_after.proposal(&id).unwrap().unwrap().decided_by, "desktop");
        assert_eq!(idx_after.proposal("pr-broken1").unwrap().unwrap().status, "rejected");
        assert_eq!(idx_after.proposal(&keep_id).unwrap().unwrap().status, "pending");
        assert!(proposal_merge_impl(&p, "pr-nope".into(), vec![]).is_err());
    }

    #[test]
    fn wave2_disk_propose_clean_batches_and_restore_flow() {
        let (_g, p) = temp_project("disk");
        let err = disk_propose_cleanup_impl(&p, vec![], None, None).unwrap_err();
        assert_eq!(err, "请至少选择一个待清理目录");

        let target = p.root.join("pkg/__pycache__");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("a.pyc"), b"0123456789abcdef").unwrap();
        backdate_dir(&target, 3 * 86_400);

        let proposed = disk_propose_cleanup_impl(
            &p,
            vec!["pkg/__pycache__".into()],
            Some(0.0),
            None,
        )
        .unwrap();
        assert_eq!(proposed["proposal"]["kind"], "clean_dirs");
        assert_eq!(proposed["proposal"]["status"], "pending");
        assert!(proposed["preview"].is_object());
        assert_eq!(proposed["preview"]["paths"], json!(["pkg/__pycache__"]));
        assert!(proposed["preview_summary"].is_string());
        assert!(target.exists(), "创建提案绝不执行清理");

        let pr_id = proposed["proposal"]["id"].as_str().unwrap().to_string();
        let idx = p.index().unwrap();
        proposals::approve(&p, &idx, &pr_id, "desktop").unwrap();
        assert!(!target.exists(), "批准后才移动到隔离批次");

        let batches = disk_env_batches_impl(&p).unwrap()["batches"]
            .as_array()
            .unwrap()
            .clone();
        assert!(!batches.is_empty());
        let batch = batches
            .iter()
            .find(|b| b["items_count"] == 1 && b["bytes"].as_u64().unwrap() > 0)
            .expect("应找到刚创建的隔离批次");
        let batch_id = batch["batch_id"].as_str().unwrap().to_string();
        assert!(batch_id.starts_with("env-"));

        // 再放入一个 manifest 损坏的 env- 目录与一个非 env- 目录，验证回退与过滤
        let broken_dir = p.layout.trash().join("env-broken");
        fs::create_dir_all(&broken_dir).unwrap();
        fs::write(broken_dir.join("manifest.json"), "{ not valid json").unwrap();
        let non_env = p.layout.trash().join("normal-trash-dir");
        fs::create_dir_all(&non_env).unwrap();
        let listed = disk_env_batches_impl(&p).unwrap()["batches"]
            .as_array()
            .unwrap()
            .clone();
        assert!(listed.iter().any(|b| b["batch_id"] == "env-broken" && b["items_count"] == 0));
        assert!(!listed.iter().any(|b| b["batch_id"] == "normal-trash-dir"));

        // dry run（yes=false）不恢复原目录；真实恢复（yes=true）恢复原文件
        let dry = disk_restore_env_impl(&p, batch_id.clone(), false).unwrap();
        assert_eq!(dry["dry_run"], true);
        assert!(!target.exists(), "dry run 不得写盘");
        let real = disk_restore_env_impl(&p, batch_id.clone(), true).unwrap();
        assert_eq!(real["restored_count"], 1);
        assert_eq!(fs::read(target.join("a.pyc")).unwrap(), b"0123456789abcdef");
        assert!(disk_restore_env_impl(&p, "bad/batch".into(), false).is_err());
    }

    #[test]
    fn wave2_review_release_updates_meta_index_and_logs_audit() {
        let (_g, p) = temp_project("release");
        let e = add_doc(&p, "external.md", Kind::Doc, "adopted", "外部资料", "来源待核对的外部内容。");
        update_entry_meta(&p, &e.meta.id, |m| {
            m.quarantine = true;
            m.never_inject = true;
            m.ttl_days = Some(5);
        });

        // clear_ttl=true 与 ttl_days=Some(30) 同时给出时，先 clear 再 set → 30 生效
        let r1 = review_release_impl(
            &p,
            e.rel_path.clone(),
            Some(true),
            Some(true),
            Some(true),
            Some(30),
            Some(true),
            Some(false),
        )
        .unwrap();
        assert!(!r1.meta.quarantine);
        assert!(!r1.meta.never_inject);
        assert_eq!(r1.meta.ttl_days, Some(30));
        assert!(!r1.meta.verified_at.is_empty());

        // kind=doc 默认 TTL 为 None，clear_ttl 后保持 None；never_inject 在 human_verify_source 后覆盖
        let prev_verified = r1.meta.verified_at.clone();
        let r2 = review_release_impl(
            &p,
            e.meta.id.clone(),
            Some(false),
            Some(false),
            Some(false),
            None,
            Some(true),
            Some(true),
        )
        .unwrap();
        assert_eq!(r2.meta.ttl_days, None);
        assert!(r2.meta.never_inject);
        assert_eq!(r2.meta.verified_at, prev_verified);

        let on_disk = meta_io::load(&p.abs(&r2.rel_path)).unwrap().meta;
        assert!(on_disk.never_inject);
        assert_eq!(on_disk.ttl_days, None);

        let tl = timeline_events_impl(&p, None, Some("human_verify".into()), None).unwrap();
        let evs = tl["events"].as_array().unwrap();
        assert!(evs.len() >= 2);
        for ev in evs {
            assert_eq!(ev["action"], "human_verify");
            assert_eq!(ev["rel_path"], r2.rel_path);
            assert_eq!(ev["lane"], "adopted");
            assert_eq!(ev["lane_label"], "收编导入");
        }
        // action_counts 统计未过滤窗口，仍包含其他动作（如 proposed）
        assert!(!tl["action_counts"].as_array().unwrap().is_empty());
    }

    #[test]
    fn wave2_timeline_lanes_dormant_and_filters() {
        let (_g, p) = temp_project("timeline");
        let a = add_doc(&p, "old-human.md", Kind::Doc, "human", "人工旧文档", "人工维护的设计说明正文。");
        let old_iso = format_rfc3339_utc(now_unix_secs() - 45 * 86_400);
        update_entry_meta(&p, &a.meta.id, |m| {
            m.updated = old_iso;
        });
        let idx = p.index().unwrap();
        let a_entry = idx.get(&a.meta.id).unwrap().unwrap();
        assert_eq!(index::age_days(&a_entry.meta.updated), 45);
        idx.log(&a.meta.id, "custom_human_act", "人工操作示例").unwrap();
        idx.log("*", "proposed", "系统级提案事件").unwrap();
        idx.flush().unwrap();

        let all = timeline_events_impl(&p, None, None, None).unwrap();
        let evs = all["events"].as_array().unwrap();
        let human_ev = evs
            .iter()
            .find(|e| e["action"] == "custom_human_act")
            .expect("应包含 human 来源文档事件");
        assert_eq!(human_ev["lane"], "human");
        assert_eq!(human_ev["lane_label"], "人工操作");
        assert_eq!(human_ev["rel_path"], a_entry.rel_path);
        assert_eq!(human_ev["title"], a_entry.title);

        let sys_ev = evs
            .iter()
            .find(|e| e["detail"] == "系统级提案事件")
            .expect("应包含 file_id=* 系统事件");
        assert_eq!(sys_ev["lane"], "system");
        assert_eq!(sys_ev["lane_label"], "治理 / 系统");
        assert_eq!(sys_ev["title"], "—");

        let lanes = all["lanes"].as_array().unwrap();
        assert!(lanes
            .iter()
            .any(|l| l["id"] == "system" && l["count"].as_u64().unwrap_or(0) >= 1));
        assert!(lanes.iter().any(|l| l["id"] == "human"));
        assert!(all["action_counts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["action"] == "proposed"));

        let sys_only = timeline_events_impl(&p, Some(500), None, Some("system".into())).unwrap();
        assert!(sys_only["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["lane"] == "system"));

        let dormant = all["dormant"].as_array().unwrap();
        assert_eq!(dormant.len(), 1);
        assert_eq!(dormant[0]["id"], a.meta.id);
        assert_eq!(dormant[0]["status"], "active");
        assert!(dormant[0]["days_idle"].as_i64().unwrap() >= 44);
    }

    #[test]
    fn wave2_local_graph_pure_fanout_synonyms_tags_and_orphan_cap() {
        let mut all = vec![make_entry("center", "中心节点", Status::Active, 2)];
        let mut edges = Vec::new();
        // 60 个权重递增的邻居：按权重降序展开只取前 PER_NODE_FANOUT(40) 个（n20..=n59）
        for i in 0..60 {
            let id = format!("n{i:02}");
            all.push(make_entry(&id, &format!("邻居{i}"), Status::Active, 1));
            edges.push(make_edge("file:center", &format!("file:{id}"), "mention", i as f64));
        }
        edges.push(make_edge("tag:rust", "tag:rust语言", "synonym", 0.9));

        let g1 = build_local_graph_value("center", &all, &edges, 1, 200, false);
        assert_eq!(g1["center"], "center");
        assert_eq!(g1["stats"]["shown_nodes"], 41);
        assert_eq!(g1["stats"]["total_nodes"], 61);
        let nodes = g1["nodes"].as_array().unwrap();
        assert_eq!(nodes[0]["id"], "center");
        assert_eq!(nodes[0]["group"], "center");
        assert_eq!(nodes[0]["hop"], 0);
        let ids: HashSet<&str> = nodes.iter().map(|n| n["id"].as_str().unwrap()).collect();
        assert!(ids.contains("n59") && ids.contains("n20"));
        assert!(!ids.contains("n19") && !ids.contains("n00"));

        // max_nodes 上限截断
        let capped = build_local_graph_value("center", &all, &edges, 2, 5, false);
        assert!(capped["nodes"].as_array().unwrap().len() <= 5);

        // tag 伪节点 + synonym 开关 + 边去重
        let tag_all = vec![
            make_entry("center", "中心节点", Status::Active, 2),
            make_entry("iso", "孤立文档", Status::Active, 0),
            make_entry("arch", "归档孤立", Status::Archived, 0),
        ];
        let tag_edges = vec![
            make_edge("file:center", "tag:rust", "tag", 1.0),
            make_edge("tag:rust", "tag:rust语言", "synonym", 0.8),
            make_edge("tag:rust", "tag:rust语言", "synonym", 0.6),
        ];
        let no_syn = build_local_graph_value("center", &tag_all, &tag_edges, 2, 60, false);
        let n_syn: Vec<&Value> = no_syn["nodes"].as_array().unwrap().iter().collect();
        assert!(n_syn.iter().any(|n| n["id"] == "tag:rust" && n["group"] == "tag" && n["title"] == "#rust" && n["is_orphan"] == false));
        assert!(!n_syn.iter().any(|n| n["id"] == "tag:rust语言"));
        assert!(!no_syn["edges"].as_array().unwrap().iter().any(|e| e["kind"] == "synonym"));

        let with_syn = build_local_graph_value("center", &tag_all, &tag_edges, 2, 60, true);
        assert!(with_syn["nodes"].as_array().unwrap().iter().any(|n| n["id"] == "tag:rust语言"));
        let syn_edges: Vec<&Value> = with_syn["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "synonym")
            .collect();
        assert_eq!(syn_edges.len(), 1, "重复 (src,dst,kind) 边应去重");
        assert_eq!(syn_edges[0]["weight"].as_f64().unwrap(), 0.8);

        // orphan_files 40 上限与 orphan_count 真实总数（Archived 不计入）
        let mut many_all = vec![make_entry("center", "中心节点", Status::Active, 2)];
        for i in 0..45 {
            many_all.push(make_entry(&format!("iso{i:02}"), &format!("孤立{i}"), Status::Active, 0));
        }
        many_all.push(make_entry("arch", "归档孤立", Status::Archived, 0));
        let many_edges = vec![make_edge("file:center", "tag:rust", "tag", 1.0)];
        let mg = build_local_graph_value("center", &many_all, &many_edges, 1, 200, false);
        assert_eq!(mg["orphan_files"].as_array().unwrap().len(), 40);
        assert_eq!(mg["stats"]["orphan_count"], 45);
        assert_eq!(mg["orphan_count"], 45);
    }

    #[test]
    fn wave2_local_graph_impl_real_project_resolves_rel_path() {
        let (_g, p) = temp_project("graph-real");
        let b = add_doc(&p, "target-b.md", Kind::Doc, "agent", "被引用文档乙", "乙的正文内容。");
        let mut ma = p.new_meta(Kind::Doc, "agent", "wave2-test");
        ma.status = Status::Active;
        ma.tags = vec!["Rust".into()];
        let pa = p.layout.docs().join("source-a.md");
        meta_io::save(&pa, &ma, "# 中心文档甲\n\n本文参考 .quillbox/docs/target-b.md 展开说明。\n").unwrap();
        p.sync().unwrap();
        let c = add_doc(&p, "orphan-c.md", Kind::Doc, "agent", "孤岛丙文档", "完全没有被引用过的独立正文。");

        let idx = p.index().unwrap();
        let ea = idx.by_path(".quillbox/docs/source-a.md").unwrap().unwrap();
        drop(idx);

        let g = local_graph_impl(&p, ea.rel_path.clone(), Some(1), None, Some(false)).unwrap();
        assert_eq!(g["center"], ea.meta.id);
        let nodes = g["nodes"].as_array().unwrap();
        assert!(nodes.iter().any(|n| n["id"] == b.meta.id && n["hop"] == 1 && n["group"] == "file"));
        assert!(nodes.iter().any(|n| n["id"] == ea.meta.id && n["group"] == "center"));
        let tag_nodes: Vec<&Value> = nodes.iter().filter(|n| n["kind"] == "tag").collect();
        assert!(!tag_nodes.is_empty());
        assert_eq!(tag_nodes[0]["group"], "tag");

        // 所有返回边的 src/dst 都能在 nodes[].id 中找到
        let node_ids: HashSet<&str> = nodes.iter().map(|n| n["id"].as_str().unwrap()).collect();
        for e in g["edges"].as_array().unwrap() {
            assert!(node_ids.contains(e["src"].as_str().unwrap()));
            assert!(node_ids.contains(e["dst"].as_str().unwrap()));
        }

        assert!(g["stats"]["orphan_count"].as_u64().unwrap() >= 1);
        assert!(g["orphan_files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["id"] == c.meta.id));
    }
}
