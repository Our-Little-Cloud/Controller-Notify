//! Battery levels of the user's controller, headphones and mouse (docs/battery_plan.md).
//!
//! Four readers, each on its own so one failing never hides the others: Flydigi controllers through
//! Space Station's service, Bluetooth headphones through Windows, the MCHOSE A5 Pro through HID,
//! and the G7 Pro, whose level nothing can read. A level we can't trust is `None`, never a guess.
//! Bluetooth ids and device paths hold addresses and serials: never log one.

use crate::events::{Emit, Event};
use crate::live_monitor::Busy;
use crate::store::{lock, SharedStore};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Get_Device_Interface_ListW,
    CM_Get_Device_Interface_List_SizeW, CM_Locate_DevNodeW, CM_Register_Notification, CM_GETIDLIST_FILTER_ENUMERATOR,
    CM_GETIDLIST_FILTER_PRESENT, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CM_NOTIFY_ACTION,
    CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES,
    CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_SetFeature, HidP_GetCaps, HIDP_CAPS,
    HIDP_STATUS_SUCCESS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPKEY_NAME, DEVPROPTYPE};
use windows::Win32::Foundation::{DEVPROPKEY, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE};

/// How often levels are checked: often in dev builds, so testing isn't slow.
const INTERVAL: TimeDelta = TimeDelta::minutes(if cfg!(debug_assertions) { 1 } else { 5 });
/// The scheduler ticks every 30 s, so a tick just short of the interval still counts.
const SLACK: TimeDelta = TimeDelta::seconds(5);
/// Longest wait for one reader, in case a driver or service hangs.
const READER_TIMEOUT: Duration = Duration::from_secs(5);
/// Connecting one device raises many events, and it needs a moment before it answers.
const SETTLE: Duration = Duration::from_secs(3);
/// At least this long between two checks started by device events.
const EVENT_GAP: Duration = Duration::from_secs(10);
/// The popup warns at this level, and again only after the level has been above `REARM`, so a
/// level moving around the limit warns once.
const LOW: u8 = 20;
const REARM: u8 = 30;

/// In display order.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Controller,
    Headphones,
    Mouse,
}

/// A device that is connected now. The dashboard page gets it as JSON.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Device {
    pub kind: Kind,
    pub name: String,
    /// `None`: connected, but no level we trust.
    pub percent: Option<u8>,
    /// The device reports only 20% steps.
    pub approx: bool,
    pub charging: bool,
}

impl Device {
    /// `~80%`, or `?` when unknown.
    fn level(&self) -> String {
        match self.percent {
            Some(p) => format!("{}{p}%", if self.approx { "~" } else { "" }),
            None => "?".into(),
        }
    }

    /// `🎮 Vader 4 Pro ~80%`, with `?` for an unknown level and ⚡ while charging.
    pub fn label(&self) -> String {
        let symbol = match self.kind {
            Kind::Controller => "🎮",
            Kind::Headphones => "🎧",
            Kind::Mouse => "🖱️",
        };
        format!("{symbol} {} {}{}", self.name, self.level(), if self.charging { " ⚡" } else { "" })
    }
}

// --- Flydigi, through Space Station's service --------------------------------

const PIPE: &str = r"\\.\pipe\fcs.sock";
const HEADER: &[u8] = b"FDG_PROTOCOL\n";
const GET_CONNECTED_DEVICES: u64 = 4097;
/// The only request we ever send to the service.
const REQUEST: [u8; 5] = [0x08, 0x81, 0x20, 0x1A, 0x00];
const MAX_FRAME: usize = 64 * 1024;
const PIPE_TIMEOUT: Duration = Duration::from_secs(2);
/// The service refuses the next client for about 0.2 s after each one (measured 2026-12-30).
const PIPE_RETRY: Duration = Duration::from_millis(100);

enum Field<'a> {
    Int(u64),
    Bytes(&'a [u8]),
    /// A fixed 32 or 64-bit value, which no field we read uses.
    Other,
}

fn varint(buf: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for i in 0..10 {
        let (&byte, rest) = buf.split_first()?;
        *buf = rest;
        value |= u64::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn take<'a>(buf: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = buf.split_at_checked(n)?;
    *buf = rest;
    Some(head)
}

/// A protobuf message's fields. `None` when it is cut off or malformed.
fn fields(mut buf: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf)?;
        let field = match key & 7 {
            0 => Field::Int(varint(&mut buf)?),
            1 => take(&mut buf, 8).map(|_| Field::Other)?,
            2 => {
                let len = usize::try_from(varint(&mut buf)?).ok()?;
                Field::Bytes(take(&mut buf, len)?)
            }
            5 => take(&mut buf, 4).map(|_| Field::Other)?,
            _ => return None,
        };
        out.push((key >> 3, field));
    }
    Some(out)
}

/// One entry of the service's list. `None` for a cooler or a controller that isn't connected.
fn flydigi_device(info: &[u8]) -> Option<Device> {
    let (mut name, mut code) = (String::new(), String::new());
    let (mut category, mut connected, mut battery) = (0, 0, 0);
    for (number, field) in fields(info)? {
        match (number, field) {
            (1, Field::Bytes(b)) => name = String::from_utf8_lossy(b).into_owned(),
            (4, Field::Bytes(b)) => code = String::from_utf8_lossy(b).into_owned(),
            (2, Field::Int(v)) => category = v,
            (8, Field::Int(v)) => connected = v,
            (9, Field::Int(v)) => battery = v,
            _ => {}
        }
    }
    if category != 1 || connected == 0 {
        return None;
    }
    let name = match code.as_str() {
        "f4" => "Vader 4 Pro".into(),
        "k2" => "Apex 4".into(),
        // "Controller (Flydigi Direwolf 4)" is "Direwolf 4".
        _ => match name.trim_start_matches("Controller (").trim_start_matches("Flydigi ").trim_end_matches(')') {
            "" => "Flydigi controller".into(),
            short => short.into(),
        },
    };
    Some(Device {
        kind: Kind::Controller,
        name,
        // 0 is "empty" or "not read yet" depending on who you ask, so it is unknown. 6 is charging.
        percent: (1..=5).contains(&battery).then_some(battery as u8 * 20),
        approx: true,
        charging: battery == 6,
    })
}

/// The connected controllers in a GetConnectedDevices reply. `None` when the message is another
/// one or malformed.
fn parse_space_station(body: &[u8]) -> Option<Vec<Device>> {
    let reply = fields(body)?;
    if !reply.iter().any(|(n, f)| *n == 1 && matches!(f, Field::Int(GET_CONNECTED_DEVICES))) {
        return None;
    }
    let mut devices = Vec::new();
    for (_, field) in reply.iter().filter(|(n, _)| matches!(n, 5 | 6)) {
        let Field::Bytes(list) = field else { continue };
        for (number, info) in fields(list)? {
            if let (1, Field::Bytes(info)) = (number, info) {
                devices.extend(flydigi_device(info));
            }
        }
    }
    Some(devices)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Asks Space Station's service for its controllers. The pipe closes on return: the service
/// takes one client at a time, and Space Station's own window needs it too.
async fn ask_space_station() -> io::Result<Vec<Device>> {
    let mut pipe = loop {
        match ClientOptions::new().open(PIPE) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => tokio::time::sleep(PIPE_RETRY).await,
            opened => break opened?,
        }
    };
    let mut request = HEADER.to_vec();
    request.extend((REQUEST.len() as i32).to_le_bytes());
    request.extend(REQUEST);
    pipe.write_all(&request).await?;
    // Skip any other message the service sends first; the caller's timeout ends the wait.
    loop {
        let mut head = [0; HEADER.len() + 4];
        pipe.read_exact(&mut head).await?;
        let (magic, len) = head.split_at(HEADER.len());
        let len = len.try_into().map(u32::from_le_bytes).map_err(|_| invalid("bad frame"))? as usize;
        if magic != HEADER || len > MAX_FRAME {
            return Err(invalid("unexpected frame header"));
        }
        let mut body = vec![0; len];
        pipe.read_exact(&mut body).await?;
        if let Some(devices) = parse_space_station(&body) {
            return Ok(devices);
        }
    }
}

/// The controllers now, given those of the last check, and whether the service answered. When it can't,
/// they stay listed with an unknown level: they were there, but their level is no longer known.
async fn read_flydigi(last: Vec<Device>) -> (Vec<Device>, bool) {
    let error = match tokio::time::timeout(PIPE_TIMEOUT, ask_space_station()).await {
        Ok(Ok(devices)) => return (devices, true),
        // No service, so no way to tell a Flydigi from any other Xbox controller.
        Ok(Err(e)) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return (Vec::new(), true),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer; Space Station's window may be open, which blocks it".into(),
    };
    eprintln!("[battery] Space Station's service: {error}");
    (last.into_iter().map(|d| Device { percent: None, charging: false, ..d }).collect(), false)
}

// --- Bluetooth headphones, through Windows -----------------------------------

const BT_BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };
const BT_CONNECTED: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29), pid: 15 };

/// What one Bluetooth node says about a headset. Its nodes share a container id.
#[derive(Debug, PartialEq)]
enum Node {
    Main { name: String, connected: bool },
    HandsFree { battery: Option<u8> },
}

/// Joins each connected device with its Hands-Free level. Windows keeps the last level of a
/// headset that is off, so only the main node's `connected` counts.
fn join_headphones(nodes: &[(Vec<u8>, Node)]) -> Vec<Device> {
    let mut devices = Vec::new();
    for (container, node) in nodes {
        let Node::Main { name, connected: true } = node else { continue };
        let level = nodes.iter().find_map(|(c, n)| match n {
            Node::HandsFree { battery } if c == container => Some(*battery),
            _ => None,
        });
        // Without a Hands-Free node it isn't a headset.
        let Some(battery) = level else { continue };
        devices.push(Device {
            kind: Kind::Headphones,
            name: name.clone(),
            percent: battery.filter(|p| *p <= 100),
            approx: false,
            charging: false,
        });
    }
    devices
}

/// Splits Windows' list format: strings each ended by a zero, then an empty one.
fn split_list(buf: &[u16]) -> Vec<String> {
    buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 1024];
    let mut len = buf.len() as u32;
    let mut kind = DEVPROPTYPE::default();
    let result = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(buf.as_mut_ptr()), &mut len, 0) };
    // A missing property is normal: most nodes have no level.
    (result == CR_SUCCESS).then(|| {
        buf.truncate(len as usize);
        buf
    })
}

fn bluetooth_ids() -> Vec<String> {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let filter = HSTRING::from("BTHENUM");
    let mut len = 0;
    let mut result = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, &filter, flags) };
    let mut buf = vec![0u16; len as usize];
    if result == CR_SUCCESS && len > 0 {
        result = unsafe { CM_Get_Device_ID_ListW(&filter, &mut buf, flags) };
    }
    if result != CR_SUCCESS {
        // Also what a PC without Bluetooth returns.
        eprintln!("[battery] listing Bluetooth devices failed: {result:?}");
        return Vec::new();
    }
    split_list(&buf)
}

fn read_headphones() -> Vec<Device> {
    let mut nodes = Vec::new();
    for id in bluetooth_ids() {
        let upper = id.to_uppercase();
        let main = upper.starts_with(r"BTHENUM\DEV_");
        if !main && !upper.starts_with(r"BTHENUM\{0000111E-") {
            continue;
        }
        let mut node = 0;
        if unsafe { CM_Locate_DevNodeW(&mut node, &HSTRING::from(&id), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
            // Gone since the list was made.
            continue;
        }
        let Some(container) = property(node, &DEVPKEY_Device_ContainerId) else { continue };
        let first_byte = |key| property(node, key).and_then(|v| v.first().copied());
        let facts = if main {
            let name = property(node, &DEVPKEY_NAME).unwrap_or_default();
            let name: Vec<u16> = name.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
            Node::Main { name: String::from_utf16_lossy(&name), connected: first_byte(&BT_CONNECTED).is_some_and(|b| b != 0) }
        } else {
            Node::HandsFree { battery: first_byte(&BT_BATTERY) }
        };
        nodes.push((container, facts));
    }
    join_headphones(&nodes)
}

// --- HID: the MCHOSE A5 Pro, and whether a G7 Pro is there --------------------

/// Matched against the lower-case HID path.
const A5_PRO: &str = "vid_2023&pid_f013&mi_02";
const G7_PRO: [&str; 2] = ["vid_3537&pid_6701", "vid_3537&pid_10a9"];
const REPORT: usize = 65;

#[derive(Debug, Default, PartialEq)]
enum Mouse {
    #[default]
    NoReceiver,
    /// Asleep or off: the receiver can't tell which.
    Silent,
    Level(Device),
}

#[derive(Default)]
struct Hid {
    g7_pro: bool,
    mouse: Mouse,
}

fn hid_paths() -> Vec<String> {
    let guid = unsafe { HidD_GetHidGuid() };
    let mut len = 0;
    let mut result = unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, &guid, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) };
    let mut buf = vec![0u16; len as usize];
    if result == CR_SUCCESS && len > 0 {
        result = unsafe { CM_Get_Device_Interface_ListW(&guid, PCWSTR::null(), &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) };
    }
    if result != CR_SUCCESS {
        eprintln!("[battery] listing HID devices failed: {result:?}");
        return Vec::new();
    }
    split_list(&buf)
}

/// Whether this is the vendor interface the battery request is for, so it never goes elsewhere.
fn is_a5_vendor_interface(device: HANDLE) -> bool {
    let mut data = PHIDP_PREPARSED_DATA::default();
    if !unsafe { HidD_GetPreparsedData(device, &mut data) } {
        return false;
    }
    let mut caps = HIDP_CAPS::default();
    let status = unsafe { HidP_GetCaps(data, &mut caps) };
    unsafe { HidD_FreePreparsedData(data) };
    status == HIDP_STATUS_SUCCESS && caps.UsagePage == 0xFFFF && caps.Usage == 0 && usize::from(caps.FeatureReportByteLength) == REPORT
}

/// `None` for an old, empty or impossible reply.
fn parse_a5(r: &[u8]) -> Option<Device> {
    let percent = *r.get(8)?;
    (r[1] == 0xA1 && r[5] == 0 && r[6] == 0x83 && percent <= 100).then(|| Device {
        kind: Kind::Mouse,
        name: "MCHOSE A5 Pro".into(),
        percent: Some(percent),
        approx: false,
        charging: r[7] != 0,
    })
}

/// The only request we ever send to the mouse: "read the battery".
fn a5_request() -> [u8; REPORT] {
    let mut request = [0; REPORT];
    (request[3], request[4], request[6]) = (0x02, 0x02, 0x83);
    request
}

/// `None` when the mouse doesn't answer.
fn ask_a5(file: &File) -> io::Result<Option<Device>> {
    let device = HANDLE(file.as_raw_handle());
    if !is_a5_vendor_interface(device) {
        return Err(invalid("not the vendor interface"));
    }
    let request = a5_request();
    let send = || {
        if unsafe { HidD_SetFeature(device, request.as_ptr().cast(), REPORT as u32) } {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    send()?;
    for attempt in 1..=8 {
        std::thread::sleep(Duration::from_millis(if attempt == 1 { 34 } else { 30 }));
        let mut reply = [0u8; REPORT];
        if unsafe { HidD_GetFeature(device, reply.as_mut_ptr().cast(), REPORT as u32) } {
            if let Some(mouse) = parse_a5(&reply) {
                return Ok(Some(mouse));
            }
        }
        if attempt == 4 {
            send()?;
        }
    }
    Ok(None)
}

fn read_hid() -> Hid {
    let paths = hid_paths();
    let find = |id: &str| paths.iter().find(|p| p.to_lowercase().contains(id));
    let mouse = match find(A5_PRO) {
        None => Mouse::NoReceiver,
        Some(path) => match OpenOptions::new().read(true).write(true).open(path).and_then(|f| ask_a5(&f)) {
            Ok(Some(mouse)) => Mouse::Level(mouse),
            Ok(None) => Mouse::Silent,
            Err(e) => {
                eprintln!("[battery] reading the MCHOSE A5 Pro failed: {e}");
                Mouse::Silent
            }
        },
    };
    Hid { g7_pro: G7_PRO.iter().any(|id| find(id).is_some()), mouse }
}

/// Nothing reads its level: Windows reports a false 10%, and it ignores vendor requests.
fn g7_pro() -> Device {
    Device { kind: Kind::Controller, name: "G7 Pro".into(), percent: None, approx: false, charging: false }
}

// --- The monitor -------------------------------------------------------------

/// Runs a blocking reader; its default when it fails or hangs.
async fn blocking<T: Default + Send + 'static>(what: &str, read: fn() -> T) -> T {
    match tokio::time::timeout(READER_TIMEOUT, tauri::async_runtime::spawn_blocking(read)).await {
        Ok(Ok(value)) => value,
        Ok(Err(e)) => {
            eprintln!("[battery] reading {what} failed: {e}");
            T::default()
        }
        Err(_) => {
            eprintln!("[battery] reading {what} timed out");
            T::default()
        }
    }
}

/// The devices to warn about now. `warned` holds the names already warned about. A device that is
/// charging needs no warning, and an unknown level never causes one.
fn newly_low<'a>(devices: &'a [Device], warned: &mut HashSet<String>) -> Vec<&'a Device> {
    let mut low = Vec::new();
    for d in devices {
        match d.percent {
            Some(p) if p > REARM => {
                warned.remove(&d.name);
            }
            Some(p) if p <= LOW && !d.charging && warned.insert(d.name.clone()) => low.push(d),
            _ => {}
        }
    }
    low
}

/// One popup for all of them, since a second popup would replace the first.
fn popup_payload(low: &[&Device]) -> Value {
    let names: Vec<&str> = low.iter().map(|d| d.name.as_str()).collect();
    let levels: Vec<String> = low.iter().map(|d| d.level()).collect();
    json!({
        "type": "battery",
        "title": names.join(", "),
        "channelTitle": format!("Battery low: {}", levels.join(", ")),
        // Empty, so the popup shows its battery symbol and not the user's controller image.
        "controllerImage": "",
    })
}

#[derive(Default)]
struct State {
    last_check: Option<DateTime<Utc>>,
    flydigi: Vec<Device>,
    /// The mouse's last answer.
    mouse: Option<(Device, DateTime<Utc>)>,
    devices: Vec<Device>,
    warned: HashSet<String>,
}

/// The mouse to list. A mouse sleeps after a short pause, so its last level stays for one interval.
fn current_mouse(read: Mouse, last: Option<(Device, DateTime<Utc>)>, now: DateTime<Utc>) -> Option<(Device, DateTime<Utc>)> {
    match read {
        Mouse::Level(mouse) => Some((mouse, now)),
        Mouse::Silent => last.filter(|(_, seen)| now - *seen <= INTERVAL + SLACK),
        Mouse::NoReceiver => None,
    }
}

pub struct BatteryMonitor {
    store: SharedStore,
    emit: Emit,
    busy: AtomicBool,
    state: Mutex<State>,
}

impl BatteryMonitor {
    pub fn new(store: SharedStore, emit: Emit) -> Self {
        BatteryMonitor { store, emit, busy: AtomicBool::new(false), state: Mutex::default() }
    }

    /// The devices found by the last check; none while the display is off.
    pub fn devices(&self) -> Vec<Device> {
        lock(&self.state).devices.clone()
    }

    /// Checks when the interval has passed since the last check (the first at once).
    pub async fn tick(&self, now: DateTime<Utc>) {
        let due = lock(&self.state).last_check.is_none_or(|t| now - t >= INTERVAL - SLACK);
        if due {
            self.check_now(now).await;
        }
    }

    /// Reads every device now, reports the list when it changed, and warns about low levels. Returns at once while a
    /// check is running. With the display and the popup both off, it contacts no device.
    pub async fn check_now(&self, now: DateTime<Utc>) {
        let Some(_busy) = Busy::take(&self.busy) else { return };
        let on = lock(&self.store).settings.battery_on();
        let last_flydigi = {
            let mut state = lock(&self.state);
            state.last_check = Some(now);
            state.flydigi.clone()
        };
        let ((flydigi, answered), headphones, hid) = if on {
            (
                read_flydigi(last_flydigi).await,
                blocking("headphones", read_headphones).await,
                blocking("HID devices", read_hid).await,
            )
        } else {
            ((Vec::new(), true), Vec::new(), Hid::default())
        };
        // Read after the devices, so a setting changed during the check already counts.
        let (display, popups) = {
            let s = &lock(&self.store).settings;
            (s.battery_display != "off", s.battery_popup && s.show_notifications)
        };
        let (changed, popup) = {
            let mut state = lock(&self.state);
            if !answered {
                // Try again at the next tick, so a controller shows up soon after Space Station closes.
                state.last_check = None;
            }
            state.mouse = current_mouse(hid.mouse, state.mouse.take(), now);
            state.flydigi.clone_from(&flydigi);
            let mut devices = flydigi;
            devices.extend(hid.g7_pro.then(g7_pro));
            devices.extend(headphones);
            devices.extend(state.mouse.iter().map(|(mouse, _)| mouse.clone()));
            devices.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
            // With popups off nothing counts as warned, so turning them on warns about a low device.
            let low = if popups { newly_low(&devices, &mut state.warned) } else { Vec::new() };
            let popup = (!low.is_empty()).then(|| popup_payload(&low));
            if !display {
                // Read for the popup only: the tray menu lists nothing.
                devices.clear();
            }
            let changed = (state.devices != devices).then(|| {
                state.devices.clone_from(&devices);
                devices
            });
            (changed, popup)
        };
        if let Some(devices) = changed {
            let labels: Vec<String> = devices.iter().map(Device::label).collect();
            eprintln!("[battery] {}", if labels.is_empty() { "no devices".into() } else { labels.join(", ") });
            (self.emit)(Event::Battery(devices));
        }
        if let Some(payload) = popup {
            (self.emit)(Event::Popup(payload));
        }
    }
}

unsafe extern "system" fn on_device_event(
    _: HCMNOTIFICATION,
    context: *const c_void,
    _: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    // `watch` leaks the sender, so it outlives every callback.
    let events = unsafe { &*context.cast::<UnboundedSender<()>>() };
    let _ = events.send(());
    0
}

/// Checks soon after any device connects or disconnects, for as long as the app runs.
pub fn watch(monitor: Arc<BatteryMonitor>) {
    let (tx, mut rx) = unbounded_channel::<()>();
    let context: &'static UnboundedSender<()> = Box::leak(Box::new(tx));
    let filter = CM_NOTIFY_FILTER {
        cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
        Flags: CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES,
        FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
        ..Default::default()
    };
    let mut handle = HCMNOTIFICATION::default();
    let result = unsafe { CM_Register_Notification(&filter, Some(std::ptr::from_ref(context).cast()), Some(on_device_event), &mut handle) };
    if result != CR_SUCCESS {
        eprintln!("[battery] no device events ({result:?}); levels update on the timer only");
        return;
    }
    tauri::async_runtime::spawn(async move {
        while rx.recv().await.is_some() {
            tokio::time::sleep(SETTLE).await;
            while rx.try_recv().is_ok() {}
            monitor.check_now(Utc::now()).await;
            tokio::time::sleep(EVENT_GAP).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One length-delimited protobuf field; `body` under 128 bytes.
    fn nested(number: u8, body: &[u8]) -> Vec<u8> {
        [&[number << 3 | 2, body.len() as u8], body].concat()
    }

    fn int(number: u8, value: u8) -> Vec<u8> {
        vec![number << 3, value]
    }

    fn info(name: &str, category: u8, code: &str, connected: u8, battery: u8) -> Vec<u8> {
        // Field 7 is a fixed32 the parser must step over.
        let fixed = vec![7 << 3 | 5, 1, 2, 3, 4];
        [nested(1, name.as_bytes()), int(2, category), int(3, 2), nested(4, code.as_bytes()), fixed, int(8, connected), int(9, battery)].concat()
    }

    fn reply(infos: &[Vec<u8>]) -> Vec<u8> {
        let list: Vec<u8> = infos.iter().flat_map(|i| nested(1, i)).collect();
        [vec![0x08, 0x81, 0x20], nested(5, &list)].concat()
    }

    fn pad(name: &str, percent: Option<u8>, charging: bool) -> Device {
        Device { kind: Kind::Controller, name: name.into(), percent, approx: true, charging }
    }

    fn mouse(percent: u8) -> Device {
        Device { kind: Kind::Mouse, name: "MCHOSE A5 Pro".into(), percent: Some(percent), approx: false, charging: false }
    }

    #[test]
    fn space_station_lists_connected_controllers_only() {
        let body = reply(&[info("BS2", 2, "bs2pro", 1, 3), info("Controller (Flydigi VADER4)", 1, "f4", 1, 4)]);
        assert_eq!(parse_space_station(&body), Some(vec![pad("Vader 4 Pro", Some(80), false)]));
        let body = reply(&[info("x", 1, "k2", 1, 5), info("x", 1, "f4", 0, 4)]);
        assert_eq!(parse_space_station(&body), Some(vec![pad("Apex 4", Some(100), false)]));
    }

    #[test]
    fn flydigi_levels_outside_1_to_5_are_unknown() {
        let read = |battery| flydigi_device(&info("New Pad", 1, "zz", 1, battery));
        assert_eq!(read(0), Some(pad("New Pad", None, false)));
        assert_eq!(read(1), Some(pad("New Pad", Some(20), false)));
        assert_eq!(read(6), Some(pad("New Pad", None, true)), "charging");
        assert_eq!(read(7), Some(pad("New Pad", None, false)));
        let named = |name| flydigi_device(&info(name, 1, "fp4", 1, 4)).map(|d| d.name);
        assert_eq!(named("Controller (Flydigi Direwolf 4)").as_deref(), Some("Direwolf 4"));
        assert_eq!(named("").as_deref(), Some("Flydigi controller"));
    }

    #[test]
    fn damaged_space_station_replies_are_rejected() {
        let body = reply(&[info("Pad", 1, "f4", 1, 4)]);
        for cut in 0..body.len() {
            assert!(parse_space_station(&body[..cut]).is_none_or(|d| d.is_empty()), "cut at {cut}");
        }
        assert_eq!(parse_space_station(&[0x08, 0x05]), None, "another message");
        assert_eq!(parse_space_station(&[0xFF; 32]), None);
        // A length far past the end.
        assert_eq!(parse_space_station(&[0x2A, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 1]), None);
    }

    #[test]
    fn a_headset_that_is_off_is_not_listed_even_with_a_level() {
        let nodes = |connected, battery| {
            [
                (vec![1], Node::Main { name: "WH-1000XM5".into(), connected }),
                (vec![1], Node::HandsFree { battery }),
                (vec![2], Node::Main { name: "Keyboard".into(), connected: true }),
            ]
        };
        assert_eq!(join_headphones(&nodes(false, Some(100))), []);
        let on = |battery| join_headphones(&nodes(true, battery)).iter().map(Device::label).collect::<Vec<_>>();
        assert_eq!(on(Some(100)), ["🎧 WH-1000XM5 100%"]);
        assert_eq!(on(None), ["🎧 WH-1000XM5 ?"]);
        assert_eq!(on(Some(255)), ["🎧 WH-1000XM5 ?"]);
    }

    #[test]
    fn a5_reply_is_checked_before_its_level_is_used() {
        let good = [0x00, 0xA1, 0x00, 0x02, 0x02, 0x00, 0x83, 0x00, 0x3E];
        assert_eq!(parse_a5(&good), Some(mouse(62)));
        let with = |i: usize, v: u8| {
            let mut r = good;
            r[i] = v;
            parse_a5(&r)
        };
        assert_eq!(with(7, 1).map(|m| m.charging), Some(true));
        for (i, v) in [(1, 0), (5, 1), (6, 0), (8, 101), (8, 0xFF)] {
            assert_eq!(with(i, v), None, "byte {i} = {v}");
        }
        assert_eq!(parse_a5(&good[..8]), None, "cut off");
        assert_eq!(parse_a5(&[0; REPORT]), None, "empty");
    }

    #[test]
    fn a_silent_mouse_stays_for_one_interval() {
        let now = Utc::now();
        let last = || Some((mouse(62), now));
        assert_eq!(current_mouse(Mouse::Silent, last(), now + INTERVAL), last());
        assert_eq!(current_mouse(Mouse::Silent, last(), now + INTERVAL * 2), None);
        assert_eq!(current_mouse(Mouse::NoReceiver, last(), now), None);
        assert_eq!(current_mouse(Mouse::Silent, None, now), None);
        assert_eq!(current_mouse(Mouse::Level(mouse(50)), last(), now), Some((mouse(50), now)));
    }

    #[test]
    fn a_low_device_warns_once_until_it_has_been_above_30() {
        let mut warned = HashSet::new();
        let mut warns = |percent| !newly_low(&[Device { percent, ..mouse(0) }], &mut warned).is_empty();
        assert!(!warns(Some(21)));
        assert!(!warns(None), "unknown");
        assert!(warns(Some(20)));
        for quiet in [Some(20), Some(15), None, Some(25), Some(20), Some(30), Some(20)] {
            assert!(!warns(quiet), "{quiet:?}");
        }
        assert!(!warns(Some(31)));
        assert!(warns(Some(20)), "after charging");
    }

    #[test]
    fn devices_warn_on_their_own_and_share_one_popup() {
        let mut warned = HashSet::new();
        let charging = Device { name: "Charging".into(), charging: true, ..mouse(5) };
        let devices = [pad("Vader 4 Pro", Some(20), false), mouse(12), charging];
        let low = newly_low(&devices, &mut warned);
        assert_eq!(
            popup_payload(&low),
            json!({ "type": "battery", "title": "Vader 4 Pro, MCHOSE A5 Pro", "channelTitle": "Battery low: ~20%, 12%", "controllerImage": "" })
        );
        // Unplugged while still low: now it warns.
        let unplugged = [Device { name: "Charging".into(), ..mouse(5) }];
        assert_eq!(newly_low(&unplugged, &mut warned).len(), 1);
    }

    #[test]
    fn labels_show_steps_unknown_and_charging() {
        assert_eq!(pad("Vader 4 Pro", Some(80), false).label(), "🎮 Vader 4 Pro ~80%");
        assert_eq!(pad("Apex 4", None, true).label(), "🎮 Apex 4 ? ⚡");
        assert_eq!(g7_pro().label(), "🎮 G7 Pro ?");
        assert_eq!(mouse(62).label(), "🖱️ MCHOSE A5 Pro 62%");
    }

    #[test]
    fn split_list_drops_the_ending_zeros() {
        let list: Vec<u16> = "ab\0c\0\0".encode_utf16().collect();
        assert_eq!(split_list(&list), ["ab", "c"]);
        assert!(split_list(&[0]).is_empty());
    }

    /// Prints names and levels only.
    #[test]
    #[ignore = "real devices: run with cargo test -- --ignored --nocapture battery_real_devices"]
    fn battery_real_devices() {
        tauri::async_runtime::block_on(async {
            let start = std::time::Instant::now();
            println!("flydigi: {:?} ({:?})", read_flydigi(Vec::new()).await, start.elapsed());
            let start = std::time::Instant::now();
            println!("headphones: {:?} ({:?})", read_headphones(), start.elapsed());
            let start = std::time::Instant::now();
            let hid = read_hid();
            println!("mouse: {:?}, G7 Pro present: {} ({:?})", hid.mouse, hid.g7_pro, start.elapsed());
        });
    }
}
