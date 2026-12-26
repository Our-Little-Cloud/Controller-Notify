//! Phase 2 commands for the settings page, plus the settings window itself.

use crate::placement::Corner;
use crate::popup;
use crate::store::Store;
use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

pub type StoreState = Mutex<Store>;

const SETTINGS: &str = "settings";

/// Creates the settings window, or shows and focuses the open one.
/// Call from an async task: building a window from a synchronous handler deadlocks on Windows.
pub fn open_settings(app: &AppHandle) {
    // A tray double click sends two events; without this the second one races the first
    // build, fails with WindowLabelAlreadyExists and never focuses the new window.
    static OPENING: Mutex<()> = Mutex::new(());
    let _opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = app.get_webview_window(SETTINGS) {
        if let Err(e) = w.unminimize().and_then(|_| w.show()).and_then(|_| w.set_focus()) {
            eprintln!("[settings] failed to focus window: {e:?}");
        }
        return;
    }
    // Matches `createSettingsWindow` in src/main/windowManager.js.
    let built = WebviewWindowBuilder::new(app, SETTINGS, WebviewUrl::App("settings/index.html".into()))
        .title("Controller Notify - Settings")
        .inner_size(700.0, 620.0)
        .decorations(false)
        .resizable(false)
        .center()
        .build();
    if let Err(e) = built {
        eprintln!("[settings] failed to build window: {e:?}");
    }
}

#[tauri::command]
pub fn get_settings(store: State<'_, StoreState>) -> Value {
    Value::Object(store.lock().unwrap_or_else(|e| e.into_inner()).settings.to_map())
}

#[tauri::command]
pub fn save_settings(store: State<'_, StoreState>, settings: Value) -> Result<Value, String> {
    let Value::Object(patch) = settings else {
        return Err("save_settings: settings must be an object".into());
    };
    // Electron echoes the incoming channelId, not the stored one.
    let channel_id = patch.get("channelId").cloned().unwrap_or(Value::Null);
    let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
    store.settings.merge(patch);
    store.save().map_err(|e| format!("save_settings: failed to save: {e}"))?;
    // shortcut: no channelUrl resolution, monitor restart or autostart toggle yet, unlike
    // Electron's save-settings; add them when the monitors and autostart are ported.
    Ok(json!({ "success": true, "channelId": channel_id }))
}

#[tauri::command]
pub fn close_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window(SETTINGS) {
        if let Err(e) = w.close() {
            eprintln!("[settings] failed to close window: {e:?}");
        }
    }
}

#[tauri::command]
pub fn minimize_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window(SETTINGS) {
        if let Err(e) = w.minimize() {
            eprintln!("[settings] failed to minimize window: {e:?}");
        }
    }
}

/// Opens an http(s) URL in the default browser. Refuses every other scheme.
#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let parsed = tauri::Url::parse(&url).map_err(|e| format!("open_external_url: invalid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        eprintln!("[shell] refused to open a {}: URL", parsed.scheme());
        return Err(format!("open_external_url: scheme {} is not allowed", parsed.scheme()));
    }
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = HSTRING::from(parsed.as_str());
    let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    // ShellExecuteW reports success as a value above 32.
    if result.0 as usize <= 32 {
        eprintln!("[shell] ShellExecuteW failed with code {}", result.0 as usize);
        return Err("open_external_url: the browser could not be opened".into());
    }
    Ok(())
}

/// The Lofi Girl test popup from Electron's `test-notification`, with `params` merged
/// over it and the store's theme and corner.
pub fn test_payload(app: &AppHandle, params: Option<Value>) -> (Value, Corner) {
    let store = app.state::<StoreState>();
    let (theme, corner) = {
        let s = &store.lock().unwrap_or_else(|e| e.into_inner()).settings;
        (s.theme.clone().unwrap_or_else(|| "pink".into()), Corner::parse(&s.popup_corner))
    };
    let mut payload = json!({
        "videoId": "0muHFBSiybw",
        "title": "lofi hip hop radio 📚 - beats to relax/study to",
        "channelTitle": "Lofi Girl",
        "thumbnail": "https://i.ytimg.com/vi/0muHFBSiybw/hqdefault.jpg",
        "theme": theme,
    });
    if let (Some(Value::Object(p)), Value::Object(base)) = (params, &mut payload) {
        base.extend(p);
    }
    (payload, corner)
}

#[tauri::command]
pub async fn test_notification(app: AppHandle, params: Option<Value>) -> Result<Value, String> {
    let (payload, corner) = test_payload(&app, params);
    popup::show(app, payload, corner).await;
    Ok(json!({ "success": true }))
}
