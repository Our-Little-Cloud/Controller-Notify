//! The corner popup: one window per notification, destroyed afterwards, and never
//! shown over a fullscreen app.

use crate::commands;
use crate::fullscreen;
use crate::media::{Music, Song};
use crate::placement::{choose_monitor, must_close, slide_coords, Corner, Decision, Monitor, Rect, Slide};
use crate::store::{lock, Settings, SharedStore};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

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
    /// The latest song that arrived while a stream or football popup was up.
    pending_music: Mutex<Option<(Song, Value)>>,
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
        lock(&self.active).clone()
    }
    fn is_active(&self, label: &str) -> bool {
        self.active().is_some_and(|a| a.label == label)
    }
    fn set(&self, a: Option<Active>) {
        *lock(&self.active) = a;
    }
    /// Clears the active popup only if it is still `label`, so a newer popup survives.
    fn clear_if(&self, label: &str) {
        let mut guard = lock(&self.active);
        if guard.as_ref().is_some_and(|a| a.label == label) {
            *guard = None;
        }
    }
}

/// Where a song popup goes, given the open popup's payload.
#[derive(Debug, PartialEq)]
enum Route {
    Show,
    /// A song popup is up: update it in place.
    Update,
    /// A stream or football popup is up: wait for it to close.
    Wait,
}

fn route(active: Option<&Value>) -> Route {
    match active {
        None => Route::Show,
        Some(p) if p["type"] == "music" => Route::Update,
        Some(_) => Route::Wait,
    }
}

/// The waiting song, only if it is still playing.
fn still_playing(pending: Option<(Song, Value)>, is_playing: impl Fn(&Song) -> bool) -> Option<(Song, Value)> {
    pending.filter(|(song, _)| is_playing(song))
}

/// Shows a song popup, unless a stream or football popup is up: then it waits, replacing an
/// older waiting song. A song popup already up shows the new song and restarts its timer.
pub async fn show_music(app: AppHandle, song: Song, payload: Value) {
    let payload = with_settings(&lock(app.state::<SharedStore>().inner()).settings, payload);
    let state = app.state::<PopupState>();
    let update = {
        let mut active = lock(&state.active);
        match route(active.as_ref().map(|a| &a.payload)) {
            Route::Wait => {
                *lock(&state.pending_music) = Some((song, payload));
                return;
            }
            Route::Update => active.as_mut().map(|a| {
                a.payload = payload.clone();
                a.label.clone()
            }),
            Route::Show => None,
        }
    };
    *lock(&state.pending_music) = None;
    match update {
        Some(label) => {
            if let Err(e) = app.emit_to(label.as_str(), "popup-update", payload) {
                eprintln!("[popup] failed to update {label}: {e:?}");
            }
        }
        None => show(app, payload).await,
    }
}

/// After a popup closes, shows the waiting song if it is still playing.
fn show_pending(app: &AppHandle) {
    let pending = lock(&app.state::<PopupState>().pending_music).take();
    let music = app.state::<Music>();
    if let Some((song, payload)) = still_playing(pending, |s| music.is_playing(s)) {
        tauri::async_runtime::spawn(show_music(app.clone(), song, payload));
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

/// Adds the store's display settings to `payload`, keeping any key it already has.
/// `controllerImage` is always set, so an empty one overrides the renderer's localStorage
/// fallback.
fn with_settings(s: &Settings, mut payload: Value) -> Value {
    if let Value::Object(m) = &mut payload {
        m.entry("autoHideDuration").or_insert(json!(s.auto_hide_duration));
        m.entry("controllerImage").or_insert(json!(s.controller_image));
        m.entry("theme").or_insert(json!(s.theme()));
        m.entry("buddyMotion").or_insert(json!(s.buddy_motion));
        if m.get("type").is_some_and(|t| t == "music") {
            m.entry("tint").or_insert(json!(s.music_tint));
            m.entry("buddy").or_insert(json!(s.music_buddy));
        }
    }
    payload
}

/// Shows a popup for `payload` (an `Event::Popup` payload), replacing any open one, unless
/// a fullscreen app is in the way. Call from an async task: building a window from a
/// synchronous handler deadlocks on Windows.
pub async fn show(app: AppHandle, payload: Value) {
    let (payload, corner) = {
        let store = lock(app.state::<SharedStore>().inner());
        (with_settings(&store.settings, payload), Corner::parse(&store.settings.popup_corner))
    };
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
            show_pending(&app);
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
    show_pending(&app);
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

/// Football, song and battery popups open their Settings tab; stream popups open the stream. Settings' History
/// calls it too, with a video id: only the active popup slides out, so its window is untouched.
#[tauri::command]
pub async fn click_popup(app: AppHandle, window: WebviewWindow, video_id: Option<String>, kind: Option<String>) {
    if kind.as_deref() == Some("football") || video_id.as_deref() == Some("football") {
        commands::open_settings(&app, Some("football"));
    } else if kind.as_deref() == Some("music") {
        commands::open_settings(&app, Some("music"));
    } else if kind.as_deref() == Some("battery") {
        commands::open_settings(&app, Some(crate::BATTERY_SETTINGS));
    } else if let Some(id) = video_id.as_deref().filter(|id| !id.is_empty() && *id != "live") {
        if let Err(e) = commands::open_stream(&app, id) {
            eprintln!("[popup] failed to open stream {id}: {e}");
        }
    } else if let Err(e) = commands::open_first_live(&app) {
        eprintln!("[popup] failed to open the live channel: {e}");
    }
    slide_out_and_destroy(app, window).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str) -> Song {
        Song { app_id: "Spotify.exe".into(), title: title.into(), artist: "A".into() }
    }

    #[test]
    fn a_song_never_replaces_a_stream_or_football_popup() {
        assert_eq!(route(None), Route::Show);
        assert_eq!(route(Some(&json!({ "type": "music" }))), Route::Update);
        assert_eq!(route(Some(&json!({ "type": "football" }))), Route::Wait);
        assert_eq!(route(Some(&json!({ "videoId": "abc" }))), Route::Wait);
    }

    #[test]
    fn the_waiting_song_shows_only_while_it_plays() {
        let playing = [song("Two")];
        let is_playing = |s: &Song| playing.contains(s);
        let kept = still_playing(Some((song("Two"), json!(2))), is_playing);
        assert_eq!(kept.map(|(_, p)| p), Some(json!(2)));
        assert_eq!(still_playing(Some((song("One"), json!(1))), is_playing), None, "stale");
        assert_eq!(still_playing(None, is_playing), None);
    }

    #[test]
    fn only_the_latest_waiting_song_is_kept() {
        let state = PopupState::default();
        for title in ["One", "Two"] {
            *lock(&state.pending_music) = Some((song(title), json!(title)));
        }
        assert_eq!(lock(&state.pending_music).take().map(|(s, _)| s.title), Some("Two".into()));
    }

    #[test]
    fn with_settings_fills_only_absent_keys() {
        let s = Settings { auto_hide_duration: 5000, controller_image: "pad.png".into(), ..Settings::default() };
        let filled = with_settings(&s, json!({ "title": "t" }));
        assert_eq!(filled, json!({ "title": "t", "autoHideDuration": 5000, "controllerImage": "pad.png", "theme": "pink", "buddyMotion": "windows" }));
        let song = with_settings(&Settings { music_tint: false, ..Settings::default() }, json!({ "type": "music" }));
        assert_eq!((&song["tint"], &song["buddy"]), (&json!(false), &json!(true)));
        let given = json!({ "autoHideDuration": 1, "controllerImage": "", "theme": "blue", "buddyMotion": "off" });
        assert_eq!(with_settings(&s, given.clone()), given);
    }
}
