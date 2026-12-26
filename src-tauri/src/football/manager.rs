//! Pure football logic, ported from src/main/footballManager.js: fixture normalization, the
//! favorite and pin lists, watched-fixture rules and the Big Match heuristic.
//!
//! Favorites and pins stay raw JSON objects, as `Settings` holds them, so keys this module
//! doesn't know (`espnSlug`, `viaFavorite`) survive every edit.

use super::{js_string, text, truthy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use unicode_normalization::UnicodeNormalization;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub crest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Competition {
    pub code: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Score {
    pub home: Option<i64>,
    pub away: Option<i64>,
}

/// The canonical Fixture. `status` is `scheduled`, `live` or `finished`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Fixture {
    pub id: String,
    pub kickoff_utc: Option<String>,
    pub status: String,
    pub minute: Option<String>,
    pub home_team: Team,
    pub away_team: Team,
    pub competition: Competition,
    pub score: Score,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn normalize_team(raw: &Value) -> Team {
    let name = [text(raw, "name"), text(raw, "shortName")]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| "Unknown".into());
    Team {
        id: raw.get("id").and_then(js_string).unwrap_or_default(),
        name,
        crest: text(raw, "crest"),
    }
}

/// A football-data.org match or an already canonical fixture to `Fixture`. `None` for input
/// without an id and for cancelled matches.
pub fn normalize_fixture(raw: &Value) -> Option<Fixture> {
    let id = raw.get("id").and_then(js_string)?;
    let status = raw["status"].as_str().unwrap_or_default();
    let status = match status {
        "CANCELLED" => return None,
        "IN_PLAY" | "LIVE" | "PAUSED" | "EXTRA_TIME" | "PENALTY_SHOOTOUT" | "SUSPENDED" | "live" => "live",
        "FINISHED" | "AWARDED" | "finished" => "finished",
        _ => "scheduled",
    };
    let score = &raw["score"];
    let side = |key: &str| {
        let direct = &score[key];
        if direct.is_null() { score["fullTime"][key].as_i64() } else { direct.as_i64() }
    };
    let kickoff = [text(raw, "kickoffUtc"), text(raw, "utcDate")].into_iter().find(|k| !k.is_empty());
    Some(Fixture {
        id,
        kickoff_utc: kickoff,
        status: status.into(),
        minute: raw.get("minute").and_then(js_string),
        home_team: normalize_team(&raw["homeTeam"]),
        away_team: normalize_team(&raw["awayTeam"]),
        competition: Competition {
            code: text(&raw["competition"], "code"),
            name: text(&raw["competition"], "name"),
        },
        score: Score { home: side("home"), away: side("away") },
        extra: Map::new(),
    })
}

/// JS `\s` and `trim()`: Unicode White_Space without U+0085, plus U+FEFF.
fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// The JS `/\s+fc$|\s+cf$|\s+afc$/` removal.
fn strip_suffix(s: &str) -> &str {
    for suffix in ["fc", "cf", "afc"] {
        if let Some(head) = s.strip_suffix(suffix) {
            if head.ends_with(js_space) {
                return head.trim_end_matches(js_space);
            }
        }
    }
    s
}

pub fn normalize_club_name(name: &str) -> String {
    strip_suffix(&name.to_lowercase()).trim_matches(js_space).to_string()
}

/// Canonical comparison form: lowercase, no diacritics, `ß` as `ss`, no punctuation, single spaces.
pub fn fold_name(name: &str) -> String {
    let folded = name
        .to_lowercase()
        .nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect::<String>()
        .replace('ß', "ss")
        .replace(['.', '\'', '`', '´'], "")
        .replace('&', "and")
        .replace('-', " ");
    let collapsed = folded.split(js_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    strip_suffix(&collapsed).to_string()
}

/// Spellings of one club across providers. Members are compared folded.
const CLUB_ALIAS_GROUPS: &[&[&str]] = &[
    &["bayern munich", "bayern munchen", "fc bayern munchen", "fc bayern", "bayern"],
    &["real madrid", "real madrid cf"],
    &["espanyol", "rcd espanyol", "espanyol de barcelona", "rcd espanyol de barcelona"],
    &["athletic club", "athletic bilbao"],
    &["wolverhampton wanderers", "wolves"],
    &["internazionale", "inter milan", "inter"],
    &["paris saint germain", "psg"],
    &["bayer leverkusen", "bayer 04 leverkusen"],
    &["atletico madrid", "club atletico de madrid"],
    &["real betis", "real betis balompie"],
    &["real sociedad", "real sociedad de futbol"],
    &["celta vigo", "rc celta de vigo", "rc celta"],
    &["deportivo alaves", "alaves"],
    &["rayo vallecano", "rayo vallecano de madrid"],
    &["sevilla", "sevilla fc"],
    &["valencia", "valencia cf"],
    &["villarreal", "villarreal cf"],
    &["elche", "elche cf"],
    &["levante", "levante ud"],
    &["getafe", "getafe cf"],
    &["osasuna", "ca osasuna"],
    &["mallorca", "rcd mallorca"],
    &["manchester united", "man utd", "manchester utd"],
    &["manchester city", "man city"],
    &["tottenham hotspur", "tottenham"],
    &["newcastle united", "newcastle"],
    &["west ham united", "west ham"],
    &["brighton and hove albion", "brighton"],
    &["leeds united", "leeds"],
];

/// True when both spellings name the same club: equal folded, or in one alias group.
pub fn names_match(a: &str, b: &str) -> bool {
    let (a, b) = (fold_name(a), fold_name(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let group = |n: &str| CLUB_ALIAS_GROUPS.iter().position(|g| g.iter().any(|m| fold_name(m) == n));
    a == b || group(&a).is_some_and(|g| Some(g) == group(&b))
}

/// Adds a favorite, replacing one with the same id, or with the same name when it has no id.
pub fn add_favorite_team(list: &[Value], team: &Value) -> Result<Vec<Value>, String> {
    let id = team.get("id").and_then(js_string);
    if id.is_none() && text(team, "name").is_empty() {
        return Err("invalid favorite team data: id or name required".into());
    }
    let id = id.unwrap_or_default();
    let name = Some(text(team, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Unknown".into());
    let key = normalize_club_name(&name);
    let entry = json!({
        "id": id,
        "name": name,
        "crest": text(team, "crest"),
        "competitionCode": text(team, "competitionCode"),
    });
    let mut next = list.to_vec();
    let same = |t: &Value| {
        if id.is_empty() {
            normalize_club_name(&text(t, "name")) == key
        } else {
            t["id"].as_str() == Some(id.as_str())
        }
    };
    match next.iter().position(same) {
        Some(i) => next[i] = entry,
        None => next.push(entry),
    }
    Ok(next)
}

/// Removes favorites whose id is `identifier` or whose name matches it, ignoring case.
pub fn remove_favorite_team(list: &[Value], identifier: &str) -> Vec<Value> {
    if identifier.is_empty() {
        return list.to_vec();
    }
    let key = normalize_club_name(identifier);
    list.iter()
        .filter(|t| t["id"].as_str() != Some(identifier) && normalize_club_name(&text(t, "name")) != key)
        .cloned()
        .collect()
}

/// Pins the fixture, or unpins it when a pin with its id exists.
pub fn toggle_pinned_fixture(list: &[Value], fixture: &Value) -> Result<Vec<Value>, String> {
    let id = fixture
        .get("id")
        .filter(|v| truthy(v))
        .and_then(js_string)
        .ok_or("invalid fixture data for pinning: no id")?;
    let mut next = list.to_vec();
    match next.iter().position(|f| f["id"].as_str() == Some(id.as_str())) {
        Some(i) => {
            next.remove(i);
        }
        // A cancelled fixture doesn't normalize; it is pinned as given.
        None => next.push(normalize_fixture(fixture).map_or_else(|| fixture.clone(), |f| json!(f))),
    }
    Ok(next)
}

/// Fills each pin's missing kickoff and refreshes its status, minute and score from the schedule
/// entry with the same id or the same two clubs.
pub fn repair_pinned_fixtures(pinned: &[Value], schedule: &[Fixture]) -> Vec<Value> {
    pinned
        .iter()
        .map(|pin| {
            let Some(old) = pin.as_object() else { return pin.clone() };
            let (home, away) = (text(&pin["homeTeam"], "name"), text(&pin["awayTeam"], "name"));
            let found = schedule.iter().find(|f| {
                pin["id"].as_str() == Some(f.id.as_str())
                    || (names_match(&f.home_team.name, &home) && names_match(&f.away_team.name, &away))
            });
            let Some(found) = found else { return pin.clone() };
            let mut new = old.clone();
            let kickoff = Some(text(pin, "kickoffUtc"))
                .filter(|k| !k.is_empty())
                .or_else(|| found.kickoff_utc.clone().filter(|k| !k.is_empty()));
            new.insert("kickoffUtc".into(), json!(kickoff));
            let status = [found.status.clone(), text(pin, "status")].into_iter().find(|s| !s.is_empty());
            new.insert("status".into(), json!(status.unwrap_or_else(|| "scheduled".into())));
            if let Some(minute) = &found.minute {
                new.insert("minute".into(), json!(minute));
            }
            let side = |fresh: Option<i64>, key: &str| fresh.map_or_else(|| pin["score"][key].clone(), Value::from);
            new.insert(
                "score".into(),
                json!({ "home": side(found.score.home, "home"), "away": side(found.score.away, "away") }),
            );
            Value::Object(new)
        })
        .collect()
}

/// Watched Fixture: it is pinned, or a favorite plays in it (by team id or club name).
pub fn is_watched_fixture(fixture: &Fixture, favorites: &[Value], pinned: &[Value]) -> bool {
    if fixture.id.is_empty() {
        return false;
    }
    if pinned.iter().any(|p| p["id"].as_str() == Some(fixture.id.as_str())) {
        return true;
    }
    let sides = [&fixture.home_team, &fixture.away_team];
    favorites.iter().any(|fav| {
        let id = fav.get("id").and_then(js_string).unwrap_or_default();
        let name = text(fav, "name");
        sides.iter().any(|side| (!id.is_empty() && side.id == id) || names_match(&side.name, &name))
    })
}

const ELITE_CLUBS: &[&str] = &[
    "real madrid", "barcelona", "atletico madrid", "sevilla", "valencia",
    "manchester united", "manchester city", "liverpool", "arsenal", "chelsea",
    "tottenham hotspur", "bayern munich", "borussia dortmund", "rb leipzig",
    "juventus", "inter milan", "inter", "ac milan", "milan", "napoli", "roma",
    "paris saint-germain", "psg", "marseille", "lyon", "ajax", "porto",
    "benfica", "sporting cp", "chelsea fc",
    // Elite national teams
    "france", "germany", "spain", "england", "italy", "portugal",
    "netherlands", "belgium", "brazil", "argentina",
];

/// Both sides are elite. Compares with `names_match` (bug 7), so accents and aliases count.
pub fn is_big_match(fixture: &Fixture) -> bool {
    let elite = |name: &str| ELITE_CLUBS.iter().any(|e| names_match(name, e));
    elite(&fixture.home_team.name) && elite(&fixture.away_team.name)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BigClub {
    pub name: String,
    pub competition_code: String,
    pub elite: bool,
}

/// The bundled list for favoriting without a provider.
pub fn load_big_clubs() -> Result<Vec<BigClub>, String> {
    serde_json::from_str(include_str!("../../../src/main/data/big-clubs.json"))
        .map_err(|e| format!("[football] bundled big-clubs.json is invalid: {e}"))
}

/// Case-insensitive substring search, optionally within one competition. No query and no
/// competition gives nothing, so the UI never gets the whole list.
pub fn search_big_clubs<'a>(clubs: &'a [BigClub], query: &str, competition_code: &str) -> Vec<&'a BigClub> {
    let query = query.trim_matches(js_space).to_lowercase();
    if query.is_empty() && competition_code.is_empty() {
        return Vec::new();
    }
    clubs
        .iter()
        .filter(|c| competition_code.is_empty() || c.competition_code == competition_code)
        .filter(|c| c.name.to_lowercase().contains(&query))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;

    fn arg<T: DeserializeOwned>(args: &[Value], i: usize) -> T {
        serde_json::from_value(args[i].clone()).unwrap()
    }

    fn list(v: &Value) -> Vec<Value> {
        v.as_array().cloned().unwrap_or_default()
    }

    fn string(v: &Value) -> String {
        js_string(v).unwrap_or_default()
    }

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        Ok(match name {
            "normalizeFixture" => json!(normalize_fixture(&args[0])),
            "normalizeClubName" => json!(normalize_club_name(&string(&args[0]))),
            "foldName" => json!(fold_name(&string(&args[0]))),
            "namesMatch" => json!(names_match(&string(&args[0]), &string(&args[1]))),
            "addFavoriteTeam" => json!(add_favorite_team(&list(&args[0]), &args[1])?),
            "removeFavoriteTeam" => json!(remove_favorite_team(&list(&args[0]), &string(&args[1]))),
            "togglePinnedFixture" => json!(toggle_pinned_fixture(&list(&args[0]), &args[1])?),
            "repairPinnedFixtures" => {
                let schedule: Vec<Fixture> = list(&args[1])
                    .into_iter()
                    .filter(|f| !f.is_null())
                    .map(|f| serde_json::from_value(f).unwrap())
                    .collect();
                json!(repair_pinned_fixtures(&list(&args[0]), &schedule))
            }
            "isWatchedFixture" => {
                let fixture: Option<Fixture> = arg(args, 0);
                json!(fixture.is_some_and(|f| is_watched_fixture(&f, &list(&args[1]), &list(&args[2]))))
            }
            "isBigMatch" => {
                let fixture: Option<Fixture> = arg(args, 0);
                json!(fixture.is_some_and(|f| is_big_match(&f)))
            }
            "searchBigClubs" => {
                let clubs: Vec<BigClub> = arg(args, 0);
                let code = args.get(2).map(|o| text(o, "competitionCode")).unwrap_or_default();
                json!(search_big_clubs(&clubs, &string(&args[1]), &code))
            }
            other => panic!("no Rust function for parity case fn {other}"),
        })
    }

    #[test]
    fn parity_with_the_js_reference() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/parity/football.json");
        let cases: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(!cases.is_empty());
        let failures: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let got = call(case["fn"].as_str().unwrap(), case["args"].as_array().unwrap());
                let want = case.get("rustExpected").or_else(|| case.get("expected"));
                let ok = match &got {
                    Ok(v) => want == Some(v),
                    Err(_) => case.get("throws").is_some(),
                };
                (!ok).then(|| format!("{}: got {got:?}, want {want:?}", case["name"]))
            })
            .collect();
        assert!(failures.is_empty(), "{} of {} differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
    }

    #[test]
    fn bundled_clubs_load() {
        let clubs = load_big_clubs().unwrap();
        assert!(clubs.len() >= 100);
        assert_eq!(search_big_clubs(&clubs, "real madrid", "").len(), 1);
    }
}
