//! Windows' media sessions (Chrome, Spotify, ...): the current song for Settings, and a song
//! popup when a ticked player starts a new song.

use crate::events::{Emit, Event};
use crate::fullscreen;
use crate::store::{lock, Settings, SharedStore};
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Props,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;

/// Players fire several events for one song (the art arrives late): read once they settle.
const DEBOUNCE: Duration = Duration::from_millis(400);
/// Bigger art is dropped rather than sent to a window. Full-size covers can pass 1 MB.
const MAX_ART: u64 = 4 * 1024 * 1024;
/// How often, and how far apart, a new song's art is read before settling for none.
const ART_TRIES: usize = 5;
const ART_WAIT: Duration = Duration::from_millis(400);

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub player: &'static str,
    pub app_id: String,
    pub playing: bool,
    /// A `data:` URL, or empty.
    pub thumbnail: String,
}

/// What makes a song new: the art and the play state are not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub app_id: String,
    pub title: String,
    pub artist: String,
}

impl Track {
    pub fn song(&self) -> Song {
        Song { app_id: self.app_id.clone(), title: self.title.clone(), artist: self.artist.clone() }
    }
}

/// Shared with the commands and the popup queue.
#[derive(Default)]
pub struct MusicState {
    manager: OnceLock<Manager>,
    /// Windows' current session, the one the media keys control.
    current: Mutex<Option<Track>>,
    /// The song of every session that is playing now.
    playing: Mutex<Vec<Song>>,
}

pub type Music = Arc<MusicState>;

impl MusicState {
    pub fn current(&self) -> Option<Track> {
        lock(&self.current).clone()
    }

    pub fn is_playing(&self, song: &Song) -> bool {
        lock(&self.playing).contains(song)
    }

    /// Play/Pause, Next or Previous on the current session.
    pub async fn control(&self, action: &str) -> Result<(), String> {
        if !matches!(action, "toggle" | "next" | "prev") {
            return Err(format!("music_control: unknown action {action}"));
        }
        let manager = self.manager.get().ok_or("music_control: media controls are unavailable")?;
        let session = manager.GetCurrentSession().map_err(|_| "music_control: nothing is playing".to_string())?;
        let op = match action {
            "toggle" => session.TryTogglePlayPauseAsync(),
            "next" => session.TrySkipNextAsync(),
            _ => session.TrySkipPreviousAsync(),
        };
        let done = async { op?.await }.await.map_err(|e| format!("music_control {action} failed: {e:?}"))?;
        if !done {
            eprintln!("[music] the player refused {action}");
        }
        Ok(())
    }
}

/// `chrome`, `spotify` (desktop or Store app), `apple` (the Apple Music Windows app) or `other`.
pub fn player_of(app_id: &str) -> &'static str {
    let id = app_id.to_ascii_lowercase();
    if id.contains("spotify") {
        "spotify"
    } else if id.contains("applemusic") {
        "apple"
    } else if id.contains("chrome") {
        "chrome"
    } else {
        "other"
    }
}

/// Song popups on, the player ticked, and the player not the window in front.
pub fn popup_wanted(s: &Settings, player: &str, foreground_exe: Option<&str>) -> bool {
    let (ticked, exe) = match player {
        "chrome" => (s.music_players.chrome, "chrome.exe"),
        "spotify" => (s.music_players.spotify, "spotify.exe"),
        "apple" => (s.music_players.apple, "AppleMusic.exe"),
        _ => return false,
    };
    s.show_notifications && s.music_popups && ticked && !foreground_exe.is_some_and(|f| f.eq_ignore_ascii_case(exe))
}

fn popup_payload(t: &Track, ms: u64) -> Value {
    json!({
        "type": "music",
        "title": t.title,
        "channelTitle": t.artist,
        "thumbnail": t.thumbnail,
        // Empty, so the custom controller image never covers the art.
        "controllerImage": "",
        "autoHideDuration": ms,
    })
}

/// The last song announced per player app.
#[derive(Default)]
struct Announced(HashMap<String, Song>);

impl Announced {
    /// True once per song per app: a late thumbnail or a pause keeps the same song.
    fn is_new(&mut self, song: &Song) -> bool {
        if self.0.get(&song.app_id) == Some(song) {
            return false;
        }
        self.0.insert(song.app_id.clone(), song.clone());
        true
    }
}

/// Starts the watcher. Without media controls (Windows N), it logs once and the app goes on.
pub fn start(store: SharedStore, music: Music, emit: Emit) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = run(store, music, emit).await {
            eprintln!("[music] media watcher stopped: {e:?}");
        }
    });
}

/// Each signal says whether the session list changed. Handlers only send: they run on WinRT threads.
fn signal<S, A>(tx: &UnboundedSender<bool>, sessions: bool) -> TypedEventHandler<S, A>
where
    S: windows::core::RuntimeType + 'static,
    A: windows::core::RuntimeType + 'static,
{
    let tx = tx.clone();
    // A send fails only once the watcher is gone, which already logged why.
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(sessions);
        Ok(())
    })
}

fn sessions(manager: &Manager) -> Vec<Session> {
    match manager.GetSessions() {
        Ok(list) => list.into_iter().collect(),
        Err(e) => {
            eprintln!("[music] GetSessions failed: {e:?}");
            Vec::new()
        }
    }
}

type Watched = Vec<(Session, i64, i64)>;

fn watch(manager: &Manager, tx: &UnboundedSender<bool>) -> Watched {
    let mut watched = Vec::new();
    for s in sessions(manager) {
        let props = s.MediaPropertiesChanged(&signal(tx, false));
        let playback = s.PlaybackInfoChanged(&signal(tx, false));
        match (props, playback) {
            (Ok(p), Ok(b)) => watched.push((s, p, b)),
            (p, b) => eprintln!("[music] failed to watch a session: {:?} {:?}", p.err(), b.err()),
        }
    }
    watched
}

fn unwatch(watched: Watched) {
    for (s, p, b) in watched {
        if let Err(e) = s.RemoveMediaPropertiesChanged(p).and_then(|_| s.RemovePlaybackInfoChanged(b)) {
            eprintln!("[music] failed to unwatch a session: {e:?}");
        }
    }
}

async fn run(store: SharedStore, music: Music, emit: Emit) -> windows::core::Result<()> {
    let manager = Manager::RequestAsync()?.await?;
    let (tx, mut rx) = unbounded_channel();
    manager.SessionsChanged(&signal(&tx, true))?;
    manager.CurrentSessionChanged(&signal(&tx, false))?;
    // Set once: this task is the only writer.
    let _ = music.manager.set(manager.clone());
    let mut watched = Vec::new();
    let mut announced = Announced::default();
    let mut sessions_changed = true;
    let mut first = true;
    loop {
        if sessions_changed {
            unwatch(std::mem::take(&mut watched));
            watched = watch(&manager, &tx);
        }
        pass(&manager, &store, &music, &emit, &mut announced, first).await;
        first = false;
        // `tx` lives here, so the channel never closes.
        let Some(mut changed) = rx.recv().await else { return Ok(()) };
        tokio::time::sleep(DEBOUNCE).await;
        while let Ok(c) = rx.try_recv() {
            changed |= c;
        }
        sessions_changed = changed;
    }
}

/// Reads every session: records what plays, sends the current track to Settings when it
/// changes, and asks for a popup for each newly playing song. The first pass only records.
async fn pass(manager: &Manager, store: &SharedStore, music: &MusicState, emit: &Emit, announced: &mut Announced, first: bool) {
    let mut present = HashSet::new();
    let mut playing = Vec::new();
    let mut fresh = Vec::new();
    for s in sessions(manager) {
        let track = match read(&s).await {
            Ok((track, _)) => track,
            Err(e) => {
                eprintln!("[music] failed to read a session: {e:?}");
                continue;
            }
        };
        present.insert(track.app_id.clone());
        if !track.playing || track.title.is_empty() {
            continue;
        }
        let song = track.song();
        if announced.is_new(&song) && !first {
            fresh.push((s, track));
        }
        playing.push(song);
    }
    announced.0.retain(|app_id, _| present.contains(app_id));
    *lock(&music.playing) = playing;

    // No current session is an error from Windows, and the normal idle state.
    let current = match manager.GetCurrentSession() {
        Ok(s) => match read(&s).await {
            Ok((mut t, props)) => {
                t.thumbnail = art(&props).await;
                Some(t)
            }
            Err(e) => {
                eprintln!("[music] failed to read the current session: {e:?}");
                None
            }
        },
        Err(_) => None,
    };
    let new_song = lock(&music.current).as_ref().map(Track::song) != current.as_ref().map(Track::song);
    set_current(music, emit, current.clone());

    let mut settled = None;
    for (s, mut track) in fresh {
        let foreground = fullscreen::foreground_exe();
        let ms = {
            let s = &lock(store).settings;
            popup_wanted(s, track.player, foreground.as_deref()).then(|| s.music_popup_ms())
        };
        let Some(ms) = ms else { continue };
        // The next pass handles a song that replaced this one meanwhile.
        let Some(art) = late_art(&s, &track.song()).await else { continue };
        track.thumbnail = art;
        emit(Event::MusicPopup(track.song(), popup_payload(&track, ms)));
        settled = Some((track.song(), track.thumbnail));
    }

    // Shown without art above: fill it in once it is there.
    let Some(mut track) = current.filter(|t| new_song && t.playing && t.thumbnail.is_empty()) else { return };
    let art = match settled {
        Some((song, art)) if song == track.song() => Some(art),
        _ => match manager.GetCurrentSession() {
            Ok(s) => late_art(&s, &track.song()).await,
            Err(_) => None,
        },
    };
    if let Some(art) = art.filter(|a| !a.is_empty()) {
        track.thumbnail = art;
        set_current(music, emit, Some(track));
    }
}

/// Stores the current track, and tells Settings when it changed.
fn set_current(music: &MusicState, emit: &Emit, track: Option<Track>) {
    let changed = {
        let mut c = lock(&music.current);
        let changed = *c != track;
        c.clone_from(&track);
        changed
    };
    if changed {
        emit(Event::MusicTrack(serde_json::to_value(&track).unwrap_or(Value::Null)));
    }
}

/// The art of `song`, waiting for players that send it after the title. Empty when none comes,
/// `None` when the player moved on to another song.
async fn late_art(s: &Session, song: &Song) -> Option<String> {
    settle(|| async {
        match read(s).await {
            Ok((t, props)) if t.song() == *song => Some(art(&props).await),
            Ok(_) => None,
            Err(e) => {
                eprintln!("[music] failed to read a session for its art: {e:?}");
                Some(String::new())
            }
        }
    })
    .await
}

async fn settle<F: Future<Output = Option<String>>>(read: impl Fn() -> F) -> Option<String> {
    let mut art = read().await?;
    for _ in 1..ART_TRIES {
        if !art.is_empty() {
            break;
        }
        tokio::time::sleep(ART_WAIT).await;
        art = read().await?;
    }
    Some(art)
}

async fn read(s: &Session) -> windows::core::Result<(Track, Props)> {
    let app_id = s.SourceAppUserModelId()?.to_string();
    let props = s.TryGetMediaPropertiesAsync()?.await?;
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
    let track = Track {
        title: props.Title()?.to_string(),
        artist: props.Artist()?.to_string(),
        player: player_of(&app_id),
        app_id,
        playing,
        thumbnail: String::new(),
    };
    Ok((track, props))
}

/// The album art as a data URL; empty when there is none, it is too big, or reading fails.
async fn art(props: &Props) -> String {
    // A song without art has a null thumbnail, which Windows reports as an error.
    let open = match props.Thumbnail() {
        Ok(thumbnail) => thumbnail.OpenReadAsync(),
        Err(_) => return String::new(),
    };
    // The stream interfaces aren't Send: none may live across an await.
    let read = async {
        let (reader, size, mime) = {
            let stream = open?.await?;
            (DataReader::CreateDataReader(&stream)?, stream.Size()?, stream.ContentType()?.to_string())
        };
        if size == 0 || size > MAX_ART {
            eprintln!("[music] album art skipped: {size} bytes");
            return Ok(String::new());
        }
        let n = reader.LoadAsync(size as u32)?.await?;
        let mut bytes = vec![0; n as usize];
        reader.ReadBytes(&mut bytes)?;
        let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".into() };
        windows::core::Result::Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    };
    read.await.unwrap_or_else(|e| {
        eprintln!("[music] failed to read the album art: {e:?}");
        String::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(app_id: &str, title: &str, thumbnail: &str) -> Track {
        Track {
            title: title.into(),
            artist: "Artist".into(),
            player: player_of(app_id),
            app_id: app_id.into(),
            playing: true,
            thumbnail: thumbnail.into(),
        }
    }

    #[test]
    fn player_of_knows_chrome_and_both_spotify_apps() {
        assert_eq!(player_of("Spotify.exe"), "spotify");
        assert_eq!(player_of("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "spotify");
        assert_eq!(player_of("Chrome"), "chrome");
        assert_eq!(player_of("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"), "apple");
        assert_eq!(player_of("AppleMusic.exe"), "apple");
        assert_eq!(player_of("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "other");
        assert_eq!(player_of(""), "other");
    }

    #[test]
    fn a_song_is_announced_once_per_player() {
        let mut a = Announced::default();
        assert!(a.is_new(&track("Spotify.exe", "One", "").song()));
        assert!(!a.is_new(&track("Spotify.exe", "One", "").song()), "same song");
        assert!(!a.is_new(&track("Spotify.exe", "One", "data:image/jpeg;base64,AA==").song()), "late thumbnail");
        assert!(a.is_new(&track("Spotify.exe", "Two", "").song()), "new song");
        assert!(a.is_new(&track("Chrome", "Two", "").song()), "same song, other player");
    }

    #[test]
    fn art_that_comes_late_is_waited_for() {
        let run = |answers: &[Option<&str>]| {
            let left = std::cell::RefCell::new(answers.iter().map(|a| a.map(String::from)).collect::<Vec<_>>().into_iter());
            tauri::async_runtime::block_on(settle(|| std::future::ready(left.borrow_mut().next().expect("no more reads"))))
        };
        assert_eq!(run(&[Some("art")]).as_deref(), Some("art"), "at once");
        assert_eq!(run(&[Some(""), Some("art")]).as_deref(), Some("art"), "late");
        assert_eq!(run(&[Some(""), None]), None, "another song started");
        assert_eq!(run(&[Some(""); ART_TRIES]).as_deref(), Some(""), "never came");
    }

    #[test]
    fn popup_needs_the_switch_a_ticked_player_and_the_player_behind() {
        let on = Settings::default();
        assert!(popup_wanted(&on, "spotify", Some("Code.exe")));
        assert!(popup_wanted(&on, "chrome", None));
        assert!(popup_wanted(&on, "apple", Some("chrome.exe")));
        assert!(!popup_wanted(&on, "apple", Some("AppleMusic.exe")), "Apple Music in front");
        assert!(!popup_wanted(&on, "other", None), "only listed players");

        let off = Settings { music_popups: false, ..Settings::default() };
        assert!(!popup_wanted(&off, "spotify", None), "switch off");
        let muted = Settings { show_notifications: false, ..Settings::default() };
        assert!(!popup_wanted(&muted, "spotify", None), "tray notifications off");

        let mut unticked = Settings::default();
        unticked.music_players.spotify = false;
        assert!(!popup_wanted(&unticked, "spotify", None), "player unticked");
        assert!(popup_wanted(&unticked, "chrome", None));

        assert!(!popup_wanted(&on, "spotify", Some("Spotify.exe")), "player in front");
        assert!(!popup_wanted(&on, "chrome", Some("chrome.exe")), "player in front");
    }

    #[test]
    fn control_rejects_unknown_actions_and_works_without_media_controls() {
        let music = MusicState::default();
        let bogus = tauri::async_runtime::block_on(music.control("stop"));
        assert!(bogus.is_err_and(|e| e.contains("unknown action")));
        let toggle = tauri::async_runtime::block_on(music.control("toggle"));
        assert!(toggle.is_err_and(|e| e.contains("unavailable")));
    }

    #[test]
    fn popup_payload_shows_the_art_not_the_controller_image() {
        let p = popup_payload(&track("Chrome", "Song", "data:x"), 5000);
        assert_eq!(
            p,
            json!({ "type": "music", "title": "Song", "channelTitle": "Artist", "thumbnail": "data:x", "controllerImage": "", "autoHideDuration": 5000 })
        );
    }
}
