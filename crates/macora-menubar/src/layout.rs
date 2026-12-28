//! Pure-Rust Top Menu Bar layout engine, clock formatting, active app naming,
//! and hit-testing. Fully unit-testable without Win32 windows.

use macora_config::MenuBarConfig;
use macora_core::{AudioSnapshot, PowerSnapshot, WindowEntry};

/// Identifier for every interactive element on the Top Menu Bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuItemId {
    Logo,
    ActiveApp,
    File,
    Edit,
    View,
    Window,
    Battery,
    Volume,
    Network,
    Bluetooth,
    Notifications,
    ControlCenter,
    Clock,
}

impl MenuItemId {
    pub const fn align_right(self) -> bool {
        matches!(
            self,
            MenuItemId::Battery
                | MenuItemId::Volume
                | MenuItemId::Network
                | MenuItemId::Bluetooth
                | MenuItemId::Notifications
                | MenuItemId::ControlCenter
                | MenuItemId::Clock
        )
    }
}

/// Rectangle in device-independent pixels (DIPs) relative to the bar's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectDip {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectDip {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
}

/// Computed layout entry for a single item on the Top Menu Bar.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuBarItem {
    pub id: MenuItemId,
    pub rect: RectDip,
    pub label: String,
    pub icon_only: bool,
    pub bold: bool,
    pub align_right: bool,
}

/// Complete layout for one bar frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuBarLayout {
    pub width_dip: f32,
    pub height_dip: f32,
    pub items: Vec<MenuBarItem>,
}

impl MenuBarLayout {
    /// Return the item under `(x_dip, y_dip)`, if any.
    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<MenuItemId> {
        self.items
            .iter()
            .find(|item| item.rect.contains(x_dip, y_dip))
            .map(|item| item.id)
    }

    /// Look up a laid-out item by identifier.
    pub fn find_item(&self, id: MenuItemId) -> Option<&MenuBarItem> {
        self.items.iter().find(|item| item.id == id)
    }
}

/// Local wall-clock snapshot derived from Win32 `GetLocalTime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockSnapshot {
    pub year: u16,
    /// 1..=12
    pub month: u16,
    /// 0 = Sunday .. 6 = Saturday (matches Win32 `SYSTEMTIME::wDayOfWeek`).
    pub day_of_week: u16,
    /// 1..=31
    pub day: u16,
    /// 0..=23
    pub hour: u16,
    /// 0..=59
    pub minute: u16,
    /// 0..=59
    pub second: u16,
    /// 0..=999
    pub millisecond: u16,
}

impl Default for ClockSnapshot {
    fn default() -> Self {
        Self {
            year: 2026,
            month: 1,
            day_of_week: 4,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            millisecond: 0,
        }
    }
}

impl ClockSnapshot {
    /// Read the current local system time from Windows `GetLocalTime`.
    #[cfg(windows)]
    pub fn now() -> Self {
        let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        Self {
            year: st.wYear,
            month: st.wMonth,
            day_of_week: st.wDayOfWeek,
            day: st.wDay,
            hour: st.wHour,
            minute: st.wMinute,
            second: st.wSecond,
            millisecond: st.wMilliseconds,
        }
    }

    #[cfg(not(windows))]
    pub fn now() -> Self {
        Self::default()
    }

    /// Format compact macOS-style menu bar clock string.
    pub fn format_bar_text(&self, use_24h: bool, show_seconds: bool, show_date: bool) -> String {
        let time_part = if use_24h {
            if show_seconds {
                format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
            } else {
                format!("{:02}:{:02}", self.hour, self.minute)
            }
        } else {
            let (hour12, period) = match self.hour {
                0 => (12, "AM"),
                1..=11 => (self.hour, "AM"),
                12 => (12, "PM"),
                _ => (self.hour - 12, "PM"),
            };
            if show_seconds {
                format!("{hour12}:{:02}:{:02} {period}", self.minute, self.second)
            } else {
                format!("{hour12}:{:02} {period}", self.minute)
            }
        };

        if show_date {
            let dow = short_weekday(self.day_of_week);
            let mon = short_month(self.month);
            format!("{dow} {mon} {}  {time_part}", self.day)
        } else {
            time_part
        }
    }

    /// Format full human-readable date for the Clock dropdown header.
    pub fn format_full_date(&self) -> String {
        format!(
            "{}, {} {}, {}",
            long_weekday(self.day_of_week),
            long_month(self.month),
            self.day,
            self.year
        )
    }

    /// Milliseconds until the next minute (or second if `show_seconds == true`) boundary.
    /// Event-aligned to eliminate busy polling while keeping the clock punctual.
    pub fn ms_until_next_tick(&self, show_seconds: bool) -> u32 {
        let ms = self.millisecond.min(999) as u32;
        let sec = self.second.min(59) as u32;
        let delay = if show_seconds {
            1000u32.saturating_sub(ms)
        } else {
            (60u32.saturating_sub(sec)) * 1000 - ms
        };
        delay.max(50)
    }
}

fn short_weekday(w: u16) -> &'static str {
    match w {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        _ => "",
    }
}

fn long_weekday(w: u16) -> &'static str {
    match w {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        6 => "Saturday",
        _ => "Today",
    }
}

fn short_month(m: u16) -> &'static str {
    match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

fn long_month(m: u16) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

/// Produce a clean, human-friendly active application label capped at `max_chars`.
pub fn format_active_app_name(foreground: Option<&WindowEntry>, max_chars: usize) -> String {
    let raw = match foreground {
        Some(win) if !win.app_name.trim().is_empty() => win.app_name.trim(),
        Some(win) if !win.title.trim().is_empty() => win.title.trim(),
        _ => return "Desktop".to_string(),
    };

    let stripped = strip_exe_suffix(raw);
    let friendly = match stripped.to_ascii_lowercase().as_str() {
        "explorer" => "File Explorer".to_string(),
        "windowsterminal" | "wt" => "Terminal".to_string(),
        "cmd" => "Command Prompt".to_string(),
        "powershell" | "pwsh" => "PowerShell".to_string(),
        "code" => "VS Code".to_string(),
        "msedge" => "Edge".to_string(),
        "chrome" => "Chrome".to_string(),
        "firefox" => "Firefox".to_string(),
        "notepad" => "Notepad".to_string(),
        "taskmgr" => "Task Manager".to_string(),
        "applicationframehost" => {
            if let Some(win) = foreground {
                let t = win.title.trim();
                if !t.is_empty() {
                    t.to_string()
                } else {
                    "App".to_string()
                }
            } else {
                "App".to_string()
            }
        }
        "systemsettings" => "Settings".to_string(),
        "shellexperiencehost" | "progman" | "workerw" => "Desktop".to_string(),
        _ => {
            if stripped.chars().all(|c| !c.is_ascii_uppercase()) {
                title_case_ascii(stripped)
            } else {
                stripped.to_string()
            }
        }
    };

    truncate_ellipsis(&friendly, max_chars)
}

fn strip_exe_suffix(s: &str) -> &str {
    if s.len() > 4 && s[s.len() - 4..].eq_ignore_ascii_case(".exe") {
        &s[..s.len() - 4]
    } else {
        s
    }
}

fn title_case_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cap_next = true;
    for ch in s.chars() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            cap_next = true;
        } else if cap_next {
            for upper in ch.to_uppercase() {
                out.push(upper);
            }
            cap_next = false;
        } else {
            out.push(ch);
            if ch.is_whitespace() {
                cap_next = true;
            }
        }
    }
    out
}

/// Truncate a UTF-8 string to at most `max_chars` Unicode scalar values, appending `…` if cut.
pub fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Pure-Rust glyph width estimator (in DIPs) used by unit tests and non-Windows builds.
pub fn estimate_text_width_dip(text: &str, font_size: f32, bold: bool) -> f32 {
    let bold_mul = if bold { 1.07 } else { 1.0 };
    let mut sum = 0.0f32;
    for ch in text.chars() {
        let factor = match ch {
            ' ' => 0.28,
            'i' | 'l' | 'I' | '|' | '.' | ',' | ':' | ';' | '!' => 0.27,
            'f' | 'j' | 'r' | 't' | '(' | ')' | '-' => 0.36,
            'm' | 'w' | 'M' | 'W' | '…' => 0.80,
            'A'..='Z' => 0.64,
            '0'..='9' => 0.56,
            '%' => 0.78,
            _ => 0.53,
        };
        sum += factor;
    }
    sum * font_size * bold_mul
}

/// Compute non-overlapping DIP layout rectangles for the Top Menu Bar.
///
/// `measure_text` accepts `(text, is_bold)` and returns its rendered width in DIPs.
#[allow(clippy::too_many_arguments)]
pub fn compute_layout<F>(
    width_dip: f32,
    height_dip: f32,
    config: &MenuBarConfig,
    foreground: Option<&WindowEntry>,
    power: PowerSnapshot,
    audio: AudioSnapshot,
    clock: &ClockSnapshot,
    mut measure_text: F,
) -> MenuBarLayout
where
    F: FnMut(&str, bool) -> f32,
{
    let w = width_dip.max(0.0);
    let h = height_dip.max(1.0);
    let edge_pad = 8.0f32;
    let item_pad_x = 9.0f32;
    let item_gap = 2.0f32;
    let pill_inset_y = 2.0f32;
    let pill_h = (h - pill_inset_y * 2.0).max(16.0);
    let min_center_gap = 16.0f32;

    // --- 1. Right section (packed right-to-left) ---
    let mut right_items = Vec::new();
    let mut cursor_r = w - edge_pad;

    let mut push_right = |id: MenuItemId, label: String, item_w: f32, icon_only: bool| {
        let clamped_w = item_w.max(24.0);
        let x = cursor_r - clamped_w;
        if x >= edge_pad {
            right_items.push(MenuBarItem {
                id,
                rect: RectDip::new(x, pill_inset_y, clamped_w, pill_h),
                label,
                icon_only,
                bold: false,
                align_right: true,
            });
            cursor_r = x - item_gap;
        }
    };

    if config.show_clock {
        let text = clock.format_bar_text(config.use_24h_clock, config.show_seconds, config.show_date);
        let tw = measure_text(&text, false).ceil();
        push_right(MenuItemId::Clock, text, tw + item_pad_x * 2.0, false);
    }

    // Always expose Control Center and Notification Center shortcuts on the right edge.
    push_right(MenuItemId::ControlCenter, String::new(), 28.0, true);
    push_right(MenuItemId::Notifications, String::new(), 26.0, true);

    if config.show_network {
        push_right(MenuItemId::Bluetooth, String::new(), 24.0, true);
        push_right(MenuItemId::Network, String::new(), 28.0, true);
    }

    if config.show_volume {
        let pct_label = if audio.available {
            if audio.muted {
                "Muted".to_string()
            } else {
                format!("{}%", (audio.volume_scalar.clamp(0.0, 1.0) * 100.0).round() as u8)
            }
        } else {
            String::new()
        };
        let label_w = if pct_label.is_empty() {
            0.0
        } else {
            6.0 + measure_text(&pct_label, false).ceil()
        };
        // Icon area (~20 DIP including 3 wave arcs) + optional label + horizontal padding.
        push_right(
            MenuItemId::Volume,
            pct_label,
            20.0 + label_w + 10.0,
            !audio.available,
        );
    }

    // Hide battery cleanly on AC-only desktops where Windows reports no battery percentage.
    if config.show_battery {
        if let Some(pct) = power.battery_percent {
            let pct_label = format!("{pct}%");
            let tw = measure_text(&pct_label, false).ceil();
            // Battery shell (~22 DIP) + gap (5 DIP) + text + padding.
            push_right(MenuItemId::Battery, pct_label, 22.0 + 5.0 + tw + 10.0, false);
        }
    }

    let right_min_x = right_items
        .iter()
        .map(|it| it.rect.x)
        .fold(w - edge_pad, f32::min);
    let left_limit_x = (right_min_x - min_center_gap).max(edge_pad);

    // --- 2. Left section (packed left-to-right, guaranteed non-overlapping) ---
    let mut left_items = Vec::new();
    let mut cursor_l = edge_pad;

    let logo_w = 30.0f32;
    if cursor_l + logo_w <= w - edge_pad {
        left_items.push(MenuBarItem {
            id: MenuItemId::Logo,
            rect: RectDip::new(cursor_l, pill_inset_y, logo_w, pill_h),
            label: String::new(),
            icon_only: true,
            bold: false,
            align_right: false,
        });
        cursor_l += logo_w + item_gap;
    }

    if config.show_active_app && cursor_l < left_limit_x {
        let app_label = format_active_app_name(foreground, 28);
        let tw = measure_text(&app_label, true).ceil();
        let avail = (left_limit_x - cursor_l).max(0.0);
        let ideal_w = tw + item_pad_x * 2.0;
        if ideal_w <= avail {
            left_items.push(MenuBarItem {
                id: MenuItemId::ActiveApp,
                rect: RectDip::new(cursor_l, pill_inset_y, ideal_w, pill_h),
                label: app_label,
                icon_only: false,
                bold: true,
                align_right: false,
            });
            cursor_l += ideal_w + item_gap;
        } else if avail >= 42.0 {
            let short = truncate_ellipsis(&app_label, 12);
            let stw = measure_text(&short, true).ceil();
            let clamped = (stw + item_pad_x * 2.0).min(avail);
            left_items.push(MenuBarItem {
                id: MenuItemId::ActiveApp,
                rect: RectDip::new(cursor_l, pill_inset_y, clamped, pill_h),
                label: short,
                icon_only: false,
                bold: true,
                align_right: false,
            });
            cursor_l += clamped + item_gap;
        }
    }

    for (id, text) in [
        (MenuItemId::File, "File"),
        (MenuItemId::Edit, "Edit"),
        (MenuItemId::View, "View"),
        (MenuItemId::Window, "Window"),
    ] {
        let tw = measure_text(text, false).ceil();
        let item_w = tw + item_pad_x * 2.0;
        if cursor_l + item_w <= left_limit_x {
            left_items.push(MenuBarItem {
                id,
                rect: RectDip::new(cursor_l, pill_inset_y, item_w, pill_h),
                label: text.to_string(),
                icon_only: false,
                bold: false,
                align_right: false,
            });
            cursor_l += item_w + item_gap;
        } else {
            break;
        }
    }

    // Reverse right items so they appear left-to-right in visual order.
    right_items.reverse();
    left_items.extend(right_items);

    MenuBarLayout {
        width_dip: w,
        height_dip: h,
        items: left_items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_clock() -> ClockSnapshot {
        ClockSnapshot {
            year: 2026,
            month: 12,
            day_of_week: 1, // Monday
            day: 28,
            hour: 23,
            minute: 42,
            second: 15,
            millisecond: 250,
        }
    }

    fn sample_win(app_name: &str, title: &str) -> WindowEntry {
        WindowEntry {
            hwnd: 42,
            title: title.to_string(),
            app_name: app_name.to_string(),
            exe_path: None,
            process_id: 1234,
            is_foreground: true,
            is_minimized: false,
        }
    }

    fn measure(text: &str, bold: bool) -> f32 {
        estimate_text_width_dip(text, 12.5, bold)
    }

    fn assert_no_overlap(layout: &MenuBarLayout) {
        for i in 0..layout.items.len() {
            let a = &layout.items[i].rect;
            assert!(a.x >= 0.0, "item {:?} starts offscreen left: {}", layout.items[i].id, a.x);
            assert!(
                a.right() <= layout.width_dip + 0.01,
                "item {:?} overflows right edge: {} > {}",
                layout.items[i].id,
                a.right(),
                layout.width_dip
            );
            for j in (i + 1)..layout.items.len() {
                let b = &layout.items[j].rect;
                let overlaps_x = a.x < b.right() && b.x < a.right();
                let overlaps_y = a.y < b.bottom() && b.y < a.bottom();
                assert!(
                    !(overlaps_x && overlaps_y),
                    "overlap between {:?} ({:?}) and {:?} ({:?})",
                    layout.items[i].id,
                    a,
                    layout.items[j].id,
                    b
                );
            }
        }
    }

    #[test]
    fn clock_formatting_variants() {
        let c = sample_clock();
        assert_eq!(c.format_bar_text(false, false, true), "Mon Dec 28  11:42 PM");
        assert_eq!(c.format_bar_text(false, true, false), "11:42:15 PM");
        assert_eq!(c.format_bar_text(true, false, true), "Mon Dec 28  23:42");
        assert_eq!(c.format_bar_text(true, true, false), "23:42:15");
        assert_eq!(c.format_full_date(), "Monday, December 28, 2026");

        let midnight = ClockSnapshot {
            hour: 0,
            minute: 5,
            ..c
        };
        assert_eq!(midnight.format_bar_text(false, false, false), "12:05 AM");
        assert_eq!(midnight.format_bar_text(true, false, false), "00:05");

        let noon = ClockSnapshot {
            hour: 12,
            minute: 0,
            ..c
        };
        assert_eq!(noon.format_bar_text(false, false, false), "12:00 PM");
    }

    #[test]
    fn timer_delay_is_event_aligned() {
        let c = sample_clock(); // :15.250
        assert_eq!(c.ms_until_next_tick(true), 750);
        assert_eq!(c.ms_until_next_tick(false), 44_750);

        let edge = ClockSnapshot {
            second: 59,
            millisecond: 990,
            ..c
        };
        assert_eq!(edge.ms_until_next_tick(true), 50);
        assert_eq!(edge.ms_until_next_tick(false), 50);
    }

    #[test]
    fn active_app_name_formatting_and_truncation() {
        assert_eq!(format_active_app_name(None, 24), "Desktop");
        assert_eq!(
            format_active_app_name(Some(&sample_win("explorer.exe", "Downloads")), 24),
            "File Explorer"
        );
        assert_eq!(
            format_active_app_name(Some(&sample_win("WindowsTerminal", "PowerShell")), 24),
            "Terminal"
        );
        assert_eq!(
            format_active_app_name(Some(&sample_win("code", "lib.rs - MACORA")), 24),
            "VS Code"
        );
        assert_eq!(
            format_active_app_name(Some(&sample_win("my_cool_app.exe", "Doc")), 24),
            "My Cool App"
        );
        assert_eq!(
            format_active_app_name(Some(&sample_win("VeryLongApplicationNameHere", "x")), 12),
            "VeryLongApp…"
        );
    }

    #[test]
    fn layout_packs_without_overlap_at_1536_and_1920() {
        let mut cfg = MenuBarConfig::default();
        cfg.show_network = true;
        cfg.show_seconds = true;

        let fg = sample_win("code.exe", "main.rs - Visual Studio Code");
        let power = PowerSnapshot {
            on_ac: true,
            battery_percent: Some(87),
            charging: true,
            battery_saver: false,
        };
        let audio = AudioSnapshot {
            volume_scalar: 0.72,
            muted: false,
            available: true,
        };
        let clock = sample_clock();

        for width in [1536.0, 1920.0, 1280.0, 640.0] {
            let layout = compute_layout(width, 28.0, &cfg, Some(&fg), power, audio, &clock, measure);
            assert_no_overlap(&layout);
            assert!(layout.find_item(MenuItemId::Logo).is_some());
            assert!(layout.find_item(MenuItemId::Clock).is_some());
            assert!(layout.find_item(MenuItemId::Battery).is_some());
            assert!(layout.find_item(MenuItemId::Volume).is_some());
        }
    }

    #[test]
    fn battery_hidden_when_desktop_has_no_battery() {
        let cfg = MenuBarConfig::default();
        let desktop_power = PowerSnapshot {
            on_ac: true,
            battery_percent: None,
            charging: false,
            battery_saver: false,
        };
        let audio = AudioSnapshot::default();
        let clock = sample_clock();

        let layout = compute_layout(1920.0, 28.0, &cfg, None, desktop_power, audio, &clock, measure);
        assert!(layout.find_item(MenuItemId::Battery).is_none());
        assert_no_overlap(&layout);
    }

    #[test]
    fn hit_testing_matches_item_bounds() {
        let mut cfg = MenuBarConfig::default();
        cfg.show_network = true;
        let power = PowerSnapshot {
            on_ac: false,
            battery_percent: Some(64),
            charging: false,
            battery_saver: false,
        };
        let audio = AudioSnapshot {
            volume_scalar: 0.5,
            muted: false,
            available: true,
        };
        let clock = sample_clock();
        let layout = compute_layout(1536.0, 28.0, &cfg, None, power, audio, &clock, measure);

        for item in &layout.items {
            let cx = item.rect.x + item.rect.width * 0.5;
            let cy = item.rect.y + item.rect.height * 0.5;
            assert_eq!(layout.hit_test(cx, cy), Some(item.id));
        }
        assert_eq!(layout.hit_test(-5.0, 14.0), None);
        assert_eq!(layout.hit_test(1540.0, 14.0), None);
        assert_eq!(layout.hit_test(100.0, 40.0), None);
    }
}
