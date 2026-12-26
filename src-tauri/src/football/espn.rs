//! ESPN's public scoreboard API, the only football source (ported from src/main/football.js).
//! Parsing is pure functions over the JSON; `Espn` does the I/O behind `EspnApi`.

use std::future::Future;
use super::manager::{names_match, Competition, Fixture, Score, Team};
use super::{js_string, text};
use crate::http;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const BASE: &str = "https://site.web.api.espn.com/apis/site/v2/sports/soccer";

pub struct League {
    pub code: &'static str,
    pub espn_slug: &'static str,
}

const fn league(code: &'static str, espn_slug: &'static str) -> League {
    League { code, espn_slug }
}

/// The selectable competitions.
pub const LEAGUES: &[League] = &[
    league("PL", "eng.1"),
    league("PD", "esp.1"),
    league("SA", "ita.1"),
    league("BL1", "ger.1"),
    league("FL1", "fra.1"),
    league("CL", "uefa.champions"),
    league("WC", "fifa.world"),
    league("EC", "uefa.euro"),
    league("ELC", "eng.2"),
    league("DED", "ned.1"),
    league("PPL", "por.1"),
    league("BSA", "bra.1"),
    league("UNL", "uefa.nations"),
    league("INT-FR", "fifa.friendly"),
];

/// Domestic cups of the big five countries.
pub const EXTRA_LEAGUES: &[League] = &[
    league("ENG-FA", "eng.fa"),
    league("ENG-LC", "eng.league_cup"),
    league("ESP-CDR", "esp.copa_del_rey"),
    league("ITA-CI", "ita.coppa_italia"),
    league("GER-PK", "ger.dfb_pokal"),
    league("GER-SC", "ger.super_cup"),
    league("FRA-TC", "fra.super_cup"),
];

fn all_leagues() -> impl Iterator<Item = &'static League> {
    LEAGUES.iter().chain(EXTRA_LEAGUES)
}

pub fn espn_slug_for(code: &str) -> Option<&'static str> {
    all_leagues().find(|l| l.code == code).map(|l| l.espn_slug)
}

/// Empty for a slug that isn't registered.
pub fn code_for_espn_slug(slug: &str) -> &'static str {
    all_leagues().find(|l| l.espn_slug == slug).map_or("", |l| l.code)
}

/// One match on today's scoreboard, for the watcher.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LiveState {
    pub event_id: String,
    pub kickoff_utc: Option<String>,
    pub competition_code: String,
    pub home_name: String,
    pub away_name: String,
    /// `pre`, `in` or `post`.
    pub state: String,
    pub completed: bool,
    pub minute: Option<String>,
    pub score_home: Option<i64>,
    pub score_away: Option<i64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryTeam {
    pub id: String,
    pub name: String,
    pub espn_slug: String,
}

/// Serializes to the keys a favorite team stores.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EspnIdentity {
    pub espn_slug: String,
    pub espn_team_id: String,
}

/// What the monitors need from ESPN, so tests can fake it.
/// Futures are `Send` so Phase 5 monitors can run them inside `tauri::async_runtime::spawn`.
pub trait EspnApi {
    /// The current round plus every matchday in `date_from..=date_to` (`YYYY-MM-DD`) that the
    /// league calendar lists. An unknown code gives no fixtures.
    fn fetch_fixtures(&self, code: &str, date_from: &str, date_to: &str) -> impl Future<Output = Result<Vec<Fixture>, String>> + Send;
    /// A team's upcoming fixtures in any competition.
    fn fetch_team_schedule(&self, slug: &str, team_id: &str) -> impl Future<Output = Result<Vec<Fixture>, String>> + Send;
    fn fetch_team_directory(&self, slug: &str) -> impl Future<Output = Result<Vec<DirectoryTeam>, String>> + Send;
    /// Today's matches of these leagues. A failing league is logged and left out.
    fn fetch_live_state(&self, codes: &[String]) -> impl Future<Output = Vec<LiveState>> + Send;
}

pub struct Espn;

/// Errors carry the URL and the whole cause chain.
async fn get_json(url: &str) -> Result<Value, String> {
    let chain = |e: reqwest::Error| {
        let mut message = format!("[espn] request failed: {e}");
        let mut source = std::error::Error::source(&e);
        while let Some(cause) = source {
            message.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        message
    };
    let response = http::client().get(url).send().await.map_err(chain)?;
    if !response.status().is_success() {
        return Err(format!("[espn] HTTP {} ({url})", response.status().as_u16()));
    }
    response.json().await.map_err(chain)
}

/// Stored slugs and team ids go into the URL path, so only plain ids pass.
fn segment(s: &str) -> Result<&str, String> {
    let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    if plain && !s.is_empty() && !s.starts_with('.') {
        Ok(s)
    } else {
        Err(format!("[espn] invalid slug or team id: {s:?}"))
    }
}

impl EspnApi for Espn {
    async fn fetch_fixtures(&self, code: &str, date_from: &str, date_to: &str) -> Result<Vec<Fixture>, String> {
        let Some(slug) = espn_slug_for(code) else { return Ok(Vec::new()) };
        let url = format!("{BASE}/{slug}/scoreboard");
        let board = get_json(&url).await.map_err(|e| format!("{e} [{code} scoreboard]"))?;
        let mut events = events_of(&board);
        for day in calendar_days(&board, date_from, date_to) {
            if has_day(&events, &day) {
                continue;
            }
            // One failing matchday keeps the rest of the window.
            match get_json(&format!("{url}?dates={day}")).await {
                Ok(data) => events.extend(events_of(&data)),
                Err(e) => eprintln!("{e} [{code} matchday {day}]"),
            }
        }
        Ok(scoreboard_fixtures(&events, code, &text(&board["leagues"][0], "name")))
    }

    async fn fetch_team_schedule(&self, slug: &str, team_id: &str) -> Result<Vec<Fixture>, String> {
        let url = format!("{BASE}/{}/teams/{}/schedule?fixture=true", segment(slug)?, segment(team_id)?);
        Ok(parse_team_schedule(&get_json(&url).await?, slug))
    }

    async fn fetch_team_directory(&self, slug: &str) -> Result<Vec<DirectoryTeam>, String> {
        let data = get_json(&format!("{BASE}/{}/teams", segment(slug)?)).await?;
        Ok(parse_team_directory(&data, slug))
    }

    async fn fetch_live_state(&self, codes: &[String]) -> Vec<LiveState> {
        let mut all = Vec::new();
        for code in codes {
            let Some(slug) = espn_slug_for(code) else { continue };
            match get_json(&format!("{BASE}/{slug}/scoreboard")).await {
                Ok(data) => all.extend(parse_live_state(&data, code)),
                Err(e) => eprintln!("{e} [{code} live state]"),
            }
        }
        all
    }
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn events_of(data: &Value) -> Vec<Value> {
    array(&data["events"]).to_vec()
}

/// `YYYYMMDD` of the calendar entries inside the window. Only `day` calendars (lists of date
/// strings) count; cup and tournament calendars list rounds as objects.
fn calendar_days(board: &Value, date_from: &str, date_to: &str) -> Vec<String> {
    let calendar = array(&board["leagues"][0]["calendar"]);
    if !calendar.first().is_some_and(Value::is_string) || date_from.is_empty() || date_to.is_empty() {
        return Vec::new();
    }
    let (from, to) = (date_from.replace('-', ""), date_to.replace('-', ""));
    calendar
        .iter()
        .filter_map(Value::as_str)
        .map(compact_day)
        .filter(|day| *day >= from && *day <= to)
        .collect()
}

fn compact_day(date: &str) -> String {
    date.chars().take(10).filter(|c| *c != '-').collect()
}

fn has_day(events: &[Value], day: &str) -> bool {
    events.iter().any(|e| e["date"].as_str().is_some_and(|d| compact_day(d) == day))
}

/// JS `Number(score)`, with `NaN` (as JSON shows it) and a missing score as `None`. Team schedules
/// send `{ "value": 2.0, "displayValue": "2" }`.
fn score(v: &Value) -> Option<i64> {
    match v {
        Value::Object(o) => o.get("displayValue").and_then(score),
        Value::Number(n) => n.as_i64(),
        Value::String(s) if s.trim().is_empty() => Some(0),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn home_and_away(event: &Value) -> Option<(&Value, &Value)> {
    let competitors = array(&event["competitions"][0]["competitors"]);
    let side = |which: &str| competitors.iter().find(|c| c["homeAway"] == which);
    Some((side("home")?, side("away")?))
}

/// The match clock while in play, such as `45'+2'` or `HT`.
pub fn format_espn_minute(status: &Value) -> Option<String> {
    let kind = &status["type"];
    if kind["state"] != "in" {
        return None;
    }
    let short = text(kind, "shortDetail").trim().to_string();
    if short.contains('\'') || short == "HT" || short == "HALFTIME" {
        return Some(short);
    }
    match js_string(&status["displayClock"]).filter(|c| !c.is_empty()) {
        Some(clock) => Some(match clock.trim() {
            "0" | "0.0" => "1'".into(),
            clock if clock.contains('\'') => clock.into(),
            clock => format!("{clock}'"),
        }),
        None if short.is_empty() => Some("LIVE".into()),
        None => Some(short),
    }
}

fn team(competitor: &Value) -> Team {
    let team = &competitor["team"];
    let logo = text(team, "logo");
    Team {
        id: String::new(),
        name: text(team, "displayName"),
        crest: if logo.is_empty() { text(&team["logos"][0], "href") } else { logo },
    }
}

fn event_to_fixture(event: &Value, code: &str, league_name: &str) -> Option<Fixture> {
    let (home, away) = home_and_away(event)?;
    // bug 18: team schedules put the status under `competitions[0]` only.
    let status = if event["status"].is_null() { &event["competitions"][0]["status"] } else { &event["status"] };
    let code = if code.is_empty() { code_for_espn_slug(&text(&event["league"], "slug")) } else { code };
    Some(Fixture {
        id: format!("espn:{}", js_string(&event["id"]).unwrap_or_default()),
        kickoff_utc: Some(text(event, "date")).filter(|d| !d.is_empty()),
        status: match status["type"]["state"].as_str() {
            Some("post") => "finished",
            Some("in") => "live",
            _ => "scheduled",
        }
        .into(),
        minute: format_espn_minute(status),
        home_team: team(home),
        away_team: team(away),
        competition: Competition { code: code.into(), name: league_name.into() },
        score: Score { home: score(&home["score"]), away: score(&away["score"]) },
        extra: Default::default(),
    })
}

/// Scoreboard events to fixtures, the first of each event id.
fn scoreboard_fixtures(events: &[Value], code: &str, league_name: &str) -> Vec<Fixture> {
    let mut seen = HashSet::new();
    let mut fixtures = Vec::new();
    for event in events {
        let id = text(event, "id");
        if id.is_empty() || seen.contains(&id) {
            continue;
        }
        if let Some(fixture) = event_to_fixture(event, code, league_name) {
            seen.insert(id);
            fixtures.push(fixture);
        }
    }
    fixtures
}

/// bug 19: each event names its own competition, so a cup match isn't labelled as the league.
fn parse_team_schedule(data: &Value, slug: &str) -> Vec<Fixture> {
    let fallback_name = text(&data["season"], "displayName");
    array(&data["events"])
        .iter()
        .filter_map(|e| {
            let league = &e["league"];
            let event_slug = text(league, "slug");
            let code = code_for_espn_slug(if event_slug.is_empty() { slug } else { &event_slug });
            let name = Some(text(league, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.clone());
            event_to_fixture(e, code, &name)
        })
        .collect()
}

fn parse_team_directory(data: &Value, slug: &str) -> Vec<DirectoryTeam> {
    array(&data["sports"][0]["leagues"][0]["teams"])
        .iter()
        .map(|entry| &entry["team"])
        .filter(|team| team.is_object())
        .map(|team| DirectoryTeam {
            id: js_string(&team["id"]).unwrap_or_default(),
            name: Some(text(team, "displayName")).filter(|n| !n.is_empty()).unwrap_or_else(|| text(team, "name")),
            espn_slug: slug.into(),
        })
        .collect()
}

fn parse_live_state(data: &Value, code: &str) -> Vec<LiveState> {
    array(&data["events"])
        .iter()
        .filter_map(|event| {
            let (home, away) = home_and_away(event)?;
            let status = &event["status"];
            let state = text(&status["type"], "state");
            Some(LiveState {
                event_id: js_string(&event["id"]).unwrap_or_default(),
                kickoff_utc: Some(text(event, "date")).filter(|d| !d.is_empty()),
                competition_code: code.into(),
                home_name: text(&home["team"], "displayName"),
                away_name: text(&away["team"], "displayName"),
                state: if state.is_empty() { "pre".into() } else { state },
                completed: super::truthy(&status["type"]["completed"]),
                minute: Some(text(status, "displayClock")).filter(|m| !m.is_empty()),
                score_home: score(&home["score"]),
                score_away: score(&away["score"]),
            })
        })
        .collect()
}

/// Finds a favorite's ESPN team by name in the big-five and Nations League directories. `cache`
/// keeps each directory for later lookups. A directory that fails is logged and skipped.
pub async fn resolve_espn_identity<A: EspnApi>(
    api: &A,
    name: &str,
    cache: &mut HashMap<String, Vec<DirectoryTeam>>,
) -> Option<EspnIdentity> {
    if name.is_empty() {
        return None;
    }
    for slug in ["ger.1", "eng.1", "esp.1", "ita.1", "fra.1", "uefa.nations"] {
        if !cache.contains_key(slug) {
            match api.fetch_team_directory(slug).await {
                Ok(teams) => {
                    cache.insert(slug.into(), teams);
                }
                Err(e) => {
                    eprintln!("{e} [{slug} team directory]");
                    continue;
                }
            }
        }
        // bug 7: compare with names_match, so accents and aliases resolve.
        if let Some(hit) = cache[slug].iter().find(|t| names_match(&t.name, name)) {
            return Some(EspnIdentity { espn_slug: hit.espn_slug.clone(), espn_team_id: hit.id.clone() });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture_file(name: &str) -> Value {
        let path = format!("{}/../tests/fixtures/http/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
    }

    /// espn-expected.json holds what the Electron provider returned for the same files.
    #[test]
    fn parsers_match_the_js_provider_on_captured_responses() {
        let expected = fixture_file("espn-expected.json");
        for (key, file, code) in [
            ("scoreboard", "espn-scoreboard.json", "PL"),
            ("cup", "espn-scoreboard-cup.json", "ENG-FA"),
            ("edge", "espn-scoreboard-edge.json", "PL"),
        ] {
            let board = fixture_file(file);
            let fixtures = scoreboard_fixtures(&events_of(&board), code, &text(&board["leagues"][0], "name"));
            assert!(!fixtures.is_empty(), "{key}");
            assert_eq!(json!(fixtures), expected[key]["fixtures"], "{key} fixtures");
            assert_eq!(json!(parse_live_state(&board, code)), expected[key]["live"], "{key} live state");
        }
        let schedule = parse_team_schedule(&fixture_file("espn-team-schedule.json"), "eng.1");
        assert!(!schedule.is_empty());
        // bug 19: the name now comes from each event's league, not the season.
        let mut want = expected["schedule"].clone();
        for f in want.as_array_mut().unwrap() {
            f["competition"]["name"] = json!("English Premier League");
        }
        assert_eq!(json!(schedule), want);
        let directory = parse_team_directory(&fixture_file("espn-team-directory.json"), "eng.1");
        assert_eq!(directory.len(), 20);
        assert_eq!(json!(directory), expected["directory"]);
    }

    #[test]
    fn team_schedule_reads_status_and_competition_from_each_event() {
        let schedule = parse_team_schedule(&fixture_file("espn-team-schedule-live.json"), "eng.1");
        let cup = &schedule[0];
        assert_eq!((cup.status.as_str(), cup.minute.as_deref()), ("live", Some("67'")), "bug 18");
        assert_eq!((cup.competition.code.as_str(), cup.competition.name.as_str()), ("ENG-FA", "English FA Cup"), "bug 19");
        assert_eq!((cup.score.home, cup.score.away), (Some(1), Some(2)));
        let europa = &schedule[1];
        assert_eq!((europa.status.as_str(), europa.competition.code.as_str()), ("scheduled", ""), "unregistered cup is not PL");
        assert_eq!(europa.competition.name, "UEFA Europa League");
    }

    #[test]
    fn calendar_days_come_only_from_date_string_calendars() {
        let days = |file: &str| calendar_days(&fixture_file(file), "2026-12-25", "2027-01-02");
        let league = days("espn-scoreboard.json");
        assert!(league.contains(&"20261226".to_string()), "{league:?}");
        assert!(league.iter().all(|d| ("20261225"..="20270102").contains(&d.as_str())));
        assert!(days("espn-scoreboard-cup.json").is_empty(), "object calendar");

        let board = json!({ "leagues": [{ "calendar": ["2026-09-01T07:00Z", { "x": 1 }, 5, "2026-09-02T07:00Z"] }] });
        assert_eq!(calendar_days(&board, "2026-09-01", "2026-09-02"), ["20260901", "20260902"]);
        assert!(calendar_days(&board, "", "2026-09-02").is_empty());
        assert!(calendar_days(&json!({ "leagues": [{ "calendar": "daily" }] }), "2026-09-01", "2026-09-02").is_empty());
        assert!(calendar_days(&json!({}), "2026-09-01", "2026-09-02").is_empty());

        assert!(has_day(&[json!({ "date": "2026-09-01T19:00Z" })], "20260901"));
        assert!(!has_day(&[json!({}), json!({ "date": "2026-09-01T19:00Z" })], "20260902"));
    }

    #[test]
    fn registry_maps_codes_and_slugs_both_ways() {
        for l in all_leagues() {
            assert_eq!(espn_slug_for(l.code), Some(l.espn_slug));
            assert_eq!(code_for_espn_slug(l.espn_slug), l.code);
        }
        assert_eq!(espn_slug_for("XX"), None);
        assert_eq!(code_for_espn_slug(""), "");
    }

    #[test]
    fn url_segments_are_plain_ids() {
        assert!(segment("eng.league_cup").is_ok());
        for bad in ["", "..", "1/2", "1?x=1", "é"] {
            assert!(segment(bad).is_err(), "{bad}");
        }
    }

    struct Fake;

    impl EspnApi for Fake {
        async fn fetch_fixtures(&self, _: &str, _: &str, _: &str) -> Result<Vec<Fixture>, String> {
            unimplemented!()
        }
        async fn fetch_team_schedule(&self, _: &str, _: &str) -> Result<Vec<Fixture>, String> {
            unimplemented!()
        }
        async fn fetch_team_directory(&self, slug: &str) -> Result<Vec<DirectoryTeam>, String> {
            let team = |id: &str, name: &str| DirectoryTeam { id: id.into(), name: name.into(), espn_slug: slug.into() };
            match slug {
                "ger.1" => Err("boom".into()),
                "esp.1" => Ok(vec![team("1068", "Atlético Madrid")]),
                _ => Ok(Vec::new()),
            }
        }
        async fn fetch_live_state(&self, _: &[String]) -> Vec<LiveState> {
            unimplemented!()
        }
    }

    #[test]
    fn identity_lookup_matches_aliases_and_survives_a_failing_directory() {
        tauri::async_runtime::block_on(async {
            let mut cache = HashMap::new();
            let hit = resolve_espn_identity(&Fake, "Atletico Madrid", &mut cache).await;
            assert_eq!(json!(hit), json!({ "espnSlug": "esp.1", "espnTeamId": "1068" }));
            assert!(cache.contains_key("eng.1") && !cache.contains_key("ger.1"));
            assert_eq!(resolve_espn_identity(&Fake, "Nobody", &mut cache).await, None);
            assert_eq!(resolve_espn_identity(&Fake, "", &mut cache).await, None);
        });
    }

    /// `cargo test -- --ignored espn_live` hits the real API.
    #[test]
    #[ignore = "network"]
    fn espn_live() {
        tauri::async_runtime::block_on(async {
            let today = chrono::Utc::now();
            let day = |offset: i64| (today + chrono::Duration::days(offset)).format("%Y-%m-%d").to_string();
            let fixtures = Espn.fetch_fixtures("PL", &day(-1), &day(7)).await.unwrap();
            let schedule = Espn.fetch_team_schedule("eng.1", "359").await.unwrap();
            let directory = Espn.fetch_team_directory("eng.1").await.unwrap();
            let live = Espn.fetch_live_state(&["PL".into(), "CL".into()]).await;
            println!(
                "fixtures {}, schedule {}, directory {}, live states {}",
                fixtures.len(),
                schedule.len(),
                directory.len(),
                live.len()
            );
            assert!(directory.len() >= 18);
            assert!(!fixtures.is_empty() || !schedule.is_empty());
            let times = fixtures.iter().chain(&schedule).filter_map(|f| f.kickoff_utc.as_deref());
            for t in times.chain(live.iter().filter_map(|s| s.kickoff_utc.as_deref())) {
                assert!(super::super::dates::parse_time(t).is_some(), "{t}");
            }
        });
    }
}
