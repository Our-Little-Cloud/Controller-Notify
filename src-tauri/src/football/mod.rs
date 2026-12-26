//! Ported from src/main/footballManager.js and football.js (Phases 3-4).

pub mod dates;
pub mod espn;
pub mod manager;
pub mod monitor;

use serde_json::Value;

/// JS `String(v)` for the scalar values provider and store JSON holds. Null, arrays and objects
/// have no useful text, so they give `None`.
fn js_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// JS truthiness.
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// JS `String(v || '')`, with `v` read from an object key that may be missing.
fn text(obj: &Value, key: &str) -> String {
    obj.get(key).filter(|v| truthy(v)).and_then(js_string).unwrap_or_default()
}
