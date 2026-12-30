//! Quillbox 桌面端：把核心库的能力暴露给前端。
//!
//! 前端只做展示与交互，所有文件操作都走核心库，
//! 因此「只动 .quillbox/ 内文件、删除先进回收站、破坏性操作默认预演」
//! 这三条约束在 GUI 里同样成立。

mod tray;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

use quillbox_core::index::{Filter, Index};
use quillbox_core::meta_io::Style;
use quillbox_core::model::Event;
use quillbox_core::{adopt, guard, index, lifecycle, meta_io, scan, trash};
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
        ])
        .run(tauri::generate_context!())
        .expect("Quillbox 启动失败");
}
