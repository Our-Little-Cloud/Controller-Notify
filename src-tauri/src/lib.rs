// shortcut: channels, youtube, football and http are wired into monitors in Phase 5; until then they are unused.
#[allow(dead_code)]
mod channels;
mod commands;
#[allow(dead_code)]
mod football;
#[allow(dead_code)]
mod http;
#[allow(dead_code)]
mod youtube;
mod fullscreen;
mod placement;
mod popup;
mod store;

use std::sync::Mutex;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent};

/// The Lofi Girl test popup, as in `src/main/main.js` `test-notification`.
fn test_popup(app: AppHandle, delay: Duration) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let (payload, corner) = commands::test_payload(&app, None);
        popup::show(app, payload, corner).await;
    });
}

fn spawn_open_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { commands::open_settings(&app) });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let now = MenuItem::with_id(app, "test", "Test popup", true, None::<&str>)?;
    let later = MenuItem::with_id(app, "test-10s", "Test popup in 10 s", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&settings, &PredefinedMenuItem::separator(app)?, &now, &later, &PredefinedMenuItem::separator(app)?, &quit])?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(include_bytes!("../../assets/tray-icon.png"))?)
        .tooltip("Controller Notify (Tauri prototype)")
        .menu(&menu)
        // As in Electron: left click or double click opens Settings, right click shows the menu.
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
            | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => spawn_open_settings(tray.app_handle()),
            _ => {}
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => spawn_open_settings(app),
            "test" => test_popup(app.clone(), Duration::ZERO),
            "test-10s" => test_popup(app.clone(), Duration::from_secs(10)),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    let app = tauri::Builder::default()
        .manage(popup::PopupState::default())
        .invoke_handler(tauri::generate_handler![
            popup::popup_ready,
            popup::close_popup,
            popup::click_popup,
            commands::get_settings,
            commands::save_settings,
            commands::close_settings,
            commands::minimize_settings,
            commands::open_external_url,
            commands::test_notification,
        ])
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage::<commands::StoreState>(Mutex::new(store::Store::load(&dir, &store::electron_config_paths())));
            build_tray(app.handle())?;
            eprintln!("[app] tray ready");
            // shortcut: RAM measurement hook (N popups 1.5 s apart); remove at cutover in Phase 8.
            if let Some(n) = std::env::var("CONTROLLER_NOTIFY_SMOKE").ok().and_then(|v| v.parse::<u64>().ok()) {
                for i in 0..n {
                    test_popup(app.handle().clone(), Duration::from_millis(1500 * (i + 1)));
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        // Startup only: without a context or tray there is no app to run.
        .expect("failed to build Controller Notify");
    app.run(|_app, event| {
        // Closing the last window must not quit a tray app; Quit passes an exit code.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}
