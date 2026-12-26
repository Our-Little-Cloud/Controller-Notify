mod fullscreen;
mod placement;
mod popup;

use placement::Corner;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, RunEvent};

/// Reads `theme` and `popupCorner` from the Electron app's settings, read-only.
/// The file holds the API key, so never log its contents.
/// shortcut: Phase 1 only; Phase 2 replaces this with the imported store.
fn electron_settings() -> Option<Value> {
    let appdata = std::env::var_os("APPDATA")?;
    for dir in ["Controller Notify", "controller-notify"] {
        let path = std::path::Path::new(&appdata).join(dir).join("config.json");
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            Ok(v) => return Some(v),
            Err(e) => eprintln!("[settings] {} is not valid JSON: {e}", path.display()),
        }
    }
    None
}

/// The Lofi Girl test popup, as in `src/main/main.js` `test-notification`.
fn test_popup(app: AppHandle, delay: Duration) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let settings = electron_settings();
        let get = |key: &str| settings.as_ref().and_then(|s| s.get(key)).and_then(Value::as_str).map(str::to_owned);
        let payload = json!({
            "videoId": "0muHFBSiybw",
            "title": "lofi hip hop radio 📚 - beats to relax/study to",
            "channelTitle": "Lofi Girl",
            "thumbnail": "https://i.ytimg.com/vi/0muHFBSiybw/hqdefault.jpg",
            "theme": get("theme").unwrap_or_else(|| "pink".into()),
        });
        let corner = Corner::parse(get("popupCorner").as_deref().unwrap_or("bottom-right"));
        popup::show(app, payload, corner).await;
    });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let now = MenuItem::with_id(app, "test", "Test popup", true, None::<&str>)?;
    let later = MenuItem::with_id(app, "test-10s", "Test popup in 10 s", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&now, &later, &PredefinedMenuItem::separator(app)?, &quit])?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(include_bytes!("../../assets/tray-icon.png"))?)
        .tooltip("Controller Notify (Tauri prototype)")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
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
        .invoke_handler(tauri::generate_handler![popup::popup_ready, popup::close_popup, popup::click_popup])
        .setup(|app| {
            build_tray(app.handle())?;
            eprintln!("[app] tray ready");
            // shortcut: Phase 1 measurement hook (RAM after N popups); remove in Phase 2.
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
