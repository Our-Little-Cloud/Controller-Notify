//! The battery number on the taskbar, left of the tray (docs/battery_plan.md, Phase 3).
//!
//! Windows has no API for this, so it is our own window over the taskbar, and every doubt hides it.
//! The taskbar is its owner, so Windows keeps it above the taskbar at every level, also while Start
//! is open. One thread runs the window. Twice a second it reads what to show and where; nothing has to notify it. It also decides when the dashboard
//! opens and closes.

use crate::battery::{Device, Kind};
use crate::fullscreen;
use crate::placement::{must_close, Rect};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::{w, Error, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush, GetMonitorInfoW, GetStockObject,
    GetTextExtentPoint32W, GetTextFaceW, MonitorFromWindow, SelectObject, SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, HBITMAP, HDC,
    HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, SYSTEM_FONT, TRANSPARENT,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId,
    UIA_ControlTypePropertyId,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowExW, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    IsWindow, KillTimer, LoadCursorW, RegisterClassW, SetTimer, ShowWindow, UpdateLayeredWindow, IDC_ARROW, MSG, SW_HIDE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

/// How often the content, the place and fullscreen apps are checked.
const TICK_MS: u32 = 500;
/// Measuring the taskbar's buttons makes Explorer work, so it is rarer. A new button nearly always
/// comes with another window in front; the idle check catches the rest.
const MEASURE_EVERY: Duration = Duration::from_secs(5);
const MEASURE_IDLE: Duration = Duration::from_secs(30);
/// Runs only while the pointer is on the number or the dashboard.
const HOVER_MS: u32 = 50;
/// Passing over the number does nothing.
const OPEN_AFTER: Duration = Duration::from_millis(300);
/// Time to cross the gap between the number and the dashboard.
const CLOSE_AFTER: Duration = Duration::from_millis(300);

// Sizes in pixels at 100% scale.
const HEIGHT: f64 = 32.0;
const PADDING: f64 = 6.0;
const SYMBOL: f64 = 16.0;
const DIGITS: f64 = 13.0;
const BOLT: f64 = 10.0;
/// Between a symbol and its digits.
const INNER_GAP: f64 = 4.0;
/// Between two numbers.
const OUTER_GAP: f64 = 10.0;
/// Free space kept on both sides.
const MARGIN: f64 = 4.0;
// The dashboard. battery/styles.css has the same padding and row height.
const PANEL_WIDTH: f64 = 300.0;
const PANEL_PADDING: f64 = 8.0;
const PANEL_ROW: f64 = 32.0;
/// Between the dashboard and the taskbar or the screen edge.
const PANEL_GAP: f64 = 8.0;

// 0xRRGGBB. Each has a channel at 255: `Canvas::draw` relies on it.
const WHITE: u32 = 0xFF_FF_FF;
const ORANGE: u32 = 0xFF_9F_0A;
const RED: u32 = 0xFF_45_3A;

const BOLT_GLYPH: &str = "\u{E945}";

/// One symbol with its level.
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    kind: Kind,
    percent: Option<u8>,
    charging: bool,
}

/// What `batteryDisplay` shows: nothing for "off", one per type for "separate", else the lowest
/// known level. An unknown level shows only when no other is known.
pub fn numbers(devices: &[Device], display: &str) -> Vec<Number> {
    let lowest = |devices: &mut dyn Iterator<Item = &Device>| {
        // Unknown sorts last; `min_by_key` keeps the first of equals, so the list's order decides.
        devices.min_by_key(|d| d.percent.unwrap_or(u8::MAX)).map(|d| Number { kind: d.kind, percent: d.percent, charging: d.charging })
    };
    match display {
        "off" => Vec::new(),
        "separate" => [Kind::Controller, Kind::Headphones, Kind::Mouse]
            .iter()
            .filter_map(|kind| lowest(&mut devices.iter().filter(|d| d.kind == *kind)))
            .collect(),
        _ => lowest(&mut devices.iter()).into_iter().collect(),
    }
}

fn digit_color(percent: Option<u8>) -> u32 {
    match percent {
        Some(0..=10) => RED,
        Some(11..=20) => ORANGE,
        _ => WHITE,
    }
}

/// The window's place: against the tray, centred on the taskbar. `None` when it would come
/// closer than `margin` to the last button.
fn place(taskbar: Rect, last_button_right: i32, tray_left: i32, (w, h): (i32, i32), margin: i32) -> Option<Rect> {
    let x = tray_left - margin - w;
    (x >= last_button_right + margin).then_some(Rect { x, y: taskbar.y + (taskbar.h - h) / 2, w, h })
}

/// The dashboard's place: above the taskbar, centred on the number, inside the monitor.
fn panel_rect(at: &Anchor, rows: usize) -> Rect {
    let px = |v: f64| (v * at.scale).round() as i32;
    let (w, h, gap) = (px(PANEL_WIDTH), px(PANEL_PADDING * 2.0 + PANEL_ROW * rows as f64), px(PANEL_GAP));
    let x = at.number.x + (at.number.w - w) / 2;
    Rect { x: x.min(at.monitor.right() - gap - w).max(at.monitor.x + gap), y: at.taskbar.y - gap - h, w, h }
}

/// Where the pointer is in opening and closing the dashboard.
#[derive(Debug, PartialEq)]
enum Hover {
    Away,
    OnNumber {
        since: Instant,
    },
    Open {
        left: Option<Instant>,
    },
    /// Clicked: no dashboard until the pointer has left, or it would cover the menu.
    Clicked,
}

#[derive(Debug, PartialEq)]
enum Step {
    Open,
    Close,
}

impl Hover {
    /// `over_panel` counts only while the dashboard is open.
    fn step(&mut self, over_number: bool, over_panel: bool, now: Instant) -> Option<Step> {
        match self {
            Hover::Away if over_number => *self = Hover::OnNumber { since: now },
            Hover::OnNumber { .. } | Hover::Clicked if !over_number => *self = Hover::Away,
            Hover::OnNumber { since } if now - *since >= OPEN_AFTER => {
                *self = Hover::Open { left: None };
                return Some(Step::Open);
            }
            Hover::Open { left } if over_number || over_panel => *left = None,
            Hover::Open { left } => {
                if now - *left.get_or_insert(now) >= CLOSE_AFTER {
                    *self = Hover::Away;
                    return Some(Step::Close);
                }
            }
            _ => {}
        }
        None
    }
}

// --- Drawing -----------------------------------------------------------------

struct Font(HFONT);

impl Font {
    fn new(face: &str, size: i32, weight: i32) -> Self {
        // A negative height is the character size, as in a CSS font-size.
        Font(unsafe {
            CreateFontW(
                -size,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                &HSTRING::from(face),
            )
        })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0 .0)) };
    }
}

/// Windows 11's symbol font, or Windows 10's, which has the same symbols.
fn symbol_face(dc: HDC) -> &'static str {
    const FLUENT: &str = "Segoe Fluent Icons";
    let font = Font::new(FLUENT, 16, 400);
    let mut name = [0u16; 64];
    // Windows silently picks another font when the name is missing, so ask which one it chose.
    let len = unsafe {
        SelectObject(dc, HGDIOBJ(font.0 .0));
        let len = GetTextFaceW(dc, Some(&mut name));
        SelectObject(dc, GetStockObject(SYSTEM_FONT));
        len
    };
    let name = String::from_utf16_lossy(&name[..len.max(0) as usize]);
    if name.trim_end_matches('\0') == FLUENT {
        FLUENT
    } else {
        "Segoe MDL2 Assets"
    }
}

/// The drawn numbers, ready for `UpdateLayeredWindow`.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    size: (i32, i32),
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // The DC goes first: a bitmap can't be deleted while selected into one.
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
        }
    }
}

impl Canvas {
    fn draw(numbers: &[Number], scale: f64) -> windows::core::Result<Canvas> {
        let px = |v: f64| (v * scale).round() as i32;
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(Error::from_thread());
        }
        // Owns the DC from here on, so every early return frees it.
        let mut canvas = Canvas { dc, bitmap: HBITMAP::default(), size: (0, px(HEIGHT)) };
        let face = symbol_face(dc);
        let (symbol, digits, bolt) =
            (Font::new(face, px(SYMBOL), 400), Font::new("Segoe UI", px(DIGITS), 400), Font::new(face, px(BOLT), 400));

        // Each piece of text with its x position.
        let mut pieces: Vec<(&Font, Vec<u16>, u32, i32, i32)> = Vec::new();
        let mut x = px(PADDING);
        let mut add = |font, text: &str, color, gap: f64| {
            let text: Vec<u16> = text.encode_utf16().collect();
            let mut size = SIZE::default();
            let font: &Font = font;
            unsafe {
                SelectObject(dc, HGDIOBJ(font.0 .0));
                let _ = GetTextExtentPoint32W(dc, &text, &mut size);
            }
            x += px(gap);
            pieces.push((font, text, color, x, (px(HEIGHT) - size.cy) / 2));
            x += size.cx;
        };
        for (i, n) in numbers.iter().enumerate() {
            let glyph = match n.kind {
                Kind::Controller => "\u{E7FC}",
                Kind::Headphones => "\u{E7F6}",
                Kind::Mouse => "\u{E962}",
            };
            add(&symbol, glyph, WHITE, if i == 0 { 0.0 } else { OUTER_GAP });
            add(&digits, &n.percent.map_or("?".into(), |p| p.to_string()), digit_color(n.percent), INNER_GAP);
            if n.charging {
                add(&bolt, BOLT_GLYPH, WHITE, 1.0);
            }
        }
        canvas.size.0 = x + px(PADDING);

        let (w, h) = canvas.size;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        canvas.bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
        unsafe {
            SelectObject(dc, HGDIOBJ(canvas.bitmap.0));
            SetBkMode(dc, TRANSPARENT);
            for (font, text, color, x, y) in &pieces {
                SelectObject(dc, HGDIOBJ(font.0 .0));
                // COLORREF is 0xBBGGRR.
                SetTextColor(dc, COLORREF(color.swap_bytes() >> 8));
                let _ = TextOutW(dc, *x, *y, text);
            }
            // The fonts are deleted on return, so none may stay selected.
            SelectObject(dc, GetStockObject(SYSTEM_FONT));
            let _ = GdiFlush();
        }
        // GDI leaves alpha at 0. Text over black is already the colour times its coverage, so with one
        // channel at 255 the largest channel is the coverage. At least 1: Windows sends the mouse
        // through pixels with alpha 0, and the gaps must react too.
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize) };
        for p in pixels {
            let [b, g, r, _] = p.to_le_bytes();
            *p = u32::from_le_bytes([b, g, r, b.max(g).max(r).max(1)]);
        }
        Ok(canvas)
    }
}

// --- The taskbar -------------------------------------------------------------

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

fn monitor_rect(hwnd: HWND) -> Option<Rect> {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let ok = unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi) }.as_bool();
    let r = mi.rcMonitor;
    ok.then_some(Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

struct Taskbar {
    hwnd: HWND,
    rect: Rect,
    monitor: Rect,
    tray_left: i32,
}

/// The main taskbar, when it is horizontal and fully on its monitor, so not auto-hidden. `None`
/// also while Explorer restarts.
fn taskbar() -> Option<Taskbar> {
    let hwnd = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()?;
    let tray = unsafe { FindWindowExW(Some(hwnd), None, w!("TrayNotifyWnd"), PCWSTR::null()) }.ok()?;
    let (rect, monitor) = (window_rect(hwnd)?, monitor_rect(hwnd)?);
    // A game there would be covered.
    if rect.w < rect.h || !monitor.covers(&rect) || must_close(monitor, fullscreen::probe()) {
        return None;
    }
    Some(Taskbar { hwnd, rect, monitor, tray_left: window_rect(tray)?.x })
}

/// The right edge of the last taskbar button left of the tray. Windows 11's old button window
/// reports a wrong size, so this asks UI Automation.
fn last_button_right(automation: &IUIAutomation, bar: &Taskbar) -> windows::core::Result<Option<i32>> {
    unsafe {
        let buttons = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_ButtonControlTypeId.0.into())?;
        let cache = automation.CreateCacheRequest()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        let found = automation.ElementFromHandle(bar.hwnd)?.FindAllBuildCache(TreeScope_Descendants, &buttons, &cache)?;
        let mut last = None;
        for i in 0..found.Length()? {
            let right = found.GetElement(i)?.CachedBoundingRectangle()?.right;
            if right <= bar.tray_left {
                last = last.max(Some(right));
            }
        }
        Ok(last)
    }
}

// --- The window --------------------------------------------------------------

/// What the widget shows now.
pub struct View {
    pub numbers: Vec<Number>,
    /// Devices in the dashboard.
    pub rows: usize,
}

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    LeftClick,
    RightClick,
    /// The dashboard's place in physical pixels, and the display scale.
    OpenPanel(Rect, f64),
    ClosePanel,
}

/// Where the number is, for placing the dashboard.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    number: Rect,
    taskbar: Rect,
    monitor: Rect,
    scale: f64,
}

struct Widget {
    /// The window and its owner, the taskbar. Explorer destroys both when it restarts.
    window: Option<(HWND, HWND)>,
    /// 0 until first used. A thread timer, so it outlives the window.
    hover_timer: usize,
    automation: IUIAutomation,
    /// What `canvas` shows, and at which DPI.
    drawn: (Vec<Number>, u32),
    canvas: Option<Canvas>,
    /// The last button's right edge, for this taskbar, tray position and window in front.
    measured: Option<(Instant, Rect, i32, HWND, Option<i32>)>,
    shown: Option<Anchor>,
    hover: Hover,
    /// The open dashboard, and its number of rows.
    panel: Option<(Rect, usize)>,
}

impl Widget {
    /// Follows the pointer. Returns what to do with the dashboard.
    fn track(&mut self, rows: usize) -> Option<Action> {
        let mut p = POINT::default();
        // Fails on the lock screen, where the pointer is nowhere.
        let pointer = unsafe { GetCursorPos(&mut p) }.is_ok();
        let over = |r: Option<Rect>| pointer && r.is_some_and(|r| r.contains(p.x, p.y));
        let (over_number, over_panel) = (over(self.shown.map(|a| a.number)), over(self.panel.map(|(r, _)| r)));
        let step = self.hover.step(over_number, over_panel, Instant::now());
        if self.hover == Hover::Away {
            let _ = unsafe { KillTimer(None, self.hover_timer) };
        }
        match (step?, self.shown) {
            (Step::Open, Some(at)) => {
                let rect = panel_rect(&at, rows);
                self.panel = Some((rect, rows));
                Some(Action::OpenPanel(rect, at.scale))
            }
            _ => self.close_panel(Hover::Away),
        }
    }

    fn close_panel(&mut self, next: Hover) -> Option<Action> {
        self.hover = next;
        if self.hover == Hover::Clicked {
            // The timer sees the pointer leave, even if it wasn't running yet.
            self.start_hover_timer();
        }
        self.panel.take().map(|_| Action::ClosePanel)
    }

    fn start_hover_timer(&mut self) {
        self.hover_timer = unsafe { SetTimer(None, self.hover_timer, HOVER_MS, None) };
        if self.hover_timer == 0 {
            eprintln!("[taskbar] failed to follow the pointer: {:?}", Error::from_thread());
        }
    }

    /// The window owned by this taskbar, created when there is none yet.
    fn window(&mut self, taskbar: HWND) -> windows::core::Result<HWND> {
        if let Some((hwnd, owner)) = self.window {
            if owner == taskbar && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return Ok(hwnd);
            }
            eprintln!("[taskbar] the taskbar was replaced; making a new window");
        }
        self.shown = None;
        self.window = None;
        let hwnd = create_window(taskbar)?;
        self.window = Some((hwnd, taskbar));
        Ok(hwnd)
    }

    fn update(&mut self, numbers: Vec<Number>) {
        let target = if numbers.is_empty() { None } else { taskbar() }.and_then(|bar| Some((self.target(&bar, numbers)?, bar)));
        let Some(((rect, redrawn), bar)) = target else {
            if let (Some(_), Some((hwnd, _))) = (self.shown.take(), self.window) {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            return;
        };
        let hwnd = match self.window(bar.hwnd) {
            Ok(hwnd) => hwnd,
            Err(e) => {
                eprintln!("[taskbar] failed to create the window: {e:?}");
                return;
            }
        };
        if redrawn || self.shown.map(|a| a.number) != Some(rect) {
            if let Err(e) = self.present(hwnd, rect) {
                eprintln!("[taskbar] failed to draw: {e:?}");
                return;
            }
            if self.shown.is_none() {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
        }
        self.shown = Some(Anchor { number: rect, taskbar: bar.rect, monitor: bar.monitor, scale: f64::from(self.drawn.1) / 96.0 });
    }

    /// Draws the numbers if they changed, and finds their place. `None` when there is no room.
    fn target(&mut self, bar: &Taskbar, numbers: Vec<Number>) -> Option<(Rect, bool)> {
        let dpi = unsafe { GetDpiForWindow(bar.hwnd) }.max(96);
        let wanted = (numbers, dpi);
        let scale = f64::from(dpi) / 96.0;
        let redraw = self.canvas.is_none() || self.drawn != wanted;
        if redraw {
            match Canvas::draw(&wanted.0, scale) {
                Ok(canvas) => self.canvas = Some(canvas),
                Err(e) => {
                    eprintln!("[taskbar] failed to draw the numbers: {e:?}");
                    return None;
                }
            }
            self.drawn = wanted;
            // Even if there is no room now, the next showing presents the new canvas.
        }
        let last = self.last_button(bar)?;
        let size = self.canvas.as_ref()?.size;
        let rect = place(bar.rect, last, bar.tray_left, size, (MARGIN * scale).round() as i32)?;
        Some((rect, redraw))
    }

    fn last_button(&mut self, bar: &Taskbar) -> Option<i32> {
        let front = unsafe { GetForegroundWindow() };
        if let Some((at, rect, tray_left, old_front, last)) = self.measured {
            let every = if front == old_front { MEASURE_IDLE } else { MEASURE_EVERY };
            if at.elapsed() < every && rect == bar.rect && tray_left == bar.tray_left {
                return last;
            }
        }
        let last = last_button_right(&self.automation, bar).unwrap_or_else(|e| {
            eprintln!("[taskbar] failed to measure the buttons: {e:?}");
            None
        });
        self.measured = Some((Instant::now(), bar.rect, bar.tray_left, front, last));
        last
    }

    fn present(&self, hwnd: HWND, rect: Rect) -> windows::core::Result<()> {
        let Some(canvas) = &self.canvas else { return Ok(()) };
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x: rect.x, y: rect.y }),
                Some(&SIZE { cx: rect.w, cy: rect.h }),
                Some(canvas.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

const CLASS: PCWSTR = w!("ControllerNotifyBattery");

fn register_class() -> windows::core::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }
    }
    Ok(())
}

/// Owned by the taskbar: a plain topmost window ends up under it while Start is open, when Windows
/// moves the taskbar to a level closed to apps. Their threads then share input, so this one must
/// never block for long.
fn create_window(taskbar: HWND) -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        // Never takes focus, and stays out of Alt+Tab.
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        CreateWindowExW(style, CLASS, w!("Controller Notify battery"), WS_POPUP, 0, 0, 0, 0, Some(taskbar), None, Some(instance), None)
    }
}

/// Owns the window for as long as the app runs. Every message it handles is a posted one, so all
/// the work happens here and never inside the window procedure.
fn run(read: impl Fn() -> View, act: impl Fn(Action)) -> windows::core::Result<()> {
    let mut widget = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        register_class()?;
        Widget {
            window: None,
            hover_timer: 0,
            automation,
            drawn: (Vec::new(), 0),
            canvas: None,
            measured: None,
            shown: None,
            hover: Hover::Away,
            panel: None,
        }
    };
    // A thread timer, since the window can be replaced.
    if unsafe { SetTimer(None, 0, TICK_MS, None) } == 0 {
        return Err(Error::from_thread());
    }
    widget.update(read().numbers);
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        let action = match msg.message {
            WM_TIMER if msg.wParam.0 == widget.hover_timer => widget.track(read().rows),
            WM_TIMER => {
                let view = read();
                widget.update(view.numbers);
                // Hidden, or sized for another number of devices: pointing again opens a new one.
                let outdated = widget.panel.is_some_and(|(_, rows)| widget.shown.is_none() || rows != view.rows);
                if outdated {
                    widget.close_panel(Hover::Clicked)
                } else {
                    None
                }
            }
            WM_MOUSEMOVE => {
                if widget.hover == Hover::Away {
                    widget.start_hover_timer();
                    widget.track(read().rows)
                } else {
                    None
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                if let Some(close) = widget.close_panel(Hover::Clicked) {
                    act(close);
                }
                Some(if msg.message == WM_LBUTTONUP { Action::LeftClick } else { Action::RightClick })
            }
            _ => {
                unsafe { DispatchMessageW(&msg) };
                None
            }
        };
        if let Some(action) = action {
            act(action);
        }
    }
    Ok(())
}

/// Shows the numbers `read` returns, and reports what the user does, until the app exits. If it fails, the tray menu still lists the levels.
pub fn start(read: impl Fn() -> View + Send + 'static, act: impl Fn(Action) + Send + 'static) {
    let thread = std::thread::Builder::new().name("taskbar".into()).spawn(move || {
        if let Err(e) = run(read, act) {
            eprintln!("[taskbar] the battery number is off: {e:?}");
        }
    });
    if let Err(e) = thread {
        eprintln!("[taskbar] failed to start the thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(kind: Kind, percent: Option<u8>) -> Device {
        Device { kind, name: String::new(), percent, approx: false, charging: false }
    }

    fn number(kind: Kind, percent: Option<u8>) -> Number {
        Number { kind, percent, charging: false }
    }

    #[test]
    fn one_number_is_the_lowest_known_level() {
        use Kind::*;
        let devices = [device(Controller, None), device(Controller, Some(80)), device(Headphones, Some(40)), device(Mouse, Some(60))];
        assert_eq!(numbers(&devices, "one"), [number(Headphones, Some(40))]);
        assert_eq!(numbers(&devices, "damaged"), [number(Headphones, Some(40))], "the default");
        assert_eq!(numbers(&devices[..1], "one"), [number(Controller, None)], "only unknown");
        assert_eq!(numbers(&devices, "off"), []);
        assert_eq!(numbers(&[], "one"), []);
        let tie = [device(Controller, Some(60)), device(Mouse, Some(60))];
        assert_eq!(numbers(&tie, "one"), [number(Controller, Some(60))]);
    }

    #[test]
    fn separate_shows_one_per_type_in_order() {
        use Kind::*;
        let devices = [device(Controller, None), device(Controller, Some(80)), device(Mouse, Some(60)), device(Mouse, Some(70))];
        assert_eq!(numbers(&devices, "separate"), [number(Controller, Some(80)), number(Mouse, Some(60))]);
        assert_eq!(numbers(&devices[..1], "separate"), [number(Controller, None)]);
    }

    #[test]
    fn digits_turn_orange_then_red() {
        for (percent, color) in
            [(None, WHITE), (Some(100), WHITE), (Some(21), WHITE), (Some(20), ORANGE), (Some(11), ORANGE), (Some(10), RED), (Some(0), RED)]
        {
            assert_eq!(digit_color(percent), color, "{percent:?}");
        }
    }

    #[test]
    fn placed_against_the_tray_or_not_at_all() {
        // The user's taskbar, measured 2026-12-30.
        let bar = Rect { x: 0, y: 1032, w: 1920, h: 48 };
        assert_eq!(place(bar, 1159, 1601, (60, 32), 4), Some(Rect { x: 1537, y: 1040, w: 60, h: 32 }));
        assert_eq!(place(bar, 1533, 1601, (60, 32), 4).map(|r| r.x), Some(1537), "just fits");
        assert_eq!(place(bar, 1534, 1601, (60, 32), 4), None);
    }

    #[test]
    fn dashboard_sits_above_the_taskbar_inside_the_monitor() {
        let at = |x, scale| Anchor {
            number: Rect { x, y: 1040, w: 60, h: 32 },
            taskbar: Rect { x: 0, y: 1032, w: 1920, h: 48 },
            monitor: Rect { x: 0, y: 0, w: 1920, h: 1080 },
            scale,
        };
        assert_eq!(panel_rect(&at(1500, 1.0), 2), Rect { x: 1380, y: 944, w: 300, h: 80 });
        assert_eq!(panel_rect(&at(1850, 1.0), 1).right(), 1912, "kept on the monitor");
        assert_eq!(panel_rect(&at(1500, 2.0), 1), Rect { x: 1230, y: 920, w: 600, h: 96 });
    }

    #[test]
    fn dashboard_opens_after_a_rest_and_closes_after_leaving_both() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut h = Hover::Away;
        assert_eq!(h.step(true, false, at(0)), None);
        assert_eq!(h.step(false, false, at(100)), None);
        assert_eq!(h, Hover::Away, "only passing over");
        h.step(true, false, at(200));
        assert_eq!(h.step(true, false, at(499)), None);
        assert_eq!(h.step(true, false, at(500)), Some(Step::Open));
        assert_eq!(h.step(false, false, at(600)), None, "crossing the gap");
        assert_eq!(h.step(false, true, at(800)), None);
        assert_eq!(h.step(false, false, at(900)), None);
        assert_eq!(h.step(false, false, at(1200)), Some(Step::Close));
        assert_eq!(h, Hover::Away);
    }

    #[test]
    fn no_dashboard_after_a_click_until_the_pointer_left() {
        let now = Instant::now();
        let mut h = Hover::Clicked;
        assert_eq!(h.step(true, false, now + Duration::from_secs(5)), None);
        assert_eq!(h, Hover::Clicked);
        h.step(false, false, now);
        assert_eq!(h, Hover::Away);
    }

    #[test]
    fn drawing_grows_with_scale_and_every_pixel_takes_the_mouse() {
        let shown = [number(Kind::Controller, Some(80)), Number { charging: true, ..number(Kind::Mouse, None) }];
        let small = Canvas::draw(&shown, 1.0).expect("draws");
        let large = Canvas::draw(&shown, 2.0).expect("draws");
        assert_eq!((small.size.1, large.size.1), (32, 64));
        assert!(large.size.0 > small.size.0 * 3 / 2, "{:?} {:?}", small.size, large.size);
        assert!(Canvas::draw(&shown[..1], 1.0).expect("draws").size.0 < small.size.0);
    }

    /// Shows made-up numbers on the real taskbar for 20 s. Clicks and hovers are printed.
    #[test]
    #[ignore = "draws on the taskbar: run with cargo test -- --ignored --nocapture taskbar_preview"]
    fn taskbar_preview() {
        // Time to measure the process without the number first.
        std::thread::sleep(Duration::from_secs(3));
        let shown = vec![
            number(Kind::Controller, Some(80)),
            number(Kind::Headphones, Some(20)),
            Number { charging: true, ..number(Kind::Mouse, Some(9)) },
        ];
        start(move || View { numbers: shown.clone(), rows: 3 }, |action| println!("{action:?}"));
        std::thread::sleep(Duration::from_secs(20));
        let bar = taskbar().expect("a visible taskbar");
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().expect("COM");
        let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.expect("UI Automation");
        for _ in 0..4 {
            let start = Instant::now();
            let last = last_button_right(&automation, &bar);
            println!("measured {last:?} in {:?}", start.elapsed());
        }
    }
}
