//! Module J — Native Liquid Glass Spotlight Search overlay (Ctrl+Space).
//!
//! Searches installed Start Menu apps, open windows, MACORA & Windows settings, instant math
//! expressions, and hands off questions directly to Siri AI.

pub mod math;

pub use math::{eval_math, format_number};

use macora_config::SpotlightConfig;
use macora_core::{DisplayMetrics, ThemeTokens, WindowEntry};
use macora_windows::dpi::{dip_to_px, px_to_dip};
use macora_windows::shell_apps::DiscoveredApp;

pub const SPOTLIGHT_WINDOW_CLASS: &str = "MACORA.Spotlight";
const WIN_W_DIP: f32 = 560.0;
const BAR_H_DIP: f32 = 52.0;
const ROW_H_DIP: f32 = 38.0;
const PAD_DIP: f32 = 12.0;
const MAX_RESULTS: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotlightAction {
    Launch { target: String },
    FocusWindow(isize),
    OpenMacoraSettings,
    AskSiri(String),
    CopyText(String),
    Dismiss,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotlightResult {
    pub title: String,
    pub subtitle: String,
    pub badge: &'static str,
    pub action: SpotlightAction,
}

/// Rank and return Spotlight matches cleanly without blocking on disk I/O.
pub fn build_results(
    cfg: &SpotlightConfig,
    query: &str,
    apps: &[DiscoveredApp],
    windows: &[WindowEntry],
) -> Vec<SpotlightResult> {
    let q = query.trim();
    let ql = q.to_ascii_lowercase();
    let mut out = Vec::new();

    if cfg.show_calculator && !q.is_empty() {
        if let Some(val) = eval_math(q) {
            let formatted = format_number(val);
            out.push(SpotlightResult {
                title: formatted.clone(),
                subtitle: format!("{q} = {formatted}  (Enter to dismiss)"),
                badge: "CALC",
                action: SpotlightAction::CopyText(formatted),
            });
        }
    }

    // Open windows.
    for w in windows {
        if q.is_empty()
            || w.title.to_ascii_lowercase().contains(&ql)
            || w.app_name.to_ascii_lowercase().contains(&ql)
        {
            if !q.is_empty() {
                out.push(SpotlightResult {
                    title: if !w.title.is_empty() {
                        w.title.clone()
                    } else {
                        w.app_name.clone()
                    },
                    subtitle: "Switch to open window".to_string(),
                    badge: "WIN",
                    action: SpotlightAction::FocusWindow(w.hwnd),
                });
            }
        }
    }

    // Built-in settings & system tools catalog.
    if cfg.show_settings {
        let catalog = [
            ("MACORA Settings", "Appearance, Liquid Glass, Dock, Siri AI & Performance", SpotlightAction::OpenMacoraSettings),
            ("Display Settings", "Windows resolution, scale & brightness", SpotlightAction::Launch { target: "ms-settings:display".into() }),
            ("Sound Settings", "Output devices & volume mixer", SpotlightAction::Launch { target: "ms-settings:sound".into() }),
            ("Wi-Fi Settings", "Networks & internet connection", SpotlightAction::Launch { target: "ms-settings:network-wifi".into() }),
            ("Bluetooth Settings", "Paired audio & input devices", SpotlightAction::Launch { target: "ms-settings:bluetooth".into() }),
            ("Task Manager", "Processes, CPU, memory & startup", SpotlightAction::Launch { target: "taskmgr.exe".into() }),
            ("File Explorer", "Browse local drives & folders", SpotlightAction::Launch { target: "explorer.exe".into() }),
            ("Terminal", "Windows Terminal", SpotlightAction::Launch { target: "wt.exe".into() }),
        ];
        for (title, sub, action) in catalog {
            if q.is_empty()
                || title.to_ascii_lowercase().contains(&ql)
                || sub.to_ascii_lowercase().contains(&ql)
            {
                out.push(SpotlightResult {
                    title: title.to_string(),
                    subtitle: sub.to_string(),
                    badge: "SYS",
                    action,
                });
            }
        }
    }

    // Discovered Start Menu apps.
    if !q.is_empty() {
        for app in apps {
            if app.name.to_ascii_lowercase().contains(&ql) {
                out.push(SpotlightResult {
                    title: app.name.clone(),
                    subtitle: "Application".to_string(),
                    badge: "APP",
                    action: SpotlightAction::Launch {
                        target: app.target.clone(),
                    },
                });
            }
        }
    }

    out.truncate(MAX_RESULTS);

    if cfg.show_ask_siri && !q.is_empty() {
        out.push(SpotlightResult {
            title: format!("Ask Siri: {q}"),
            subtitle: "Send query to your configured AI provider".to_string(),
            badge: "AI",
            action: SpotlightAction::AskSiri(q.to_string()),
        });
    }

    out
}

pub struct SpotlightOverlay {
    cfg: SpotlightConfig,
    theme: ThemeTokens,
    display: DisplayMetrics,
    query: String,
    results: Vec<SpotlightResult>,
    selected: usize,
    apps: Vec<DiscoveredApp>,
    windows: Vec<WindowEntry>,
    visible: bool,
    dirty: bool,
    pending_actions: Vec<SpotlightAction>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
}

impl SpotlightOverlay {
    pub fn new(cfg: SpotlightConfig, theme: ThemeTokens, display: DisplayMetrics) -> Self {
        let mut s = Self {
            cfg,
            theme,
            display,
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            apps: Vec::new(),
            windows: Vec::new(),
            visible: false,
            dirty: true,
            pending_actions: Vec::new(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
        };
        s.recompute();
        s
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn take_actions(&mut self) -> Vec<SpotlightAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn set_apps(&mut self, apps: Vec<DiscoveredApp>) {
        self.apps = apps;
        self.recompute();
    }

    pub fn sync_state(
        &mut self,
        cfg: SpotlightConfig,
        theme: ThemeTokens,
        display: DisplayMetrics,
        windows: Vec<WindowEntry>,
    ) {
        self.cfg = cfg;
        self.theme = theme;
        self.display = display;
        self.windows = windows;
        self.recompute();
    }

    fn recompute(&mut self) {
        self.results = build_results(&self.cfg, &self.query, &self.apps, &self.windows);
        if self.selected >= self.results.len() {
            self.selected = 0;
        }
        self.dirty = true;
    }

    fn desired_height_dip(&self) -> f32 {
        let rows = self.results.len() as f32;
        PAD_DIP * 2.0 + BAR_H_DIP + if rows > 0.0 { 8.0 + rows * ROW_H_DIP } else { 0.0 }
    }

    #[cfg(windows)]
    pub fn init_window(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        wnd_proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
        user_data: *const core::ffi::c_void,
    ) -> Result<windows::Win32::Foundation::HWND, macora_windows::WinError> {
        use macora_windows::graphics::CompositionSurface;
        use macora_windows::window::{WindowSpec, create_shell_window, register_window_class};

        register_window_class(SPOTLIGHT_WINDOW_CLASS, wnd_proc)?;
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(self.desired_height_dip(), self.display.dpi).max(1);
        let mut spec = WindowSpec::shell_overlay(SPOTLIGHT_WINDOW_CLASS, "MACORA Spotlight", 0, 0, w, h);
        spec.no_activate = false;
        let hwnd = create_shell_window(&spec, user_data)?;
        self.surface = Some(CompositionSurface::new(gfx, hwnd, w as u32, h as u32, self.display.dpi)?);
        self.hwnd = Some(hwnd);
        Ok(hwnd)
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.hwnd
    }

    #[cfg(windows)]
    fn sync_bounds(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        let Some(hwnd) = self.hwnd else { return };
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(self.desired_height_dip(), self.display.dpi).max(1);
        let x = self.display.origin_x + (self.display.width_px - w) / 2;
        let y = self.display.origin_y + (self.display.height_px / 5);
        macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        if let Some(ref mut surf) = self.surface {
            let _ = surf.resize(gfx, w as u32, h as u32, self.display.dpi);
        }
    }

    #[cfg(windows)]
    pub fn show(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        let Some(hwnd) = self.hwnd else { return };
        self.query.clear();
        self.selected = 0;
        self.recompute();
        self.visible = true;
        self.sync_bounds(gfx);
        let _ = self.render_if_dirty(gfx);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_SHOW,
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        }
    }

    #[cfg(windows)]
    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        if let Some(hwnd) = self.hwnd {
            macora_windows::window::hide_window(hwnd);
        }
    }

    #[cfg(windows)]
    pub fn handle_message(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_ACTIVATE, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE,
        };
        match msg {
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) == 0 && self.visible {
                    self.pending_actions.push(SpotlightAction::Dismiss);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                match wparam {
                    0x1B => self.pending_actions.push(SpotlightAction::Dismiss),
                    0x26 => { // Up
                        if self.selected > 0 {
                            self.selected -= 1;
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                    }
                    0x28 => { // Down
                        if self.selected + 1 < self.results.len() {
                            self.selected += 1;
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                    }
                    0x0D => { // Enter
                        if let Some(res) = self.results.get(self.selected).cloned() {
                            self.pending_actions.push(SpotlightAction::Dismiss);
                            self.pending_actions.push(res.action);
                        }
                    }
                    0x08 => { // Backspace
                        self.query.pop();
                        self.recompute();
                        self.sync_bounds(gfx);
                        let _ = self.render_if_dirty(gfx);
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam as u32) {
                    if !ch.is_control() {
                        self.query.push(ch);
                        self.recompute();
                        self.sync_bounds(gfx);
                        let _ = self.render_if_dirty(gfx);
                    }
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                let y_dip = px_to_dip(((lparam >> 16) & 0xFFFF) as i16 as i32, self.display.dpi);
                let list_top = PAD_DIP + BAR_H_DIP + 8.0;
                if y_dip >= list_top {
                    let idx = ((y_dip - list_top) / ROW_H_DIP) as usize;
                    if idx < self.results.len() && idx != self.selected {
                        self.selected = idx;
                        self.dirty = true;
                        let _ = self.render_if_dirty(gfx);
                    }
                }
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let y_dip = px_to_dip(((lparam >> 16) & 0xFFFF) as i16 as i32, self.display.dpi);
                let list_top = PAD_DIP + BAR_H_DIP + 8.0;
                if y_dip >= list_top {
                    let idx = ((y_dip - list_top) / ROW_H_DIP) as usize;
                    if let Some(res) = self.results.get(idx).cloned() {
                        self.pending_actions.push(SpotlightAction::Dismiss);
                        self.pending_actions.push(res.action);
                    }
                }
                Some(0)
            }
            _ => None,
        }
    }

    #[cfg(windows)]
    pub fn render_if_dirty(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
    ) -> Result<bool, macora_windows::WinError> {
        use macora_core::Rgba;
        use macora_windows::graphics::to_d2d_color;
        use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
        use windows::Win32::Graphics::Direct2D::{
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
            D2D1_ROUNDED_RECT, ID2D1StrokeStyle,
        };
        use windows::Win32::Graphics::DirectWrite::{
            DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        };

        if !self.dirty || !self.visible {
            return Ok(false);
        }
        let Some(ref surface) = self.surface else {
            return Ok(false);
        };
        let w = px_to_dip(surface.width_px as i32, self.display.dpi);
        let h = px_to_dip(surface.height_px as i32, self.display.dpi);
        let card = D2D_RECT_F {
            left: PAD_DIP,
            top: PAD_DIP,
            right: w - PAD_DIP,
            bottom: h - PAD_DIP,
        };
        let radius = self.theme.spacing.popover_corner_radius.max(16.0);

        let fmt_q = gfx.create_text_format(self.theme.typography.font_family, 18.0, 400)?;
        let fmt_t = gfx.create_text_format(self.theme.typography.font_family, 13.0, 500)?;
        let fmt_s = gfx.create_text_format(self.theme.typography.font_family, 11.0, 400)?;
        let fmt_b = gfx.create_text_format(self.theme.typography.font_family, 9.5, 600)?;
        unsafe {
            for f in [&fmt_q, &fmt_t, &fmt_s, &fmt_b] {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }
            let _ = fmt_b.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }

        surface.begin_draw(gfx, self.display.dpi)?;
        let dc = &gfx.d2d_context;
        unsafe {
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
            dc.Clear(Some(&clear));

            if let Ok(sh) = dc.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(0, 0, 0, 72)), None) {
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: card.left - 4.0, top: card.top, right: card.right + 4.0, bottom: card.bottom + 7.0 },
                        radiusX: radius + 3.0,
                        radiusY: radius + 3.0,
                    },
                    &sh,
                );
            }
            if let Ok(fill) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.popover_surface), None) {
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card, radiusX: radius, radiusY: radius }, &fill);
            }
            if let Ok(border) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.popover_border), None) {
                dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card, radiusX: radius, radiusY: radius }, &border, 1.0, None::<&ID2D1StrokeStyle>);
            }

            // Crisp magnifying glass vector icon.
            let mut pt = D2D1_ELLIPSE::default().point;
            pt.x = card.left + 26.0;
            pt.y = card.top + 25.0;
            let mut p2 = pt;
            p2.x += 5.0;
            p2.y += 5.0;
            let mut p3 = pt;
            p3.x += 9.5;
            p3.y += 9.5;
            if let Ok(icon_b) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.text_secondary), None) {
                dc.DrawEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 6.5, radiusY: 6.5 }, &icon_b, 1.8, None::<&ID2D1StrokeStyle>);
                dc.DrawLine(p2, p3, &icon_b, 1.8, None::<&ID2D1StrokeStyle>);
            }

            // Search query text.
            let (q_txt, q_col) = if self.query.is_empty() {
                ("Spotlight Search…", self.theme.palette.text_secondary)
            } else {
                (self.query.as_str(), self.theme.palette.text_primary)
            };
            let q_w: Vec<u16> = q_txt.encode_utf16().collect();
            let q_r = D2D_RECT_F {
                left: card.left + 48.0,
                top: card.top,
                right: card.right - 16.0,
                bottom: card.top + BAR_H_DIP,
            };
            if let Ok(br) = dc.CreateSolidColorBrush(&to_d2d_color(q_col), None) {
                dc.DrawText(&q_w, &fmt_q, &q_r, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if !self.results.is_empty() {
                let mut dl = pt;
                dl.x = card.left + 12.0;
                dl.y = card.top + BAR_H_DIP + 0.5;
                let mut dr = dl;
                dr.x = card.right - 12.0;
                if let Ok(sep) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.popover_border), None) {
                    dc.DrawLine(dl, dr, &sep, 1.0, None::<&ID2D1StrokeStyle>);
                }

                for (idx, res) in self.results.iter().enumerate() {
                    let ry = card.top + BAR_H_DIP + 6.0 + idx as f32 * ROW_H_DIP;
                    let row = D2D_RECT_F {
                        left: card.left + 8.0,
                        top: ry,
                        right: card.right - 8.0,
                        bottom: ry + ROW_H_DIP - 2.0,
                    };
                    let sel = idx == self.selected;
                    if sel {
                        if let Ok(ab) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.accent), None) {
                            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0, radiusY: 8.0 }, &ab);
                        }
                    }

                    // Badge pill.
                    let badge_r = D2D_RECT_F {
                        left: row.left + 8.0,
                        top: row.top + 8.0,
                        right: row.left + 48.0,
                        bottom: row.bottom - 8.0,
                    };
                    let badge_bg = if sel {
                        Rgba::from_u8(255, 255, 255, 52)
                    } else {
                        self.theme.palette.hover_fill
                    };
                    if let Ok(bb) = dc.CreateSolidColorBrush(&to_d2d_color(badge_bg), None) {
                        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: badge_r, radiusX: 5.0, radiusY: 5.0 }, &bb);
                    }
                    let bw: Vec<u16> = res.badge.encode_utf16().collect();
                    let fg = if sel { Rgba::from_u8(255, 255, 255, 255) } else { self.theme.palette.text_primary };
                    if let Ok(tb) = dc.CreateSolidColorBrush(&to_d2d_color(fg), None) {
                        dc.DrawText(&bw, &fmt_b, &badge_r, &tb, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        let tr = D2D_RECT_F { left: row.left + 58.0, top: row.top + 2.0, right: row.right - 10.0, bottom: row.top + 20.0 };
                        let tw: Vec<u16> = res.title.encode_utf16().collect();
                        dc.DrawText(&tw, &fmt_t, &tr, &tb, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let sf = if sel { Rgba::from_u8(235, 244, 255, 230) } else { self.theme.palette.text_secondary };
                    if let Ok(sb) = dc.CreateSolidColorBrush(&to_d2d_color(sf), None) {
                        let sr = D2D_RECT_F { left: row.left + 58.0, top: row.top + 18.0, right: row.right - 10.0, bottom: row.bottom - 2.0 };
                        let sw: Vec<u16> = res.subtitle.encode_utf16().collect();
                        dc.DrawText(&sw, &fmt_s, &sr, &sb, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        }
        surface.end_draw_and_present(gfx)?;
        self.dirty = false;
        Ok(true)
    }

    #[cfg(windows)]
    pub fn handle_device_lost(&mut self) {
        self.surface = None;
        self.dirty = true;
    }

    #[cfg(windows)]
    pub fn rebuild_graphics(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        if let Some(hwnd) = self.hwnd {
            let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1) as u32;
            let h = dip_to_px(self.desired_height_dip(), self.display.dpi).max(1) as u32;
            self.surface = macora_windows::graphics::CompositionSurface::new(gfx, hwnd, w, h, self.display.dpi).ok();
            self.dirty = true;
            if self.visible {
                let _ = self.render_if_dirty(gfx);
            }
        }
    }

    #[cfg(windows)]
    pub fn destroy_window(&mut self) {
        self.hide();
        self.surface = None;
        if let Some(hwnd) = self.hwnd.take() {
            macora_windows::window::destroy_window_safe(hwnd);
        }
    }
}

#[cfg(windows)]
impl Drop for SpotlightOverlay {
    fn drop(&mut self) {
        self.destroy_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_calc_settings_and_siri_results() {
        let cfg = SpotlightConfig::default();
        let res = build_results(&cfg, "12 * 8", &[], &[]);
        assert_eq!(res[0].badge, "CALC");
        assert_eq!(res[0].title, "96");
        assert_eq!(res.last().unwrap().badge, "AI");

        let sys = build_results(&cfg, "liquid glass", &[], &[]);
        assert!(sys.iter().any(|r| r.action == SpotlightAction::OpenMacoraSettings));
    }
}
