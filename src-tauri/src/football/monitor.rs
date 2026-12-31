//! Ported from src/main/footballMonitor.js (Phase 5): schedule sweeps, the live watcher and the
//! Fixture Events (reminder, kickoff, goal, full-time).
//!
//! The scheduler calls `tick` every 30 s and the monitor decides what is due. Settings are read
//! from the store on every tick, so favorites, pins, leagues and reminder time apply at once
//! (bug 10). Status changes go to the store; the running minute and score stay in memory.

use super::dates::parse_time;
use super::espn::{EspnApi, LiveState, LEAGUES};
use super::manager::{fold_name, is_watched_fixture, names_match, Competition, Fixture, Score, Team};
use super::{text, truthy};
use crate::events::{Emit, Event};
use crate::store::{FootballPopups, lock, Settings, SharedStore};
use chrono::{DateTime, Duration, Local, Utc};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const FIXTURES_KEY: &str = "footballFixtures";
const MAX_HISTORY: usize = 50;
const INTERNATIONAL: &[&str] = &["UNL", "WC", "EC", "INT-FR"];
/// Each domestic cup, in `EXTRA_LEAGUES` order, with the league of its country.
const CUP_PARENTS: &[(&str, &str)] = &[
    ("ENG-FA", "PL"),
    ("ENG-LC", "PL"),
    ("ESP-CDR", "PD"),
    ("ITA-CI", "SA"),
    ("GER-PK", "BL1"),
    ("GER-SC", "BL1"),
    ("FRA-TC", "FL1"),
];

const WATCH_EVERY: Duration = Duration::seconds(75);
const SWEEP_EVERY: Duration = Duration::hours(6);
/// Favorite team schedules, and the retry after a failed league sweep.
const TEAM_EVERY: Duration = Duration::minutes(20);
const WINDOW_BEFORE: Duration = Duration::minutes(30);
const WINDOW_AFTER: Duration = Duration::minutes(165);
/// A fixture still live this long after kickoff, with no source reporting it, is over.
const DEAD_MAN: Duration = Duration::hours(3);
const PRUNE_AFTER: Duration = Duration::days(2);
const PACE: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 0 } else { 250 });

/// The settings one tick works from.
struct Config {
    favorites: Vec<Value>,
    pins: Vec<Value>,
    /// Leagues, then the cups to sweep.
    codes: Vec<String>,
    live_boost: bool,
    reminder_minutes: i64,
    popups: bool,
    football_popups: FootballPopups,
    theme: String,
}

impl Config {
    fn from(s: &Settings) -> Config {
        let chosen: Vec<&str> = if s.football_all_leagues {
            LEAGUES.iter().map(|l| l.code).collect()
        } else {
            s.football_leagues.iter().map(String::as_str).collect()
        };
        let mut codes: Vec<String> = Vec::new();
        for c in &chosen {
            let expanded = match *c {
                "__INTL__" => INTERNATIONAL,
                "__CUPS__" => &[],
                _ => std::slice::from_ref(c),
            };
            for code in expanded {
                if !codes.iter().any(|x| x == code) {
                    codes.push(code.to_string());
                }
            }
        }
        if s.football_cups_enabled {
            let all_cups = s.football_leagues.iter().any(|c| c == "__CUPS__");
            for (cup, parent) in CUP_PARENTS {
                if all_cups || codes.iter().any(|c| c == parent) {
                    codes.push(cup.to_string());
                }
            }
        }
        Config {
            favorites: s.football_favorite_teams.clone(),
            pins: s.football_pinned_fixtures.clone(),
            codes,
            live_boost: s.football_live_boost,
            reminder_minutes: s.reminder_minutes(),
            popups: s.show_notifications,
            football_popups: s.football_popups.clone(),
            theme: s.theme().into(),
        }
    }

    fn reminder(&self) -> Duration {
        Duration::minutes(self.reminder_minutes)
    }

    fn watches(&self, id: &str, home: &str, away: &str) -> bool {
        let probe = Fixture {
            id: id.into(),
            home_team: Team { name: home.into(), ..Team::default() },
            away_team: Team { name: away.into(), ..Team::default() },
            ..Fixture::default()
        };
        is_watched_fixture(&probe, &self.favorites, &self.pins)
    }
}

/// A watched fixture the watcher follows this tick.
struct Target {
    id: String,
    home: String,
    away: String,
    code: String,
    kickoff_utc: Option<String>,
    kickoff: Option<DateTime<Utc>>,
    cached_status: String,
    status: String,
    /// A source reported this fixture this tick.
    reported: bool,
    from_cache: bool,
    minute: Option<String>,
    score: Score,
    /// The in-play score from the last tick, for goal detection.
    last_score: Option<Score>,
}

#[derive(Clone)]
struct LiveScore {
    minute: Option<String>,
    score: Score,
}

#[derive(Default)]
struct State {
    last_statuses: HashMap<String, String>,
    /// Fixture id to its minute and score while in play.
    live: HashMap<String, LiveScore>,
    /// When each competition code, `team:<slug>/<id>` and `watch` is next due.
    due: HashMap<String, DateTime<Utc>>,
    last_sweep: Option<DateTime<Utc>>,
    last_watch: Option<DateTime<Utc>>,
}

pub struct FootballMonitor<A> {
    api: A,
    store: SharedStore,
    emit: Emit,
    state: Mutex<State>,
    /// Held for one run, so runs never overlap.
    running: tokio::sync::Mutex<()>,
}

impl<A: EspnApi> FootballMonitor<A> {
    pub fn new(api: A, store: SharedStore, emit: Emit) -> Self {
        FootballMonitor { api, store, emit, state: Mutex::default(), running: tokio::sync::Mutex::new(()) }
    }

    /// Does whatever is due: league and cup sweeps every 6 h, favorite team schedules every
    /// 20 min, and the watcher every 75 s. A tick that overlaps a running one does nothing.
    pub async fn tick(&self, now: DateTime<Utc>) {
        if let Ok(_running) = self.running.try_lock() {
            self.run(now).await;
        }
    }

    /// The Check Now button: waits for a running tick, sweeps everything, then watches.
    /// Returns the status.
    pub async fn check_now(&self, now: DateTime<Utc>) -> Value {
        let _running = self.running.lock().await;
        lock(&self.state).due.clear();
        self.run(now).await;
        self.status(&lock(&self.store).settings)
    }

    /// Waits for a running tick, then watches, as after pinning a fixture. Returns the status.
    pub async fn check_watch(&self, now: DateTime<Utc>) -> Value {
        let _running = self.running.lock().await;
        lock(&self.state).due.remove("watch");
        self.run(now).await;
        self.status(&lock(&self.store).settings)
    }

    /// The stored fixtures with the in-play minute and score. Takes the settings so a caller
    /// that holds the store lock can use it.
    pub fn schedule(&self, s: &Settings) -> Vec<Fixture> {
        let st = lock(&self.state);
        let mut fixtures = read_fixtures(s);
        for f in &mut fixtures {
            if let Some(live) = st.live.get(&f.id) {
                f.minute = live.minute.clone();
                f.score = live.score.clone();
            }
        }
        fixtures
    }

    /// Electron's `getStatus()` shape.
    pub fn status(&self, s: &Settings) -> Value {
        let schedule = self.schedule(s);
        let watched: Vec<&Fixture> = schedule
            .iter()
            .filter(|f| is_watched_fixture(f, &s.football_favorite_teams, &s.football_pinned_fixtures))
            .collect();
        let next = watched
            .iter()
            .filter(|f| f.status != "finished")
            .min_by_key(|f| kickoff_of(f).unwrap_or(DateTime::<Utc>::MIN_UTC));
        let live: Vec<&&Fixture> = watched.iter().filter(|f| f.status == "live").collect();
        let st = lock(&self.state);
        json!({
            "nextWatched": next,
            "liveWatched": live,
            "watchedCount": watched.len(),
            "lastSweep": st.last_sweep.map(|t| t.timestamp_millis()),
            "lastWatch": st.last_watch.map(|t| t.timestamp_millis()),
        })
    }

    async fn run(&self, now: DateTime<Utc>) {
        let cfg = Config::from(&lock(&self.store).settings);
        let (codes, teams, watch) = {
            let st = lock(&self.state);
            let due = |key: &str| st.due.get(key).is_none_or(|t| *t <= now);
            let codes: Vec<String> = cfg.codes.iter().filter(|c| due(c)).cloned().collect();
            let teams: Vec<(String, String, String)> = cfg
                .favorites
                .iter()
                .map(|f| (text(f, "name"), text(f, "espnSlug"), text(f, "espnTeamId")))
                .filter(|(_, slug, id)| !slug.is_empty() && !id.is_empty() && due(&format!("team:{slug}/{id}")))
                .collect();
            (codes, teams, due("watch"))
        };

        if !codes.is_empty() || !teams.is_empty() {
            self.sweep(now, &codes, &teams).await;
        }
        if watch {
            lock(&self.state).due.insert("watch".into(), now + WATCH_EVERY);
            self.watch(now, &cfg).await;
        }
        if !codes.is_empty() || !teams.is_empty() || watch {
            let status = self.status(&lock(&self.store).settings);
            (self.emit)(Event::FootballStatus(status));
        }
    }

    /// Fetches the due competitions and team schedules, then merges them into the stored fixtures.
    async fn sweep(&self, now: DateTime<Utc>, codes: &[String], teams: &[(String, String, String)]) {
        let day = |d: Duration| (now + d).format("%Y-%m-%d").to_string();
        let (from, to) = (day(-Duration::days(1)), day(Duration::days(7)));
        let mut fetched = Vec::new();
        for (i, code) in codes.iter().enumerate() {
            if i > 0 {
                pace().await;
            }
            let next = match self.api.fetch_fixtures(code, &from, &to).await {
                Ok(fixtures) => {
                    fetched.extend(fixtures);
                    now + SWEEP_EVERY
                }
                Err(e) => {
                    eprintln!("[football] ESPN {code} sweep failed: {e}");
                    now + TEAM_EVERY
                }
            };
            lock(&self.state).due.insert(code.clone(), next);
        }
        for (name, slug, id) in teams {
            pace().await;
            match self.api.fetch_team_schedule(slug, id).await {
                Ok(fixtures) => fetched.extend(fixtures.into_iter().map(|mut f| {
                    f.extra.insert("viaFavorite".into(), json!(name));
                    f
                })),
                Err(e) => eprintln!("[football] ESPN team schedule for {name} ({slug}/{id}) failed: {e}"),
            }
            lock(&self.state).due.insert(format!("team:{slug}/{id}"), now + TEAM_EVERY);
        }

        // Merge into the fixtures as they are now, so watcher writes made meanwhile survive.
        let mut store = lock(&self.store);
        let before = read_fixtures(&store.settings);
        let mut fixtures = before.clone();
        for f in fetched {
            merge_fixture(&mut fixtures, f);
        }
        let cutoff = now - PRUNE_AFTER;
        fixtures.retain(|f| kickoff_of(f).is_some_and(|k| k > cutoff));
        // Events of fixtures that are neither stored nor pinned can never fire again.
        let s = &mut store.settings;
        let known: HashSet<String> =
            fixtures.iter().map(|f| f.id.clone()).chain(s.football_pinned_fixtures.iter().map(|p| text(p, "id"))).collect();
        let logged = s.match_event_log.len();
        s.match_event_log.retain(|id, _| known.contains(id));
        if fixtures != before || s.match_event_log.len() != logged {
            write_fixtures(s, &fixtures);
            store.mark_dirty();
        }
        let mut st = lock(&self.state);
        st.live.retain(|id, _| fixtures.iter().any(|f| f.id == *id));
        st.last_statuses.retain(|id, _| known.contains(id));
        st.last_sweep = Some(now);
    }

    /// Polls today's scoreboards of competitions with a fixture near kickoff, updates statuses,
    /// and fires the Fixture Events of watched fixtures.
    async fn watch(&self, now: DateTime<Utc>, cfg: &Config) {
        let (mut targets, codes) = self.watch_targets(now, cfg);
        // bug 16: nothing near kickoff, nothing fetched.
        let states = if cfg.live_boost && !codes.is_empty() {
            self.api.fetch_live_state(&codes).await
        } else {
            Vec::new()
        };
        let popups = {
            let mut store = lock(&self.store);
            let mut st = lock(&self.state);
            let s = &mut store.settings;
            let before = read_fixtures(s);
            let mut fixtures = before.clone();
            apply_live_states(&states, &mut targets, &mut fixtures, &mut st.live, &cfg.favorites);
            let (popups, logged) = fire_events(&targets, s, &mut st, &mut fixtures, now, cfg);
            let changed = fixtures != before;
            if changed {
                write_fixtures(s, &fixtures);
            }
            if logged || changed {
                store.mark_dirty();
            }
            st.last_watch = Some(now);
            popups
        };
        for p in popups {
            (self.emit)(Event::Popup(p));
        }
    }

    /// The watched fixtures and pins near kickoff, and the competitions whose scoreboards to poll.
    fn watch_targets(&self, now: DateTime<Utc>, cfg: &Config) -> (Vec<Target>, Vec<String>) {
        // Wide enough for the reminder, which may be set up to 120 min before kickoff.
        let before = cfg.reminder().max(WINDOW_BEFORE);
        let near = |k: Option<DateTime<Utc>>, status: &str| {
            status == "live" || k.is_none_or(|k| now >= k - before && now <= k + WINDOW_AFTER)
        };
        let store = lock(&self.store);
        let st = lock(&self.state);
        let mut targets: Vec<Target> = Vec::new();
        let mut codes: Vec<String> = Vec::new();
        for f in &read_fixtures(&store.settings) {
            let kickoff = kickoff_of(f);
            if !near(kickoff, &f.status) {
                continue;
            }
            let watched = cfg.watches(&f.id, &f.home_team.name, &f.away_team.name);
            // Unwatched fixtures of enabled competitions get live scores too.
            if watched || cfg.codes.contains(&f.competition.code) {
                codes.push(f.competition.code.clone());
            }
            if watched {
                targets.push(Target {
                    id: f.id.clone(),
                    home: f.home_team.name.clone(),
                    away: f.away_team.name.clone(),
                    code: f.competition.code.clone(),
                    kickoff_utc: f.kickoff_utc.clone(),
                    kickoff,
                    cached_status: f.status.clone(),
                    status: f.status.clone(),
                    reported: false,
                    from_cache: true,
                    minute: f.minute.clone(),
                    score: st.live.get(&f.id).map_or_else(|| f.score.clone(), |l| l.score.clone()),
                    last_score: st.live.get(&f.id).map(|l| l.score.clone()),
                });
            }
        }
        for p in &cfg.pins {
            let id = text(p, "id");
            if id.is_empty() || targets.iter().any(|t| t.id == id) {
                continue;
            }
            let kickoff_utc = Some(text(p, "kickoffUtc")).filter(|k| !k.is_empty());
            let kickoff = kickoff_utc.as_deref().and_then(parse_time);
            let status = Some(text(p, "status")).filter(|s| !s.is_empty()).unwrap_or_else(|| "scheduled".into());
            if !near(kickoff, &status) {
                continue;
            }
            let code = text(&p["competition"], "code");
            codes.push(code.clone());
            targets.push(Target {
                home: text(&p["homeTeam"], "name"),
                away: text(&p["awayTeam"], "name"),
                code,
                kickoff_utc,
                kickoff,
                cached_status: status.clone(),
                status,
                reported: false,
                from_cache: false,
                minute: None,
                score: Score::default(),
                last_score: st.live.get(&id).map(|l| l.score.clone()),
                id,
            });
        }
        codes.retain(|c| !c.is_empty());
        codes.sort();
        codes.dedup();
        (targets, codes)
    }
}

/// Writes the scoreboards into the targets, the stored fixtures and the in-play scores. A
/// favorite's match that no sweep cached becomes a pseudo fixture and a target.
fn apply_live_states(
    states: &[LiveState],
    targets: &mut Vec<Target>,
    fixtures: &mut Vec<Fixture>,
    live_scores: &mut HashMap<String, LiveScore>,
    favorites: &[Value],
) {
    for state in states {
        let status = status_of(&state.state);
        let live = LiveScore { minute: state.minute.clone(), score: Score { home: state.score_home, away: state.score_away } };
        if let Some(t) = targets.iter_mut().find(|t| same_match(&t.home, &t.away, t.kickoff_utc.as_deref(), state)) {
            t.status = status.into();
            t.minute = live.minute.clone();
            t.score = live.score.clone();
            t.reported = true;
            set_live(live_scores, &t.id, status, &live);
        } else if favorites.iter().any(|f| {
            let name = text(f, "name");
            names_match(&name, &state.home_name) || names_match(&name, &state.away_name)
        }) {
            let target = pseudo_target(state, status, live_scores.get(&pseudo_id(state)).map(|l| l.score.clone()));
            if let Some(f) = fixtures.iter_mut().find(|f| f.id == target.id) {
                set_status(f, status, &live.score);
            } else {
                fixtures.push(pseudo_fixture(&target));
            }
            set_live(live_scores, &target.id, status, &live);
            targets.push(target);
        }
        // bug 8: names and kickoff day, so a repeat pairing updates the right fixture.
        if let Some(f) = fixtures.iter_mut().find(|f| same_match(&f.home_team.name, &f.away_team.name, f.kickoff_utc.as_deref(), state)) {
            set_status(f, status, &live.score);
            set_live(live_scores, &f.id, status, &live);
        }
    }
}

/// Fires each target's due Fixture Events, records them, and stores its new status. Returns the
/// popups and whether History changed.
fn fire_events(
    targets: &[Target],
    s: &mut Settings,
    st: &mut State,
    fixtures: &mut [Fixture],
    now: DateTime<Utc>,
    cfg: &Config,
) -> (Vec<Value>, bool) {
    let mut popups = Vec::new();
    let mut logged = false;
    for t in targets {
        let prev = st.last_statuses.get(&t.id).cloned().filter(|p| !p.is_empty()).or_else(|| {
            Some(t.cached_status.clone()).filter(|c| !c.is_empty())
        });
        let silent_too_long = !t.reported && t.kickoff.is_some_and(|k| now > k + DEAD_MAN);
        let cur = if t.status == "live" && silent_too_long { "finished" } else { t.status.as_str() };
        let fired = |kind: &str| truthy(&s.match_event_log.get(&t.id).map_or(Value::Null, |e| e[kind].clone()));

        let mut events: Vec<(&str, Option<&Score>)> = Vec::new();
        if !fired("reminder") && cur == "scheduled" && t.kickoff.is_some_and(|k| now >= k - cfg.reminder() && now < k) {
            events.push(("reminder", None));
        }
        if !fired("kickoff") && prev.as_deref().is_none_or(|p| p == "scheduled") && cur == "live" {
            events.push(("kickoff", None));
        }
        if t.reported && cur == "live" && t.last_score.as_ref().is_some_and(|old| scored(old, &t.score)) {
            events.push(("goal", Some(&t.score)));
        }
        if !fired("fulltime") && cur == "finished" && prev.as_deref() != Some("finished") {
            events.push(("fulltime", Some(&t.score)));
        }
        for (kind, score) in events {
            if !cfg.watches(&t.id, &t.home, &t.away) {
                continue;
            }
            // Goals are popups only: History has no label for them.
            if kind != "goal" {
                record(s, t, kind, score, now);
                logged = true;
            }
            if cfg.popups && cfg.football_popups.wants(kind) {
                popups.push(popup(t, kind, score, cfg));
            }
        }

        st.last_statuses.insert(t.id.clone(), cur.into());
        if cur != "live" {
            st.live.remove(&t.id);
        }
        if t.from_cache {
            if let Some(f) = fixtures.iter_mut().find(|f| f.id == t.id) {
                set_status(f, cur, &t.score);
            }
        }
    }
    (popups, logged)
}

async fn pace() {
    if !PACE.is_zero() {
        tokio::time::sleep(PACE).await;
    }
}

pub fn clear_history(s: &mut Settings) {
    s.match_history.clear();
    s.match_event_log.clear();
}

/// Removes history entries with the item's `fixtureId` or `timestamp`.
pub fn delete_history_item(s: &mut Settings, item: &Value) {
    let hit = |key: &str, h: &Value| truthy(&item[key]) && h[key] == item[key];
    s.match_history.retain(|h| !hit("fixtureId", h) && !hit("timestamp", h));
}

fn read_fixtures(s: &Settings) -> Vec<Fixture> {
    let list = s.extra.get(FIXTURES_KEY).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let fixtures: Vec<Fixture> = list.iter().filter_map(|f| serde_json::from_value(f.clone()).ok()).collect();
    // Logged when the count changes, since this runs on every status read.
    static DROPPED: AtomicUsize = AtomicUsize::new(0);
    let dropped = list.len() - fixtures.len();
    if DROPPED.swap(dropped, Ordering::Relaxed) != dropped && dropped > 0 {
        eprintln!("[football] ignoring {dropped} stored fixtures with missing or mistyped fields");
    }
    fixtures
}

fn write_fixtures(s: &mut Settings, fixtures: &[Fixture]) {
    s.extra.insert(FIXTURES_KEY.into(), json!(fixtures));
}

fn kickoff_of(f: &Fixture) -> Option<DateTime<Utc>> {
    f.kickoff_utc.as_deref().and_then(parse_time)
}

fn status_of(espn_state: &str) -> &'static str {
    match espn_state {
        "post" => "finished",
        "in" => "live",
        _ => "scheduled",
    }
}

/// JS `sameFixture`'s day rule: the same local calendar day, or either kickoff unknown.
fn same_day(a: Option<&str>, b: Option<&str>) -> bool {
    match (a.and_then(parse_time), b.and_then(parse_time)) {
        (Some(a), Some(b)) => a.with_timezone(&Local).date_naive() == b.with_timezone(&Local).date_naive(),
        _ => true,
    }
}

fn same_match(home: &str, away: &str, kickoff: Option<&str>, s: &LiveState) -> bool {
    names_match(home, &s.home_name) && names_match(away, &s.away_name) && same_day(kickoff, s.kickoff_utc.as_deref())
}

fn same_fixture(a: &Fixture, b: &Fixture) -> bool {
    names_match(&a.home_team.name, &b.home_team.name)
        && names_match(&a.away_team.name, &b.away_team.name)
        && same_day(a.kickoff_utc.as_deref(), b.kickoff_utc.as_deref())
}

/// Adds a swept fixture. For an entry already holding the same real match, the existing one wins,
/// unless it lacks a competition code that the new one has.
fn merge_fixture(list: &mut Vec<Fixture>, f: Fixture) {
    let (fh, fa) = (&f.home_team.name, &f.away_team.name);
    let dup = list.iter().position(|e| {
        let (eh, ea) = (&e.home_team.name, &e.away_team.name);
        e.id == f.id
            || same_fixture(e, &f)
            // A pseudo entry's kickoff and side order are guesses, so club identity alone retires it.
            || (e.extra.get("pseudo").is_some_and(truthy)
                && ((names_match(eh, fh) && names_match(ea, fa)) || (names_match(eh, fa) && names_match(ea, fh))))
    });
    match dup {
        None => list.push(f),
        Some(i) if list[i].id == f.id => {}
        Some(i) => {
            if list[i].competition.code.is_empty() && !f.competition.code.is_empty() {
                list.remove(i);
                list.push(f);
            }
        }
    }
}

/// Writes a status change, keeping the stored score where the new one is unknown. An unchanged
/// status writes nothing: the running minute and score live in `State::live`.
fn set_status(f: &mut Fixture, status: &str, score: &Score) {
    if f.status != status {
        f.status = status.into();
        f.score.home = score.home.or(f.score.home);
        f.score.away = score.away.or(f.score.away);
    }
}

fn set_live(live: &mut HashMap<String, LiveScore>, id: &str, status: &str, info: &LiveScore) {
    if status == "live" {
        live.insert(id.into(), info.clone());
    } else {
        live.remove(id);
    }
}

fn scored(old: &Score, new: &Score) -> bool {
    let up = |a: Option<i64>, b: Option<i64>| matches!((a, b), (Some(a), Some(b)) if b > a);
    up(old.home, new.home) || up(old.away, new.away)
}

fn pseudo_id(s: &LiveState) -> String {
    let day = s.kickoff_utc.as_deref().and_then(parse_time).map_or_else(|| "na".into(), |d| d.format("%Y-%m-%d").to_string());
    let slug = |n: &str| Some(fold_name(n).replace(' ', "-")).filter(|s| !s.is_empty()).unwrap_or_else(|| "unknown".into());
    format!("espn:{}-vs-{}@{day}", slug(&s.home_name), slug(&s.away_name))
}

fn pseudo_target(s: &LiveState, status: &str, last_score: Option<Score>) -> Target {
    Target {
        id: pseudo_id(s),
        home: s.home_name.clone(),
        away: s.away_name.clone(),
        code: s.competition_code.clone(),
        kickoff_utc: s.kickoff_utc.clone(),
        kickoff: s.kickoff_utc.as_deref().and_then(parse_time),
        cached_status: "scheduled".into(),
        status: status.into(),
        reported: true,
        from_cache: false,
        minute: s.minute.clone(),
        score: Score { home: s.score_home, away: s.score_away },
        last_score,
    }
}

fn pseudo_fixture(t: &Target) -> Fixture {
    let team = |name: &str| Team { name: name.into(), ..Team::default() };
    Fixture {
        id: t.id.clone(),
        kickoff_utc: t.kickoff_utc.clone(),
        status: t.status.clone(),
        minute: None,
        home_team: team(&t.home),
        away_team: team(&t.away),
        competition: Competition {
            code: t.code.clone(),
            name: if t.code.is_empty() { "LIVE".into() } else { t.code.clone() },
        },
        score: t.score.clone(),
        extra: Map::from_iter([("pseudo".into(), json!(true))]),
    }
}

/// Marks the event fired and adds it to History.
fn record(s: &mut Settings, t: &Target, kind: &str, score: Option<&Score>, now: DateTime<Utc>) {
    let entry = s.match_event_log.entry(t.id.clone()).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    entry[kind] = json!(true);
    let score = score.cloned().unwrap_or_default();
    s.match_history.insert(
        0,
        json!({
            "fixtureId": t.id,
            "type": kind,
            "title": format!("{} vs {}", t.home, t.away),
            "homeName": t.home,
            "awayName": t.away,
            "competitionCode": t.code,
            "scoreHome": score.home,
            "scoreAway": score.away,
            "timestamp": now.timestamp_millis(),
        }),
    );
    s.match_history.truncate(MAX_HISTORY);
}

/// The payload Electron's `onFixtureEvent` builds for `createPopupWindow`, plus `minute` for goals.
fn popup(t: &Target, kind: &str, score: Option<&Score>, cfg: &Config) -> Value {
    let score = score.cloned().unwrap_or_default();
    let mut p = json!({
        "fixtureId": t.id,
        "homeName": t.home,
        "awayName": t.away,
        "competitionCode": t.code,
        "kickoffUtc": t.kickoff_utc,
        "scoreHome": score.home,
        "scoreAway": score.away,
        "eventType": kind,
        "type": "football",
        "theme": cfg.theme,
        "reminderMinutes": cfg.reminder_minutes,
    });
    if kind == "goal" {
        p["minute"] = json!(t.minute);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::espn::{DirectoryTeam, EXTRA_LEAGUES};
    use crate::store::Store;
    use std::sync::Arc;

    const KICKOFF: &str = "2026-08-22T16:30:00Z";

    fn kickoff() -> DateTime<Utc> {
        parse_time(KICKOFF).unwrap()
    }

    fn mins(n: i64) -> DateTime<Utc> {
        kickoff() + Duration::minutes(n)
    }

    fn fixture(id: &str, home: &str, away: &str, code: &str) -> Fixture {
        Fixture {
            id: id.into(),
            kickoff_utc: Some(KICKOFF.into()),
            status: "scheduled".into(),
            home_team: Team { name: home.into(), ..Team::default() },
            away_team: Team { name: away.into(), ..Team::default() },
            competition: Competition { code: code.into(), name: code.into() },
            ..Fixture::default()
        }
    }

    fn state(home: &str, away: &str, espn_state: &str, score: (Option<i64>, Option<i64>), minute: Option<&str>) -> LiveState {
        LiveState {
            event_id: String::new(),
            kickoff_utc: Some(KICKOFF.into()),
            competition_code: "PL".into(),
            home_name: home.into(),
            away_name: away.into(),
            state: espn_state.into(),
            completed: espn_state == "post",
            minute: minute.map(String::from),
            score_home: score.0,
            score_away: score.1,
        }
    }

    /// Answers from canned data, records every call, and checks the store is unlocked during each.
    #[derive(Default)]
    struct Fake {
        store: Mutex<Option<SharedStore>>,
        live: Mutex<Vec<LiveState>>,
        fixtures: Mutex<HashMap<String, Result<Vec<Fixture>, String>>>,
        teams: Mutex<Vec<Fixture>>,
        calls: Mutex<Vec<String>>,
    }

    impl Fake {
        fn called(&self, call: &str) {
            if let Some(store) = lock(&self.store).as_ref() {
                assert!(store.try_lock().is_ok(), "store locked across a fetch");
            }
            lock(&self.calls).push(call.into());
        }
    }

    impl EspnApi for Arc<Fake> {
        async fn fetch_fixtures(&self, code: &str, _: &str, _: &str) -> Result<Vec<Fixture>, String> {
            self.called(&format!("fixtures:{code}"));
            lock(&self.fixtures).get(code).cloned().unwrap_or(Ok(Vec::new()))
        }
        async fn fetch_team_schedule(&self, slug: &str, id: &str) -> Result<Vec<Fixture>, String> {
            self.called(&format!("team:{slug}/{id}"));
            Ok(lock(&self.teams).clone())
        }
        async fn fetch_team_directory(&self, _: &str) -> Result<Vec<DirectoryTeam>, String> {
            unimplemented!()
        }
        async fn fetch_live_state(&self, codes: &[String]) -> Vec<LiveState> {
            self.called(&format!("live:{}", codes.join(",")));
            lock(&self.live).clone()
        }
    }

    struct Harness {
        fake: Arc<Fake>,
        store: SharedStore,
        events: Arc<Mutex<Vec<Event>>>,
        mon: FootballMonitor<Arc<Fake>>,
    }

    /// Favorite Arsenal, league PL only, no cups, the given cached fixtures.
    fn harness(fixtures: &[Fixture]) -> Harness {
        let dir = std::env::temp_dir().join("cn-football-monitor-never-written");
        let mut store = Store::load(&dir, &[]);
        let s = &mut store.settings;
        s.football_all_leagues = false;
        s.football_leagues = vec!["PL".into()];
        s.football_cups_enabled = false;
        s.football_favorite_teams = vec![json!({ "id": "", "name": "Arsenal" })];
        write_fixtures(s, fixtures);
        let store: SharedStore = Arc::new(Mutex::new(store));
        let fake = Arc::new(Fake::default());
        *lock(&fake.store) = Some(store.clone());
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let emit: Emit = Arc::new(move |e| lock(&sink).push(e));
        let mon = FootballMonitor::new(fake.clone(), store.clone(), emit);
        Harness { fake, store, events, mon }
    }

    impl Harness {
        fn tick(&self, now: DateTime<Utc>) {
            tauri::async_runtime::block_on(self.mon.tick(now));
        }
        fn watch(&self, now: DateTime<Utc>) {
            tauri::async_runtime::block_on(self.mon.check_watch(now));
        }
        fn set(&self, f: impl FnOnce(&mut Settings)) {
            f(&mut lock(&self.store).settings);
        }
        fn settings(&self) -> Settings {
            lock(&self.store).settings.clone()
        }
        fn stored(&self) -> Vec<Fixture> {
            read_fixtures(&lock(&self.store).settings)
        }
        fn live(&self, states: Vec<LiveState>) {
            *lock(&self.fake.live) = states;
        }
        fn popups(&self) -> Vec<Value> {
            lock(&self.events)
                .iter()
                .filter_map(|e| match e {
                    Event::Popup(p) => Some(p.clone()),
                    _ => None,
                })
                .collect()
        }
        fn kinds(&self) -> Vec<String> {
            self.popups().iter().map(|p| p["eventType"].as_str().unwrap_or_default().to_string()).collect()
        }
        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.fake.calls))
        }
    }

    #[test]
    fn reminder_fires_once_inside_the_window() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.live(vec![state("Arsenal", "Chelsea", "pre", (None, None), None)]);
        h.watch(mins(-20));
        assert!(h.kinds().is_empty(), "too early");
        h.watch(mins(-10));
        assert_eq!(h.kinds(), ["reminder"]);
        h.watch(mins(-9));
        assert_eq!(h.kinds(), ["reminder"], "deduped");
    }

    #[test]
    fn reminder_follows_a_reminder_time_changed_at_runtime() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.watch(mins(-50));
        assert!(h.kinds().is_empty());
        h.set(|s| s.match_reminder_minutes = 60); // bug 10, and wider than the 30 min watch window
        h.watch(mins(-49));
        assert_eq!(h.kinds(), ["reminder"]);
    }

    #[test]
    fn kickoff_goal_and_fulltime_with_the_final_score() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.live(vec![state("Arsenal", "Chelsea", "pre", (None, None), None)]);
        h.watch(mins(5));
        assert!(h.kinds().is_empty());
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(0), Some(0)), Some("12'"))]);
        h.watch(mins(6));
        assert_eq!(h.kinds(), ["kickoff"]);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(1), Some(0)), Some("30'"))]);
        h.watch(mins(31));
        h.watch(mins(32)); // same score: no second goal
        h.live(vec![state("Arsenal", "Chelsea", "post", (Some(2), Some(1)), Some("FT"))]);
        h.watch(mins(120));
        assert_eq!(h.kinds(), ["kickoff", "goal", "fulltime"]);

        let popups = h.popups();
        assert_eq!(
            popups[1],
            json!({
                "fixtureId": "fx1", "homeName": "Arsenal", "awayName": "Chelsea", "competitionCode": "PL",
                "kickoffUtc": KICKOFF, "scoreHome": 1, "scoreAway": 0, "eventType": "goal", "type": "football",
                "theme": "pink", "reminderMinutes": 15, "minute": "30'"
            })
        );
        assert_eq!((popups[0]["scoreHome"].clone(), popups[2]["scoreHome"].clone()), (Value::Null, json!(2)));
        assert_eq!(popups[2]["scoreAway"], 1);

        let history = h.settings().match_history;
        let types: Vec<&str> = history.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["fulltime", "kickoff"], "goals are not History entries");
        assert_eq!(history[0]["title"], "Arsenal vs Chelsea");
        assert_eq!(h.stored()[0].status, "finished");
        assert_eq!(h.stored()[0].score, Score { home: Some(2), away: Some(1) });
    }

    #[test]
    fn no_goal_on_the_first_live_observation() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(2), Some(0)), Some("50'"))]);
        h.watch(mins(50));
        assert_eq!(h.kinds(), ["kickoff"]);
    }

    #[test]
    fn history_is_capped_at_fifty() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.match_history = (0..50).map(|i| json!({ "fixtureId": format!("old{i}") })).collect());
        h.live(vec![state("Arsenal", "Chelsea", "post", (Some(1), Some(0)), None)]);
        h.watch(mins(120));
        let history = h.settings().match_history;
        assert_eq!(history.len(), 50);
        assert_eq!((history[0]["type"].as_str(), history[0]["fixtureId"].as_str()), (Some("fulltime"), Some("fx1")));
    }

    #[test]
    fn a_muted_event_shows_no_popup_but_is_recorded() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.football_popups.kickoff = false);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(0), Some(0)), None)]);
        h.watch(mins(5));
        assert!(h.popups().is_empty());
        assert_eq!(h.settings().match_history.len(), 1);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(1), Some(0)), Some("30'"))]);
        h.watch(mins(30));
        assert_eq!(h.kinds(), ["goal"], "the others still show");
    }

    #[test]
    fn notifications_off_still_records_history() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.show_notifications = false);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(0), Some(0)), None)]);
        h.watch(mins(5));
        assert!(h.popups().is_empty());
        assert_eq!(h.settings().match_history.len(), 1);
    }

    #[test]
    fn unwatched_matches_fire_nothing() {
        let h = harness(&[
            fixture("fx1", "Arsenal", "Chelsea", "PL"),
            fixture("fx2", "Tottenham", "West Ham", "PL"),
        ]);
        h.live(vec![
            state("Tottenham", "West Ham", "in", (Some(1), Some(0)), Some("25'")),
            state("Arsenal", "Chelsea", "in", (Some(0), Some(0)), Some("10'")),
        ]);
        h.watch(mins(10));
        assert_eq!(h.kinds(), ["kickoff"]);
        assert_eq!(h.popups()[0]["homeName"], "Arsenal");
        assert_eq!(h.settings().match_history.len(), 1);
    }

    #[test]
    fn favorites_changed_between_ticks_apply_at_once() {
        let h = harness(&[fixture("fx1", "Real Madrid", "Barcelona", "PL")]);
        h.live(vec![state("Real Madrid", "Barcelona", "in", (Some(1), Some(0)), Some("15'"))]);
        h.watch(mins(15));
        assert!(h.kinds().is_empty());
        h.set(|s| s.football_favorite_teams = vec![json!({ "name": "Real Madrid" })]);
        h.live(vec![state("Real Madrid", "Barcelona", "post", (Some(2), Some(0)), None)]);
        h.watch(mins(110));
        assert_eq!(h.kinds(), ["fulltime"]);
        assert_eq!(h.settings().match_history.len(), 1);
    }

    #[test]
    fn live_scores_reach_unwatched_fixtures_in_memory_only() {
        let h = harness(&[fixture("espn:101", "Unwatched Home", "Unwatched Away", "PL")]);
        h.live(vec![state("Unwatched Home", "Unwatched Away", "in", (Some(2), Some(1)), Some("35'"))]);
        h.watch(mins(30));
        let stored = &h.stored()[0];
        assert_eq!(stored.status, "live");
        assert_eq!(stored.minute, None, "minute is not written to the store");
        let s = h.settings();
        let shown = &h.mon.schedule(&s)[0];
        assert_eq!((shown.minute.as_deref(), &shown.score), (Some("35'"), &Score { home: Some(2), away: Some(1) }));

        h.live(vec![state("Unwatched Home", "Unwatched Away", "in", (Some(3), Some(1)), Some("60'"))]);
        h.watch(mins(60));
        assert_eq!(h.stored()[0].score.home, Some(2), "an unchanged status writes nothing");
        assert_eq!(h.mon.schedule(&h.settings())[0].score.home, Some(3));
    }

    #[test]
    fn status_shows_watched_fixtures_with_the_live_score() {
        let mut later = fixture("fx2", "Arsenal", "Spurs", "PL");
        later.kickoff_utc = Some("2026-08-29T16:30:00Z".into());
        let h = harness(&[later, fixture("fx1", "Arsenal", "Chelsea", "PL"), fixture("fx3", "Everton", "Fulham", "PL")]);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(1), Some(0)), Some("20'"))]);
        h.watch(mins(20));
        let status = h.mon.status(&h.settings());
        assert_eq!(status["watchedCount"], 2);
        assert_eq!(status["nextWatched"]["id"], "fx1");
        assert_eq!(status["liveWatched"][0]["score"], json!({ "home": 1, "away": 0 }));
        assert_eq!(status["lastWatch"], mins(20).timestamp_millis());
        assert!(lock(&h.events).iter().any(|e| matches!(e, Event::FootballStatus(_))));
    }

    #[test]
    fn repeat_pairing_updates_only_the_fixture_on_that_day() {
        let mut earlier = fixture("first-leg", "Arsenal", "Chelsea", "CL");
        earlier.kickoff_utc = Some("2026-08-21T16:30:00Z".into());
        earlier.status = "finished".into();
        let h = harness(&[earlier, fixture("second-leg", "Arsenal", "Chelsea", "CL")]);
        h.live(vec![state("Arsenal", "Chelsea", "in", (Some(0), Some(0)), Some("5'"))]);
        h.watch(mins(5));
        let stored = h.stored();
        assert_eq!((stored[0].status.as_str(), stored[1].status.as_str()), ("finished", "live"), "bug 8");
        assert_eq!(h.popups()[0]["fixtureId"], "second-leg");
    }

    #[test]
    fn pinned_fixture_outside_the_cache_is_watched() {
        let h = harness(&[]);
        h.set(|s| {
            s.football_favorite_teams.clear();
            s.football_pinned_fixtures = vec![json!(fixture("pin1", "Everton", "Fulham", "ELC"))];
        });
        h.live(vec![state("Everton", "Fulham", "in", (Some(0), Some(0)), Some("3'"))]);
        h.watch(mins(3));
        h.live(vec![state("Everton", "Fulham", "in", (Some(0), Some(1)), Some("40'"))]);
        h.watch(mins(40));
        assert!(h.calls().contains(&"live:ELC".to_string()));
        assert_eq!(h.kinds(), ["kickoff", "goal"]);
    }

    #[test]
    fn favorite_match_missing_from_the_cache_becomes_a_pseudo_fixture() {
        let h = harness(&[fixture("bl1", "Mainz", "Freiburg", "BL1")]);
        h.set(|s| {
            s.football_leagues = vec!["BL1".into()];
            s.football_favorite_teams = vec![json!({ "name": "Barcelona" }), json!({ "name": "Bayern Munich" })];
        });
        h.live(vec![state("Barcelona", "Bayern Munich", "in", (Some(1), Some(0)), Some("34'"))]);
        h.watch(mins(30));
        let stored = h.stored();
        assert_eq!(stored.len(), 2);
        let pseudo = &stored[1];
        assert_eq!(pseudo.id, "espn:barcelona-vs-bayern-munich@2026-08-22");
        assert_eq!((pseudo.status.as_str(), pseudo.competition.code.as_str()), ("live", "PL"));
        assert_eq!(pseudo.score.home, Some(1));
        assert_eq!(pseudo.extra["pseudo"], true);
        assert_eq!(h.kinds(), ["kickoff"]);
    }

    #[test]
    fn watcher_polls_watched_cup_competitions() {
        let mut cup = fixture("cupfx", "Bayern Munich", "Borussia Dortmund", "GER-SC");
        cup.kickoff_utc = Some(mins(10).to_rfc3339());
        let h = harness(&[cup]);
        h.set(|s| s.football_favorite_teams = vec![json!({ "name": "Bayern Munich" })]);
        h.live(vec![state("Bayern Munich", "Borussia Dortmund", "in", (Some(0), Some(0)), Some("5'"))]);
        h.watch(kickoff());
        assert!(h.calls().contains(&"live:GER-SC".to_string()));
        assert_eq!(h.kinds(), ["kickoff"]);
    }

    #[test]
    fn stuck_live_fixture_finishes_three_hours_after_kickoff() {
        let mut stuck = fixture("stuck1", "Bayern Munich", "Borussia Dortmund", "GER-SC");
        stuck.status = "live".into();
        stuck.minute = Some("45+3'".into());
        let h = harness(&[stuck]);
        h.set(|s| s.football_favorite_teams = vec![json!({ "name": "Bayern Munich" })]);
        h.watch(mins(4 * 60));
        assert_eq!(h.kinds(), ["fulltime"]);
        assert_eq!(h.stored()[0].status, "finished");
    }

    #[test]
    fn nothing_near_kickoff_fetches_no_scoreboard() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.watch(mins(-31));
        assert!(!h.calls().iter().any(|c| c.starts_with("live:")), "bug 16");
        h.watch(mins(-29));
        assert_eq!(h.calls(), ["live:PL"]);
        h.watch(mins(166));
        assert!(h.calls().is_empty());
    }

    #[test]
    fn live_boost_off_fetches_no_scoreboard() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.football_live_boost = false);
        h.watch(mins(-10));
        assert!(h.calls().iter().all(|c| !c.starts_with("live:")));
        assert_eq!(h.kinds(), ["reminder"]);
    }

    #[test]
    fn tick_runs_each_job_only_when_due() {
        let h = harness(&[]);
        h.set(|s| s.football_favorite_teams = vec![json!({ "name": "Arsenal", "espnSlug": "eng.1", "espnTeamId": "359" })]);
        h.tick(kickoff());
        assert_eq!(h.calls(), ["fixtures:PL", "team:eng.1/359"]);
        h.tick(kickoff() + Duration::seconds(30));
        assert!(h.calls().is_empty(), "nothing due 30 s later");
        h.tick(kickoff() + Duration::minutes(21));
        assert_eq!(h.calls(), ["team:eng.1/359"], "team schedules every 20 min");

        // Enabling a league sweeps that league only.
        h.set(|s| s.football_leagues.push("PD".into()));
        h.tick(kickoff() + Duration::minutes(22));
        assert_eq!(h.calls(), ["fixtures:PD"]);
        h.tick(kickoff() + Duration::hours(6));
        assert!(h.calls().contains(&"fixtures:PL".to_string()));
    }

    #[test]
    fn failed_sweep_retries_after_twenty_minutes() {
        let h = harness(&[]);
        lock(&h.fake.fixtures).insert("PL".into(), Err("offline".into()));
        h.tick(kickoff());
        h.calls();
        h.tick(kickoff() + Duration::minutes(19));
        assert!(h.calls().is_empty());
        h.tick(kickoff() + Duration::minutes(20));
        assert_eq!(h.calls(), ["fixtures:PL"]);
    }

    #[test]
    fn check_now_sweeps_everything_again() {
        let h = harness(&[]);
        h.tick(kickoff());
        h.calls();
        tauri::async_runtime::block_on(h.mon.check_now(kickoff() + Duration::minutes(1)));
        assert_eq!(h.calls(), ["fixtures:PL"]);
        assert_eq!(h.mon.status(&h.settings())["lastSweep"], (kickoff() + Duration::minutes(1)).timestamp_millis());
    }

    #[test]
    fn cups_follow_their_parent_league() {
        let codes = |leagues: &[&str], cups: bool| {
            let s = Settings {
                football_all_leagues: false,
                football_leagues: leagues.iter().map(|c| c.to_string()).collect(),
                football_cups_enabled: cups,
                ..Settings::default()
            };
            Config::from(&s).codes
        };
        assert_eq!(codes(&["PL"], true), ["PL", "ENG-FA", "ENG-LC"]);
        assert_eq!(codes(&["PL"], false), ["PL"]);
        assert_eq!(codes(&["CL", "__CUPS__"], true).len(), 1 + EXTRA_LEAGUES.len());
        assert_eq!(codes(&["__INTL__", "UNL"], false), INTERNATIONAL);
        let all = Config::from(&Settings::default()).codes;
        assert_eq!(all.len(), LEAGUES.len() + EXTRA_LEAGUES.len(), "every cup has a parent");
    }

    #[test]
    fn sweep_pulls_cups_and_international_fixtures() {
        let h = harness(&[]);
        h.set(|s| {
            s.football_leagues = vec!["BL1".into(), "__INTL__".into()];
            s.football_cups_enabled = true;
        });
        lock(&h.fake.fixtures).insert("GER-SC".into(), Ok(vec![fixture("espn:sc1", "Bayern Munich", "Borussia Dortmund", "GER-SC")]));
        lock(&h.fake.fixtures).insert("UNL".into(), Ok(vec![fixture("espn:unl-123", "England", "Germany", "UNL")]));
        h.tick(kickoff());
        let calls = h.calls();
        for code in ["fixtures:BL1", "fixtures:UNL", "fixtures:WC", "fixtures:GER-PK", "fixtures:GER-SC"] {
            assert!(calls.contains(&code.to_string()), "{code} in {calls:?}");
        }
        assert!(!calls.contains(&"fixtures:ENG-FA".to_string()), "parent league off");
        let ids: Vec<String> = h.stored().into_iter().map(|f| f.id).collect();
        assert_eq!(ids, ["espn:unl-123", "espn:sc1"]);
    }

    #[test]
    fn sweep_replaces_a_stale_pseudo_with_the_canonical_fixture() {
        let mut pseudo = fixture("espn:bayern-munich-vs-borussia-dortmund@na", "Bayern Munich", "Borussia Dortmund", "");
        pseudo.status = "live".into();
        pseudo.extra.insert("pseudo".into(), json!(true));
        let h = harness(&[pseudo]);
        let mut canonical = fixture("espn:401873679", "Borussia Dortmund", "Bayern Munich", "PL");
        canonical.minute = Some("76'".into());
        lock(&h.fake.fixtures).insert("PL".into(), Ok(vec![canonical]));
        h.tick(kickoff());
        let stored = h.stored();
        assert_eq!(stored.len(), 1);
        assert_eq!((stored[0].id.as_str(), stored[0].minute.as_deref()), ("espn:401873679", Some("76'")));
    }

    #[test]
    fn sweep_merges_team_schedules_and_skips_duplicates() {
        let h = harness(&[fixture("fd-dup", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.football_favorite_teams = vec![json!({ "name": "Bayern Munich", "espnSlug": "ger.1", "espnTeamId": "132" })]);
        let mut new = fixture("espn:new1", "Bayern Munich", "Borussia Dortmund", "GER-SC");
        new.kickoff_utc = Some(mins(60).to_rfc3339());
        *lock(&h.fake.teams) = vec![fixture("espn:dup1", "Arsenal", "Chelsea", ""), new];
        h.tick(kickoff());
        let stored = h.stored();
        let ids: Vec<&str> = stored.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["fd-dup", "espn:new1"]);
        assert_eq!(stored[1].extra["viaFavorite"], "Bayern Munich");
    }

    #[test]
    fn sweep_prunes_fixtures_older_than_two_days() {
        let mut old = fixture("old", "A", "B", "PL");
        old.kickoff_utc = Some("2026-08-19T16:30:00Z".into());
        let mut undated = fixture("undated", "C", "D", "PL");
        undated.kickoff_utc = None;
        let h = harness(&[old, undated, fixture("recent", "E", "F", "PL")]);
        h.tick(kickoff());
        assert_eq!(h.stored().iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["recent"]);
    }

    #[test]
    fn sweep_prunes_event_log_and_statuses_of_dropped_fixtures() {
        let mut old = fixture("old", "Arsenal", "B", "PL");
        old.kickoff_utc = Some("2026-08-19T16:30:00Z".into());
        let h = harness(&[old, fixture("recent", "Arsenal", "F", "PL")]);
        h.set(|s| {
            s.football_pinned_fixtures = vec![json!({ "id": "pinned" })];
            for id in ["old", "recent", "pinned"] {
                s.match_event_log.insert(id.into(), json!({ "kickoff": true }));
            }
        });
        lock(&h.mon.state).last_statuses.extend(["old", "recent"].map(|id| (id.to_string(), "finished".to_string())));
        h.tick(kickoff());
        let log: Vec<String> = h.settings().match_event_log.keys().cloned().collect();
        assert_eq!(log, ["pinned", "recent"]);
        assert!(!lock(&h.mon.state).last_statuses.contains_key("old"));
    }

    #[test]
    fn huge_reminder_minutes_does_not_panic() {
        let h = harness(&[fixture("fx1", "Arsenal", "Chelsea", "PL")]);
        h.set(|s| s.match_reminder_minutes = u64::MAX);
        h.watch(mins(-600));
        assert_eq!(h.kinds(), ["reminder"]);
        assert_eq!(h.popups()[0]["reminderMinutes"], 1440);
    }

    #[test]
    fn tick_skips_while_running_but_checks_wait_and_run() {
        use std::future::Future;
        use std::task::Poll;
        let h = harness(&[]);
        tauri::async_runtime::block_on(async {
            let running = h.mon.running.lock().await;
            h.mon.tick(kickoff()).await;
            assert!(h.calls().is_empty(), "an overlapping tick does nothing");
            let mut check = std::pin::pin!(h.mon.check_now(kickoff()));
            std::future::poll_fn(|cx| {
                assert!(check.as_mut().poll(cx).is_pending(), "a check waits for the running tick");
                Poll::Ready(())
            })
            .await;
            drop(running);
            check.await;
        });
        assert_eq!(h.calls(), ["fixtures:PL"]);
    }

    #[test]
    fn clear_and_delete_history() {
        let mut s = Settings {
            match_history: vec![
                json!({ "fixtureId": "a", "timestamp": 1 }),
                json!({ "fixtureId": "b", "timestamp": 2 }),
                json!({ "fixtureId": "c", "timestamp": 3 }),
            ],
            ..Settings::default()
        };
        s.match_event_log.insert("a".into(), json!({ "kickoff": true }));
        delete_history_item(&mut s, &json!({ "fixtureId": "a" }));
        delete_history_item(&mut s, &json!({ "timestamp": 3 }));
        assert_eq!(s.match_history, [json!({ "fixtureId": "b", "timestamp": 2 })]);
        clear_history(&mut s);
        assert!(s.match_history.is_empty() && s.match_event_log.is_empty());
    }
}
