//! The settings and data file, `config.json`. It holds the user's API key, so never
//! log a value from it: log key names and paths only.

use crate::videos::{NewVideo, VideoChannel};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The keys of Electron's store, with its defaults (`src/main/main.js`). Unknown keys
/// land in `extra`, so they survive a round trip.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub channels: Vec<Value>,
    pub channel_id: String,
    pub channel_url: String,
    pub popup_corner: String,
    pub auto_hide_duration: u64,
    pub show_notifications: bool,
    pub open_in_browser: bool,
    pub launch_at_startup: bool,
    pub controller_image: String,
    pub football_enabled: bool,
    pub football_api_key: String,
    pub football_favorite_teams: Vec<Value>,
    pub football_pinned_fixtures: Vec<Value>,
    pub football_leagues: Vec<String>,
    pub football_all_leagues: bool,
    pub football_cups_enabled: bool,
    pub football_live_boost: bool,
    /// Untrusted: read it through `reminder_minutes()`.
    pub match_reminder_minutes: u64,
    pub match_event_log: Map<String, Value>,
    pub match_history: Vec<Value>,
    /// Tauri only, like the two below: song popups.
    pub music_popups: bool,
    /// Seconds. Untrusted: read it through `music_popup_ms()`.
    pub music_popup_duration: u64,
    pub music_players: MusicPlayers,
    /// Song popups: tint them in the cover's colour, and show the buddy.
    pub music_tint: bool,
    pub music_buddy: bool,
    /// Tauri only: which Fixture Events show a popup. History records them all.
    pub football_popups: FootballPopups,
    /// Tauri only: "windows" (follow its animation setting), "always" or "off".
    pub buddy_motion: String,
    /// Tauri only, like the four below: new uploads from 🎬 channels (docs/new_videos_plan.md).
    pub video_popups: bool,
    /// Channels added later start with 🎬 on.
    pub new_channel_videos: bool,
    /// Untrusted: read it through `video_check_interval()`.
    pub video_check_minutes: u64,
    pub new_videos: Vec<NewVideo>,
    /// Milliseconds. Videos found after it are unseen.
    pub new_videos_seen_at: i64,
    pub video_channels: BTreeMap<String, VideoChannel>,
    /// Tauri only, like the one below (docs/battery_plan.md): "one", "separate" or "off".
    pub battery_display: String,
    pub battery_popup: bool,
    /// Not an Electron default: readers fall back to "pink".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            channels: Vec::new(),
            channel_id: String::new(),
            channel_url: String::new(),
            popup_corner: "bottom-right".into(),
            auto_hide_duration: 10000,
            show_notifications: true,
            open_in_browser: true,
            launch_at_startup: false,
            controller_image: String::new(),
            football_enabled: true,
            football_api_key: String::new(),
            football_favorite_teams: Vec::new(),
            football_pinned_fixtures: Vec::new(),
            football_leagues: ["PL", "PD", "BL1", "CL"].map(String::from).to_vec(),
            football_all_leagues: true,
            football_cups_enabled: true,
            football_live_boost: true,
            match_reminder_minutes: 15,
            match_event_log: Map::new(),
            match_history: Vec::new(),
            music_popups: true,
            music_popup_duration: 5,
            music_players: MusicPlayers::default(),
            music_tint: true,
            music_buddy: true,
            football_popups: FootballPopups::default(),
            buddy_motion: "windows".into(),
            video_popups: false,
            new_channel_videos: false,
            video_check_minutes: 60,
            new_videos: Vec::new(),
            new_videos_seen_at: 0,
            video_channels: BTreeMap::new(),
            battery_display: "one".into(),
            battery_popup: false,
            theme: None,
            extra: Map::new(),
        }
    }
}

/// The players whose song changes show a popup.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct MusicPlayers {
    pub chrome: bool,
    pub spotify: bool,
    /// The Apple Music Windows app.
    pub apple: bool,
}

impl Default for MusicPlayers {
    fn default() -> Self {
        MusicPlayers { chrome: true, spotify: true, apple: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct FootballPopups {
    pub reminder: bool,
    pub kickoff: bool,
    pub goal: bool,
    pub fulltime: bool,
}

impl Default for FootballPopups {
    fn default() -> Self {
        FootballPopups { reminder: true, kickoff: true, goal: true, fulltime: true }
    }
}

impl FootballPopups {
    /// `kind` is a Fixture Event: "reminder", "kickoff", "goal" or "fulltime".
    pub fn wants(&self, kind: &str) -> bool {
        match kind {
            "reminder" => self.reminder,
            "kickoff" => self.kickoff,
            "goal" => self.goal,
            "fulltime" => self.fulltime,
            _ => true,
        }
    }
}

impl Settings {
    /// `musicPopupDuration` in milliseconds, kept between 2 and 60 seconds.
    pub fn music_popup_ms(&self) -> u64 {
        self.music_popup_duration.clamp(2, 60) * 1000
    }

    /// `videoCheckMinutes`, kept between 20 and 180 minutes.
    pub fn video_check_interval(&self) -> chrono::TimeDelta {
        chrono::TimeDelta::minutes(self.video_check_minutes.clamp(20, 180) as i64)
    }

    /// Whether anything needs the battery levels. When false, no device is contacted.
    pub fn battery_on(&self) -> bool {
        self.battery_display != "off" || self.battery_popup
    }

    pub fn theme(&self) -> &str {
        self.theme.as_deref().unwrap_or("pink")
    }

    /// `matchReminderMinutes`, capped at a day: chrono panics on a huge duration.
    pub fn reminder_minutes(&self) -> i64 {
        self.match_reminder_minutes.min(1440) as i64
    }

    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => unreachable!("a struct of JSON-native fields always serializes to an object"),
        }
    }

    /// Shallow-merges `patch` into the settings, like Electron's `store.set` per key.
    /// A value of the wrong type for a known key is dropped, so one bad key never
    /// discards the rest.
    pub fn merge(&mut self, patch: Map<String, Value>) {
        let mut merged = self.to_map();
        merged.extend(patch.clone());
        if let Ok(s) = serde_json::from_value(Value::Object(merged)) {
            *self = s;
            return;
        }
        let mut good = self.to_map();
        for (key, value) in patch {
            let prev = good.insert(key.clone(), value);
            if serde_json::from_value::<Settings>(Value::Object(good.clone())).is_err() {
                // serde's message quotes the value, so log only the key.
                eprintln!("[store] ignoring invalid value for {key}");
                match prev {
                    Some(p) => good.insert(key, p),
                    None => good.remove(&key),
                };
            }
        }
        match serde_json::from_value(Value::Object(good)) {
            Ok(s) => *self = s,
            Err(_) => eprintln!("[store] merge failed; settings unchanged"),
        }
    }
}

pub struct Store {
    path: PathBuf,
    pub settings: Settings,
    dirty: bool,
    /// The last flush failed, so a persistent failure logs once, not every flush.
    failing: bool,
}

/// Shared by commands and the monitors' background tasks. Never hold the lock across `.await`.
pub type SharedStore = Arc<Mutex<Store>>;

/// Locks `m`, ignoring poisoning: one panicked holder must not lock everyone else out.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Parses a config file's bytes, ignoring a UTF-8 BOM. The error never quotes the file.
fn parse(bytes: &[u8]) -> Result<Map<String, Value>, serde_json::Error> {
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
}

/// Reads an Electron config for import, read-only. `None` when missing or unparseable.
fn read_import(path: &Path) -> Option<Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => match parse(&bytes) {
            Ok(map) => Some(map),
            Err(e) => {
                eprintln!("[store] skipping import of {}: {e}", path.display());
                None
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            eprintln!("[store] cannot read {}: {e}", path.display());
            None
        }
    }
}

impl Store {
    /// Loads `dir/config.json`. With no file yet, imports the first parseable file of
    /// `imports` and saves it. A corrupt file moves to `config.json.bak`.
    pub fn load(dir: &Path, imports: &[PathBuf]) -> Store {
        let mut store = Store { path: dir.join("config.json"), settings: Settings::default(), dirty: false, failing: false };
        match fs::read(&store.path) {
            Ok(bytes) => match parse(&bytes) {
                Ok(map) => store.settings.merge(map),
                Err(e) => {
                    let bak = store.path.with_extension("json.bak");
                    eprintln!("[store] {} is not valid JSON ({e}); moving it to {}", store.path.display(), bak.display());
                    if let Err(e) = fs::rename(&store.path, &bak) {
                        eprintln!("[store] failed to move {} to {}: {e}", store.path.display(), bak.display());
                    }
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some((from, map)) = imports.iter().find_map(|p| read_import(p).map(|m| (p, m))) {
                    store.settings.merge(map);
                    eprintln!("[store] imported settings from {}", from.display());
                    if let Err(e) = store.save() {
                        eprintln!("[store] failed to save imported settings: {e}");
                    }
                }
            }
            Err(e) => eprintln!("[store] cannot read {}: {e}", store.path.display()),
        }
        // The YouTube API key is no longer used: drop a stored one so it leaves the file.
        if store.settings.extra.remove("apiKey").is_some() {
            store.mark_dirty();
        }
        store
    }

    /// Writes a temp file in the same folder, then renames it over `config.json`.
    pub fn save(&mut self) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&self.settings)?)?;
        fs::rename(&tmp, &self.path)?;
        self.dirty = false;
        Ok(())
    }

    /// Monitors call this after a real change instead of saving; `flush` writes it later.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Saves only if something changed since the last save. Called by the flusher and on exit.
    pub fn flush(&mut self) {
        if !self.dirty {
            return;
        }
        match (self.save(), self.failing) {
            (Ok(()), true) => eprintln!("[store] saving works again"),
            (Err(e), false) => eprintln!("[store] failed to save, will keep retrying: {e}"),
            _ => {}
        }
        self.failing = self.dirty;
    }
}

/// Electron's config files, packaged path first.
pub fn electron_config_paths() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
    ["Controller Notify", "controller-notify"]
        .iter()
        .map(|dir| Path::new(&appdata).join(dir).join("config.json"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cn-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_keys_get_defaults() {
        let dir = temp_dir("missing");
        fs::write(dir.join("config.json"), r#"{"channelId":"UC1"}"#).unwrap();
        let s = Store::load(&dir, &[]).settings;
        assert_eq!(s.channel_id, "UC1");
        assert_eq!(s.popup_corner, "bottom-right");
        assert_eq!(s.auto_hide_duration, 10000);
        assert_eq!(s.football_leagues, ["PL", "PD", "BL1", "CL"]);
        assert_eq!(s.match_reminder_minutes, 15);
        assert!(s.show_notifications && s.football_enabled && !s.launch_at_startup);
        assert_eq!(s.theme, None);
    }

    #[test]
    fn unknown_keys_survive_round_trip() {
        let dir = temp_dir("unknown");
        fs::write(dir.join("config.json"), r#"{"theme":"blue","notificationHistory":[{"videoId":"x"}],"footballFixtures":{"a":1}}"#).unwrap();
        Store::load(&dir, &[]).save().unwrap();
        let s = Store::load(&dir, &[]).settings;
        assert_eq!(s.theme.as_deref(), Some("blue"));
        assert_eq!(s.extra["notificationHistory"], json!([{"videoId":"x"}]));
        assert_eq!(s.extra["footballFixtures"], json!({"a":1}));
    }

    #[test]
    fn bom_is_stripped() {
        let dir = temp_dir("bom");
        fs::write(dir.join("config.json"), b"\xEF\xBB\xBF{\"channelId\":\"UC2\"}").unwrap();
        assert_eq!(Store::load(&dir, &[]).settings.channel_id, "UC2");
        assert!(!dir.join("config.json.bak").exists());
    }

    #[test]
    fn corrupt_json_moves_to_bak() {
        let dir = temp_dir("corrupt");
        fs::write(dir.join("config.json.bak"), "older").unwrap();
        fs::write(dir.join("config.json"), "{not json").unwrap();
        let store = Store::load(&dir, &[]);
        assert_eq!(store.settings, Settings::default());
        assert!(!dir.join("config.json").exists());
        assert_eq!(fs::read_to_string(dir.join("config.json.bak")).unwrap(), "{not json");
    }

    #[test]
    fn import_takes_first_parseable_and_leaves_sources() {
        let dir = temp_dir("import");
        let (bad, good, later) = (dir.join("a.json"), dir.join("b.json"), dir.join("c.json"));
        fs::write(&bad, "{oops").unwrap();
        fs::write(&good, r#"{"channelId":"UC3","extraKey":true}"#).unwrap();
        fs::write(&later, r#"{"channelId":"UC4"}"#).unwrap();
        let missing = dir.join("missing.json");
        let tauri = dir.join("tauri");
        let s = Store::load(&tauri, &[missing, bad.clone(), good.clone(), later]).settings;
        assert_eq!(s.channel_id, "UC3");
        assert_eq!(fs::read_to_string(&bad).unwrap(), "{oops");
        assert_eq!(fs::read_to_string(&good).unwrap(), r#"{"channelId":"UC3","extraKey":true}"#);
        // Saved on import, so the next start reads the Tauri file.
        assert_eq!(Store::load(&tauri, &[]).settings.extra["extraKey"], json!(true));
    }

    #[test]
    fn flush_retries_until_the_save_works() {
        let dir = temp_dir("flush");
        // A folder where config.json goes makes every save fail.
        fs::create_dir_all(dir.join("config.json")).unwrap();
        let mut store = Store::load(&dir, &[]);
        store.mark_dirty();
        store.flush();
        store.flush();
        assert!(store.dirty && store.failing);
        fs::remove_dir_all(dir.join("config.json")).unwrap();
        store.flush();
        assert!(!store.dirty && !store.failing);
        assert!(dir.join("config.json").is_file());
    }

    #[test]
    fn reminder_minutes_is_capped_and_theme_defaults_to_pink() {
        let s = Settings { match_reminder_minutes: u64::MAX, ..Settings::default() };
        assert_eq!(s.reminder_minutes(), 1440);
        assert_eq!(s.theme(), "pink");
    }

    #[test]
    fn music_settings_default_on_and_duration_is_clamped() {
        let s = Store::load(&temp_dir("music"), &[]).settings;
        assert!(s.music_popups && s.music_players.chrome && s.music_players.spotify);
        assert_eq!(s.music_popup_ms(), 5000);
        let mut s = Settings::default();
        s.merge(json!({"musicPlayers": {"chrome": false}, "musicPopupDuration": 0}).as_object().unwrap().clone());
        assert_eq!(s.music_players, MusicPlayers { chrome: false, spotify: true, apple: true });
        assert_eq!(s.music_popup_ms(), 2000);
        s.music_popup_duration = u64::MAX;
        assert_eq!(s.music_popup_ms(), 60_000);
    }

    #[test]
    fn battery_is_off_only_when_nothing_uses_it() {
        let mut s = Settings::default();
        assert!(s.battery_on() && !s.battery_popup);
        s.battery_display = "off".into();
        assert!(!s.battery_on());
        s.battery_popup = true;
        assert!(s.battery_on());
    }

    #[test]
    fn merge_drops_only_the_invalid_key() {
        let mut s = Settings::default();
        let patch = json!({"autoHideDuration": null, "channelId": "UC5", "theme": "green"});
        s.merge(patch.as_object().unwrap().clone());
        assert_eq!(s.auto_hide_duration, 10000);
        assert_eq!(s.channel_id, "UC5");
        assert_eq!(s.theme.as_deref(), Some("green"));
    }
}
