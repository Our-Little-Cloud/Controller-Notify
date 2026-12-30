//! Popup placement and game-guard decisions, in physical pixels.
//! No Win32 or Tauri calls here, so every rule is unit-tested.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    /// True when `self` covers all of `other`.
    pub fn covers(&self, other: &Rect) -> bool {
        self.x <= other.x
            && self.y <= other.y
            && self.right() >= other.right()
            && self.bottom() >= other.bottom()
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl Corner {
    /// Parses the `popupCorner` setting; anything unknown is the default, bottom-right.
    pub fn parse(s: &str) -> Corner {
        match s {
            "bottom-left" => Corner::BottomLeft,
            "top-right" => Corner::TopRight,
            "top-left" => Corner::TopLeft,
            _ => Corner::BottomRight,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub full: Rect,
    pub work: Rect,
    pub scale: f64,
    pub primary: bool,
}

/// Where the popup starts (just outside the work area) and where it slides to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slide {
    pub x: i32,
    pub start_y: i32,
    pub target_y: i32,
}

/// Uses the work area's origin, so a top or left taskbar doesn't misplace the popup (bug 12).
pub fn slide_coords(corner: Corner, work: Rect, w: i32, h: i32) -> Slide {
    let left = matches!(corner, Corner::BottomLeft | Corner::TopLeft);
    let top = matches!(corner, Corner::TopLeft | Corner::TopRight);
    Slide {
        x: if left { work.x } else { work.right() - w },
        target_y: if top { work.y } else { work.bottom() - h },
        start_y: if top { work.y - h } else { work.bottom() },
    }
}

/// What Windows reports in `SHQueryUserNotificationState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationState {
    Accepts,
    /// A fullscreen app is running, or presentation settings are on.
    Busy,
    /// An exclusive-mode Direct3D app is running.
    D3dFullscreen,
    Presentation,
    /// Locked, screen saver, or another user's session: nobody would see a popup.
    NotPresent,
    QuietTime,
    App,
    /// The call failed or returned a value we don't know.
    Unknown,
}

/// Facts about the foreground window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    pub rect: Rect,
    /// The full bounds of the monitor the window is on.
    pub monitor: Rect,
    /// The desktop or the taskbar, which cover the monitor but aren't apps.
    pub shell: bool,
    /// A normal maximised window with a title bar, which only covers the
    /// monitor when the taskbar auto-hides.
    pub maximized_with_caption: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fullscreen {
    None,
    /// A fullscreen app fills this monitor.
    OnMonitor(Rect),
    /// Something is fullscreen, or popups are unwelcome, but we can't tell where.
    Unknown,
}

/// Combines the Windows notification state with the foreground-window check.
/// The rect check catches borderless games, which the Windows docs don't promise to cover.
pub fn classify(state: NotificationState, fg: Option<Foreground>) -> Fullscreen {
    if let Some(f) = fg {
        if !f.shell && !f.maximized_with_caption && f.rect.covers(&f.monitor) {
            return Fullscreen::OnMonitor(f.monitor);
        }
    }
    match state {
        // Busy is also raised by click-through overlays (seen: cua-driver's cursor overlay over
        // both monitors), so it only blocks when the foreground check above couldn't run.
        NotificationState::Busy if fg.is_some() => Fullscreen::None,
        NotificationState::Busy
        | NotificationState::D3dFullscreen
        | NotificationState::Presentation
        | NotificationState::NotPresent => Fullscreen::Unknown,
        // Quiet time is the first hour after a first login; it shouldn't silence the app.
        NotificationState::Accepts
        | NotificationState::QuietTime
        | NotificationState::App
        | NotificationState::Unknown => Fullscreen::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Show { monitor: usize },
    Drop,
}

/// Picks the monitor for a new popup: the primary, unless a fullscreen app is on it,
/// then any monitor the fullscreen app doesn't touch. Drops the popup when unsure.
pub fn choose_monitor(monitors: &[Monitor], fs: Fullscreen) -> Decision {
    let primary = monitors
        .iter()
        .position(|m| m.primary)
        .or(if monitors.is_empty() { None } else { Some(0) });
    let pick = match fs {
        Fullscreen::None => primary,
        Fullscreen::Unknown => None,
        Fullscreen::OnMonitor(game) => {
            let free = |i: &usize| !monitors[*i].full.intersects(&game);
            primary.filter(free).or_else(|| (0..monitors.len()).find(free))
        }
    };
    pick.map_or(Decision::Drop, |monitor| Decision::Show { monitor })
}

/// While a popup is up: does it have to close now?
pub fn must_close(popup_monitor: Rect, fs: Fullscreen) -> bool {
    match fs {
        Fullscreen::None => false,
        Fullscreen::Unknown => true,
        Fullscreen::OnMonitor(game) => game.intersects(&popup_monitor),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The user's setup: primary 1920x1080 at 0,0 with a bottom taskbar;
    // a second 1920x1080 to the left, 140 px lower.
    const PRIMARY_FULL: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };
    const LEFT_FULL: Rect = Rect { x: -1920, y: 140, w: 1920, h: 1080 };

    fn monitors() -> Vec<Monitor> {
        vec![
            Monitor {
                full: LEFT_FULL,
                work: Rect { x: -1920, y: 140, w: 1920, h: 1032 },
                scale: 1.0,
                primary: false,
            },
            Monitor {
                full: PRIMARY_FULL,
                work: Rect { x: 0, y: 0, w: 1920, h: 1032 },
                scale: 1.0,
                primary: true,
            },
        ]
    }

    fn fg(rect: Rect, monitor: Rect) -> Foreground {
        Foreground { rect, monitor, shell: false, maximized_with_caption: false }
    }

    #[test]
    fn corners_on_primary() {
        let work = monitors()[1].work;
        assert_eq!(slide_coords(Corner::BottomRight, work, 320, 140), Slide { x: 1600, start_y: 1032, target_y: 892 });
        assert_eq!(slide_coords(Corner::BottomLeft, work, 320, 140), Slide { x: 0, start_y: 1032, target_y: 892 });
        assert_eq!(slide_coords(Corner::TopRight, work, 320, 140), Slide { x: 1600, start_y: -140, target_y: 0 });
        assert_eq!(slide_coords(Corner::TopLeft, work, 320, 140), Slide { x: 0, start_y: -140, target_y: 0 });
    }

    #[test]
    fn corners_on_left_monitor_use_its_origin() {
        let work = monitors()[0].work;
        assert_eq!(slide_coords(Corner::BottomRight, work, 320, 140), Slide { x: -320, start_y: 1172, target_y: 1032 });
        assert_eq!(slide_coords(Corner::TopLeft, work, 320, 140), Slide { x: -1920, start_y: 0, target_y: 140 });
    }

    #[test]
    fn top_and_left_taskbars_shift_the_popup() {
        // Taskbar on top: work area starts at y=48.
        let top_bar = Rect { x: 0, y: 48, w: 1920, h: 1032 };
        assert_eq!(slide_coords(Corner::TopRight, top_bar, 320, 140).target_y, 48);
        // Taskbar on the left: work area starts at x=62.
        let left_bar = Rect { x: 62, y: 0, w: 1858, h: 1080 };
        assert_eq!(slide_coords(Corner::BottomLeft, left_bar, 320, 140).x, 62);
        assert_eq!(slide_coords(Corner::BottomRight, left_bar, 320, 140).x, 1600);
    }

    #[test]
    fn scaled_popup_size_still_fits_the_corner() {
        let work = monitors()[1].work;
        // 150% scaling: 480x210 physical.
        assert_eq!(slide_coords(Corner::BottomRight, work, 480, 210), Slide { x: 1440, start_y: 1032, target_y: 822 });
    }

    #[test]
    fn corner_setting_parses_with_a_safe_default() {
        assert_eq!(Corner::parse("top-left"), Corner::TopLeft);
        assert_eq!(Corner::parse("bottom-left"), Corner::BottomLeft);
        assert_eq!(Corner::parse("top-right"), Corner::TopRight);
        assert_eq!(Corner::parse("bottom-right"), Corner::BottomRight);
        assert_eq!(Corner::parse("nonsense"), Corner::BottomRight);
    }

    #[test]
    fn borderless_game_is_found_by_its_rect() {
        let fs = classify(NotificationState::Accepts, Some(fg(PRIMARY_FULL, PRIMARY_FULL)));
        assert_eq!(fs, Fullscreen::OnMonitor(PRIMARY_FULL));
    }

    #[test]
    fn exclusive_game_without_a_usable_rect_is_unknown() {
        assert_eq!(classify(NotificationState::D3dFullscreen, None), Fullscreen::Unknown);
        assert_eq!(classify(NotificationState::Busy, None), Fullscreen::Unknown);
        assert_eq!(classify(NotificationState::Presentation, None), Fullscreen::Unknown);
    }

    #[test]
    fn normal_windows_desktop_and_taskbar_are_not_games() {
        let small = Rect { x: 100, y: 100, w: 800, h: 600 };
        assert_eq!(classify(NotificationState::Accepts, Some(fg(small, PRIMARY_FULL))), Fullscreen::None);

        let desktop = Foreground { shell: true, ..fg(PRIMARY_FULL, PRIMARY_FULL) };
        assert_eq!(classify(NotificationState::Accepts, Some(desktop)), Fullscreen::None);

        let maximised = Foreground { maximized_with_caption: true, ..fg(PRIMARY_FULL, PRIMARY_FULL) };
        assert_eq!(classify(NotificationState::Accepts, Some(maximised)), Fullscreen::None);
    }

    #[test]
    fn busy_from_an_overlay_with_a_normal_foreground_does_not_block() {
        let small = Rect { x: 100, y: 100, w: 800, h: 600 };
        assert_eq!(classify(NotificationState::Busy, Some(fg(small, PRIMARY_FULL))), Fullscreen::None);
        // A fullscreen foreground still wins over Busy.
        assert_eq!(classify(NotificationState::Busy, Some(fg(PRIMARY_FULL, PRIMARY_FULL))), Fullscreen::OnMonitor(PRIMARY_FULL));
    }

    #[test]
    fn quiet_time_and_store_apps_do_not_block() {
        assert_eq!(classify(NotificationState::QuietTime, None), Fullscreen::None);
        assert_eq!(classify(NotificationState::App, None), Fullscreen::None);
    }

    #[test]
    fn no_game_uses_the_primary() {
        assert_eq!(choose_monitor(&monitors(), Fullscreen::None), Decision::Show { monitor: 1 });
    }

    #[test]
    fn game_on_primary_moves_the_popup_to_the_other_monitor() {
        assert_eq!(choose_monitor(&monitors(), Fullscreen::OnMonitor(PRIMARY_FULL)), Decision::Show { monitor: 0 });
    }

    #[test]
    fn game_on_the_other_monitor_keeps_the_primary() {
        assert_eq!(choose_monitor(&monitors(), Fullscreen::OnMonitor(LEFT_FULL)), Decision::Show { monitor: 1 });
    }

    #[test]
    fn unknown_fullscreen_drops_the_popup() {
        assert_eq!(choose_monitor(&monitors(), Fullscreen::Unknown), Decision::Drop);
    }

    #[test]
    fn single_monitor_with_a_game_drops_the_popup() {
        let one = vec![monitors()[1]];
        assert_eq!(choose_monitor(&one, Fullscreen::OnMonitor(PRIMARY_FULL)), Decision::Drop);
        assert_eq!(choose_monitor(&one, Fullscreen::None), Decision::Show { monitor: 0 });
    }

    #[test]
    fn no_monitors_drops_the_popup() {
        assert_eq!(choose_monitor(&[], Fullscreen::None), Decision::Drop);
    }

    #[test]
    fn game_spanning_both_monitors_drops_the_popup() {
        let span = Rect { x: -1920, y: 0, w: 3840, h: 1220 };
        assert_eq!(choose_monitor(&monitors(), Fullscreen::OnMonitor(span)), Decision::Drop);
    }

    #[test]
    fn open_popup_closes_only_for_a_game_on_its_monitor() {
        assert!(must_close(PRIMARY_FULL, Fullscreen::OnMonitor(PRIMARY_FULL)));
        assert!(!must_close(PRIMARY_FULL, Fullscreen::OnMonitor(LEFT_FULL)));
        assert!(must_close(PRIMARY_FULL, Fullscreen::Unknown));
        assert!(!must_close(PRIMARY_FULL, Fullscreen::None));
    }
}
