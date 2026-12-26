//! Ported from src/main/channelManager.js (Phase 3).
//!
//! Channels stay `serde_json::Value` objects, the form the store keeps them in
//! (`Settings::channels`), so fields this module doesn't know survive every list operation.

use crate::youtube::{js_trim, sanitize_string};
use serde::Serialize;
use serde_json::{Map, Value};

/// The normalized channel record that `normalizeChannel` returns.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub handle: String,
    pub url: String,
    pub title: String,
    pub avatar: String,
    pub enabled: bool,
    pub is_live: bool,
    pub current_stream: Option<Value>,
    pub last_live_video_id: Option<String>,
}

impl Channel {
    pub fn into_value(self) -> Value {
        serde_json::to_value(self).expect("Channel always serializes")
    }
}

/// JS truthiness of a JSON value.
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `a || b || ''` over string fields. shortcut: a non-string value counts as absent (JS would
/// keep it and often throw later); the store and the CSV import only ever hold strings.
fn first_str(raw: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|k| raw.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_string()
}

fn is_uc_id(id: &str) -> bool {
    id.starts_with("UC") && id.chars().count() == 24
}

/// `normalizeChannel`. `None` for a falsy input, like JS's `null`.
pub fn normalize_channel(raw: &Value) -> Option<Channel> {
    if !truthy(raw) {
        return None;
    }
    let id = first_str(raw, &["id", "channelId"]);
    let mut url = first_str(raw, &["url", "channelUrl"]);
    let mut title = first_str(raw, &["title", "channelTitle"]);
    let mut handle = first_str(raw, &["handle"]);

    if handle.is_empty() {
        if let Some((_, rest)) = url.split_once("/@") {
            let name = rest.split(['/', '?', '#']).next().unwrap_or("");
            handle = format!("@{name}");
        } else if url.starts_with('@') {
            handle = url.clone();
        }
    }

    if title.is_empty() {
        title = if !handle.is_empty() {
            handle.strip_prefix('@').unwrap_or(&handle).to_string()
        } else if !id.is_empty() {
            id.clone()
        } else {
            "Streamer".into()
        };
    }
    let title = sanitize_string(&title);

    if !url.starts_with("http") {
        if !handle.is_empty() {
            let at = if handle.starts_with('@') { "" } else { "@" };
            url = format!("https://www.youtube.com/{at}{handle}");
        } else if is_uc_id(&id) {
            url = format!("https://www.youtube.com/channel/{id}");
        } else if url.starts_with('@') {
            url = format!("https://www.youtube.com/{url}");
        } else if !id.is_empty() {
            let at = if id.starts_with('@') { "" } else { "@" };
            url = format!("https://www.youtube.com/{at}{id}");
        }
    }

    let current_stream = raw.get("currentStream").filter(|v| truthy(v)).map(|cs| match cs {
        Value::Object(map) => {
            let mut map = map.clone();
            if let Some(Value::String(t)) = map.get("title") {
                map.insert("title".into(), Value::String(sanitize_string(t)));
            }
            let channel_title = match map.get("channelTitle") {
                Some(v) if truthy(v) => match v {
                    Value::String(s) => Value::String(sanitize_string(s)),
                    other => other.clone(),
                },
                _ => Value::String(sanitize_string(&title)),
            };
            map.insert("channelTitle".into(), channel_title);
            Value::Object(map)
        }
        other => other.clone(),
    });

    let id = [&id, &handle, &url].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
    Some(Channel {
        id,
        handle,
        url,
        title: if title.is_empty() { "Streamer".into() } else { title },
        avatar: first_str(raw, &["avatar"]),
        enabled: raw.get("enabled") != Some(&Value::Bool(false)),
        is_live: raw.get("isLive").is_some_and(truthy),
        current_stream,
        last_live_video_id: raw.get("lastLiveVideoId").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
    })
}

/// `parseCsvRow`: one CSV line, honouring quotes and `""` escapes. Cells are trimmed.
fn parse_csv_row(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => cells.push(js_trim(&std::mem::take(&mut current)).to_string()),
            _ => current.push(ch),
        }
    }
    cells.push(js_trim(&current).to_string());
    cells
}

/// `parseSubscriptionsCsv`: Google Takeout `subscriptions.csv` content to normalized channels.
pub fn parse_subscriptions_csv(csv: &str) -> Vec<Channel> {
    let lines: Vec<&str> = csv.split('\n').map(|l| js_trim(l.strip_suffix('\r').unwrap_or(l))).filter(|l| !l.is_empty()).collect();
    let Some(first) = lines.first() else { return Vec::new() };

    let first_lower = first.to_lowercase();
    let has_header = ["channel", "id", "title"].iter().any(|w| first_lower.contains(w));
    let (mut id_col, mut url_col, mut title_col) = (None, None, None);
    if has_header {
        for (idx, h) in parse_csv_row(first).iter().map(|h| h.to_lowercase()).enumerate() {
            if h.contains("id") {
                id_col = Some(idx);
            } else if h.contains("url") || h.contains("link") {
                url_col = Some(idx);
            } else if h.contains("title") || h.contains("name") {
                title_col = Some(idx);
            }
        }
    }
    let (id_col, url_col, title_col) = (id_col.unwrap_or(0), url_col.unwrap_or(1), title_col.unwrap_or(2));

    lines[usize::from(has_header)..]
        .iter()
        .filter_map(|line| {
            let row = parse_csv_row(line);
            let cell = |i: usize| row.get(i).cloned().unwrap_or_default();
            let (id, url, title) = (cell(id_col), cell(url_col), cell(title_col));
            if id.is_empty() && url.is_empty() && title.is_empty() {
                return None;
            }
            normalize_channel(&serde_json::json!({ "id": id, "url": url, "title": title }))
                .filter(|c| !c.id.is_empty() || !c.url.is_empty())
        })
        .collect()
}

fn str_field<'a>(c: &'a Value, key: &str) -> Option<&'a str> {
    c.get(key).and_then(Value::as_str)
}

/// True when `c` is the channel `identifier` names: exact id, or handle/url in any case.
fn matches_identifier(c: &Value, identifier: &str, lower: &str) -> bool {
    str_field(c, "id") == Some(identifier)
        || str_field(c, "handle").is_some_and(|h| h.to_lowercase() == lower)
        || str_field(c, "url").is_some_and(|u| u.to_lowercase() == lower)
}

/// `addChannelToList`: adds, or merges into an existing entry matched by id, handle or url
/// (keeping that entry's `isLive` and `lastLiveVideoId`).
pub fn add_channel_to_list(channels: &[Value], new_channel: &Value) -> Result<Vec<Value>, String> {
    let normalized = normalize_channel(new_channel)
        .filter(|n| !n.id.is_empty() || !n.url.is_empty() || !n.handle.is_empty())
        .ok_or_else(|| "Invalid channel data".to_string())?;
    let mut list = channels.to_vec();

    let handle_lower = normalized.handle.to_lowercase();
    let url_lower = normalized.url.to_lowercase();
    let existing = list.iter().position(|c| {
        (!normalized.id.is_empty() && str_field(c, "id") == Some(&normalized.id))
            || (!handle_lower.is_empty() && str_field(c, "handle").is_some_and(|h| !h.is_empty() && h.to_lowercase() == handle_lower))
            || (!url_lower.is_empty() && str_field(c, "url").is_some_and(|u| !u.is_empty() && u.to_lowercase() == url_lower))
    });

    let Value::Object(fresh) = normalized.into_value() else { unreachable!("Channel serializes to an object") };
    match existing {
        Some(i) => {
            let mut merged = list[i].as_object().cloned().unwrap_or_default();
            let kept: Vec<(&str, Option<Value>)> =
                ["isLive", "lastLiveVideoId"].iter().map(|k| (*k, merged.get(*k).cloned())).collect();
            merged.extend(fresh);
            // JS spreads `isLive: existing.isLive`; an absent field becomes undefined and drops out.
            for (k, v) in kept {
                match v {
                    Some(v) => merged.insert(k.into(), v),
                    None => merged.remove(k),
                };
            }
            list[i] = Value::Object(merged);
        }
        None => list.push(Value::Object(fresh)),
    }
    Ok(list)
}

/// `removeChannelFromList`. An empty identifier leaves the list unchanged.
pub fn remove_channel_from_list(channels: &[Value], identifier: &str) -> Vec<Value> {
    if identifier.is_empty() {
        return channels.to_vec();
    }
    let lower = identifier.to_lowercase();
    channels.iter().filter(|c| !matches_identifier(c, identifier, &lower)).cloned().collect()
}

/// `toggleChannelEnabled`: sets `enabled`, or flips it when `enabled` is `None`.
pub fn toggle_channel_enabled(channels: &[Value], identifier: &str, enabled: Option<bool>) -> Vec<Value> {
    if identifier.is_empty() {
        return channels.to_vec();
    }
    let lower = identifier.to_lowercase();
    channels
        .iter()
        .map(|c| {
            let mut c = c.clone();
            if matches_identifier(&c, identifier, &lower) {
                let next = enabled.unwrap_or_else(|| !c.get("enabled").is_some_and(truthy));
                if let Some(map) = c.as_object_mut() {
                    map.insert("enabled".into(), Value::Bool(next));
                }
            }
            c
        })
        .collect()
}

/// JS `url.replace(/^.*[@/]/, '')`: drop everything up to the last `@` or `/` on the first line.
fn after_last_at_or_slash(url: &str) -> &str {
    let first_line = url.find(['\n', '\r', '\u{2028}', '\u{2029}']).map_or(url, |end| &url[..end]);
    first_line.rfind(['@', '/']).map_or(url, |i| &url[i + 1..])
}

/// `migrateChannelsStore`: turns the legacy single `channelId`/`channelUrl` into the channel
/// list when the list is empty.
pub fn migrate_channels_store(channels: &[Value], channel_id: &str, channel_url: &str) -> Vec<Value> {
    let mut list = channels.to_vec();
    if (!channel_id.is_empty() || !channel_url.is_empty()) && list.is_empty() {
        let title = if channel_url.is_empty() { "Default Channel" } else { after_last_at_or_slash(channel_url) };
        let mut raw = Map::new();
        raw.insert("id".into(), channel_id.into());
        raw.insert("url".into(), channel_url.into());
        raw.insert("title".into(), title.into());
        if let Some(c) = normalize_channel(&Value::Object(raw)) {
            list.push(c.into_value());
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The JS default-param and `Array.isArray` guards, at the replay boundary only.
    fn list_arg(v: &Value) -> Vec<Value> {
        v.as_array().cloned().unwrap_or_default()
    }

    fn run(fn_name: &str, args: &[Value]) -> Result<Value, String> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
        let s = |i: usize| arg(i).as_str().unwrap_or_default().to_string();
        Ok(match fn_name {
            "normalizeChannel" => normalize_channel(&arg(0)).map_or(Value::Null, Channel::into_value),
            "parseSubscriptionsCsv" => {
                // JS returns [] for non-string content.
                let rows = arg(0).as_str().map(parse_subscriptions_csv).unwrap_or_default();
                Value::Array(rows.into_iter().map(Channel::into_value).collect())
            }
            "addChannelToList" => Value::Array(add_channel_to_list(&list_arg(&arg(0)), &arg(1))?),
            "removeChannelFromList" => Value::Array(remove_channel_from_list(&list_arg(&arg(0)), &s(1))),
            "toggleChannelEnabled" => Value::Array(toggle_channel_enabled(&list_arg(&arg(0)), &s(1), arg(2).as_bool())),
            "migrateChannelsStore" => {
                let store = arg(0);
                let f = |k: &str| store.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                Value::Array(migrate_channels_store(&list_arg(&store["channels"]), &f("channelId"), &f("channelUrl")))
            }
            other => panic!("no Rust port for {other}"),
        })
    }

    #[test]
    fn replays_every_parity_case() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/parity/channels.json");
        let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).expect("read channels.json")).unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            let name = case["name"].as_str().unwrap();
            let fn_name = case["fn"].as_str().unwrap();
            let got = run(fn_name, case["args"].as_array().unwrap());
            match case.get("throws") {
                Some(msg) => assert_eq!(got.as_ref().err().map(String::as_str), msg.as_str(), "{fn_name}: {name}"),
                None => {
                    let want = case.get("rustExpected").unwrap_or(&case["expected"]);
                    assert_eq!(&got.unwrap_or_else(|e| panic!("{fn_name}: {name}: {e}")), want, "{fn_name}: {name}");
                }
            }
        }
    }

    #[test]
    fn merge_keeps_unknown_fields() {
        let list = vec![json!({ "id": "x", "custom": 1, "isLive": true })];
        let out = add_channel_to_list(&list, &json!({ "id": "x", "title": "New" })).unwrap();
        assert_eq!(out[0]["custom"], 1);
        assert_eq!(out[0]["isLive"], true);
        assert_eq!(out[0]["title"], "New");
    }
}
