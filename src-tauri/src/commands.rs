//! The settings page's commands, ported from the `ipcMain` handlers in src/main/main.js with
//! their return shapes, plus the settings and player windows.

use crate::channels;
use crate::football::espn::{resolve_espn_identity, DirectoryTeam, Espn, LEAGUES};
use crate::football::manager::{self, BigClub};
use crate::football::monitor::{self as football_monitor, FootballMonitor};
use crate::football::truthy;
use crate::live_monitor::{LiveMonitor, YouTube};
use crate::media::{Music, Track};
use crate::popup;
use crate::store::{lock, Settings, SharedStore, Store};
use crate::youtube::{self, LiveStatus, YoutubeError};
use chrono::Utc;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tauri::webview::PageLoadEvent;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::ManagerExt;

pub type Live = Arc<LiveMonitor<YouTube>>;
pub type Football = Arc<FootballMonitor<Espn>>;

const SETTINGS: &str = "settings";
/// Loads YouTube, so it has no capability and can call no command.
const PLAYER: &str = "player";

fn store(app: &AppHandle) -> MutexGuard<'_, Store> {
    lock(app.state::<SharedStore>().inner())
}

/// Saves at once, as Electron's `store.set` does after a user command.
pub fn save(s: &mut Store) {
    if let Err(e) = s.save() {
        eprintln!("[store] failed to save: {e}");
    }
}

fn live(app: &AppHandle) -> Live {
    app.state::<Live>().inner().clone()
}

fn football(app: &AppHandle) -> Football {
    app.state::<Football>().inner().clone()
}

/// Electron's `liveMonitor.checkNow(false)` after a channel change: runs in the background.
fn spawn_live_check(app: &AppHandle) {
    let live = live(app);
    tauri::async_runtime::spawn(async move {
        live.check_now(false, Utc::now()).await;
    });
}

pub fn emit_to_settings<S: serde::Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Err(e) = app.emit_to(SETTINGS, event, payload) {
        eprintln!("[settings] failed to send {event}: {e:?}");
    }
}

/// Creates the settings window, or shows and focuses the open one, then switches to `tab`.
/// Call from an async task: building a window from a synchronous handler deadlocks on Windows.
pub fn open_settings(app: &AppHandle, tab: Option<&'static str>) {
    // A tray double click sends two events; without this the second one races the first
    // build, fails with WindowLabelAlreadyExists and never focuses the new window.
    static OPENING: Mutex<()> = Mutex::new(());
    let _opening = lock(&OPENING);
    if let Some(w) = app.get_webview_window(SETTINGS) {
        if let Err(e) = w.unminimize().and_then(|_| w.show()).and_then(|_| w.set_focus()) {
            eprintln!("[settings] failed to focus window: {e:?}");
        }
        if let Some(tab) = tab {
            emit_to_settings(app, "select-tab", tab);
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
        // Transparent until the page paints, so it never shows a white frame (Phase 0 pattern).
        .transparent(true)
        .background_color(Color(0, 0, 0, 0))
        .no_redirection_bitmap(true)
        // A tab request waits for the page, or its listener isn't registered yet.
        .on_page_load(move |w, p| {
            if let (Some(tab), PageLoadEvent::Finished) = (tab, p.event()) {
                emit_to_settings(w.app_handle(), "select-tab", tab);
            }
        })
        .build();
    if let Err(e) = built {
        eprintln!("[settings] failed to build window: {e:?}");
    }
}

// --- Settings ----------------------------------------------------------------

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Value {
    Value::Object(store(&app).settings.to_map())
}

/// Merges a partial patch of known keys. Resolves a changed `channelUrl` to its id, and
/// re-checks channels only when the patch changes `apiKey` or `channelId` (bug 9).
#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Value) -> Result<Value, String> {
    let Value::Object(mut patch) = settings else {
        return Err("save_settings: settings must be an object".into());
    };
    retain_known_keys(&mut patch);
    let (old_key, old_id, old_url) = {
        let s = &store(&app).settings;
        (s.api_key.clone(), s.channel_id.clone(), s.channel_url.clone())
    };
    let text = |patch: &Map<String, Value>, key: &str| patch.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let url = text(&patch, "channelUrl");
    if !url.is_empty() && (url != old_url || text(&patch, "channelId").is_empty()) {
        let key = Some(text(&patch, "apiKey")).filter(|k| !k.is_empty()).unwrap_or_else(|| old_key.clone());
        // On failure Electron keeps the given or stored channelId.
        match youtube::get_channel_id_from_url(&key, &url).await {
            Ok(id) => {
                patch.insert("channelId".into(), id.into());
            }
            Err(e) => eprintln!("[settings] keeping the channelId, channelUrl did not resolve: {e}"),
        }
    }
    let recheck = needs_recheck(&patch, &old_key, &old_id);
    let notifications = patch.get("showNotifications").and_then(Value::as_bool);
    let launch_at_startup = patch.get("launchAtStartup").and_then(Value::as_bool);
    // Electron echoes the patch's channelId, not the stored one.
    let channel_id = patch.get("channelId").cloned().unwrap_or(Value::Null);
    {
        let mut s = store(&app);
        s.settings.merge(patch);
        s.save().map_err(|e| format!("save_settings: failed to save: {e}"))?;
    }
    if let Some(enabled) = launch_at_startup {
        apply_autostart(&app, enabled);
    }
    if let Some(on) = notifications {
        crate::set_tray_notifications(&app, on);
    }
    if recheck {
        spawn_live_check(&app);
    }
    Ok(json!({ "success": true, "channelId": channel_id }))
}

/// Drops keys the store doesn't know, so a stray renderer key never lands in config.json.
fn retain_known_keys(patch: &mut Map<String, Value>) {
    let known = Settings::default().to_map();
    patch.retain(|key, _| {
        let ok = known.contains_key(key) || key == "theme";
        if !ok {
            eprintln!("[settings] ignoring unknown key {key}");
        }
        ok
    });
}

/// Bug 9: only a patch that changes `apiKey` or `channelId` re-checks the channels.
fn needs_recheck(patch: &Map<String, Value>, old_key: &str, old_id: &str) -> bool {
    let changed = |key: &str, old: &str| patch.get(key).is_some_and(|v| v.as_str() != Some(old));
    changed("apiKey", old_key) || changed("channelId", old_id)
}

fn param(params: &Value, key: &str) -> String {
    params[key].as_str().unwrap_or("").trim().to_string()
}

fn test_result(status: &LiveStatus, channel_id: &str, warning: Option<&str>) -> Value {
    let (is_live, title) = match status {
        LiveStatus::Live(s) => (true, json!(s.title)),
        _ => (false, Value::Null),
    };
    let mut result = json!({ "success": true, "isLive": is_live, "title": title, "channelId": channel_id });
    if let Some(w) = warning {
        result["warning"] = w.into();
    }
    result
}

fn failure(e: impl std::fmt::Display) -> Value {
    json!({ "success": false, "error": e.to_string() })
}

/// Checks one channel with the API key, falling back to the free probe when the API fails.
#[tauri::command]
pub async fn test_api(params: Value) -> Value {
    let api_key = param(&params, "apiKey");
    let input = Some(param(&params, "channelUrl")).filter(|s| !s.is_empty()).unwrap_or_else(|| param(&params, "channelId"));
    if input.is_empty() {
        return failure("Channel URL, handle, or ID is required");
    }
    if !api_key.is_empty() {
        let id = youtube::get_channel_id_from_url(&api_key, &input).await.unwrap_or_else(|e| {
            eprintln!("[settings] test: channel did not resolve, trying it as an id: {e}");
            input.clone()
        });
        let api_error = match youtube::check_live_status(&api_key, &id).await {
            Ok(status) => return test_result(&status, &id, None),
            Err(e) => e,
        };
        let limited = matches!(api_error, YoutubeError::QuotaExceeded | YoutubeError::Api { status: 403 | 429, .. });
        let warning = limited.then_some("API key rate-limited (429) — Connected via Free Mode!");
        return match youtube::check_free(&input).await {
            Ok(status) => test_result(&status, &input, warning),
            Err(e) => {
                eprintln!("[settings] test: the free probe failed too: {e}");
                failure(api_error)
            }
        };
    }
    match youtube::check_free(&input).await {
        Ok(status) => test_result(&status, &input, None),
        Err(e) => failure(e),
    }
}

#[tauri::command]
pub async fn resolve_channel_id(params: Value) -> Value {
    match youtube::get_channel_id_from_url(&param(&params, "apiKey"), &param(&params, "channelUrl")).await {
        Ok(id) => json!({ "success": true, "channelId": id }),
        Err(e) => failure(e),
    }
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

/// Turns the startup entry on or off, as Electron's `setLoginItemSettings` does.
pub fn apply_autostart(app: &AppHandle, enabled: bool) {
    // A dev build would point the user's real startup entry at target/debug.
    if cfg!(debug_assertions) {
        eprintln!("[autostart] dev build: not applying launchAtStartup={enabled}");
        return;
    }
    let autolaunch = app.autolaunch();
    let result = if enabled { autolaunch.enable() } else { autolaunch.disable() };
    if let Err(e) = result {
        eprintln!("[autostart] failed to apply launchAtStartup={enabled}: {e}");
    }
}

// --- Channels ----------------------------------------------------------------

#[tauri::command]
pub fn get_channels(app: AppHandle) -> Value {
    json!(store(&app).settings.channels)
}

/// Changes the stored channels under one lock, so a concurrent change is never lost, then
/// re-checks them in the background.
fn update_channels(app: &AppHandle, change: impl FnOnce(&[Value]) -> Result<Vec<Value>, String>) -> Result<Vec<Value>, String> {
    let updated = {
        let mut s = store(app);
        let updated = change(&s.settings.channels)?;
        s.settings.channels = updated.clone();
        save(&mut s);
        updated
    };
    spawn_live_check(app);
    Ok(updated)
}

#[tauri::command]
pub async fn add_channel(app: AppHandle, channel_input: Value) -> Value {
    let Some(input) = channel_input.as_str().map(str::trim) else {
        return failure("Channel handle or URL is required");
    };
    let api_key = store(&app).settings.api_key.clone();
    let mut id = input.to_string();
    if !api_key.is_empty() {
        match youtube::get_channel_id_from_url(&api_key, input).await {
            Ok(resolved) => id = resolved,
            Err(e) => eprintln!("[channels] adding unresolved, the live check resolves it later: {e}"),
        }
    }
    // JS: input.replace(/^.*[@/]/, '')
    let title = input.rsplit(['@', '/']).next().unwrap_or(input);
    let channel = json!({ "id": id, "url": input, "title": title });
    match update_channels(&app, |current| channels::add_channel_to_list(current, &channel)) {
        Ok(updated) => json!({ "success": true, "channels": updated }),
        Err(e) => failure(e),
    }
}

#[tauri::command]
pub fn remove_channel(app: AppHandle, channel_id: String) -> Value {
    let updated = update_channels(&app, |current| Ok(channels::remove_channel_from_list(current, &channel_id)));
    crate::refresh_tray(&app);
    json!({ "success": true, "channels": updated.unwrap_or_default() })
}

#[tauri::command]
pub fn toggle_channel(app: AppHandle, params: Value) -> Value {
    let id = params["channelId"].as_str().unwrap_or("");
    let updated = update_channels(&app, |current| Ok(channels::toggle_channel_enabled(current, id, params["enabled"].as_bool())));
    json!({ "success": true, "channels": updated.unwrap_or_default() })
}

#[tauri::command]
pub fn import_subscriptions_csv(app: AppHandle, csv_content: String) -> Value {
    let parsed = channels::parse_subscriptions_csv(&csv_content);
    if parsed.is_empty() {
        return failure("No valid channels found in CSV");
    }
    let count = parsed.len();
    let added = update_channels(&app, |current| {
        parsed.into_iter().try_fold(current.to_vec(), |list, ch| channels::add_channel_to_list(&list, &ch.into_value()))
    });
    match added {
        Ok(list) => json!({ "success": true, "count": count, "channels": list }),
        Err(e) => failure(e),
    }
}

// --- Live --------------------------------------------------------------------

#[tauri::command]
pub fn get_live_status(app: AppHandle) -> Value {
    live(&app).get_status()
}

#[tauri::command]
pub async fn check_live_now(app: AppHandle) -> Value {
    live(&app).check_now(true, Utc::now()).await
}

/// Opens an http(s) URL in the default browser. Refuses every other scheme.
fn open_in_browser(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        eprintln!("[shell] refused to open a {}: URL", url.scheme());
        return Err(format!("scheme {} is not allowed", url.scheme()));
    }
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = HSTRING::from(url.as_str());
    let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    // ShellExecuteW reports success as a value above 32.
    if result.0 as usize <= 32 {
        eprintln!("[shell] ShellExecuteW failed with code {}", result.0 as usize);
        return Err("the browser could not be opened".into());
    }
    Ok(())
}

fn open_url(url: &str) -> Result<(), String> {
    open_in_browser(&Url::parse(url).map_err(|e| format!("invalid URL: {e}"))?)
}

/// A stored channel URL or handle as a full YouTube URL.
fn youtube_url(url: &str) -> String {
    if url.starts_with("http") {
        url.to_string()
    } else {
        format!("https://www.youtube.com/{}{url}", if url.starts_with('@') { "" } else { "@" })
    }
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    open_url(&url).map_err(|e| format!("open_external_url: {e}"))
}

/// Electron's `open-stream-url`: a URL opens as is, a video id as a stream, and nothing at all
/// opens the configured channel.
#[tauri::command]
pub async fn open_stream_url(app: AppHandle, video_id: Option<String>) -> Result<(), String> {
    let target = video_id.unwrap_or_default();
    if target.starts_with("https://") || target.starts_with("http://") {
        return open_url(&target);
    }
    if !target.is_empty() {
        return open_stream(&app, &target);
    }
    let channel_url = store(&app).settings.channel_url.clone();
    if channel_url.is_empty() {
        return Ok(());
    }
    open_url(&youtube_url(&channel_url))
}

/// Opens a YouTube video in the browser or, with `openInBrowser` off, the in-app player.
/// Call from an async task, since it may build a window.
pub fn open_stream(app: &AppHandle, video_id: &str) -> Result<(), String> {
    let url = Url::parse_with_params("https://www.youtube.com/watch", [("v", video_id)]).map_err(|e| e.to_string())?;
    if store(app).settings.open_in_browser {
        return open_in_browser(&url);
    }
    open_player(app, url).map_err(|e| format!("player window: {e}"))
}

/// A stream popup clicked without a video id: the first live stream, else the first live
/// channel's page, else the configured channel, as Electron's `click-stream` fallback.
pub fn open_first_live(app: &AppHandle) -> Result<(), String> {
    let status = live(app).get_status();
    if let Some(id) = status["streamData"]["videoId"].as_str().filter(|id| !id.is_empty() && *id != "live") {
        return open_stream(app, id);
    }
    let ch = &status["liveChannels"][0];
    let url = [&ch["url"], &ch["currentStream"]["url"], &ch["handle"]]
        .into_iter()
        .find_map(|v| v.as_str().filter(|s| !s.is_empty()).map(String::from))
        .or_else(|| Some(store(app).settings.channel_url.clone()).filter(|u| !u.is_empty()));
    match url {
        Some(url) => open_url(&youtube_url(&url)),
        None => Ok(()),
    }
}

/// The in-app player, reused if open, as Electron's `openInAppPlayer`.
fn open_player(app: &AppHandle, url: Url) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(PLAYER) {
        w.navigate(url)?;
        w.unminimize()?;
        w.show()?;
        return w.set_focus();
    }
    WebviewWindowBuilder::new(app, PLAYER, WebviewUrl::External(url))
        .title("Controller Notify - Live Stream")
        .inner_size(800.0, 600.0)
        .build()?;
    Ok(())
}

// --- History -----------------------------------------------------------------

#[tauri::command]
pub fn get_history(app: AppHandle) -> Value {
    live(&app).get_history()
}

#[tauri::command]
pub fn clear_history(app: AppHandle) -> Value {
    live(&app).clear_history();
    let mut s = store(&app);
    football_monitor::clear_history(&mut s.settings);
    save(&mut s);
    json!({ "success": true })
}

#[tauri::command]
pub fn delete_history_item(app: AppHandle, item: Option<Value>) -> Value {
    let Some(item) = item.filter(|v| !v.is_null()) else {
        return json!({ "success": false });
    };
    let is_fixture = item["kind"] == "fixture" || truthy(&item["fixtureId"]);
    if !is_fixture {
        live(&app).delete_history_item(&item);
    }
    let mut s = store(&app);
    if is_fixture {
        football_monitor::delete_history_item(&mut s.settings, &item);
    }
    save(&mut s);
    json!({ "success": true })
}

#[tauri::command]
pub fn mark_history_clicked(app: AppHandle, video_id: String) -> Value {
    live(&app).mark_history_clicked(&video_id);
    save(&mut store(&app));
    json!({ "success": true })
}

// --- Popups ------------------------------------------------------------------

/// The Lofi Girl test popup from Electron's `test-notification`, with `params` merged over it.
pub fn test_payload(params: Option<Value>) -> Value {
    let mut payload = json!({
        "videoId": "0muHFBSiybw",
        "title": "lofi hip hop radio 📚 - beats to relax/study to",
        "channelTitle": "Lofi Girl",
        "thumbnail": "https://i.ytimg.com/vi/0muHFBSiybw/hqdefault.jpg",
    });
    if let (Some(Value::Object(p)), Value::Object(base)) = (params, &mut payload) {
        base.extend(p);
    }
    payload
}

#[tauri::command]
pub async fn test_notification(app: AppHandle, params: Option<Value>) -> Value {
    popup::show(app, test_payload(params)).await;
    json!({ "success": true })
}

// --- Music -------------------------------------------------------------------

/// Windows' current song, the one the media keys control, whichever player it is.
#[tauri::command]
pub fn music_now(music: tauri::State<'_, Music>) -> Option<Track> {
    music.current()
}

/// `toggle`, `next` or `prev` on the current session.
#[tauri::command]
pub async fn music_control(music: tauri::State<'_, Music>, action: String) -> Result<(), String> {
    music.control(&action).await.inspect_err(|e| eprintln!("[music] {e}"))
}

// --- Football ----------------------------------------------------------------
// Every football command but set_football_enabled is guarded, as Electron's `guardFootball`.

fn football_off(app: &AppHandle) -> Option<Value> {
    (!store(app).settings.football_enabled).then(|| json!({ "success": false, "disabled": true }))
}

fn football_error(e: String) -> Value {
    eprintln!("[football] {e}");
    failure(e)
}

#[tauri::command]
pub fn get_football_state(app: AppHandle) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let monitor = football(&app);
    let mut store = store(&app);
    // Lock order: store, then the monitor.
    let repaired = manager::repair_pinned_fixtures(&store.settings.football_pinned_fixtures, &monitor.schedule(&store.settings));
    if repaired != store.settings.football_pinned_fixtures {
        store.settings.football_pinned_fixtures = repaired;
        save(&mut store);
    }
    let s = &store.settings;
    json!({
        "success": true,
        "enabled": true,
        "apiKey": s.football_api_key,
        "favoriteTeams": s.football_favorite_teams,
        "pinnedFixtures": s.football_pinned_fixtures,
        "leagues": s.football_leagues,
        "allLeagues": s.football_all_leagues,
        "cupsEnabled": s.football_cups_enabled,
        "liveBoost": s.football_live_boost,
        "reminderMinutes": s.match_reminder_minutes,
        "status": monitor.status(s),
    })
}

#[tauri::command]
pub fn get_football_schedule(app: AppHandle) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let monitor = football(&app);
    let store = store(&app);
    let s = &store.settings;
    let fixtures: Vec<Value> = monitor
        .schedule(s)
        .iter()
        .map(|f| {
            let mut v = json!(f);
            v["bigMatch"] = manager::is_big_match(f).into();
            v["watched"] = manager::is_watched_fixture(f, &s.football_favorite_teams, &s.football_pinned_fixtures).into();
            v
        })
        .collect();
    json!({ "success": true, "fixtures": fixtures })
}

fn big_clubs() -> &'static [BigClub] {
    static CLUBS: OnceLock<Vec<BigClub>> = OnceLock::new();
    CLUBS.get_or_init(|| {
        manager::load_big_clubs().unwrap_or_else(|e| {
            eprintln!("{e}");
            Vec::new()
        })
    })
}

/// Searches the bundled big-clubs list, as Electron does since football-data.org was dropped.
#[tauri::command]
pub fn search_football_teams(app: AppHandle, params: Option<Value>) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let params = params.unwrap_or_default();
    let query = params["query"].as_str().unwrap_or("");
    let competition = params["competitionCode"].as_str().unwrap_or("");
    let teams: Vec<&BigClub> = manager::search_big_clubs(big_clubs(), query, competition).into_iter().take(30).collect();
    json!({ "success": true, "source": "bundled", "teams": teams })
}

/// ESPN team directories, kept for later lookups as Electron's `espnDirectoryCache`.
static DIRECTORIES: Mutex<Option<HashMap<String, Vec<DirectoryTeam>>>> = Mutex::new(None);

#[tauri::command]
pub async fn add_favorite_team(app: AppHandle, team: Value) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    // Validated first, so a bad team returns before any network request.
    let lookup = match manager::add_favorite_team(&store(&app).settings.football_favorite_teams, &team) {
        Ok(list) => list.last().and_then(|t| t["name"].as_str()).unwrap_or("").to_string(),
        Err(e) => return football_error(e),
    };
    // Best effort: an ESPN identity lets per-team schedules cover cup matches too. The lookup
    // works on a copy of the cache, so no lock is held across it.
    let mut cache = lock(&DIRECTORIES).clone().unwrap_or_default();
    let identity = resolve_espn_identity(&Espn, &lookup, &mut cache).await;
    lock(&DIRECTORIES).get_or_insert_with(HashMap::new).extend(cache);
    // Added to the list as it is now, so a change made during the lookup survives.
    let mut s = store(&app);
    let mut updated = match manager::add_favorite_team(&s.settings.football_favorite_teams, &team) {
        Ok(list) => list,
        Err(e) => return football_error(e),
    };
    if let Some(identity) = identity {
        let key = manager::normalize_club_name(&lookup);
        for t in updated.iter_mut().filter(|t| manager::normalize_club_name(t["name"].as_str().unwrap_or("")) == key) {
            t["espnSlug"] = identity.espn_slug.clone().into();
            t["espnTeamId"] = identity.espn_team_id.clone().into();
        }
    }
    s.settings.football_favorite_teams = updated.clone();
    save(&mut s);
    json!({ "success": true, "favoriteTeams": updated })
}

#[tauri::command]
pub fn remove_favorite_team(app: AppHandle, team_id: Value) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let id = team_id.as_str().map_or_else(|| team_id.to_string(), String::from);
    let mut s = store(&app);
    let updated = manager::remove_favorite_team(&s.settings.football_favorite_teams, &id);
    s.settings.football_favorite_teams = updated.clone();
    save(&mut s);
    json!({ "success": true, "favoriteTeams": updated })
}

#[tauri::command]
pub fn toggle_pin_fixture(app: AppHandle, fixture: Value) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let Some(normalized) = manager::normalize_fixture(&fixture) else {
        return football_error("Invalid fixture data".into());
    };
    let updated = {
        let mut s = store(&app);
        match manager::toggle_pinned_fixture(&s.settings.football_pinned_fixtures, &json!(normalized)) {
            Ok(list) => {
                s.settings.football_pinned_fixtures = list.clone();
                save(&mut s);
                list
            }
            Err(e) => return football_error(e),
        }
    };
    let monitor = football(&app);
    tauri::async_runtime::spawn(async move {
        monitor.check_watch(Utc::now()).await;
    });
    json!({ "success": true, "pinnedFixtures": updated })
}

/// Accepts `{ all, leagues, cupsEnabled }` or a legacy bare array of league codes.
#[tauri::command]
pub fn set_football_leagues(app: AppHandle, leagues: Value) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let (all, codes, cups) = match &leagues {
        Value::Array(_) => (None, &leagues, None),
        _ => (leagues["all"].as_bool(), &leagues["leagues"], leagues["cupsEnabled"].as_bool()),
    };
    let codes: &[Value] = match codes {
        Value::Array(list) => list,
        Value::Null => &[],
        _ => return football_error("leagues must be an array".into()),
    };
    let valid: Vec<String> = codes
        .iter()
        .filter_map(Value::as_str)
        .filter(|c| LEAGUES.iter().any(|l| l.code == *c) || matches!(*c, "__CUPS__" | "__INTL__"))
        .map(String::from)
        .collect();
    let mut store = store(&app);
    let s = &mut store.settings;
    if let Some(all) = all {
        s.football_all_leagues = all;
    }
    if let Some(cups) = cups {
        s.football_cups_enabled = cups;
    } else if valid.iter().any(|c| c == "__CUPS__") {
        s.football_cups_enabled = true;
    }
    s.football_leagues = valid;
    let result = json!({
        "success": true,
        "allLeagues": s.football_all_leagues,
        "leagues": s.football_leagues,
        "cupsEnabled": s.football_cups_enabled,
    });
    save(&mut store);
    result
}

#[tauri::command]
pub fn set_football_enabled(app: AppHandle, enabled: Value) -> Value {
    let enabled = enabled == true;
    {
        let mut s = store(&app);
        s.settings.football_enabled = enabled;
        save(&mut s);
    }
    crate::refresh_tray(&app);
    json!({ "success": true, "enabled": enabled })
}

#[tauri::command]
pub async fn check_football_now(app: AppHandle) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    json!({ "success": true, "status": football(&app).check_now(Utc::now()).await })
}

#[tauri::command]
pub async fn test_football_notification(app: AppHandle) -> Value {
    if let Some(off) = football_off(&app) {
        return off;
    }
    let payload = json!({
        "type": "football",
        "fixtureId": "test",
        "eventType": "kickoff",
        "eventLabel": "KICKED OFF",
        "homeName": "Arsenal",
        "awayName": "Chelsea",
        "homeCrest": "",
        "awayCrest": "",
        "competitionCode": "PL",
        "scoreHome": null,
        "scoreAway": null,
        "minute": null,
    });
    popup::show(app, payload).await;
    json!({ "success": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_settings_patch_keeps_known_keys_and_merges_partially() {
        let mut patch = json!({ "autoHideDuration": 5000, "theme": "blue", "bogus": 1 }).as_object().unwrap().clone();
        retain_known_keys(&mut patch);
        assert_eq!(Value::Object(patch.clone()), json!({ "autoHideDuration": 5000, "theme": "blue" }));
        let mut s = Settings { channel_id: "UC1".into(), ..Settings::default() };
        s.merge(patch);
        assert_eq!((s.auto_hide_duration, s.theme.as_deref(), s.channel_id.as_str()), (5000, Some("blue"), "UC1"));
        assert!(!s.extra.contains_key("bogus"));
    }

    #[test]
    fn only_a_changed_api_key_or_channel_id_rechecks() {
        let patch = |v: Value| v.as_object().unwrap().clone();
        assert!(!needs_recheck(&patch(json!({ "autoHideDuration": 1 })), "k", "UC1"));
        assert!(!needs_recheck(&patch(json!({ "apiKey": "k", "channelId": "UC1" })), "k", "UC1"));
        assert!(needs_recheck(&patch(json!({ "apiKey": "k2" })), "k", "UC1"));
        assert!(needs_recheck(&patch(json!({ "channelId": "UC2" })), "k", "UC1"));
    }
}
