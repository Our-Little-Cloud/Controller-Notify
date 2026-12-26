//! Ported from src/main/youtube.js (Phases 3-4).
//!
//! Parsing is pure (`live_url`, `parse_live_page`, `throttle_status`, `parse_search_response`,
//! `parse_api_error`, `channel_lookups`) and tested from fixtures; the `async fn`s only do I/O.
//! Never log an API key: reqwest errors are logged `without_url()`, and URLs through `redact_key`.

use crate::http;
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const YOUTUBE_API_BASE: &str = "https://www.googleapis.com/youtube/v3";

// ---------- Phase 3: string helpers ----------

/// JS `String.prototype.trim`: Unicode White_Space plus the BOM, minus U+0085.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

/// The Windows-1252 bytes 0x80-0x9F that map to characters outside Latin-1.
fn win1252_byte(c: char) -> Option<u8> {
    Some(match c {
        '\u{20AC}' => 0x80, '\u{201A}' => 0x82, '\u{0192}' => 0x83, '\u{201E}' => 0x84,
        '\u{2026}' => 0x85, '\u{2020}' => 0x86, '\u{2021}' => 0x87, '\u{02C6}' => 0x88,
        '\u{2030}' => 0x89, '\u{0160}' => 0x8A, '\u{2039}' => 0x8B, '\u{0152}' => 0x8C,
        '\u{017D}' => 0x8E, '\u{2018}' => 0x91, '\u{2019}' => 0x92, '\u{201C}' => 0x93,
        '\u{201D}' => 0x94, '\u{2022}' => 0x95, '\u{2013}' => 0x96, '\u{2014}' => 0x97,
        '\u{02DC}' => 0x98, '\u{2122}' => 0x99, '\u{0161}' => 0x9A, '\u{203A}' => 0x9B,
        '\u{0153}' => 0x9C, '\u{017E}' => 0x9E, '\u{0178}' => 0x9F,
        _ => return None,
    })
}

/// `fixMojibake`: re-decodes text that was UTF-8 read as Latin-1/Windows-1252. Returns the
/// input unchanged when it isn't mojibake.
pub fn fix_mojibake(s: &str) -> String {
    let suspicious = |c: char| ('\u{80}'..='\u{FF}').contains(&c) || win1252_byte(c).is_some();
    if !s.chars().any(suspicious) {
        return s.to_string();
    }
    let mut bytes = Vec::with_capacity(s.len());
    for c in s.chars() {
        match (c as u32, win1252_byte(c)) {
            (code, _) if code < 128 => bytes.push(code as u8),
            (_, Some(b)) => bytes.push(b),
            (code, None) if code <= 255 => bytes.push(code as u8),
            _ => return s.to_string(),
        }
    }
    match String::from_utf8(bytes) {
        Ok(decoded) if !decoded.contains('\u{FFFD}') => decoded,
        _ => s.to_string(),
    }
}

/// One pass of JS `s.replace(/&#(\d+);/g, …)` (or the `&#x` hex form). A code point that
/// isn't a valid `char` stays as written.
fn replace_numeric_entities(s: &str, prefix: &str, radix: u32) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find(prefix) {
        out.push_str(&rest[..start]);
        let after = &rest[start + prefix.len()..];
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_digit(radix)).len();
        let decoded = (digits > 0 && after[digits..].starts_with(';'))
            .then(|| u32::from_str_radix(&after[..digits], radix).ok().and_then(char::from_u32))
            .flatten();
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[digits + 1..];
            }
            None => {
                out.push_str(&rest[start..start + 1]);
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `decodeHtmlEntities`: the same replacements, in the same order, as the JS chain.
pub fn decode_html_entities(s: &str) -> String {
    let s = s
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    replace_numeric_entities(&replace_numeric_entities(&s, "&#", 10), "&#x", 16)
}

/// `sanitizeString`: decode entities, then repair mojibake.
pub fn sanitize_string(s: &str) -> String {
    fix_mojibake(&decode_html_entities(s))
}

// ---------- Phase 4: types ----------

/// A live broadcast, shaped like the JS result minus `isLive`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveStream {
    pub video_id: String,
    pub title: String,
    pub channel_title: String,
    pub thumbnail: String,
    pub published_at: String,
}

/// A scheduled stream the channel's `/live` page points at.
#[derive(Clone, Debug, PartialEq)]
pub struct UpcomingStream {
    pub video_id: String,
    pub title: String,
    pub start_time: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiveStatus {
    Live(LiveStream),
    /// Not live, but a stream is scheduled (free probe only).
    Upcoming(UpcomingStream),
    Offline,
    /// YouTube is rate-limiting us: stop the sweep and wait `retry_after` (when given).
    Throttled { retry_after: Option<Duration> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum YoutubeError {
    /// A required argument was empty; carries the JS error message.
    MissingInput(&'static str),
    /// The API's daily quota is spent (bug 14: skip the API until the reset).
    QuotaExceeded,
    /// Any other API error, with Google's `reason` and `message`.
    Api { status: u16, reason: String, message: String },
    Timeout,
    Network(String),
    /// `getChannelIdFromUrl` found no channel.
    Unresolved,
}

impl fmt::Display for YoutubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingInput(msg) => f.write_str(msg),
            Self::QuotaExceeded => f.write_str("YouTube API quota exceeded"),
            Self::Api { status, reason, message } => write!(f, "YouTube API error {status} ({reason}): {message}"),
            Self::Timeout => f.write_str("Request timeout"),
            Self::Network(msg) => write!(f, "Network error: {msg}"),
            Self::Unresolved => f.write_str("Could not resolve channel ID from URL"),
        }
    }
}

impl std::error::Error for YoutubeError {}

fn network_error(e: reqwest::Error) -> YoutubeError {
    if e.is_timeout() {
        YoutubeError::Timeout
    } else {
        // without_url: the URL may carry the API key.
        YoutubeError::Network(e.without_url().to_string())
    }
}

/// Replaces the `key=` query value so a URL is safe to log.
pub fn redact_key(url: &str) -> String {
    // Every `?key=`/`&key=` parameter, not just the first "key=" text (`monkey=` must not stop it).
    let Some((base, query)) = url.split_once('?') else { return url.to_string() };
    let query: Vec<String> = query
        .split('&')
        .map(|p| if p.starts_with("key=") { "key=REDACTED".to_string() } else { p.to_string() })
        .collect();
    format!("{base}?{}", query.join("&"))
}

// ---------- Phase 4: pure parsing ----------

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// JS `/^UC[a-zA-Z0-9_-]{22}$/`.
fn is_uc_channel_id(s: &str) -> bool {
    s.len() == 24 && s.starts_with("UC") && s.chars().all(is_id_char)
}

/// The first regex-style match of `prefix` + `[pred]+` (+ `suffix`), as JS `match` finds it.
fn capture<'a>(hay: &'a str, prefix: &str, pred: impl Fn(char) -> bool, suffix: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = hay[from..].find(prefix) {
        let start = from + i + prefix.len();
        let run = hay[start..].find(|c: char| !pred(c)).unwrap_or(hay.len() - start);
        if run > 0 && hay[start + run..].starts_with(suffix) {
            return Some(&hay[start..start + run]);
        }
        from = from + i + 1;
    }
    None
}

fn meta(html: &str, prefix: &str) -> Option<String> {
    capture(html, prefix, |c| c != '"', "\"").map(String::from)
}

/// `checkLiveStatusFree`'s URL rules.
pub fn live_url(identifier: &str) -> Result<String, YoutubeError> {
    if identifier.is_empty() {
        return Err(YoutubeError::MissingInput("Channel URL or ID is required"));
    }
    let t = js_trim(identifier);
    Ok(if let Some(handle) = t.strip_prefix('@') {
        format!("https://www.youtube.com/@{handle}/live")
    } else if is_uc_channel_id(t) {
        format!("https://www.youtube.com/channel/{t}/live")
    } else if t.contains("youtube.com") {
        if t.ends_with("/live") { t.to_string() } else { format!("{}/live", t.trim_end_matches('/')) }
    } else {
        format!("https://www.youtube.com/@{t}/live")
    })
}

fn retry_after_secs(header: Option<&str>) -> Option<Duration> {
    // shortcut: only the delta-seconds form; an HTTP-date Retry-After falls back to our own backoff.
    header.and_then(|h| h.trim().parse::<u64>().ok()).map(Duration::from_secs)
}

/// A 429, Google's `/sorry` captcha page, or a consent page as the final URL means YouTube is
/// throttling us. (`check_free` sends a consent cookie, so a consent page that still appears
/// is not the normal first-visit redirect.)
pub fn throttle_status(status: u16, final_url: &str, retry_after: Option<&str>) -> Option<LiveStatus> {
    let parsed = reqwest::Url::parse(final_url).ok();
    let host = parsed.as_ref().and_then(|u| u.host_str()).unwrap_or("");
    let path = parsed.as_ref().map_or("", |u| u.path());
    let sorry = (host == "google.com" || host.ends_with(".google.com")) && path.starts_with("/sorry");
    let consent = host.starts_with("consent.");
    (status == 429 || sorry || consent).then(|| LiveStatus::Throttled { retry_after: retry_after_secs(retry_after) })
}

/// og:title, else `<title>`, without the " - YouTube" suffix, sanitized once.
fn page_title(html: &str) -> Option<String> {
    let raw = meta(html, "<meta property=\"og:title\" content=\"")
        .or_else(|| capture(html, "<title>", |c| c != '<', "</title>").map(String::from))?;
    Some(sanitize_string(js_trim(raw.strip_suffix(" - YouTube").unwrap_or(&raw))))
}

fn canonical_video_id(html: &str) -> Option<&str> {
    capture(html, "<link rel=\"canonical\" href=\"https://www.youtube.com/watch?v=", is_id_char, "\"")
}

/// The body of a `/live` page. `identifier` is the trimmed probe input, the channel title
/// fallback; `now` becomes `publishedAt`, as in JS.
pub fn parse_live_page(html: &str, identifier: &str, now: DateTime<Utc>) -> LiveStatus {
    if html.contains("\"isLiveNow\":true") && html.contains("\"isLive\":true") {
        let video_id = canonical_video_id(html)
            .or_else(|| capture(html, "watch?v=", is_id_char, ""))
            .or_else(|| capture(html, "\"videoId\":\"", is_id_char, "\""))
            .map(String::from);
        // JS sanitizes the title and the author twice; kept for parity.
        let title = page_title(html).map_or_else(|| "Live Stream".to_string(), |t| sanitize_string(&t));
        let channel_title = meta(html, "<meta name=\"author\" content=\"")
            .or_else(|| meta(html, "<link itemprop=\"name\" content=\""))
            .map_or_else(|| sanitize_string(identifier), |a| sanitize_string(&sanitize_string(&a)));
        let thumbnail = meta(html, "<meta property=\"og:image\" content=\"").unwrap_or_else(|| {
            video_id.as_ref().map_or_else(String::new, |v| format!("https://i.ytimg.com/vi/{v}/hqdefault.jpg"))
        });
        return LiveStatus::Live(LiveStream {
            video_id: video_id.unwrap_or_else(|| "live".into()),
            title,
            channel_title,
            thumbnail,
            published_at: now.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        });
    }
    // An upcoming stream's watch page: videoDetails.isUpcoming plus a unix scheduledStartTime.
    if html.contains("\"isUpcoming\":true") {
        let start = capture(html, "\"scheduledStartTime\":\"", |c| c.is_ascii_digit(), "\"")
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|secs| Utc.timestamp_opt(secs, 0).single());
        if let (Some(video_id), Some(start_time)) = (canonical_video_id(html), start) {
            return LiveStatus::Upcoming(UpcomingStream {
                video_id: video_id.to_string(),
                title: page_title(html).unwrap_or_default(),
                start_time,
            });
        }
    }
    LiveStatus::Offline
}

/// A `search.list` success body.
pub fn parse_search_response(body: &Value) -> Result<LiveStatus, YoutubeError> {
    let Some(video) = body["items"].as_array().and_then(|items| items.first()) else {
        return Ok(LiveStatus::Offline);
    };
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let video_id = video["id"]["videoId"]
        .as_str()
        .ok_or_else(|| YoutubeError::Network("search result without id.videoId".into()))?;
    let snippet = &video["snippet"];
    let thumbs = &snippet["thumbnails"];
    let thumbnail = thumbs["high"]["url"].as_str().filter(|u| !u.is_empty()).or_else(|| thumbs["default"]["url"].as_str());
    Ok(LiveStatus::Live(LiveStream {
        video_id: video_id.to_string(),
        title: sanitize_string(&s(&snippet["title"])),
        channel_title: sanitize_string(&s(&snippet["channelTitle"])),
        thumbnail: thumbnail.unwrap_or_default().to_string(),
        published_at: s(&snippet["publishedAt"]),
    }))
}

/// A non-2xx API body. `quotaExceeded`/`dailyLimitExceeded` become `QuotaExceeded`.
pub fn parse_api_error(status: u16, body: &str) -> YoutubeError {
    let json: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let err = &json["error"];
    let reason = err["errors"][0]["reason"].as_str().unwrap_or("unknown").to_string();
    if matches!(reason.as_str(), "quotaExceeded" | "dailyLimitExceeded") {
        return YoutubeError::QuotaExceeded;
    }
    let message = err["message"].as_str().map_or_else(|| format!("HTTP {status}"), String::from);
    YoutubeError::Api { status, reason, message }
}

/// `getChannelIdFromUrl`'s patterns, in order: each match as the `channels.list` parameter to
/// query and its value.
pub fn channel_lookups(url: &str) -> Vec<(&'static str, String)> {
    let handle_char = |c: char| is_id_char(c) || c == '.';
    let t = js_trim(url);
    let bare_handle = t.strip_prefix('@').filter(|h| !h.is_empty() && h.chars().all(handle_char));
    [
        ("id", capture(t, "youtube.com/channel/", is_id_char, "")),
        ("forHandle", capture(t, "youtube.com/@", handle_char, "")),
        ("forHandle", bare_handle),
        ("forUsername", capture(t, "youtube.com/c/", handle_char, "")),
        ("forUsername", capture(t, "youtube.com/user/", handle_char, "")),
    ]
    .into_iter()
    .filter_map(|(param, v)| v.map(|v| (param, v.to_string())))
    .collect()
}

// ---------- Phase 4: I/O ----------

/// `checkLiveStatusFree`: probe the channel's `/live` page. No API quota.
pub async fn check_free(identifier: &str) -> Result<LiveStatus, YoutubeError> {
    let url = live_url(identifier)?;
    let resp = http::client()
        .get(&url)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        // "Rejected all" consent: no EU consent redirect. Don't add a cookie store: its pending
        // consent cookie makes YouTube serve the consent form instead of the page (measured 2026-12-26).
        .header(reqwest::header::COOKIE, "SOCS=CAI")
        .send()
        .await
        .map_err(|e| {
            let err = network_error(e);
            eprintln!("[youtube] free probe {url} failed: {err}");
            err
        })?;
    let status = resp.status();
    let retry_after = resp.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).map(String::from);
    if let Some(throttled) = throttle_status(status.as_u16(), resp.url().as_str(), retry_after.as_deref()) {
        eprintln!("[youtube] throttled probing {url}: HTTP {status}, ended at {}", resp.url());
        return Ok(throttled);
    }
    if !status.is_success() {
        eprintln!("[youtube] free probe {url}: HTTP {status}");
        return Err(YoutubeError::Network(format!("HTTP {status}")));
    }
    let html = resp.text().await.map_err(network_error)?;
    Ok(parse_live_page(&html, js_trim(identifier), Utc::now()))
}

/// GET an API endpoint; non-2xx bodies become a `YoutubeError`.
async fn api_get(endpoint: &str, params: &[(&str, &str)]) -> Result<Value, YoutubeError> {
    let url = reqwest::Url::parse_with_params(&format!("{YOUTUBE_API_BASE}/{endpoint}"), params)
        .map_err(|e| YoutubeError::Network(format!("bad API URL: {e}")))?;
    let safe_url = redact_key(url.as_str());
    let resp = http::client().get(url).send().await.map_err(|e| {
        let err = network_error(e);
        eprintln!("[youtube] {safe_url} failed: {err}");
        err
    })?;
    let status = resp.status();
    let body = resp.text().await.map_err(network_error)?;
    if !status.is_success() {
        let err = parse_api_error(status.as_u16(), &body);
        eprintln!("[youtube] {safe_url}: {err}");
        return Err(err);
    }
    serde_json::from_str(&body).map_err(|e| YoutubeError::Network(format!("bad JSON from {endpoint}: {e}")))
}

/// `checkLiveStatus`: one `search.list` call (100 quota units).
pub async fn check_live_status(api_key: &str, channel_id: &str) -> Result<LiveStatus, YoutubeError> {
    if api_key.is_empty() || channel_id.is_empty() {
        return Err(YoutubeError::MissingInput("API key and channel ID are required"));
    }
    let params = [
        ("part", "snippet"),
        ("channelId", channel_id),
        ("eventType", "live"),
        ("type", "video"),
        ("key", api_key),
        ("maxResults", "1"),
    ];
    parse_search_response(&api_get("search", &params).await?)
}

fn first_item_id(body: &Value) -> Option<String> {
    body["items"][0]["id"].as_str().map(String::from)
}

/// `getChannelIdFromUrl`: a UC id, channel URL, @handle, /c/ or /user/ URL to a channel id.
pub async fn get_channel_id_from_url(api_key: &str, channel_url: &str) -> Result<String, YoutubeError> {
    if api_key.is_empty() || channel_url.is_empty() {
        return Err(YoutubeError::Unresolved);
    }
    let trimmed = js_trim(channel_url);
    if is_uc_channel_id(trimmed) {
        // JS returns the id itself whenever the lookup fails or comes back empty.
        let found = api_get("channels", &[("part", "id"), ("id", trimmed), ("key", api_key)]).await;
        return Ok(found.ok().and_then(|b| first_item_id(&b)).unwrap_or_else(|| trimmed.to_string()));
    }
    for (param, value) in channel_lookups(trimmed) {
        match api_get("channels", &[("part", "id"), (param, &value), ("key", api_key)]).await {
            Ok(body) => {
                if let Some(id) = first_item_id(&body) {
                    return Ok(id);
                }
            }
            // Already logged by api_get; JS moves on to the next pattern.
            Err(_) => continue,
        }
    }
    Err(YoutubeError::Unresolved)
}

/// What `check_live_status_unified` found, plus the API error that sent it to the free probe.
#[derive(Clone, Debug, PartialEq)]
pub struct Unified {
    pub status: LiveStatus,
    /// `Some(QuotaExceeded)` tells the caller to skip the API until the reset (bug 14).
    pub api_error: Option<YoutubeError>,
}

/// `checkLiveStatusUnified`: the API when a key and a plain channel id are given, else (or on
/// any API error) the free probe.
pub async fn check_live_status_unified(api_key: &str, channel_id: &str, channel_url: &str) -> Result<Unified, YoutubeError> {
    let target = if channel_url.is_empty() { channel_id } else { channel_url };
    if !api_key.is_empty() && !channel_id.is_empty() && !channel_id.starts_with('@') && !channel_id.contains("youtube.com") {
        match check_live_status(api_key, channel_id).await {
            Ok(status) => return Ok(Unified { status, api_error: None }),
            Err(err) => {
                eprintln!("[youtube] API check for {channel_id} failed ({err}); using the free probe");
                return Ok(Unified { status: check_free(target).await?, api_error: Some(err) });
            }
        }
    }
    if target.is_empty() {
        return Err(YoutubeError::MissingInput("Channel URL or ID is required"));
    }
    Ok(Unified { status: check_free(target).await?, api_error: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> String {
        let path = format!("{}/../tests/fixtures/http/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 26, 12, 0, 0).unwrap()
    }

    #[test]
    fn replays_every_parity_case() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/parity/youtube.json");
        let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).expect("read youtube.json")).unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            let (name, fn_name) = (case["name"].as_str().unwrap(), case["fn"].as_str().unwrap());
            let input = case["args"][0].as_str().unwrap_or_else(|| panic!("{name}: string arg expected"));
            let got = match fn_name {
                "decodeHtmlEntities" => decode_html_entities(input),
                "fixMojibake" => fix_mojibake(input),
                "sanitizeString" => sanitize_string(input),
                other => panic!("no Rust port for {other}"),
            };
            assert!(case.get("throws").is_none(), "{name}: helpers never throw");
            let want = case.get("rustExpected").unwrap_or(&case["expected"]);
            assert_eq!(&Value::String(got), want, "{fn_name}: {name}");
        }
    }

    #[test]
    fn live_url_rules() {
        let cases = [
            ("@gamingchannel", "https://www.youtube.com/@gamingchannel/live"),
            ("  @padded ", "https://www.youtube.com/@padded/live"),
            ("UC_x5XG1OV2P6uZZ5FSM9Ttw", "https://www.youtube.com/channel/UC_x5XG1OV2P6uZZ5FSM9Ttw/live"),
            ("https://www.youtube.com/@x/", "https://www.youtube.com/@x/live"),
            ("https://www.youtube.com/@x///", "https://www.youtube.com/@x/live"),
            ("https://www.youtube.com/@x/live", "https://www.youtube.com/@x/live"),
            ("plainname", "https://www.youtube.com/@plainname/live"),
            ("UCshort", "https://www.youtube.com/@UCshort/live"),
            ("   ", "https://www.youtube.com/@/live"),
        ];
        for (input, want) in cases {
            assert_eq!(live_url(input).unwrap(), want, "{input:?}");
        }
        assert_eq!(live_url("").unwrap_err().to_string(), "Channel URL or ID is required");
    }

    #[test]
    fn live_fixture_matches_js() {
        // Expected values come from running src/main/youtube.js over the same file.
        let status = parse_live_page(&fixture("youtube-live.html"), "@x", now());
        assert_eq!(
            status,
            LiveStatus::Live(LiveStream {
                video_id: "4t4AQ15yj1M".into(),
                title: "christmas lofi radio 🎄 cozy ambience to relax to".into(),
                channel_title: "Lofi Girl".into(),
                thumbnail: "https://i.ytimg.com/vi/4t4AQ15yj1M/maxresdefault.jpg?v=6aea0b77".into(),
                published_at: "2026-12-26T12:00:00.000Z".into(),
            })
        );
    }

    #[test]
    fn offline_and_consent_fixtures_are_offline() {
        assert_eq!(parse_live_page(&fixture("youtube-offline.html"), "@x", now()), LiveStatus::Offline);
        assert_eq!(parse_live_page(&fixture("youtube-consent.html"), "@x", now()), LiveStatus::Offline);
    }

    #[test]
    fn upcoming_fixture_has_start_time() {
        let status = parse_live_page(&fixture("youtube-upcoming.html"), "@x", now());
        assert_eq!(
            status,
            LiveStatus::Upcoming(UpcomingStream {
                video_id: "PhI1EBqEcmc".into(),
                title: "NASA's Artemis III Short Stack Live Views from Kennedy Space Center".into(),
                start_time: Utc.with_ymd_and_hms(2026, 12, 28, 11, 0, 0).unwrap(),
            })
        );
    }

    /// The inline pages from tests/freeYoutube.test.js.
    #[test]
    fn js_test_pages() {
        let page = r#"<title>🔴 Big Gaming Championship Finals! - YouTube</title>
            <link rel="canonical" href="https://www.youtube.com/watch?v=liveVid12345">
            <meta property="og:title" content="🔴 Big Gaming Championship Finals!">
            <meta property="og:image" content="https://i.ytimg.com/vi/liveVid12345/maxresdefault.jpg">
            <meta name="author" content="Pro Gaming Channel">
            {"status":"LIVE","isLive":true,"videoDetails":{"isLiveNow":true}}"#;
        let LiveStatus::Live(s) = parse_live_page(page, "@gamingchannel", now()) else { panic!("not live") };
        assert_eq!((s.video_id.as_str(), s.channel_title.as_str()), ("liveVid12345", "Pro Gaming Channel"));
        assert_eq!(s.title, "🔴 Big Gaming Championship Finals!");

        let entities = r#"<title>x</title><link rel="canonical" href="https://www.youtube.com/watch?v=lofi123">
            <meta property="og:title" content="lofi hip hop radio &#128218; &amp; beats &#x1F4DA; - YouTube">
            <meta name="author" content="Lofi Girl &amp; Friends">{"isLiveNow":true,"isLive":true}"#;
        let LiveStatus::Live(s) = parse_live_page(entities, "@lofigirl", now()) else { panic!("not live") };
        assert_eq!((s.title.as_str(), s.channel_title.as_str()), ("lofi hip hop radio 📚 & beats 📚", "Lofi Girl & Friends"));

        // No canonical, no metas: videoId from JSON, defaults elsewhere.
        let bare = r#"{"videoId":"abc_DEF-1","isLiveNow":true,"isLive":true}"#;
        let LiveStatus::Live(s) = parse_live_page(bare, "@who", now()) else { panic!("not live") };
        assert_eq!(s.video_id, "abc_DEF-1");
        assert_eq!(s.title, "Live Stream");
        assert_eq!(s.channel_title, "@who");
        assert_eq!(s.thumbnail, "https://i.ytimg.com/vi/abc_DEF-1/hqdefault.jpg");

        let only_live_now = r#"{"isLiveNow":true}"#;
        assert_eq!(parse_live_page(only_live_now, "@x", now()), LiveStatus::Offline);
    }

    #[test]
    fn throttling_is_distinct() {
        let t = |s, u, r| throttle_status(s, u, r);
        assert_eq!(t(429, "https://www.youtube.com/@x/live", Some("120")), Some(LiveStatus::Throttled { retry_after: Some(Duration::from_secs(120)) }));
        assert_eq!(t(429, "https://www.youtube.com/@x/live", Some("Wed, 21 Oct 2026 07:28:00 GMT")), Some(LiveStatus::Throttled { retry_after: None }));
        assert!(t(200, "https://www.google.com/sorry/index?continue=https://www.youtube.com/", None).is_some());
        assert!(t(200, "https://consent.youtube.com/m?continue=https%3A%2F%2Fwww.youtube.com%2F", None).is_some());
        assert_eq!(t(200, "https://www.youtube.com/@x/live", None), None);
        assert_eq!(t(200, "https://www.youtube.com/watch?v=sorry", None), None);
        assert_eq!(t(404, "https://www.youtube.com/@x/live", None), None);
    }

    #[test]
    fn search_response_parsing() {
        let live = json!({ "items": [{ "id": { "videoId": "live_vid_999" }, "snippet": {
            "title": "Speedrunning &amp; Elden Ring Live!", "channelTitle": "Gamer Channel",
            "thumbnails": { "high": { "url": "https://i.ytimg.com/vi/live_vid_999/hqdefault.jpg" }, "default": { "url": "d.jpg" } },
            "publishedAt": "2026-08-18T12:00:00Z" } }] });
        let LiveStatus::Live(s) = parse_search_response(&live).unwrap() else { panic!("not live") };
        assert_eq!(s.title, "Speedrunning & Elden Ring Live!");
        assert_eq!(s.thumbnail, "https://i.ytimg.com/vi/live_vid_999/hqdefault.jpg");
        assert_eq!(s.published_at, "2026-08-18T12:00:00Z");

        let default_thumb = json!({ "items": [{ "id": { "videoId": "v" }, "snippet": { "thumbnails": { "default": { "url": "d.jpg" } } } }] });
        let LiveStatus::Live(s) = parse_search_response(&default_thumb).unwrap() else { panic!("not live") };
        assert_eq!(s.thumbnail, "d.jpg");

        assert_eq!(parse_search_response(&json!({ "items": [] })).unwrap(), LiveStatus::Offline);
        assert_eq!(parse_search_response(&json!({})).unwrap(), LiveStatus::Offline);
        assert!(parse_search_response(&json!({ "items": [{ "id": {} }] })).is_err());
    }

    #[test]
    fn api_errors_from_fixtures() {
        let bad_key = parse_api_error(400, &fixture("youtube-api-bad-key.json"));
        assert_eq!(bad_key, YoutubeError::Api { status: 400, reason: "badRequest".into(), message: "API key not valid. Please pass a valid API key.".into() });
        let forbidden = parse_api_error(403, &fixture("youtube-api-forbidden.json"));
        assert!(matches!(forbidden, YoutubeError::Api { status: 403, ref reason, .. } if reason == "forbidden"));

        // Hand-written from Google's documented error shape: no key is used to capture it.
        let quota = r#"{"error":{"code":403,"message":"The request cannot be completed because you have exceeded your <a href=\"/youtube/v3/getting-started#quota\">quota</a>.","errors":[{"message":"...","domain":"youtube.quota","reason":"quotaExceeded"}]}}"#;
        assert_eq!(parse_api_error(403, quota), YoutubeError::QuotaExceeded);
        assert_eq!(parse_api_error(502, "<html>bad gateway</html>"), YoutubeError::Api { status: 502, reason: "unknown".into(), message: "HTTP 502".into() });
    }

    #[test]
    fn channel_lookup_patterns() {
        let l = |s| channel_lookups(s);
        assert_eq!(l("https://www.youtube.com/channel/UC_x5XG1OV2P6uZZ5FSM9Ttw"), vec![("id", "UC_x5XG1OV2P6uZZ5FSM9Ttw".to_string())]);
        assert_eq!(l("youtube.com/@Some.One-9/videos"), vec![("forHandle", "Some.One-9".to_string())]);
        assert_eq!(l("@handle_1"), vec![("forHandle", "handle_1".to_string())]);
        assert_eq!(l("@bad handle"), vec![]);
        assert_eq!(l("https://youtube.com/c/OldName"), vec![("forUsername", "OldName".to_string())]);
        assert_eq!(l("http://www.youtube.com/user/legacy.user"), vec![("forUsername", "legacy.user".to_string())]);
        assert_eq!(l("https://example.com/@x"), vec![]);
        assert_eq!(l("youtube.com/channel/"), vec![]);
    }

    #[test]
    fn redacts_api_key() {
        assert_eq!(redact_key("https://x/search?part=a&key=SECRET&maxResults=1"), "https://x/search?part=a&key=REDACTED&maxResults=1");
        assert_eq!(redact_key("https://x/channels?key=SECRET"), "https://x/channels?key=REDACTED");
        assert_eq!(redact_key("https://x/?monkey=1"), "https://x/?monkey=1");
        assert_eq!(redact_key("https://x/?monkey=1&key=SECRET"), "https://x/?monkey=1&key=REDACTED");
    }

    #[test]
    fn missing_inputs_fail_before_any_request() {
        assert_eq!(tauri::async_runtime::block_on(check_live_status("", "UC1")),Err(YoutubeError::MissingInput("API key and channel ID are required")));
        assert_eq!(tauri::async_runtime::block_on(get_channel_id_from_url("", "@x")), Err(YoutubeError::Unresolved));
        assert_eq!(
            tauri::async_runtime::block_on(check_live_status_unified("", "", "")),
            Err(YoutubeError::MissingInput("Channel URL or ID is required"))
        );
    }

    /// Hits the real `/live` endpoints through the shared client.
    #[test]
    #[ignore = "network: run with cargo test -- --ignored live_probe_real_endpoint"]
    fn live_probe_real_endpoint() {
        tauri::async_runtime::block_on(async {
            for who in ["@LofiGirl", "@Google", "@LofiGirl"] {
                let status = check_free(who).await.expect("probe failed");
                println!("{who}: {status:?}");
                assert!(!matches!(status, LiveStatus::Throttled { .. }), "{who} throttled");
            }
        });
    }
}
