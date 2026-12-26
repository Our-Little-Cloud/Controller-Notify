//! Ported from src/main/liveMonitor.js (Phase 5).
//!
//! A sweep checks every channel once per 20 minutes, spread across the interval. `tick` checks
//! the channels that are due and returns, so the scheduler calls it every ~30 s. Results are
//! written back by channel id under the store lock (bug 1), and the lock is never held across
//! `.await`.

use crate::channels::migrate_channels_store;
use crate::events::{Emit, Event};
use crate::store::{lock, Settings, SharedStore, Store};
use crate::youtube::{self, LiveStatus, Unified, YoutubeError};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const HISTORY_KEY: &str = "notificationHistory";
const MAX_HISTORY: usize = 50;
const INTERVAL: TimeDelta = TimeDelta::minutes(20);
const MIN_PACE: Duration = Duration::from_millis(300);
const THROTTLE_BACKOFF: TimeDelta = TimeDelta::minutes(5);
/// Ticks come every 30 s, so a sweep later than this (and than one slot) means the PC slept.
const LATE: TimeDelta = TimeDelta::minutes(1);

/// The YouTube check and the pause between checks, so tests run without network or real sleeps.
pub trait Provider: Send + Sync {
    fn check(&self, api_key: &str, channel_id: &str, channel_url: &str) -> impl Future<Output = Result<Unified, YoutubeError>> + Send;
    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send;
}

pub struct YouTube;

impl Provider for YouTube {
    async fn check(&self, api_key: &str, channel_id: &str, channel_url: &str) -> Result<Unified, YoutubeError> {
        youtube::check_live_status_unified(api_key, channel_id, channel_url).await
    }
    async fn sleep(&self, d: Duration) {
        tokio::time::sleep(d).await
    }
}

struct Sweep {
    queue: VecDeque<String>,
    spacing: TimeDelta,
    next_at: DateTime<Utc>,
    manual: bool,
}

struct State {
    sweep: Option<Sweep>,
    next_sweep: Option<DateTime<Utc>>,
    last_checked: Option<i64>,
    status: &'static str,
    error: Option<&'static str>,
    api_blocked_until: Option<DateTime<Utc>>,
}

/// An upcoming stream's start, and its title and channel title until the reminder fires. Kept
/// until the start passes, so later sweeps that still see the stream don't re-add it.
type Reminder = (DateTime<Utc>, Option<(String, String)>);

pub struct LiveMonitor<P> {
    store: SharedStore,
    provider: P,
    emit: Emit,
    busy: AtomicBool,
    state: Mutex<State>,
    reminders: Mutex<HashMap<String, Reminder>>,
}

/// Holds `busy` for one sweep step, so ticks and `check_now` never overlap.
struct Busy<'a>(&'a AtomicBool);

impl<'a> Busy<'a> {
    fn take(flag: &'a AtomicBool) -> Option<Self> {
        (!flag.swap(true, Ordering::AcqRel)).then_some(Busy(flag))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// `span` divided across `n` channels, at least `MIN_PACE` apart.
fn spacing(span: TimeDelta, n: usize) -> TimeDelta {
    (span / i32::try_from(n).unwrap_or(i32::MAX)).max(TimeDelta::from_std(MIN_PACE).unwrap_or_default())
}

/// 300 ms plus up to 300 ms of jitter, so requests don't arrive on a fixed beat.
fn pace() -> Duration {
    let r = std::collections::hash_map::RandomState::new().hash_one(());
    MIN_PACE + MIN_PACE.mul_f64((r % 1000) as f64 / 1000.0)
}

/// The API quota resets at midnight Pacific time. 08:00 UTC is midnight PST, an hour late in
/// summer, so the API is never retried before the reset.
fn next_quota_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    let reset = now.date_naive().and_time(chrono::NaiveTime::MIN).and_utc() + TimeDelta::hours(8);
    if reset > now { reset } else { reset + TimeDelta::days(1) }
}

fn history(s: &mut Settings) -> &mut Vec<Value> {
    let v = s.extra.entry(HISTORY_KEY).or_insert_with(|| json!([]));
    if !v.is_array() {
        *v = json!([]);
    }
    match v {
        Value::Array(a) => a,
        _ => unreachable!("set to an array above"),
    }
}

fn add_to_history(s: &mut Settings, stream: &Value, now: DateTime<Utc>) {
    let h = history(s);
    if h.iter().any(|item| item["videoId"] == stream["videoId"]) {
        return;
    }
    h.insert(0, json!({
        "videoId": stream["videoId"],
        "title": stream["title"],
        "channelTitle": stream["channelTitle"],
        "thumbnail": stream["thumbnail"],
        "timestamp": now.timestamp_millis(),
        "clicked": false,
    }));
    h.truncate(MAX_HISTORY);
}

fn is_live(c: &Value) -> bool {
    c["isLive"] == true && !c["currentStream"].is_null()
}

impl<P: Provider> LiveMonitor<P> {
    pub fn new(store: SharedStore, provider: P, emit: Emit) -> Self {
        LiveMonitor {
            store,
            provider,
            emit,
            busy: AtomicBool::new(false),
            state: Mutex::new(State {
                sweep: None,
                next_sweep: None,
                last_checked: None,
                status: "idle",
                error: None,
                api_blocked_until: None,
            }),
            reminders: Mutex::new(HashMap::new()),
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Fires due stream reminders, starts a sweep every 20 minutes (the first at once), and checks
    /// the channels that are due by `now`.
    pub async fn tick(&self, now: DateTime<Utc>) {
        self.fire_reminders(now);
        let Some(_busy) = Busy::take(&self.busy) else { return };
        let due = {
            let mut st = self.state();
            let rest = st.next_sweep.map(|t| t - now).filter(|d| *d > TimeDelta::zero()).unwrap_or(INTERVAL);
            // After sleep the overdue channels would fire back-to-back: spread the rest again.
            if let Some(sw) = st.sweep.as_mut().filter(|sw| !sw.spacing.is_zero() && now - sw.next_at > sw.spacing.max(LATE)) {
                sw.spacing = spacing(rest, sw.queue.len());
                sw.next_at = now;
            }
            st.sweep.is_none() && st.next_sweep.is_none_or(|t| now >= t)
        };
        if !due || self.start_sweep(now, false, true) {
            self.process(now).await;
        }
    }

    /// `checkNow(manual)`: checks every channel now, 300 ms apart. `manual` re-sends popups for
    /// channels already live. Returns at once with the current status while a check is running.
    pub async fn check_now(&self, manual: bool, now: DateTime<Utc>) -> Value {
        if let Some(_busy) = Busy::take(&self.busy) {
            if self.start_sweep(now, manual, false) {
                self.process(now).await;
            }
        }
        self.get_status()
    }

    /// `getStatus`. `liveChannels` holds the channels themselves, each with its `currentStream`,
    /// so readers get the channel's title, handle and url (bug 4).
    pub fn get_status(&self) -> Value {
        let (last_checked, status, error) = {
            let st = self.state();
            (st.last_checked, st.status, st.error)
        };
        let store = self.store();
        let s = &store.settings;
        let live: Vec<&Value> = s.channels.iter().filter(|c| is_live(c)).collect();
        json!({
            "isLive": !live.is_empty(),
            "streamData": live.first().map(|c| c["currentStream"].clone()),
            "liveChannels": live,
            "channels": s.channels,
            "lastChecked": last_checked,
            "status": status,
            "error": error,
            "channelUrl": s.channel_url,
            "channelId": s.channel_id,
        })
    }

    fn emit_status(&self) {
        (self.emit)(Event::LiveStatus(self.get_status()));
    }

    /// Queues every channel, muted ones included (bug 3), spread across the interval or 300 ms
    /// apart. `false` when there is nothing to check.
    fn start_sweep(&self, now: DateTime<Utc>, manual: bool, spread: bool) -> bool {
        let ids: VecDeque<String> = {
            let mut store = self.store();
            if store.settings.channels.is_empty() {
                let s = &store.settings;
                let migrated = migrate_channels_store(&[], &s.channel_id, &s.channel_url);
                if !migrated.is_empty() {
                    store.settings.channels = migrated;
                    store.mark_dirty();
                }
            }
            store.settings.channels.iter().filter_map(|c| c["id"].as_str()).map(String::from).collect()
        };
        let mut st = self.state();
        st.last_checked = Some(now.timestamp_millis());
        st.next_sweep = Some(now + INTERVAL);
        if ids.is_empty() {
            st.sweep = None;
            st.status = "not_configured";
            st.error = Some("No channels configured");
            drop(st);
            self.emit_status();
            return false;
        }
        let spacing = if spread { spacing(INTERVAL, ids.len()) } else { TimeDelta::zero() };
        st.sweep = Some(Sweep { queue: ids, spacing, next_at: now, manual });
        true
    }

    async fn process(&self, now: DateTime<Utc>) {
        let mut first = true;
        loop {
            let (id, manual, api_ok) = {
                let mut st = self.state();
                if st.api_blocked_until.is_some_and(|t| now >= t) {
                    st.api_blocked_until = None;
                }
                let api_ok = st.api_blocked_until.is_none();
                match &st.sweep {
                    Some(sw) if sw.next_at <= now => match sw.queue.front() {
                        Some(id) => (id.clone(), sw.manual, api_ok),
                        None => return,
                    },
                    _ => return,
                }
            };
            let args = {
                let store = self.store();
                let s = &store.settings;
                s.channels.iter().find(|c| c["id"] == id.as_str()).map(|c| {
                    let url = [&c["url"], &c["handle"]].into_iter().filter_map(Value::as_str).find(|u| !u.is_empty());
                    let key = if api_ok { s.api_key.clone() } else { String::new() };
                    (url.unwrap_or_default().to_string(), key)
                })
            };
            // Removed mid-sweep: skip it without a request.
            let Some((url, api_key)) = args else {
                self.advance();
                continue;
            };
            // Bug 13: pace between every pair of requests, failed ones included.
            if !first {
                self.provider.sleep(pace()).await;
            }
            first = false;
            match self.provider.check(&api_key, &id, &url).await {
                Ok(Unified { status, api_error }) => {
                    if api_error == Some(YoutubeError::QuotaExceeded) {
                        self.state().api_blocked_until = Some(next_quota_reset(now));
                    }
                    if let LiveStatus::Throttled { retry_after } = status {
                        let wait = retry_after.and_then(|d| TimeDelta::from_std(d).ok()).unwrap_or(THROTTLE_BACKOFF);
                        eprintln!("[live] YouTube is throttling; pausing the sweep for {} s", wait.num_seconds());
                        if let Some(sw) = &mut self.state().sweep {
                            sw.next_at = now + wait;
                        }
                        return;
                    }
                    self.apply(&id, status, manual, now);
                }
                Err(e) => eprintln!("[live] check of {id} failed: {e}"),
            }
            self.advance();
        }
    }

    /// Moves past the queue's front channel and ends the sweep after the last one.
    fn advance(&self) {
        let done = {
            let mut st = self.state();
            let Some(sw) = &mut st.sweep else { return };
            sw.queue.pop_front();
            sw.next_at += sw.spacing;
            sw.queue.is_empty()
        };
        if done {
            let any_live = self.store().settings.channels.iter().any(is_live);
            let mut st = self.state();
            st.sweep = None;
            st.status = if any_live { "live" } else { "offline" };
            st.error = None;
            drop(st);
            self.emit_status();
        }
    }

    /// Writes one result into the channel with `id`, if it still exists, and emits what changed.
    fn apply(&self, id: &str, status: LiveStatus, manual: bool, now: DateTime<Utc>) {
        let mut popups = Vec::new();
        let live_changed = {
            let mut store = self.store();
            let s = &mut store.settings;
            let (theme, show) = (s.theme().to_string(), s.show_notifications);
            let Some(ch) = s.channels.iter_mut().find(|c| c["id"] == id).and_then(Value::as_object_mut) else { return };
            let before = ch.clone();
            let enabled = ch.get("enabled") != Some(&Value::Bool(false));
            let mut new_stream = None;
            match status {
                LiveStatus::Live(l) => {
                    let stream = json!({
                        "isLive": true,
                        "videoId": l.video_id,
                        "title": l.title,
                        "channelTitle": l.channel_title,
                        "thumbnail": l.thumbnail,
                        "publishedAt": l.published_at,
                    });
                    if manual || ch.get("lastLiveVideoId").and_then(Value::as_str) != Some(&l.video_id) {
                        ch.insert("lastLiveVideoId".into(), l.video_id.into());
                        new_stream = Some(stream.clone());
                    }
                    ch.insert("isLive".into(), true.into());
                    ch.insert("currentStream".into(), stream);
                }
                other => {
                    if let (LiveStatus::Upcoming(u), true) = (&other, enabled) {
                        let title = ch.get("title").and_then(Value::as_str).unwrap_or_default().to_string();
                        lock(&self.reminders).entry(u.video_id.clone()).or_insert((u.start_time, Some((u.title.clone(), title))));
                    }
                    ch.insert("isLive".into(), false.into());
                    ch.insert("currentStream".into(), Value::Null);
                }
            }
            let changed = *ch != before;
            let live_changed = before.get("isLive") != ch.get("isLive");
            // Bug 3: a muted channel's status updates, but it gets no popup or history entry.
            if let (Some(stream), true) = (new_stream, enabled) {
                add_to_history(s, &stream, now);
                if show {
                    let mut payload = Map::from_iter([("theme".to_string(), Value::String(theme))]);
                    payload.extend(stream.as_object().cloned().unwrap_or_default());
                    popups.push(Value::Object(payload));
                }
            }
            if changed {
                store.mark_dirty();
            }
            live_changed
        };
        for p in popups {
            (self.emit)(Event::Popup(p));
        }
        if live_changed {
            self.emit_status();
        }
    }

    /// One "starts in N min" popup per upcoming stream, `matchReminderMinutes` before it starts.
    /// It reuses the stream popup payload, so the renderer needs no change.
    fn fire_reminders(&self, now: DateTime<Utc>) {
        let (theme, show, lead) = {
            let store = self.store();
            let s = &store.settings;
            (s.theme().to_string(), s.show_notifications, TimeDelta::minutes(s.reminder_minutes()))
        };
        let mut due = Vec::new();
        {
            let mut reminders = lock(&self.reminders);
            for (video_id, (start, r)) in reminders.iter_mut() {
                if now >= *start - lead {
                    if let Some((title, channel_title)) = r.take() {
                        due.push((video_id.clone(), *start, title, channel_title));
                    }
                }
            }
            reminders.retain(|_, (start, _)| *start > now);
        }
        for (video_id, start, title, channel_title) in due {
            // Missed while asleep or with notifications off: drop it silently.
            if start <= now || !show {
                continue;
            }
            let mins = ((start - now).num_seconds() + 59) / 60;
            (self.emit)(Event::Popup(json!({
                "theme": theme,
                "isLive": false,
                "videoId": video_id,
                "title": format!("Starts in {mins} min: {title}"),
                "channelTitle": channel_title,
                "thumbnail": format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"),
            })));
        }
    }

    pub fn get_history(&self) -> Value {
        Value::Array(history(&mut self.store().settings).clone())
    }

    pub fn clear_history(&self) {
        let mut store = self.store();
        history(&mut store.settings).clear();
        store.mark_dirty();
    }

    /// `deleteHistoryItem({ videoId, timestamp })`: drops entries matching either field.
    pub fn delete_history_item(&self, item: &Value) {
        let video_id = item["videoId"].as_str().filter(|v| !v.is_empty());
        let timestamp = item["timestamp"].as_i64().filter(|t| *t != 0);
        let mut store = self.store();
        history(&mut store.settings).retain(|h| {
            video_id.is_none_or(|v| h["videoId"] != v) && timestamp.is_none_or(|t| h["timestamp"].as_i64() != Some(t))
        });
        store.mark_dirty();
    }

    pub fn mark_history_clicked(&self, video_id: &str) {
        let mut store = self.store();
        if let Some(h) = history(&mut store.settings).iter_mut().find(|h| h["videoId"] == video_id) {
            h["clicked"] = true.into();
            store.mark_dirty();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::youtube::{LiveStream, UpcomingStream};
    use std::sync::{mpsc, Arc};

    type CheckFn = dyn Fn(&str, &str) -> Result<Unified, YoutubeError> + Send + Sync;

    /// Answers each check with `check(api_key, channel_id)` and records sleeps instead of sleeping.
    struct Fake {
        check: Box<CheckFn>,
        slept: Mutex<Vec<Duration>>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl Provider for Fake {
        fn check(&self, api_key: &str, channel_id: &str, _url: &str) -> impl Future<Output = Result<Unified, YoutubeError>> + Send {
            lock(&self.calls).push((api_key.into(), channel_id.into()));
            std::future::ready((self.check)(api_key, channel_id))
        }
        fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send {
            lock(&self.slept).push(d);
            std::future::ready(())
        }
    }

    struct Harness {
        m: Arc<LiveMonitor<Fake>>,
        events: Arc<Mutex<Vec<Event>>>,
        store: SharedStore,
    }

    impl Harness {
        fn popups(&self) -> Vec<Value> {
            lock(&self.events).iter().filter_map(|e| if let Event::Popup(p) = e { Some(p.clone()) } else { None }).collect()
        }
        fn channels(&self) -> Vec<Value> {
            lock(&self.store).settings.channels.clone()
        }
        fn calls(&self) -> Vec<(String, String)> {
            lock(&self.m.provider.calls).clone()
        }
    }

    fn harness(channels: Value, check: impl Fn(&str, &str) -> Result<Unified, YoutubeError> + Send + Sync + 'static) -> Harness {
        let dir = std::env::temp_dir().join("cn-live-monitor-test-never-saved");
        let mut s = Store::load(&dir, &[]);
        s.settings.api_key = String::new();
        s.settings.channels = channels.as_array().cloned().unwrap_or_default();
        let store: SharedStore = Arc::new(Mutex::new(s));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let emit: Emit = Arc::new(move |e| lock(&sink).push(e));
        let fake = Fake { check: Box::new(check), slept: Mutex::new(Vec::new()), calls: Mutex::new(Vec::new()) };
        Harness { m: Arc::new(LiveMonitor::new(store.clone(), fake, emit)), events, store }
    }

    fn ok(status: LiveStatus) -> Result<Unified, YoutubeError> {
        Ok(Unified { status, api_error: None })
    }

    fn live(video_id: &str, title: &str) -> Result<Unified, YoutubeError> {
        ok(LiveStatus::Live(LiveStream {
            video_id: video_id.into(),
            title: title.into(),
            channel_title: "Streamer One".into(),
            thumbnail: format!("https://img.youtube.com/vi/{video_id}/hqdefault.jpg"),
            published_at: "2026-12-26T10:00:00Z".into(),
        }))
    }

    fn t0() -> DateTime<Utc> {
        "2026-12-26T10:00:00Z".parse().unwrap()
    }

    fn one_channel() -> Value {
        json!([{ "id": "UC123", "handle": "@streamer1", "title": "Streamer One", "enabled": true, "isLive": false }])
    }

    fn run<F: Future>(f: F) -> F::Output {
        tauri::async_runtime::block_on(f)
    }

    #[test]
    fn tick_future_is_send() {
        fn assert_send<T: Send>(_: T) {}
        let h = harness(one_channel(), |_, _| ok(LiveStatus::Offline));
        assert_send(h.m.tick(t0()));
        assert_send(h.m.check_now(true, t0()));
    }

    // liveMonitor.test.js 1
    #[test]
    fn new_live_stream_pops_up_and_enters_history() {
        let h = harness(one_channel(), |_, _| live("vid999", "Championship Live Match"));
        let status = run(h.m.check_now(false, t0()));
        let popups = h.popups();
        assert_eq!(popups.len(), 1);
        assert_eq!(popups[0]["videoId"], "vid999");
        assert_eq!(popups[0]["theme"], "pink");
        assert_eq!(popups[0]["isLive"], true);
        assert_eq!(status["isLive"], true);
        assert_eq!(status["status"], "live");
        assert_eq!(status["liveChannels"].as_array().unwrap().len(), 1);
        let history = h.m.get_history();
        assert_eq!(history.as_array().unwrap().len(), 1);
        assert_eq!(history[0]["videoId"], "vid999");
        assert_eq!(history[0]["title"], "Championship Live Match");
        assert_eq!(history[0]["timestamp"], t0().timestamp_millis());
    }

    // liveMonitor.test.js 1
    #[test]
    fn same_video_id_pops_up_once() {
        let h = harness(one_channel(), |_, _| live("vid999", "Championship Live Match"));
        run(h.m.check_now(false, t0()));
        run(h.m.check_now(false, t0()));
        assert_eq!(h.popups().len(), 1);
    }

    // liveMonitor.test.js 2
    #[test]
    fn history_mark_clicked_delete_and_clear() {
        let h = harness(one_channel(), |_, _| live("videoA", "Stream A"));
        run(h.m.check_now(false, t0()));
        assert_eq!(h.m.get_history()[0]["clicked"], false);
        h.m.mark_history_clicked("videoA");
        assert_eq!(h.m.get_history()[0]["clicked"], true);
        h.m.delete_history_item(&json!({ "videoId": "other" }));
        assert_eq!(h.m.get_history().as_array().unwrap().len(), 1);
        h.m.delete_history_item(&json!({ "timestamp": t0().timestamp_millis() }));
        assert_eq!(h.m.get_history(), json!([]));
        run(h.m.check_now(true, t0()));
        h.m.clear_history();
        assert_eq!(h.m.get_history(), json!([]));
    }

    // liveMonitor.test.js 3
    #[test]
    fn no_channels_reports_not_configured() {
        let h = harness(json!([]), |_, _| ok(LiveStatus::Offline));
        let status = run(h.m.check_now(false, t0()));
        assert_eq!(status["status"], "not_configured");
        assert_eq!(status["isLive"], false);
        assert!(h.calls().is_empty());
    }

    #[test]
    fn legacy_channel_id_is_migrated_and_checked() {
        let h = harness(json!([]), |_, _| ok(LiveStatus::Offline));
        lock(&h.store).settings.channel_id = "UCaaaaaaaaaaaaaaaaaaaaaa".into();
        let status = run(h.m.check_now(false, t0()));
        assert_eq!(status["status"], "offline");
        assert_eq!(h.calls(), [(String::new(), "UCaaaaaaaaaaaaaaaaaaaaaa".to_string())]);
    }

    // liveMonitor.test.js 3
    #[test]
    fn offline_channel_reports_offline() {
        let h = harness(json!([{ "id": "UC123", "handle": "@offlineStreamer", "enabled": true }]), |_, _| ok(LiveStatus::Offline));
        let status = run(h.m.check_now(false, t0()));
        assert_eq!(status["status"], "offline");
        assert_eq!(status["isLive"], false);
        assert_eq!(status["streamData"], Value::Null);
    }

    // liveCheckRefresh.test.js 1
    #[test]
    fn manual_check_resends_popup_for_live_channel() {
        let h = harness(json!([{ "id": "UC123", "title": "Streamer One", "lastLiveVideoId": "newVid123" }]), |_, _| live("newVid123", "New Live Broadcast"));
        let status = run(h.m.check_now(true, t0()));
        assert_eq!(h.popups().len(), 1);
        assert_eq!(status["isLive"], true);
        assert_eq!(status["channels"][0]["isLive"], true);
        assert_eq!(status["channels"][0]["currentStream"]["videoId"], "newVid123");
    }

    #[test]
    fn show_notifications_off_means_no_popup() {
        let h = harness(one_channel(), |_, _| live("vid1", "Live"));
        lock(&h.store).settings.show_notifications = false;
        run(h.m.check_now(true, t0()));
        assert!(h.popups().is_empty());
        assert_eq!(h.m.get_history().as_array().unwrap().len(), 1, "history is kept, as in Electron");
    }

    // Bug 1
    #[test]
    fn channel_added_or_removed_mid_sweep_is_kept() {
        let store_slot: Arc<Mutex<Option<SharedStore>>> = Arc::new(Mutex::new(None));
        let slot = store_slot.clone();
        let channels = json!([{ "id": "UC1", "title": "One" }, { "id": "UC2", "title": "Two" }, { "id": "UC3", "title": "Three" }]);
        let h = harness(channels, move |_, id| {
            if id == "UC1" {
                // The user adds UC4 and removes UC3 while the sweep's request is in flight.
                let store = lock(&slot).clone().unwrap();
                let s = &mut lock(&store).settings;
                s.channels.push(json!({ "id": "UC4", "title": "Four" }));
                s.channels.retain(|c| c["id"] != "UC3");
            }
            live(&format!("v-{id}"), "Live")
        });
        *lock(&store_slot) = Some(h.store.clone());
        run(h.m.check_now(false, t0()));
        let ids: Vec<Value> = h.channels().iter().map(|c| c["id"].clone()).collect();
        assert_eq!(ids, [json!("UC1"), json!("UC2"), json!("UC4")]);
        assert_eq!(h.channels()[0]["isLive"], true);
        assert!(h.calls().iter().all(|(_, id)| id != "UC3"), "a removed channel is not requested");
    }

    #[test]
    fn get_status_does_not_wait_for_a_slow_check() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let rx = Mutex::new(release_rx);
        let h = harness(one_channel(), move |_, _| {
            started_tx.send(()).unwrap();
            lock(&rx).recv().unwrap();
            live("vid1", "Live")
        });
        let m = h.m.clone();
        let sweep = std::thread::spawn(move || run(m.check_now(false, t0())));
        started_rx.recv().unwrap();
        // The check is blocked mid-request; these must not wait for it.
        assert_eq!(h.m.get_status()["isLive"], false);
        assert_eq!(run(h.m.check_now(false, t0()))["isLive"], false, "an overlapping check returns at once");
        release_tx.send(()).unwrap();
        assert_eq!(sweep.join().unwrap()["isLive"], true);
        assert_eq!(h.calls().len(), 1);
    }

    // Bug 3
    #[test]
    fn muted_channel_is_polled_without_popup() {
        let h = harness(json!([{ "id": "UC1", "title": "Muted", "enabled": false }]), |_, _| live("vid1", "Live"));
        let status = run(h.m.check_now(false, t0()));
        assert_eq!(h.calls().len(), 1);
        assert_eq!(status["channels"][0]["isLive"], true);
        assert!(h.popups().is_empty());
        assert_eq!(h.m.get_history(), json!([]));
    }

    // Bug 4
    #[test]
    fn live_channels_carry_channel_and_stream() {
        let h = harness(json!([{ "id": "UC1", "title": "Channel Name", "handle": "@chan", "url": "https://www.youtube.com/@chan" }]), |_, _| live("vid1", "Stream Title"));
        let status = run(h.m.check_now(false, t0()));
        let ch = &status["liveChannels"][0];
        assert_eq!(ch["title"], "Channel Name");
        assert_eq!(ch["handle"], "@chan");
        assert_eq!(ch["url"], "https://www.youtube.com/@chan");
        assert_eq!(ch["currentStream"]["title"], "Stream Title");
        assert_eq!(status["streamData"]["videoId"], "vid1");
    }

    // Bug 13
    #[test]
    fn paces_after_every_channel_even_on_error() {
        let channels = json!([{ "id": "UC1" }, { "id": "UC2" }, { "id": "UC3" }]);
        let h = harness(channels, |_, id| if id == "UC1" { Err(YoutubeError::Timeout) } else { ok(LiveStatus::Offline) });
        run(h.m.check_now(false, t0()));
        let slept = lock(&h.m.provider.slept).clone();
        assert_eq!(slept.len(), 2);
        assert!(slept.iter().all(|d| *d >= MIN_PACE && *d < MIN_PACE * 2));
    }

    // Bug 13
    #[test]
    fn throttle_pauses_sweep_until_retry_after() {
        let throttled = Arc::new(AtomicBool::new(true));
        let flag = throttled.clone();
        let h = harness(json!([{ "id": "UC1" }, { "id": "UC2" }]), move |_, id| {
            if id == "UC2" && flag.load(Ordering::SeqCst) {
                return ok(LiveStatus::Throttled { retry_after: Some(Duration::from_secs(120)) });
            }
            ok(LiveStatus::Offline)
        });
        run(h.m.check_now(false, t0()));
        assert_eq!(h.calls().len(), 2);
        throttled.store(false, Ordering::SeqCst);
        run(h.m.tick(t0() + TimeDelta::seconds(119)));
        assert_eq!(h.calls().len(), 2, "still backing off");
        run(h.m.tick(t0() + TimeDelta::seconds(120)));
        assert_eq!(h.calls().iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["UC1", "UC2", "UC2"]);
        assert_eq!(h.m.get_status()["status"], "offline");
    }

    // Bug 14
    #[test]
    fn quota_exceeded_skips_api_until_reset() {
        let h = harness(json!([{ "id": "UC1" }]), |key, _| {
            Ok(Unified { status: LiveStatus::Offline, api_error: (!key.is_empty()).then_some(YoutubeError::QuotaExceeded) })
        });
        lock(&h.store).settings.api_key = "k".into();
        run(h.m.check_now(false, t0()));
        run(h.m.check_now(false, t0() + TimeDelta::hours(1)));
        // t0 is 10:00 UTC, so the reset is 08:00 UTC the next day.
        run(h.m.check_now(false, "2026-12-27T08:00:00Z".parse().unwrap()));
        let keys: Vec<String> = h.calls().into_iter().map(|c| c.0).collect();
        assert_eq!(keys, ["k", "", "k"]);
    }

    #[test]
    fn sweep_is_spread_across_the_interval() {
        let channels = json!([{ "id": "UC1" }, { "id": "UC2" }, { "id": "UC3" }, { "id": "UC4" }]);
        let h = harness(channels, |_, _| ok(LiveStatus::Offline));
        // Four channels: one due every 5 minutes.
        run(h.m.tick(t0()));
        assert_eq!(h.calls().len(), 1);
        run(h.m.tick(t0() + TimeDelta::minutes(4)));
        assert_eq!(h.calls().len(), 1);
        run(h.m.tick(t0() + TimeDelta::minutes(10)));
        assert_eq!(h.calls().len(), 3);
        run(h.m.tick(t0() + TimeDelta::minutes(15)));
        assert_eq!(h.calls().len(), 4);
        assert_eq!(h.m.get_status()["status"], "offline");
        run(h.m.tick(t0() + TimeDelta::minutes(19)));
        assert_eq!(h.calls().len(), 4, "the next sweep starts 20 minutes after the last");
        run(h.m.tick(t0() + TimeDelta::minutes(20)));
        assert_eq!(h.calls().len(), 5);
    }

    #[test]
    fn upcoming_stream_reminds_once_before_start() {
        let start = t0() + TimeDelta::minutes(40);
        let h = harness(json!([{ "id": "UC1", "title": "Channel" }]), move |_, _| {
            ok(LiveStatus::Upcoming(UpcomingStream { video_id: "up1".into(), title: "Big Stream".into(), start_time: start }))
        });
        run(h.m.tick(t0()));
        assert!(h.popups().is_empty());
        run(h.m.tick(t0() + TimeDelta::minutes(25) + TimeDelta::seconds(30)));
        let popups = h.popups();
        assert_eq!(popups.len(), 1);
        assert_eq!(popups[0]["title"], "Starts in 15 min: Big Stream");
        assert_eq!(popups[0]["channelTitle"], "Channel");
        assert_eq!(popups[0]["videoId"], "up1");
        run(h.m.tick(t0() + TimeDelta::minutes(30)));
        assert_eq!(h.popups().len(), 1, "a later sweep sees it again but does not remind twice");
        run(h.m.tick(start));
        assert!(lock(&h.m.reminders).is_empty(), "dropped once the stream starts");
    }

    #[test]
    fn huge_reminder_minutes_does_not_panic() {
        let start = t0() + TimeDelta::minutes(40);
        let h = harness(json!([{ "id": "UC1", "title": "Channel" }]), move |_, _| {
            ok(LiveStatus::Upcoming(UpcomingStream { video_id: "up1".into(), title: "Big Stream".into(), start_time: start }))
        });
        lock(&h.store).settings.match_reminder_minutes = u64::MAX;
        run(h.m.tick(t0()));
        run(h.m.tick(t0() + TimeDelta::minutes(1)));
        assert_eq!(h.popups()[0]["title"], "Starts in 39 min: Big Stream");
    }

    #[test]
    fn sweep_late_after_sleep_is_spread_again() {
        let channels = json!([{ "id": "UC1" }, { "id": "UC2" }, { "id": "UC3" }, { "id": "UC4" }]);
        let h = harness(channels, |_, _| ok(LiveStatus::Offline));
        run(h.m.tick(t0()));
        // Asleep from minute 0 to 12: UC2 and UC3 are overdue, but only one is checked now.
        run(h.m.tick(t0() + TimeDelta::minutes(12)));
        assert_eq!(h.calls().len(), 2);
        // The 3 remaining share the 8 minutes left: one every 2 min 40 s.
        run(h.m.tick(t0() + TimeDelta::minutes(14)));
        assert_eq!(h.calls().len(), 2);
        run(h.m.tick(t0() + TimeDelta::minutes(14) + TimeDelta::seconds(40)));
        assert_eq!(h.calls().len(), 3);
    }

    #[test]
    fn quota_reset_is_next_0800_utc() {
        assert_eq!(next_quota_reset("2026-12-26T07:59:59Z".parse().unwrap()), "2026-12-26T08:00:00Z".parse::<DateTime<Utc>>().unwrap());
        assert_eq!(next_quota_reset("2026-12-26T08:00:00Z".parse().unwrap()), "2026-12-27T08:00:00Z".parse::<DateTime<Utc>>().unwrap());
    }
}
