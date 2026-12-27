//! New long-form uploads from channels with 🎬 on (docs/new_videos_plan.md).
//!
//! Each check reads the channel's `UULF` playlist feed: long-form videos only, no Shorts or lives,
//! free and keyless. "New" is a video id the channel hasn't seen, since the feed lags publishing
//! and a time cut-off would miss late entries. The lock is never held across `.await`.

use crate::events::{Emit, Event};
use crate::http;
use crate::live_monitor::{add_to_history, pace, Busy};
use crate::store::{lock, Settings, SharedStore};
use crate::youtube::{is_uc_channel_id, live_url, sanitize_string};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

const MAX_VIDEOS: usize = 100;
/// Seen ids kept per channel: more than the feed's 15, so a deleted video can't bring back an old one.
const MAX_SEEN: usize = 50;
const POPUP_AGE: TimeDelta = TimeDelta::hours(24);
const FIRST_RUN_AGE: TimeDelta = TimeDelta::days(7);

/// One video in the New Videos tab.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewVideo {
    pub video_id: String,
    pub title: String,
    pub channel_id: String,
    pub channel_title: String,
    pub thumbnail: String,
    /// RFC 3339 in UTC, so the strings sort by time.
    pub published_at: String,
    pub found_at: i64,
}

/// A 🎬 channel's check state. No entry, or `last_check == 0`, means its first check is due.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoChannel {
    /// The channel's `UC…` id, resolved once when the channel's own id is a handle.
    pub feed_id: String,
    pub seen: Vec<String>,
    pub last_check: i64,
}

#[derive(Debug, PartialEq)]
pub struct FeedVideo {
    pub video_id: String,
    pub title: String,
    pub published_at: DateTime<Utc>,
}

/// The text between `<name>` and `</name>`.
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let start = s.find(&format!("<{name}>"))? + name.len() + 2;
    let len = s[start..].find(&format!("</{name}>"))?;
    Some(&s[start..start + len])
}

/// The feed's entries. An entry without an id or a valid publish time is skipped.
pub fn parse_feed(xml: &str) -> Vec<FeedVideo> {
    xml.split("<entry>")
        .skip(1)
        .filter_map(|e| {
            Some(FeedVideo {
                video_id: tag(e, "yt:videoId")?.to_string(),
                title: sanitize_string(tag(e, "title").unwrap_or_default()),
                published_at: DateTime::parse_from_rfc3339(tag(e, "published")?).ok()?.with_timezone(&Utc),
            })
        })
        .collect()
}

/// The `UC…` id in a channel page's canonical link.
pub fn uc_from_page(html: &str) -> Option<String> {
    const PREFIX: &str = r#"<link rel="canonical" href="https://www.youtube.com/channel/"#;
    let start = html.find(PREFIX)? + PREFIX.len();
    html.get(start..start + 24).filter(|id| is_uc_channel_id(id)).map(String::from)
}

fn feed_url(uc: &str) -> String {
    format!("https://www.youtube.com/feeds/videos.xml?playlist_id=UULF{}", &uc[2..])
}

/// The ids of channels with 🎬 on.
fn video_channel_ids(s: &Settings) -> HashSet<String> {
    s.channels.iter().filter(|c| c["videos"] == true).filter_map(|c| c["id"].as_str()).map(String::from).collect()
}

/// Drops the state and videos of channels removed or with 🎬 off. `true` when anything changed.
pub fn prune(s: &mut Settings) -> bool {
    let on = video_channel_ids(s);
    let before = (s.video_channels.len(), s.new_videos.len());
    s.video_channels.retain(|id, _| on.contains(id));
    s.new_videos.retain(|v| on.contains(&v.channel_id));
    before != (s.video_channels.len(), s.new_videos.len())
}

/// Turns 🎬 on for the channels in `after` whose id isn't in `before`. `true` when any was.
pub fn turn_on_for_new(before: &[Value], after: &mut [Value]) -> bool {
    let old: HashSet<&str> = before.iter().filter_map(|c| c["id"].as_str()).collect();
    let mut any = false;
    for ch in after.iter_mut().filter(|c| c["id"].as_str().is_some_and(|id| !old.contains(id))) {
        if let Some(map) = ch.as_object_mut() {
            map.insert("videos".into(), true.into());
            any = true;
        }
    }
    any
}

pub fn unseen(s: &Settings) -> usize {
    s.new_videos.iter().filter(|v| v.found_at > s.new_videos_seen_at).count()
}

/// What Settings shows: the tab's videos and the unseen count.
pub fn view(s: &Settings) -> Value {
    json!({ "videos": s.new_videos, "unseen": unseen(s) })
}

/// Merges one channel's feed into the store and returns the videos to pop up. The first check
/// adds the last 7 days with no popup; later checks pop up videos published under 24 h ago.
pub fn apply_feed(s: &mut Settings, channel_id: &str, feed_id: &str, feed: &[FeedVideo], now: DateTime<Utc>) -> Vec<NewVideo> {
    let channel_title = s
        .channels
        .iter()
        .find(|c| c["id"] == channel_id)
        .and_then(|c| ["title", "handle"].iter().find_map(|k| c[*k].as_str().filter(|t| !t.is_empty())))
        .unwrap_or(channel_id)
        .to_string();
    let state = s.video_channels.entry(channel_id.to_string()).or_default();
    let first = state.last_check == 0;
    let found: Vec<NewVideo> = feed
        .iter()
        .filter(|v| !state.seen.contains(&v.video_id) && (!first || now - v.published_at < FIRST_RUN_AGE))
        .map(|v| NewVideo {
            video_id: v.video_id.clone(),
            title: v.title.clone(),
            channel_id: channel_id.to_string(),
            channel_title: channel_title.clone(),
            thumbnail: format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", v.video_id),
            published_at: v.published_at.to_rfc3339(),
            found_at: now.timestamp_millis(),
        })
        .collect();
    let mut seen: Vec<String> = feed.iter().map(|v| v.video_id.clone()).collect();
    seen.extend(state.seen.iter().filter(|id| !seen.contains(id)).cloned().collect::<Vec<_>>());
    seen.truncate(MAX_SEEN);
    state.seen = seen;
    state.last_check = now.timestamp_millis();
    state.feed_id = feed_id.to_string();

    let popups = if first {
        Vec::new()
    } else {
        found.iter().filter(|v| feed.iter().any(|f| f.video_id == v.video_id && now - f.published_at < POPUP_AGE)).cloned().collect()
    };
    s.new_videos.retain(|v| !found.iter().any(|f| f.video_id == v.video_id));
    s.new_videos.extend(found);
    s.new_videos.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    s.new_videos.truncate(MAX_VIDEOS);
    popups
}

#[derive(Debug)]
enum FetchError {
    Throttled,
    Other(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Throttled => f.write_str("throttled (HTTP 429)"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

async fn get_text(url: &str) -> Result<String, FetchError> {
    let resp = http::client()
        .get(url)
        // The same "rejected all" consent cookie as the live probe, so no consent page.
        .header(reqwest::header::COOKIE, "SOCS=CAI")
        .send()
        .await
        .map_err(|e| FetchError::Other(e.without_url().to_string()))?;
    match resp.status() {
        s if s.as_u16() == 429 => Err(FetchError::Throttled),
        s if !s.is_success() => Err(FetchError::Other(format!("HTTP {s}"))),
        _ => resp.text().await.map_err(|e| FetchError::Other(e.without_url().to_string())),
    }
}

pub struct VideoMonitor {
    store: SharedStore,
    emit: Emit,
    busy: AtomicBool,
    last_sweep: Mutex<Option<DateTime<Utc>>>,
}

impl VideoMonitor {
    pub fn new(store: SharedStore, emit: Emit) -> Self {
        VideoMonitor { store, emit, busy: AtomicBool::new(false), last_sweep: Mutex::new(None) }
    }

    /// Checks every 🎬 channel when `videoCheckMinutes` have passed since the last check (the first at once).
    pub async fn tick(&self, now: DateTime<Utc>) {
        let interval = lock(&self.store).settings.video_check_interval();
        if lock(&self.last_sweep).is_none_or(|t| now - t >= interval) {
            self.check_now(now).await;
        }
    }

    /// Checks every 🎬 channel now, one at a time with the live monitor's pace. Returns at once
    /// while a check is running.
    pub async fn check_now(&self, now: DateTime<Utc>) {
        let Some(_busy) = Busy::take(&self.busy) else { return };
        *lock(&self.last_sweep) = Some(now);
        let targets: Vec<(String, String)> = {
            let mut store = lock(&self.store);
            if prune(&mut store.settings) {
                store.mark_dirty();
            }
            let s = &store.settings;
            s.channels
                .iter()
                .filter(|c| c["videos"] == true)
                .filter_map(|c| c["id"].as_str())
                .map(|id| {
                    let known = s.video_channels.get(id).map(|v| v.feed_id.clone()).unwrap_or_default();
                    let feed_id = if is_uc_channel_id(id) { id.to_string() } else { known };
                    (id.to_string(), feed_id)
                })
                .collect()
        };
        for (i, (id, feed_id)) in targets.into_iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(pace()).await;
            }
            match self.check_channel(&id, feed_id).await {
                Ok(()) => {}
                Err(FetchError::Throttled) => {
                    eprintln!("[videos] YouTube is throttling; stopping this check");
                    break;
                }
                Err(e) => eprintln!("[videos] check of {id} failed: {e}"),
            }
        }
        let view = view(&lock(&self.store).settings);
        (self.emit)(Event::NewVideos(view));
    }

    async fn check_channel(&self, id: &str, mut feed_id: String) -> Result<(), FetchError> {
        if feed_id.is_empty() {
            let page = live_url(id).map_err(|e| FetchError::Other(e.to_string()))?;
            let html = get_text(page.trim_end_matches("/live")).await?;
            feed_id = uc_from_page(&html).ok_or_else(|| FetchError::Other("no channel id on the channel page".into()))?;
            tokio::time::sleep(pace()).await;
        }
        let feed = parse_feed(&get_text(&feed_url(&feed_id)).await?);
        let mut popups = Vec::new();
        {
            let mut store = lock(&self.store);
            let s = &mut store.settings;
            // Removed or 🎬 off while the request ran.
            if !video_channel_ids(s).contains(id) {
                return Ok(());
            }
            let now = Utc::now();
            let (theme, show) = (s.theme().to_string(), s.show_notifications && s.video_popups);
            let recent = apply_feed(s, id, &feed_id, &feed, now);
            // History holds only the videos that showed a popup.
            for v in recent.into_iter().filter(|_| show) {
                let mut payload = serde_json::to_value(&v).ok().and_then(|p| p.as_object().cloned()).unwrap_or_default();
                add_to_history(s, &Value::Object(payload.clone()), now);
                payload.extend(Map::from_iter([("type".into(), json!("video")), ("theme".into(), json!(theme))]));
                popups.push(Value::Object(payload));
            }
            store.mark_dirty();
        }
        for p in popups {
            (self.emit)(Event::Popup(p));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = include_str!("../../tests/fixtures/http/youtube-uulf-feed.xml");

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).expect("valid time").with_timezone(&Utc)
    }

    fn video(id: &str, published: &str) -> FeedVideo {
        FeedVideo { video_id: id.into(), title: format!("Title {id}"), published_at: t(published) }
    }

    fn settings() -> Settings {
        Settings { channels: vec![json!({ "id": ID, "title": "Chan", "videos": true })], ..Default::default() }
    }

    const ID: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn parses_feed_entries() {
        let feed = parse_feed(FEED);
        assert_eq!(feed.len(), 2);
        assert_eq!(feed[0].video_id, "89N5SRdfMGA");
        assert_eq!(feed[0].title, "Q&A: \"42\" questions");
        assert_eq!(feed[0].published_at, t("2026-12-17T17:00:06+00:00"));
    }

    #[test]
    fn finds_uc_id_on_channel_page() {
        let html = r#"<head><link rel="canonical" href="https://www.youtube.com/channel/UCBR8-60-B28hp2BmDPdntcQ"></head>"#;
        assert_eq!(uc_from_page(html).as_deref(), Some("UCBR8-60-B28hp2BmDPdntcQ"));
        assert_eq!(uc_from_page("<html></html>"), None);
        assert_eq!(feed_url("UCBR8-60-B28hp2BmDPdntcQ"), "https://www.youtube.com/feeds/videos.xml?playlist_id=UULFBR8-60-B28hp2BmDPdntcQ");
    }

    #[test]
    fn first_check_adds_last_week_without_popups() {
        let mut s = settings();
        let now = t("2026-12-27T12:00:00Z");
        let feed = [video("new", "2026-12-27T11:00:00Z"), video("week", "2026-12-22T12:00:00Z"), video("old", "2026-12-01T12:00:00Z")];
        assert!(apply_feed(&mut s, ID, ID, &feed, now).is_empty());
        let ids: Vec<&str> = s.new_videos.iter().map(|v| v.video_id.as_str()).collect();
        assert_eq!(ids, ["new", "week"]);
        assert_eq!(s.new_videos[0].channel_title, "Chan");
        assert_eq!(unseen(&s), 2);
    }

    #[test]
    fn later_checks_add_unseen_ids_and_pop_up_only_recent_ones() {
        let mut s = settings();
        apply_feed(&mut s, ID, ID, &[video("a", "2026-12-26T10:00:00Z")], t("2026-12-26T12:00:00Z"));
        // "late" was published before the last check but reached the feed after it: still new.
        let feed = [video("fresh", "2026-12-26T12:30:00Z"), video("late", "2026-12-26T11:50:00Z"), video("a", "2026-12-26T10:00:00Z")];
        let popups = apply_feed(&mut s, ID, ID, &feed, t("2026-12-26T13:00:00Z"));
        let ids: Vec<&str> = popups.iter().map(|v| v.video_id.as_str()).collect();
        assert_eq!(ids, ["fresh", "late"]);
        let feed = [video("sleep", "2026-12-26T20:00:00Z")];
        assert!(apply_feed(&mut s, ID, ID, &feed, t("2026-12-28T12:00:00Z")).is_empty(), "older than 24 h: tab only");
        let ids: Vec<&str> = s.new_videos.iter().map(|v| v.video_id.as_str()).collect();
        assert_eq!(ids, ["sleep", "fresh", "late", "a"]);
        // A deleted video brings an older, already seen one back into the feed: not new again.
        assert!(apply_feed(&mut s, ID, ID, &[video("fresh", "2026-12-26T12:30:00Z")], t("2026-12-28T13:00:00Z")).is_empty());
        assert_eq!(s.new_videos.len(), 4);
    }

    #[test]
    fn prune_drops_channels_with_videos_off_and_unseen_counts_after_seen_at() {
        let mut s = settings();
        apply_feed(&mut s, ID, ID, &[video("a", "2026-12-27T11:00:00Z")], t("2026-12-27T12:00:00Z"));
        assert!(!prune(&mut s));
        s.new_videos_seen_at = t("2026-12-27T12:00:00Z").timestamp_millis();
        assert_eq!(unseen(&s), 0);
        s.channels[0]["videos"] = json!(false);
        assert!(prune(&mut s));
        assert!(s.new_videos.is_empty() && s.video_channels.is_empty());
    }

    #[test]
    fn only_added_channels_get_videos_on() {
        let before = [json!({ "id": "UC1" })];
        let mut after = vec![json!({ "id": "UC1" }), json!({ "id": "@new" })];
        assert!(turn_on_for_new(&before, &mut after));
        assert_eq!(after, [json!({ "id": "UC1" }), json!({ "id": "@new", "videos": true })]);
        let mut same = before.to_vec();
        assert!(!turn_on_for_new(&before, &mut same));
    }

    #[test]
    fn keeps_the_newest_hundred() {
        let mut s = settings();
        let now = t("2026-12-27T12:00:00Z");
        let feed: Vec<FeedVideo> = (0..120).map(|i| video(&format!("v{i:03}"), &(now - TimeDelta::minutes(i)).to_rfc3339())).collect();
        apply_feed(&mut s, ID, ID, &feed, now);
        assert_eq!(s.new_videos.len(), MAX_VIDEOS);
        assert_eq!(s.new_videos[0].video_id, "v000");
    }
}
