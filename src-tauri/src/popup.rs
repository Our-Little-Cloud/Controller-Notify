//! The corner popup: one window per notification, destroyed afterwards, and never
//! shown over a fullscreen app.

use crate::fullscreen;
use crate::placement::{choose_monitor, must_close, slide_coords, Corner, Decision, Monitor, Rect, Slide};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::window::Color;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 140.0;
const SLIDE_IN: Duration = Duration::from_millis(400);
const SLIDE_OUT: Duration = Duration::from_millis(300);
const FRAME: Duration = Duration::from_millis(16);
/// Keeps a popup that a game covers alive for at most this long.
const GUARD_EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct PopupState {
    next_id: AtomicU64,
    active: Mutex<Option<Active>>,
}

#[derive(Clone)]
struct Active {
    label: String,
    monitor: Rect,
    slide: Slide,
    payload: Value,
}

impl PopupState {
    fn active(&self) -> Option<Active> {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn is_active(&self, label: &str) -> bool {
        self.active().is_some_and(|a| a.label == label)
    }
    fn set(&self, a: Option<Active>) {
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = a;
    }
    /// Clears the active popup only if it is still `label`, so a newer popup survives.
    fn clear_if(&self, label: &str) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|a| a.label == label) {
            *guard = None;
        }
    }
}

fn monitors(app: &AppHandle) -> Vec<Monitor> {
    let primary = match app.primary_monitor() {
        Ok(m) => m.map(|m| *m.position()),
        Err(e) => {
            eprintln!("[popup] primary_monitor failed: {e:?}");
            None
        }
    };
    let all = app.available_monitors().unwrap_or_else(|e| {
        eprintln!("[popup] available_monitors failed: {e:?}");
        Vec::new()
    });
    all.iter()
        .map(|m| {
            let (p, s, wa) = (m.position(), m.size(), m.work_area());
            Monitor {
                full: Rect { x: p.x, y: p.y, w: s.width as i32, h: s.height as i32 },
                work: Rect {
                    x: wa.position.x,
                    y: wa.position.y,
                    w: wa.size.width as i32,
                    h: wa.size.height as i32,
                },
                scale: m.scale_factor(),
                primary: Some(*p) == primary,
            }
        })
        .collect()
}

/// Shows a popup for `payload`, replacing any open one. Call from an async task:
/// building a window from a synchronous handler deadlocks on Windows.
pub async fn show(app: AppHandle, payload: Value, corner: Corner) {
    let monitors = monitors(&app);
    let fs = fullscreen::probe();
    let index = match choose_monitor(&monitors, fs) {
        Decision::Show { monitor } => monitor,
        Decision::Drop => {
            eprintln!("[guard] popup dropped: {fs:?}");
            return;
        }
    };
    let m = monitors[index];
    let (w, h) = ((WIDTH * m.scale).round() as i32, (HEIGHT * m.scale).round() as i32);
    let slide = slide_coords(corner, m.work, w, h);

    let state = app.state::<PopupState>();
    if let Some(old) = state.active() {
        destroy(&app, &old.label);
    }
    let label = format!("popup-{}", state.next_id.fetch_add(1, Ordering::Relaxed));
    // Stored before the window exists, so `popup_ready` always finds its payload.
    state.set(Some(Active { label: label.clone(), monitor: m.full, slide, payload }));
    eprintln!("[popup] {label} on monitor at {},{} ({fs:?})", m.full.x, m.full.y);

    let built = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("popup/index.html".into()))
        .title("Controller Notify")
        .inner_size(WIDTH, HEIGHT)
        .position(slide.x as f64 / m.scale, slide.start_y as f64 / m.scale)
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
        // Created visible off-screen: hiding and re-showing transparent windows flashes white.
        .visible(true)
        .build();
    let window = match built {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[popup] failed to build {label}: {e:?}");
            state.clear_if(&label);
            return;
        }
    };
    // The builder takes logical units; pin the exact physical rect for this monitor.
    if let Err(e) = window
        .set_size(PhysicalSize::new(w as u32, h as u32))
        .and_then(|_| window.set_position(PhysicalPosition::new(slide.x, slide.start_y)))
    {
        eprintln!("[popup] failed to place {label}: {e:?}");
    }
    tauri::async_runtime::spawn(guard(app.clone(), label, m.full));
}

/// Closes the popup within `GUARD_EVERY` if a fullscreen app takes its monitor.
async fn guard(app: AppHandle, label: String, monitor: Rect) {
    loop {
        tokio::time::sleep(GUARD_EVERY).await;
        if !app.state::<PopupState>().is_active(&label) {
            return;
        }
        let fs = fullscreen::probe();
        if must_close(monitor, fs) {
            eprintln!("[guard] {label} closed: {fs:?}");
            destroy(&app, &label);
            return;
        }
    }
}

fn destroy(app: &AppHandle, label: &str) {
    app.state::<PopupState>().clear_if(label);
    if let Some(w) = app.get_webview_window(label) {
        if let Err(e) = w.destroy() {
            eprintln!("[popup] failed to destroy {label}: {e:?}");
        }
    }
}

/// Moves the window from `from` to `to` on the y axis. Stops early, returning false,
/// when the popup is no longer active or the window is gone.
async fn animate(app: &AppHandle, window: &WebviewWindow, x: i32, from: i32, to: i32, duration: Duration, ease: fn(f64) -> f64) -> bool {
    let start = Instant::now();
    loop {
        if !app.state::<PopupState>().is_active(window.label()) {
            return false;
        }
        let t = (start.elapsed().as_secs_f64() / duration.as_secs_f64()).min(1.0);
        let y = from + ((to - from) as f64 * ease(t)).round() as i32;
        if let Err(e) = window.set_position(PhysicalPosition::new(x, y)) {
            eprintln!("[popup] set_position failed: {e:?}");
            return false;
        }
        if t >= 1.0 {
            return true;
        }
        tokio::time::sleep(FRAME).await;
    }
}

fn ease_out_cubic(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_cubic(t: f64) -> f64 {
    t.powi(3)
}

async fn slide_out_and_destroy(app: AppHandle, window: WebviewWindow) {
    let label = window.label().to_string();
    let Some(a) = app.state::<PopupState>().active().filter(|a| a.label == label) else {
        return;
    };
    let from = match window.outer_position() {
        Ok(p) => p.y,
        Err(_) => a.slide.target_y,
    };
    animate(&app, &window, a.slide.x, from, a.slide.start_y, SLIDE_OUT, ease_in_cubic).await;
    destroy(&app, &label);
}

/// Called by the popup page once loaded. Returns its data and starts the slide-in.
#[tauri::command]
pub async fn popup_ready(app: AppHandle, window: WebviewWindow, state: State<'_, PopupState>) -> Result<Value, String> {
    let a = state
        .active()
        .filter(|a| a.label == window.label())
        .ok_or_else(|| format!("no active popup for {}", window.label()))?;
    // A game may have gone fullscreen while the page loaded.
    let fs = fullscreen::probe();
    if must_close(a.monitor, fs) {
        eprintln!("[guard] {} closed before sliding in: {fs:?}", a.label);
        destroy(&app, &a.label);
        return Err("fullscreen app in front".into());
    }
    let payload = a.payload.clone();
    tauri::async_runtime::spawn(async move {
        animate(&app, &window, a.slide.x, a.slide.start_y, a.slide.target_y, SLIDE_IN, ease_out_cubic).await;
    });
    Ok(payload)
}

#[tauri::command]
pub async fn close_popup(app: AppHandle, window: WebviewWindow) {
    slide_out_and_destroy(app, window).await;
}

/// Phase 1 only logs the click; Phase 6 opens the stream.
#[tauri::command]
pub async fn click_popup(app: AppHandle, window: WebviewWindow, video_id: Option<String>, kind: Option<String>) {
    eprintln!("[popup] clicked {} video={video_id:?} kind={kind:?}", window.label());
    slide_out_and_destroy(app, window).await;
}
