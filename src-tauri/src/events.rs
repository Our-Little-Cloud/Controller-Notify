//! What the monitors report. `lib.rs` turns these into popups and window events, so monitors
//! never touch windows and tests can collect them in a `Vec`.

use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A popup payload, the same object Electron passes to `createPopupWindow`.
    Popup(Value),
    /// Sent to Settings as `live-status-updated`.
    LiveStatus(Value),
    /// Sent to Settings as `football-status-updated`.
    FootballStatus(Value),
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;
