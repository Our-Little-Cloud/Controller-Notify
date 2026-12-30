//! The small panel over the taskbar number, with one row per device (docs/battery_plan.md, Phase 4).
//! One window per hover, destroyed afterwards, like the popups. `taskbar.rs` decides when and where.

use crate::battery::BatteryMonitor;
use crate::placement::Rect;
use crate::store::{lock, SharedStore};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

#[derive(Default)]
pub struct Dashboard {
    next_id: AtomicU64,
    /// The open window's label. Set before the window exists, so a close during the build counts.
    open: Mutex<Option<String>>,
}

/// What the page shows.
fn view(app: &AppHandle) -> Value {
    let theme = lock(app.state::<SharedStore>().inner()).settings.theme().to_string();
    json!({ "theme": theme, "devices": app.state::<Arc<BatteryMonitor>>().devices() })
}

/// Opens the panel at `rect`, in physical pixels, replacing an open one.
pub fn open(app: &AppHandle, rect: Rect, scale: f64) {
    close(app);
    let state = app.state::<Dashboard>();
    let label = format!("battery-{}", state.next_id.fetch_add(1, Ordering::Relaxed));
    *lock(&state.open) = Some(label.clone());
    let app = app.clone();
    // Async: building a window from a synchronous handler deadlocks on Windows.
    tauri::async_runtime::spawn(async move {
        let built = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("battery/index.html".into()))
            .title("Controller Notify battery")
            .inner_size(f64::from(rect.w) / scale, f64::from(rect.h) / scale)
            .position(f64::from(rect.x) / scale, f64::from(rect.y) / scale)
            .decorations(false)
            .transparent(true)
            .background_color(Color(0, 0, 0, 0))
            .no_redirection_bitmap(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .build();
        let window = match built {
            Ok(w) => w,
            Err(e) => {
                eprintln!("[battery] failed to build the dashboard: {e:?}");
                return;
            }
        };
        // The builder takes logical units; pin the exact physical rect.
        let placed = window
            .set_size(PhysicalSize::new(rect.w as u32, rect.h as u32))
            .and_then(|_| window.set_position(PhysicalPosition::new(rect.x, rect.y)));
        if let Err(e) = placed {
            eprintln!("[battery] failed to place the dashboard: {e:?}");
        }
        // The pointer may have left while the window was being built.
        if lock(&app.state::<Dashboard>().open).as_deref() != Some(label.as_str()) {
            destroy(&app, &label);
        }
    });
}

pub fn close(app: &AppHandle) {
    let label = lock(&app.state::<Dashboard>().open).take();
    if let Some(label) = label {
        destroy(app, &label);
    }
}

fn destroy(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        if let Err(e) = w.destroy() {
            eprintln!("[battery] failed to close the dashboard: {e:?}");
        }
    }
}

/// Sends new levels to the open panel.
pub fn update(app: &AppHandle) {
    let label = lock(&app.state::<Dashboard>().open).clone();
    if let Some(label) = label {
        if let Err(e) = app.emit_to(label.as_str(), "battery-update", view(app)) {
            eprintln!("[battery] failed to update the dashboard: {e:?}");
        }
    }
}

/// Called by the page once loaded, so it can't miss an early event.
#[tauri::command]
pub fn battery_ready(app: AppHandle) -> Value {
    view(&app)
}
