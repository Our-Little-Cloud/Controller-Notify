mod battery;
mod channels;
mod commands;
mod dashboard;
mod events;
mod football;
mod fullscreen;
mod http;
mod live_monitor;
mod media;
mod placement;
mod popup;
mod store;
mod taskbar;
mod videos;
mod youtube;

use battery::BatteryMonitor;
use chrono::{Local, Utc};
use commands::{Football, Live, Videos};
use events::{Emit, Event};
use football::espn::Espn;
use football::monitor::FootballMonitor;
use live_monitor::{LiveMonitor, YouTube};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::{lock, SharedStore, Store};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, Wry};
use videos::VideoMonitor;
use tokio::time::MissedTickBehavior;

const TRAY: &str = "main";
/// The Battery section of Settings, for `open_settings`.
const BATTERY_SETTINGS: &str = "general#battery";
/// How often the scheduler ticks both monitors.
const TICK: Duration = Duration::from_secs(30);
const FLUSH_EVERY: Duration = Duration::from_millis(1500);
/// Passed by the startup entry, so a login start stays in the tray (bug 15).
const AUTOSTART_ARG: &str = "--autostart";

fn spawn_open_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { commands::open_settings(&app, None) });
}

fn spawn_open_tab(app: &AppHandle, tab: &'static str) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { commands::open_settings(&app, Some(tab)) });
}

/// Applies `launchAtStartup`, then deletes Electron's startup entry so the app never starts
/// twice. Runs on every launch, like Electron's `setLoginItemSettings`, so it is idempotent.
fn sync_autostart(app: &AppHandle) {
    let enabled = lock(app.state::<SharedStore>().inner()).settings.launch_at_startup;
    commands::apply_autostart(app, enabled);
    if cfg!(debug_assertions) {
        return;
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let deleted = std::process::Command::new("reg")
        .args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "electron.app.Controller Notify", "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match deleted {
        // A failure here is the normal "value not found".
        Ok(out) if out.status.success() => eprintln!("[autostart] removed Electron's startup entry"),
        Ok(_) => {}
        Err(e) => eprintln!("[autostart] failed to run reg: {e}"),
    }
}

/// Monitor events: popups go to the popup window, status to Settings and the tray.
fn emitter(app: AppHandle) -> Emit {
    Arc::new(move |event| {
        let (name, status) = match event {
            Event::Popup(payload) => {
                tauri::async_runtime::spawn(popup::show(app.clone(), payload));
                return;
            }
            Event::MusicPopup(song, payload) => {
                tauri::async_runtime::spawn(popup::show_music(app.clone(), song, payload));
                return;
            }
            Event::MusicTrack(track) => return commands::emit_to_settings(&app, "music-track", track),
            Event::LiveStatus(s) => ("live-status-updated", s),
            Event::FootballStatus(s) => ("football-status-updated", s),
            Event::NewVideos(v) => ("new-videos-updated", v),
            Event::Battery(devices) => {
                dashboard::update(&app);
                return set_battery_lines(&app, devices);
            }
        };
        commands::emit_to_settings(&app, name, status);
        // Off the monitor's call stack, so it never waits on a lock the monitor holds.
        let app = app.clone();
        tauri::async_runtime::spawn(async move { refresh_tray(&app) });
    })
}

/// One scheduler ticks the monitors, each in its own task so a long sweep never delays another;
/// each drops a tick that overlaps its running one. A flusher writes monitor changes to disk.
fn start_background(app: &AppHandle, store: SharedStore) {
    let live = app.state::<Live>().inner().clone();
    let football = app.state::<Football>().inner().clone();
    let videos = app.state::<Videos>().inner().clone();
    let battery = app.state::<Arc<BatteryMonitor>>().inner().clone();
    battery::watch(battery.clone());
    let flush_store = store.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(TICK);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut last = Utc::now();
        loop {
            interval.tick().await;
            // Wall clock, since the PC sleeping pauses the timer: give the network time to return.
            if (Utc::now() - last).to_std().unwrap_or_default() > TICK * 2 {
                eprintln!("[scheduler] resumed after a gap; waiting {}s", TICK.as_secs());
                tokio::time::sleep(TICK).await;
            }
            last = Utc::now();
            let live = live.clone();
            tauri::async_runtime::spawn(async move { live.tick(Utc::now()).await });
            let videos = videos.clone();
            tauri::async_runtime::spawn(async move { videos.tick(Utc::now()).await });
            let battery = battery.clone();
            tauri::async_runtime::spawn(async move { battery.tick(Utc::now()).await });
            if lock(&store).settings.football_enabled {
                let football = football.clone();
                tauri::async_runtime::spawn(async move { football.tick(Utc::now()).await });
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(FLUSH_EVERY).await;
            lock(&flush_store).flush();
        }
    });
}

/// Electron's `updateTrayTooltip`: live channels, else the live or next watched fixture,
/// else what is being watched.
fn tray_tooltip(live: &Value, football: Option<&Value>, channels: &[Value]) -> String {
    let name = |c: &Value| ["title", "handle"].iter().find_map(|k| c[*k].as_str().filter(|s| !s.is_empty())).unwrap_or("Streamer").to_string();
    let live_channels = live["liveChannels"].as_array().filter(|l| live["isLive"] == true && !l.is_empty());
    if let Some(list) = live_channels {
        let titles: Vec<String> = list.iter().map(name).collect();
        let more = if titles.len() > 2 { format!(" +{} more", titles.len() - 2) } else { String::new() };
        return format!("🎮 {}{more} is LIVE!", titles[..titles.len().min(2)].join(", "));
    }
    if let Some(fb) = football {
        let teams = |f: &Value| format!("{} vs {}", f["homeTeam"]["name"].as_str().unwrap_or(""), f["awayTeam"]["name"].as_str().unwrap_or(""));
        if let Some(m) = fb["liveWatched"].get(0) {
            let score = if m["score"]["home"].is_null() { String::new() } else { format!(" {}-{}", m["score"]["home"], m["score"]["away"]) };
            return format!("⚽ LIVE:{score} {}", teams(m));
        }
        let next = &fb["nextWatched"];
        if !next.is_null() {
            let kickoff = next["kickoffUtc"].as_str().and_then(football::dates::parse_time);
            let time = kickoff.map(|t| t.with_timezone(&Local).format("%H:%M").to_string()).unwrap_or_default();
            return format!("⚽ Next: {} · {time}", teams(next));
        }
    }
    match channels {
        [] => "Controller Notify (No channels configured)".into(),
        [c] => format!("Controller Notify is watching {}...", name(c)),
        _ => format!("Controller Notify is watching {} channels...", channels.len()),
    }
}

/// How many lines `TrayCounts` puts at the top of the menu.
const COUNT_LINES: usize = 2;

/// The menu's count lines: unseen new videos and channels live now.
struct TrayCounts {
    videos: MenuItem<Wry>,
    live: MenuItem<Wry>,
}

fn count_label(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Sets the tray icon, tooltip and count lines from the monitors' status.
pub fn refresh_tray(app: &AppHandle) {
    let (Some(tray), Some(live), Some(football)) = (app.tray_by_id(TRAY), app.try_state::<Live>(), app.try_state::<Football>()) else {
        return;
    };
    let status = live.get_status();
    let (tooltip, unseen) = {
        let store = lock(app.state::<SharedStore>().inner());
        let s = &store.settings;
        // Lock order: store, then the monitor.
        let fb = s.football_enabled.then(|| football.status(s));
        (tray_tooltip(&status, fb.as_ref(), &s.channels), videos::unseen(s))
    };
    if let Some(counts) = app.try_state::<TrayCounts>() {
        let live_n = status["liveChannels"].as_array().map_or(0, Vec::len);
        let set = counts
            .videos
            .set_text(format!("🎬 {}", count_label(unseen, "new video", "new videos")))
            .and_then(|_| counts.live.set_text(format!("🔴 {} live now", live_n)));
        if let Err(e) = set {
            eprintln!("[tray] failed to update the counts: {e:?}");
        }
    }
    let icon: &[u8] = if status["isLive"] == true {
        include_bytes!("../../assets/tray-icon-live.png")
    } else {
        include_bytes!("../../assets/tray-icon.png")
    };
    if let Err(e) = Image::from_bytes(icon).and_then(|i| tray.set_icon(Some(i))).and_then(|_| tray.set_tooltip(Some(tooltip))) {
        eprintln!("[tray] failed to update: {e:?}");
    }
}

/// The tray menu and its battery lines, which sit below the counts.
struct BatteryLines {
    menu: Menu<Wry>,
    /// Between the counts and the lines; in the menu only while there are lines.
    separator: PredefinedMenuItem<Wry>,
    items: Mutex<Vec<MenuItem<Wry>>>,
}

/// Lists one line per device in the tray menu. Everything runs on the main thread, so two updates
/// never mix, and no lock is held while a menu call waits for that thread.
fn set_battery_lines(app: &AppHandle, devices: Vec<battery::Device>) {
    let handle = app.clone();
    let queued = app.run_on_main_thread(move || {
        let Some(lines) = handle.try_state::<BatteryLines>() else { return };
        let old = std::mem::take(&mut *lock(&lines.items));
        let update = || -> tauri::Result<Vec<MenuItem<Wry>>> {
            for item in &old {
                lines.menu.remove(item)?;
            }
            if !old.is_empty() {
                lines.menu.remove(&lines.separator)?;
            }
            if !devices.is_empty() {
                lines.menu.insert(&lines.separator, COUNT_LINES)?;
            }
            let mut items = Vec::new();
            for (i, device) in devices.iter().enumerate() {
                // A single & in a menu underlines the next letter instead of showing.
                let text = device.label().replace('&', "&&");
                let item = MenuItem::with_id(&handle, format!("battery-{i}"), text, true, None::<&str>)?;
                lines.menu.insert(&item, COUNT_LINES + 1 + i)?;
                items.push(item);
            }
            Ok(items)
        };
        match update() {
            Ok(items) => *lock(&lines.items) = items,
            Err(e) => eprintln!("[tray] failed to update the battery lines: {e:?}"),
        }
    });
    if let Err(e) = queued {
        eprintln!("[tray] failed to queue the battery lines: {e:?}");
    }
}

/// The battery number on the taskbar: left click opens its settings, right click the tray menu,
/// and pointing at it the dashboard.
fn start_battery_number(app: &AppHandle, store: SharedStore) {
    let battery = app.state::<Arc<BatteryMonitor>>().inner().clone();
    let read = move || {
        let display = lock(&store).settings.battery_display.clone();
        let devices = battery.devices();
        taskbar::View { numbers: taskbar::numbers(&devices, &display), rows: devices.len() }
    };
    let app = app.clone();
    taskbar::start(read, move |action| match action {
        taskbar::Action::OpenPanel(rect, scale) => dashboard::open(&app, rect, scale),
        taskbar::Action::ClosePanel => dashboard::close(&app),
        taskbar::Action::LeftClick => spawn_open_tab(&app, BATTERY_SETTINGS),
        taskbar::Action::RightClick => {
            let handle = app.clone();
            // Queued, since the call returns only when the menu closes.
            let queued = app.run_on_main_thread(move || {
                if let Some(Err(e)) = handle.tray_by_id(TRAY).map(|tray| tray.show_menu()) {
                    eprintln!("[tray] failed to open the menu: {e:?}");
                }
            });
            if let Err(e) = queued {
                eprintln!("[tray] failed to queue the menu: {e:?}");
            }
        }
    });
}

/// Reflects `showNotifications` in the tray checkbox, after a save from Settings.
pub fn set_tray_notifications(app: &AppHandle, on: bool) {
    if let Some(item) = app.try_state::<CheckMenuItem<Wry>>() {
        if let Err(e) = item.set_checked(on) {
            eprintln!("[tray] failed to set Show Notifications: {e:?}");
        }
    }
}

fn toggle_notifications(app: &AppHandle) {
    let on = {
        let mut store = lock(app.state::<SharedStore>().inner());
        store.settings.show_notifications = !store.settings.show_notifications;
        commands::save(&mut store);
        store.settings.show_notifications
    };
    // Set explicitly rather than trusting the menu's own toggle, so the two never drift.
    set_tray_notifications(app, on);
    commands::emit_to_settings(app, "notification-setting-changed", on);
}

/// Electron's tray Check Now: a manual check, and a popup when nobody is live. Also checks new videos.
fn check_now(app: &AppHandle) {
    let videos = app.state::<Videos>().inner().clone();
    tauri::async_runtime::spawn(async move { videos.check_now(Utc::now()).await });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let live = app.state::<Live>().inner().clone();
        let status = live.check_now(true, Utc::now()).await;
        if status["liveChannels"].as_array().is_none_or(|l| l.is_empty()) {
            let checked = status["channels"].as_array().map_or(0, Vec::len);
            let payload = json!({ "title": "Nobody is live right now", "channelTitle": format!("Checked {checked} channels") });
            popup::show(app, payload).await;
        }
    });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = lock(app.state::<SharedStore>().inner()).settings.show_notifications;
    let notifications = CheckMenuItem::with_id(app, "notifications", "Show Notifications", true, show, None::<&str>)?;
    // refresh_tray fills in the counts.
    let counts = TrayCounts {
        videos: MenuItem::with_id(app, "videos", "🎬 0 new videos", true, None::<&str>)?,
        live: MenuItem::with_id(app, "live", "🔴 0 live now", true, None::<&str>)?,
    };
    let menu = Menu::with_items(
        app,
        &[
            &counts.videos,
            &counts.live,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "check", "Check Now", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &notifications,
            &MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
        ],
    )?;
    app.manage(notifications);
    app.manage(counts);
    app.manage(BatteryLines { menu: menu.clone(), separator: PredefinedMenuItem::separator(app)?, items: Mutex::default() });
    TrayIconBuilder::with_id(TRAY)
        .icon(Image::from_bytes(include_bytes!("../../assets/tray-icon.png"))?)
        .menu(&menu)
        // As in Electron: left click or double click opens Settings, right click shows the menu.
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
            | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => spawn_open_settings(tray.app_handle()),
            _ => {}
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            "videos" => spawn_open_tab(app, "channels"),
            "live" => spawn_open_tab(app, "live"),
            "check" => check_now(app),
            "notifications" => toggle_notifications(app),
            "settings" => spawn_open_settings(app),
            "quit" => app.exit(0),
            id if id.starts_with("battery-") => spawn_open_tab(app, BATTERY_SETTINGS),
            _ => {}
        })
        .build(app)?;
    refresh_tray(app);
    Ok(())
}

pub fn run() {
    let app = tauri::Builder::default()
        // Registered first, so a second launch exits before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| spawn_open_settings(app)))
        .plugin(tauri_plugin_autostart::Builder::new().arg(AUTOSTART_ARG).build())
        .manage(popup::PopupState::default())
        .manage(dashboard::Dashboard::default())
        .invoke_handler(tauri::generate_handler![
            popup::popup_ready,
            popup::close_popup,
            popup::click_popup,
            dashboard::battery_ready,
            commands::get_settings,
            commands::save_settings,
            commands::close_settings,
            commands::minimize_settings,
            commands::get_history,
            commands::clear_history,
            commands::delete_history_item,
            commands::mark_history_clicked,
            commands::get_live_status,
            commands::check_live_now,
            commands::open_stream_url,
            commands::open_external_url,
            commands::get_channels,
            commands::add_channel,
            commands::remove_channel,
            commands::toggle_channel,
            commands::toggle_channel_videos,
            commands::import_subscriptions_csv,
            commands::test_notification,
            commands::get_football_state,
            commands::get_football_schedule,
            commands::search_football_teams,
            commands::add_favorite_team,
            commands::remove_favorite_team,
            commands::toggle_pin_fixture,
            commands::set_football_leagues,
            commands::set_football_enabled,
            commands::check_football_now,
            commands::test_football_notification,
            commands::music_now,
            commands::music_control,
            commands::get_new_videos,
            commands::mark_new_videos_seen,
            commands::clear_new_videos,
        ])
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let store: SharedStore = Arc::new(Mutex::new(Store::load(&dir, &store::electron_config_paths())));
            app.manage(store.clone());
            let emit = emitter(app.handle().clone());
            app.manage::<Live>(Arc::new(LiveMonitor::new(store.clone(), YouTube, emit.clone())));
            app.manage::<Football>(Arc::new(FootballMonitor::new(Espn, store.clone(), emit.clone())));
            app.manage::<Videos>(Arc::new(VideoMonitor::new(store.clone(), emit.clone())));
            app.manage(Arc::new(BatteryMonitor::new(store.clone(), emit.clone())));
            let music = media::Music::default();
            app.manage(music.clone());
            media::start(store.clone(), music, emit);
            build_tray(app.handle())?;
            start_battery_number(app.handle(), store.clone());
            start_background(app.handle(), store);
            eprintln!("[app] tray ready");
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || sync_autostart(&handle));
            if !std::env::args().any(|a| a == AUTOSTART_ARG) {
                spawn_open_settings(app.handle());
            }
            // shortcut: RAM measurement hook (N popups 1.5 s apart); remove at cutover in Phase 8.
            if let Some(n) = std::env::var("CONTROLLER_NOTIFY_SMOKE").ok().and_then(|v| v.parse::<u64>().ok()) {
                for i in 1..=n {
                    let app = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(1500 * i)).await;
                        popup::show(app, commands::test_payload(None)).await;
                    });
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        // Startup only: without a context or tray there is no app to run.
        .expect("failed to build Controller Notify");
    app.run(|app, event| match event {
        // Closing the last window must not quit a tray app; Quit passes an exit code.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => lock(app.state::<SharedStore>().inner()).flush(),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The text between `open` and the next `close` in `src`.
    fn between<'a>(src: &'a str, open: &str, close: char) -> &'a str {
        let start = src.find(open).expect("marker present") + open.len();
        &src[start..start + src[start..].find(close).expect("closing marker")]
    }

    fn allowed(capability: &Value) -> BTreeSet<String> {
        let perms = capability["permissions"].as_array().expect("permissions list");
        perms.iter().filter_map(Value::as_str).filter_map(|p| p.strip_prefix("allow-")).map(|p| p.replace('-', "_")).collect()
    }

    /// The player window loads YouTube: no capability may grant it commands. Every registered
    /// command is in build.rs's manifest (or it is rejected at runtime). Popups get their four
    /// commands, the battery dashboard its one, Settings every other one plus click_popup and
    /// music_control.
    #[test]
    fn each_window_gets_only_its_commands() {
        let settings: Value = serde_json::from_str(include_str!("../capabilities/settings.json")).expect("valid JSON");
        let popup: Value = serde_json::from_str(include_str!("../capabilities/popup.json")).expect("valid JSON");
        let battery: Value = serde_json::from_str(include_str!("../capabilities/battery.json")).expect("valid JSON");
        for (cap, windows) in [(&settings, json!(["settings"])), (&popup, json!(["popup-*"])), (&battery, json!(["battery-*"]))] {
            assert_eq!(cap["windows"], windows);
            assert!(cap.get("remote").is_none(), "no capability may reach remote content");
        }

        let handler: BTreeSet<String> = between(include_str!("lib.rs"), "generate_handler![", ']')
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.rsplit("::").next().unwrap_or(s).to_string())
            .collect();
        let manifest: BTreeSet<String> =
            between(include_str!("../build.rs"), ".commands(&[", ']').split('"').skip(1).step_by(2).map(String::from).collect();
        assert_eq!(handler, manifest, "generate_handler! and build.rs must list the same commands");

        // Settings' History opens streams through click_popup too, and both control music.
        let popup_only: BTreeSet<String> = ["popup_ready", "close_popup"].map(String::from).into();
        let shared: BTreeSet<String> = ["click_popup", "music_control"].map(String::from).into();
        assert_eq!(allowed(&popup), &popup_only | &shared);
        let battery_only: BTreeSet<String> = ["battery_ready".to_string()].into();
        assert_eq!(allowed(&battery), battery_only);
        assert_eq!(allowed(&settings), &(&handler - &popup_only) - &battery_only);
    }

    #[test]
    fn tooltip_prefers_live_channels_then_football_then_watchlist() {
        let ch = |title: &str| json!({ "title": title });
        let live = json!({ "isLive": true, "liveChannels": [ch("A"), ch("B"), ch("C")] });
        assert_eq!(tray_tooltip(&live, None, &[]), "🎮 A, B +1 more is LIVE!");

        let offline = json!({ "isLive": false, "liveChannels": [] });
        let fixture = |score: Value| json!({ "homeTeam": { "name": "Arsenal" }, "awayTeam": { "name": "Chelsea" }, "score": score });
        let fb = json!({ "liveWatched": [fixture(json!({ "home": 1, "away": 0 }))], "nextWatched": null });
        assert_eq!(tray_tooltip(&offline, Some(&fb), &[]), "⚽ LIVE: 1-0 Arsenal vs Chelsea");
        let fb = json!({ "liveWatched": [fixture(json!({ "home": null, "away": null }))] });
        assert_eq!(tray_tooltip(&offline, Some(&fb), &[]), "⚽ LIVE: Arsenal vs Chelsea");

        let idle = json!({ "liveWatched": [], "nextWatched": null });
        assert_eq!(tray_tooltip(&offline, Some(&idle), &[]), "Controller Notify (No channels configured)");
        assert_eq!(tray_tooltip(&offline, None, &[json!({ "handle": "@x" })]), "Controller Notify is watching @x...");
        assert_eq!(tray_tooltip(&offline, None, &[ch("A"), ch("B")]), "Controller Notify is watching 2 channels...");
    }
}
