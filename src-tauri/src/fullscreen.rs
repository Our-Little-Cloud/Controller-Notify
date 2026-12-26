//! Reads what Windows knows about fullscreen apps. Windows sends no event when one
//! starts or stops, so callers poll `probe`.

use crate::placement::{classify, Foreground, Fullscreen, NotificationState, Rect};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY, QUNS_NOT_PRESENT,
    QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, IsZoomed, GWL_STYLE, WS_CAPTION,
};

pub fn probe() -> Fullscreen {
    classify(notification_state(), foreground())
}

fn notification_state() -> NotificationState {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(s) if s == QUNS_ACCEPTS_NOTIFICATIONS => NotificationState::Accepts,
        Ok(s) if s == QUNS_BUSY => NotificationState::Busy,
        Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN => NotificationState::D3dFullscreen,
        Ok(s) if s == QUNS_PRESENTATION_MODE => NotificationState::Presentation,
        Ok(s) if s == QUNS_NOT_PRESENT => NotificationState::NotPresent,
        Ok(s) if s == QUNS_QUIET_TIME => NotificationState::QuietTime,
        Ok(s) if s == QUNS_APP => NotificationState::App,
        Ok(s) => {
            eprintln!("[guard] unknown notification state {}", s.0);
            NotificationState::Unknown
        }
        Err(e) => {
            eprintln!("[guard] SHQueryUserNotificationState failed: {e:?}");
            NotificationState::Unknown
        }
    }
}

fn foreground() -> Option<Foreground> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut r = RECT::default();
        if let Err(e) = GetWindowRect(hwnd, &mut r) {
            eprintln!("[guard] GetWindowRect failed: {e:?}");
            return None;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            eprintln!("[guard] GetMonitorInfoW failed");
            return None;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        Some(Foreground {
            rect: to_rect(r),
            monitor: to_rect(mi.rcMonitor),
            shell: matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"),
            maximized_with_caption: IsZoomed(hwnd).as_bool() && style & WS_CAPTION.0 == WS_CAPTION.0,
        })
    }
}

fn to_rect(r: RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}
