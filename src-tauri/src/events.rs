//! What the monitors report. `lib.rs` turns these into popups and window events, so monitors
//! never touch windows and tests can collect them in a `Vec`.

use crate::battery::Device;
use crate::media::Song;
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
    /// The New Videos tab's videos and unseen count. Sent to Settings as `new-videos-updated`.
    NewVideos(Value),
    /// The current track, or null. Sent to Settings as `music-track`.
    MusicTrack(Value),
    /// A song popup payload. It waits behind a stream or football popup.
    MusicPopup(Song, Value),
    /// The connected devices and their battery levels, for the tray menu.
    Battery(Vec<Device>),
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;
