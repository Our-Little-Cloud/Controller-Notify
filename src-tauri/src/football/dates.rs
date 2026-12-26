//! The one parser for every ESPN and stored fixture time.

use chrono::{DateTime, NaiveDate, Utc};

/// Accepts what JS `Date.parse` accepts in real data: `2026-08-22T19:00Z` (ESPN, no seconds),
/// `...T17:40:28Z`, `...T16:30:00.000Z` (Electron's `toISOString`), `+01:00` offsets, and a bare
/// date (UTC midnight). A time without a zone is rejected.
pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    let parse = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc));
    if let Some(d) = parse(s) {
        return Some(d);
    }
    // RFC 3339 requires seconds: add them after `YYYY-MM-DDTHH:MM`.
    if let (Some(head), Some(zone)) = (s.get(..16), s.get(16..)) {
        if !zone.starts_with(':') {
            return parse(&format!("{head}:00{zone}"));
        }
    }
    let date = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    Some(date.and_hms_opt(0, 0, 0)?.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_format_seen() {
        for (input, utc) in [
            ("2026-08-22T19:00Z", "2026-08-22T19:00:00+00:00"),
            ("2026-12-26T17:40:28Z", "2026-12-26T17:40:28+00:00"),
            ("2026-08-22T16:30:00.000Z", "2026-08-22T16:30:00+00:00"),
            ("2026-08-22T19:00+02:00", "2026-08-22T17:00:00+00:00"),
            ("2026-08-22T19:00:00+01:00", "2026-08-22T18:00:00+00:00"),
            ("2026-12-26", "2026-12-26T00:00:00+00:00"),
        ] {
            assert_eq!(parse_time(input).map(|d| d.to_rfc3339()).as_deref(), Some(utc), "{input}");
        }
    }

    #[test]
    fn rejects_what_is_not_a_time() {
        for input in ["", "soon", "2026-08-22T19:00", "2026-13-01T19:00Z", "2026-08-22T19Z", "éééééééééééééééééé"] {
            assert_eq!(parse_time(input), None, "{input}");
        }
    }
}
