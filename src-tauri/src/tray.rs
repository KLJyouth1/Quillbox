//! 系统托盘：常驻显示磁盘守卫摘要；关闭主窗口时最小化到托盘而不是退出。
//!
//! - 左键单击托盘 / 菜单「显示 Quillbox」→ 唤起主窗口；
//! - 菜单里的守卫摘要每 60 秒刷新一次（磁盘水位不产生文件事件，只能轮询）；
//! - 摘要优先当前打开的项目，其次是跨项目全局库。

use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use quillbox_core::guard;

use crate::AppState;

const TRAY_ID: &str = "quillbox-tray";
const REFRESH_SECS: u64 = 60;

pub struct TrayState {
    guard_item: MenuItem<tauri::Wry>,
}

pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示 Quillbox", true, None::<&str>)?;
    let guard_item = MenuItem::with_id(app, "guard", "磁盘守卫：读取中…", false, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "刷新守卫", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(app, &[&show, &guard_item, &sep, &refresh, &quit])?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(
            app.default_window_icon()
                .expect("缺少窗口图标")
                .clone(),
        )
        .tooltip("Quillbox")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "refresh" => update_guard(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;

    app.manage(TrayState { guard_item });
    Ok(())
}

/// 后台线程定期刷新守卫摘要。
pub fn spawn_monitor(handle: AppHandle) {
    std::thread::spawn(move || loop {
        update_guard(&handle);
        std::thread::sleep(Duration::from_secs(REFRESH_SECS));
    });
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn update_guard(app: &AppHandle) {
    let text = summary(app);
    if let Some(state) = app.try_state::<TrayState>() {
        let _ = state.guard_item.set_text(&text);
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(format!("Quillbox — {text}")));
    }
}

/// 守卫摘要：优先当前打开的项目，其次跨项目全局库。
pub fn summary(app: &AppHandle) -> String {
    let project = app
        .state::<AppState>()
        .project()
        .ok()
        .or_else(quillbox_core::global::open_if_exists);
    let Some(p) = project else {
        return "未打开项目".to_string();
    };
    match p.index().and_then(|idx| guard::report(&p, &idx)) {
        Ok(g) => format!(
            "磁盘剩余 {:.1}% · 可用 {} · 可回收 {}",
            g.free_pct,
            guard::human(g.disk_free),
            guard::human(g.reclaimable)
        ),
        Err(_) => "守卫读取失败".to_string(),
    }
}
