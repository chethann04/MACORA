//! Native Liquid Glass MACORA Settings Application (Section 6).
//!
//! Zero Electron / zero Chromium — pure Win32 + Direct2D + DirectWrite + DirectComposition.
//! Every toggle, preset, slider, and button modifies live `MacoraConfig`, persists atomically
//! to `%APPDATA%\MACORA\config.toml`, and updates Dock / Menu Bar / Popovers / Siri / Spotlight
//! immediately. API keys are saved encrypted via Windows DPAPI.

use macora_config::{
    BatteryPolicy, DockPosition, GlassPreset, MacoraConfig, ReducedMotionPolicy, SiriProvider,
    ThemeMode,
};
use macora_core::{DisplayMetrics, ThemeTokens};
use macora_windows::dpi::{dip_to_px, px_to_dip};

pub const SETTINGS_WINDOW_CLASS: &str = "MACORA.Settings";
const WIN_W_DIP: f32 = 760.0;
const WIN_H_DIP: f32 = 540.0;
const SIDEBAR_W_DIP: f32 = 196.0;
const HEADER_H_DIP: f32 = 44.0;
const ROW_H_DIP: f32 = 42.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    LiquidGlass,
    Dock,
    MenuBar,
    SiriAi,
    Spotlight,
    Performance,
    About,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 8] = [
        SettingsPage::Appearance,
        SettingsPage::LiquidGlass,
        SettingsPage::Dock,
        SettingsPage::MenuBar,
        SettingsPage::SiriAi,
        SettingsPage::Spotlight,
        SettingsPage::Performance,
        SettingsPage::About,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "Appearance",
            SettingsPage::LiquidGlass => "Liquid Glass",
            SettingsPage::Dock => "Dock",
            SettingsPage::MenuBar => "Menu Bar",
            SettingsPage::SiriAi => "Siri & AI",
            SettingsPage::Spotlight => "Spotlight",
            SettingsPage::Performance => "Performance",
            SettingsPage::About => "About & Safety",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    ConfigChanged(Box<MacoraConfig>),
    RestoreDefaults,
    OpenConfigFolder,
    OpenLogsFolder,
    OpenSiri,
    OpenSpotlight,
    ExitMacora,
    StatusMessage(String),
}

pub struct SettingsWindow {
    page: SettingsPage,
    config: MacoraConfig,
    theme: ThemeTokens,
    display: DisplayMetrics,
    status_note: Option<String>,
    mem_summary: String,
    os_summary: String,
    visible: bool,
    dirty: bool,
    pending_actions: Vec<SettingsAction>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
}

impl SettingsWindow {
    pub fn new(config: MacoraConfig, theme: ThemeTokens, display: DisplayMetrics) -> Self {
        Self {
            page: SettingsPage::LiquidGlass,
            config,
            theme,
            display,
            status_note: None,
            mem_summary: String::new(),
            os_summary: String::new(),
            visible: false,
            dirty: true,
            pending_actions: Vec::new(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn take_actions(&mut self) -> Vec<SettingsAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn sync(&mut self, config: MacoraConfig, theme: ThemeTokens, display: DisplayMetrics, mem: String, os: String) {
        self.config = config;
        self.theme = theme;
        self.display = display;
        self.mem_summary = mem;
        self.os_summary = os;
        self.dirty = true;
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

        register_window_class(SETTINGS_WINDOW_CLASS, wnd_proc)?;
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(WIN_H_DIP, self.display.dpi).max(1);
        let mut spec = WindowSpec::shell_overlay(SETTINGS_WINDOW_CLASS, "MACORA Settings", 0, 0, w, h);
        spec.no_activate = false;
        spec.topmost = false;
        spec.tool_window = false;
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
    pub fn show(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        let Some(hwnd) = self.hwnd else { return };
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(WIN_H_DIP, self.display.dpi).max(1);
        let x = self.display.origin_x + (self.display.width_px - w) / 2;
        let y = self.display.origin_y + (self.display.height_px - h) / 2;
        macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        if let Some(ref mut surf) = self.surface {
            let _ = surf.resize(gfx, w as u32, h as u32, self.display.dpi);
        }
        self.visible = true;
        self.dirty = true;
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

    fn emit_change(&mut self) {
        self.pending_actions
            .push(SettingsAction::ConfigChanged(Box::new(self.config.clone())));
        self.dirty = true;
    }

    #[cfg(windows)]
    pub fn handle_message(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN};
        match msg {
            WM_CLOSE => {
                self.hide();
                Some(0)
            }
            WM_KEYDOWN => {
                if wparam == 0x1B {
                    self.hide();
                    return Some(0);
                }
                None
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam & 0xFFFF) as i16 as i32, self.display.dpi);
                let y = px_to_dip(((lparam >> 16) & 0xFFFF) as i16 as i32, self.display.dpi);

                // Close button (top-left macOS red dot).
                if x >= 14.0 && x <= 32.0 && y >= 12.0 && y <= 30.0 {
                    self.hide();
                    return Some(0);
                }

                // Sidebar navigation.
                if x < SIDEBAR_W_DIP && y >= HEADER_H_DIP + 10.0 {
                    let idx = ((y - (HEADER_H_DIP + 10.0)) / 36.0) as usize;
                    if let Some(&pg) = SettingsPage::ALL.get(idx) {
                        self.page = pg;
                        self.status_note = None;
                        self.dirty = true;
                        let _ = self.render_if_dirty(gfx);
                    }
                    return Some(0);
                }

                // Content row click actions.
                if x >= SIDEBAR_W_DIP + 20.0 && y >= HEADER_H_DIP + 18.0 {
                    let row = ((y - (HEADER_H_DIP + 18.0)) / ROW_H_DIP) as usize;
                    self.handle_row_click(row);
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            _ => None,
        }
    }

    fn handle_row_click(&mut self, row: usize) {
        match self.page {
            SettingsPage::Appearance => match row {
                0 => {
                    self.config.appearance.theme = match self.config.appearance.theme {
                        ThemeMode::Auto => ThemeMode::Dark,
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Auto,
                    };
                    self.emit_change();
                }
                1 => {
                    const ACCENTS: [&str; 6] = [
                        "#0A84FF", "#BF5AF2", "#FF375F", "#FF9F0A", "#30D158", "#8E8E93",
                    ];
                    let cur = ACCENTS
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case(&self.config.appearance.accent_color))
                        .unwrap_or(0);
                    self.config.appearance.accent_color =
                        ACCENTS[(cur + 1) % ACCENTS.len()].to_string();
                    self.emit_change();
                }
                2 => {
                    self.config.appearance.transparency_effects =
                        !self.config.appearance.transparency_effects;
                    self.emit_change();
                }
                _ => {}
            },
            SettingsPage::LiquidGlass => match row {
                0 => {
                    let cur = GlassPreset::ALL
                        .iter()
                        .position(|p| *p == self.config.appearance.glass_preset)
                        .unwrap_or(0);
                    let next = GlassPreset::ALL[(cur + 1) % GlassPreset::ALL.len()];
                    self.config.appearance.glass_preset = next;
                    self.config.appearance.glass_tint_opacity = next.default_opacity();
                    self.config.appearance.corner_radius = next.default_corner_radius();
                    self.emit_change();
                }
                1 => {
                    let cur = self.config.appearance.glass_tint_opacity;
                    self.config.appearance.glass_tint_opacity = if cur >= 0.90 {
                        0.40
                    } else {
                        (cur + 0.12).min(0.96)
                    };
                    self.emit_change();
                }
                2 => {
                    self.config.appearance.glass_specular_rim =
                        !self.config.appearance.glass_specular_rim;
                    self.emit_change();
                }
                3 => {
                    let cur = self.config.appearance.corner_radius;
                    self.config.appearance.corner_radius = if cur >= 28.0 { 12.0 } else { cur + 4.0 };
                    self.emit_change();
                }
                4 => {
                    self.config.appearance.glass_system_backdrop =
                        !self.config.appearance.glass_system_backdrop;
                    self.config.menu_bar.use_system_backdrop =
                        self.config.appearance.glass_system_backdrop;
                    self.emit_change();
                }
                _ => {}
            },
            SettingsPage::Dock => match row {
                0 => {
                    self.config.dock.position = match self.config.dock.position {
                        DockPosition::Bottom => DockPosition::Left,
                        DockPosition::Left => DockPosition::Right,
                        DockPosition::Right => DockPosition::Bottom,
                    };
                    self.emit_change();
                }
                1 => {
                    let sz = self.config.dock.icon_size;
                    self.config.dock.icon_size = if sz >= 64.0 { 36.0 } else { sz + 4.0 };
                    self.emit_change();
                }
                2 => {
                    self.config.dock.magnification_enabled = !self.config.dock.magnification_enabled;
                    self.emit_change();
                }
                3 => {
                    let m = self.config.dock.max_magnification;
                    self.config.dock.max_magnification = if m >= 1.9 { 1.2 } else { m + 0.15 };
                    self.emit_change();
                }
                4 => {
                    self.config.dock.auto_hide = !self.config.dock.auto_hide;
                    self.emit_change();
                }
                5 => {
                    self.config.dock.show_control_center = !self.config.dock.show_control_center;
                    self.emit_change();
                }
                6 => {
                    self.config.dock.show_notifications = !self.config.dock.show_notifications;
                    self.emit_change();
                }
                _ => {}
            },
            SettingsPage::MenuBar => match row {
                0 => {
                    self.config.menu_bar.enabled = !self.config.menu_bar.enabled;
                    self.config.modules.menu_bar = self.config.menu_bar.enabled;
                    self.emit_change();
                }
                1 => {
                    self.config.menu_bar.use_24h_clock = !self.config.menu_bar.use_24h_clock;
                    self.emit_change();
                }
                2 => {
                    self.config.menu_bar.show_date = !self.config.menu_bar.show_date;
                    self.emit_change();
                }
                3 => {
                    self.config.menu_bar.show_seconds = !self.config.menu_bar.show_seconds;
                    self.emit_change();
                }
                4 => {
                    self.config.menu_bar.show_battery = !self.config.menu_bar.show_battery;
                    self.emit_change();
                }
                5 => {
                    self.config.menu_bar.show_volume = !self.config.menu_bar.show_volume;
                    self.emit_change();
                }
                6 => {
                    self.config.menu_bar.reserve_screen_space =
                        !self.config.menu_bar.reserve_screen_space;
                    self.emit_change();
                }
                _ => {}
            },
            SettingsPage::SiriAi => match row {
                0 => {
                    let cur = SiriProvider::ALL
                        .iter()
                        .position(|p| *p == self.config.siri.provider)
                        .unwrap_or(0);
                    let next = SiriProvider::ALL[(cur + 1) % SiriProvider::ALL.len()];
                    self.config.siri.provider = next;
                    self.config.siri.model = next.default_model().to_string();
                    self.emit_change();
                }
                1 => {
                    #[cfg(windows)]
                    if let Some(key) = read_clipboard_text(self.hwnd) {
                        match macora_siri::save_api_key(&key) {
                            Ok(()) => {
                                self.status_note =
                                    Some("API key encrypted & saved via Windows DPAPI.".to_string());
                            }
                            Err(err) => {
                                self.status_note = Some(format!("Failed to save key: {err}"));
                            }
                        }
                        self.dirty = true;
                    } else {
                        self.status_note =
                            Some("Copy your API key to clipboard first, then click this row.".to_string());
                        self.dirty = true;
                    }
                }
                2 => {
                    macora_siri::clear_api_key();
                    self.status_note = Some("Saved API key removed.".to_string());
                    self.dirty = true;
                }
                3 => {
                    self.pending_actions.push(SettingsAction::OpenSiri);
                }
                _ => {}
            },
            SettingsPage::Spotlight => match row {
                0 => {
                    self.config.spotlight.enabled = !self.config.spotlight.enabled;
                    self.emit_change();
                }
                1 => {
                    self.config.spotlight.show_calculator = !self.config.spotlight.show_calculator;
                    self.emit_change();
                }
                2 => {
                    self.config.spotlight.show_ask_siri = !self.config.spotlight.show_ask_siri;
                    self.emit_change();
                }
                3 => {
                    self.pending_actions.push(SettingsAction::OpenSpotlight);
                }
                _ => {}
            },
            SettingsPage::Performance => match row {
                0 => {
                    self.config.performance.reduced_motion =
                        match self.config.performance.reduced_motion {
                            ReducedMotionPolicy::Auto => ReducedMotionPolicy::On,
                            ReducedMotionPolicy::On => ReducedMotionPolicy::Off,
                            ReducedMotionPolicy::Off => ReducedMotionPolicy::Auto,
                        };
                    self.emit_change();
                }
                1 => {
                    self.config.performance.battery_friendly =
                        match self.config.performance.battery_friendly {
                            BatteryPolicy::Auto => BatteryPolicy::On,
                            BatteryPolicy::On => BatteryPolicy::Off,
                            BatteryPolicy::Off => BatteryPolicy::Auto,
                        };
                    self.emit_change();
                }
                2 => {
                    self.config.performance.suspend_on_fullscreen =
                        !self.config.performance.suspend_on_fullscreen;
                    self.emit_change();
                }
                3 => {
                    self.config.performance.target_fps_cap =
                        match self.config.performance.target_fps_cap {
                            30 => 60,
                            60 => 120,
                            _ => 30,
                        };
                    self.emit_change();
                }
                _ => {}
            },
            SettingsPage::About => match row {
                2 => self.pending_actions.push(SettingsAction::OpenConfigFolder),
                3 => self.pending_actions.push(SettingsAction::OpenLogsFolder),
                4 => {
                    self.pending_actions.push(SettingsAction::RestoreDefaults);
                    self.status_note = Some("Restored default settings.".to_string());
                    self.dirty = true;
                }
                5 => self.pending_actions.push(SettingsAction::ExitMacora),
                _ => {}
            },
        }
    }

    fn rows_for_page(&self) -> Vec<(String, String)> {
        let onoff = |b: bool| if b { "On".to_string() } else { "Off".to_string() };
        match self.page {
            SettingsPage::Appearance => vec![
                ("Theme Mode (click to cycle)".into(), format!("{:?}", self.config.appearance.theme)),
                ("Accent Color (click to cycle)".into(), self.config.appearance.accent_color.clone()),
                ("Transparency Effects".into(), onoff(self.config.appearance.transparency_effects)),
            ],
            SettingsPage::LiquidGlass => vec![
                ("Glass Preset (click to cycle)".into(), self.config.appearance.glass_preset.display_name().into()),
                ("Glass Opacity (click to step)".into(), format!("{:.0}%", self.config.appearance.glass_tint_opacity * 100.0)),
                ("Specular Top Rim".into(), onoff(self.config.appearance.glass_specular_rim)),
                ("Corner Radius (click to step)".into(), format!("{:.0} DIP", self.config.appearance.corner_radius)),
                ("Windows Acrylic Backdrop".into(), onoff(self.config.appearance.glass_system_backdrop)),
            ],
            SettingsPage::Dock => vec![
                ("Position (click to cycle)".into(), format!("{:?}", self.config.dock.position)),
                ("Icon Size (click to step)".into(), format!("{:.0} DIP", self.config.dock.icon_size)),
                ("Hover Magnification".into(), onoff(self.config.dock.magnification_enabled)),
                ("Max Magnification (click to step)".into(), format!("{:.2}x", self.config.dock.max_magnification)),
                ("Auto-Hide Dock".into(), onoff(self.config.dock.auto_hide)),
                ("Control Center in Dock".into(), onoff(self.config.dock.show_control_center)),
                ("Notifications in Dock".into(), onoff(self.config.dock.show_notifications)),
            ],
            SettingsPage::MenuBar => vec![
                ("Show Top Menu Bar".into(), onoff(self.config.menu_bar.enabled)),
                ("24-Hour Clock".into(), onoff(self.config.menu_bar.use_24h_clock)),
                ("Show Date".into(), onoff(self.config.menu_bar.show_date)),
                ("Show Seconds".into(), onoff(self.config.menu_bar.show_seconds)),
                ("Show Battery".into(), onoff(self.config.menu_bar.show_battery)),
                ("Show Volume".into(), onoff(self.config.menu_bar.show_volume)),
                ("Reserve Top Space (AppBar)".into(), onoff(self.config.menu_bar.reserve_screen_space)),
            ],
            SettingsPage::SiriAi => {
                let key_status = if !self.config.siri.provider.requires_api_key() {
                    "Not required (Local)".to_string()
                } else if macora_siri::has_saved_api_key() {
                    "Saved (DPAPI Encrypted)".to_string()
                } else {
                    "Not Set".to_string()
                };
                vec![
                    ("AI Provider (click to cycle)".into(), format!("{} ({})", self.config.siri.provider.display_name(), self.config.siri.model)),
                    ("Paste & Save API Key from Clipboard".into(), key_status),
                    ("Clear Saved API Key".into(), "Remove".into()),
                    ("Open Siri AI Overlay (Ctrl+Alt+A)".into(), "Launch →".into()),
                ]
            }
            SettingsPage::Spotlight => vec![
                ("Enable Spotlight (Ctrl+Space)".into(), onoff(self.config.spotlight.enabled)),
                ("Instant Calculator".into(), onoff(self.config.spotlight.show_calculator)),
                ("Ask Siri Fallback".into(), onoff(self.config.spotlight.show_ask_siri)),
                ("Open Spotlight Now".into(), "Launch →".into()),
            ],
            SettingsPage::Performance => vec![
                ("Reduced Motion".into(), format!("{:?}", self.config.performance.reduced_motion)),
                ("Battery-Friendly Mode".into(), format!("{:?}", self.config.performance.battery_friendly)),
                ("Auto-Hide in Fullscreen".into(), onoff(self.config.performance.suspend_on_fullscreen)),
                ("Animation FPS Cap".into(), format!("{} Hz", self.config.performance.target_fps_cap)),
            ],
            SettingsPage::About => vec![
                ("MACORA Desktop Core".into(), format!("v{} (MIT OR Apache-2.0)", env!("CARGO_PKG_VERSION"))),
                ("Runtime / OS".into(), if self.mem_summary.is_empty() { self.os_summary.clone() } else { self.mem_summary.clone() }),
                ("Open Config Folder".into(), "Open →".into()),
                ("Open Logs Folder".into(), "Open →".into()),
                ("Restore Default Settings".into(), "Reset".into()),
                ("Safe Exit MACORA".into(), "Quit".into()),
            ],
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
            DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        };

        if !self.dirty || !self.visible {
            return Ok(false);
        }
        let rows = self.rows_for_page();
        let Some(ref surface) = self.surface else {
            return Ok(false);
        };
        let w = px_to_dip(surface.width_px as i32, self.display.dpi);
        let h = px_to_dip(surface.height_px as i32, self.display.dpi);

        let fmt_title = gfx.create_text_format(self.theme.typography.font_family, 15.0, 600)?;
        let fmt_row = gfx.create_text_format(self.theme.typography.font_family, 12.5, 500)?;
        let fmt_val = gfx.create_text_format(self.theme.typography.font_family, 12.0, 500)?;
        unsafe {
            for f in [&fmt_title, &fmt_row, &fmt_val] {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }
            let _ = fmt_val.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
        }

        surface.begin_draw(gfx, self.display.dpi)?;
        let dc = &gfx.d2d_context;
        unsafe {
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let bg = if self.theme.palette.is_dark {
                Rgba::from_u8(28, 30, 36, 246)
            } else {
                Rgba::from_u8(244, 246, 250, 248)
            };
            let sidebar_bg = if self.theme.palette.is_dark {
                Rgba::from_u8(20, 22, 28, 250)
            } else {
                Rgba::from_u8(232, 236, 244, 250)
            };
            let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
            dc.Clear(Some(&clear));

            let full = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            if let Ok(bg_b) = dc.CreateSolidColorBrush(&to_d2d_color(bg), None) {
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: full, radiusX: 14.0, radiusY: 14.0 }, &bg_b);
            }
            if let Ok(sb_b) = dc.CreateSolidColorBrush(&to_d2d_color(sidebar_bg), None) {
                dc.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: SIDEBAR_W_DIP, bottom: h }, &sb_b);
            }
            // macOS traffic-light close dot.
            let mut dot_pt = D2D1_ELLIPSE::default().point;
            dot_pt.x = 22.0;
            dot_pt.y = 22.0;
            if let Ok(red) = dc.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(255, 95, 87, 255)), None) {
                dc.FillEllipse(&D2D1_ELLIPSE { point: dot_pt, radiusX: 6.2, radiusY: 6.2 }, &red);
            }
            if let Ok(br_border) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.popover_border), None) {
                dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 0.5, top: 0.5, right: w - 0.5, bottom: h - 0.5 }, radiusX: 14.0, radiusY: 14.0 },
                    &br_border,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );
            }

            let fg_b = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.text_primary), None).ok();
            let sub_b = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.text_secondary), None).ok();
            let acc_b = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.accent), None).ok();
            let card_b = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.hover_fill), None).ok();
            let white_b = dc.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(255, 255, 255, 255)), None).ok();

            // Sidebar entries.
            for (idx, pg) in SettingsPage::ALL.iter().enumerate() {
                let ry = HEADER_H_DIP + 10.0 + idx as f32 * 36.0;
                let r = D2D_RECT_F { left: 10.0, top: ry, right: SIDEBAR_W_DIP - 10.0, bottom: ry + 30.0 };
                let active = *pg == self.page;
                if active {
                    if let Some(ref ab) = acc_b {
                        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 7.0, radiusY: 7.0 }, ab);
                    }
                }
                let txt_w: Vec<u16> = pg.title().encode_utf16().collect();
                let tr = D2D_RECT_F { left: r.left + 12.0, top: r.top, right: r.right - 8.0, bottom: r.bottom };
                let brush = if active { white_b.as_ref() } else { fg_b.as_ref() };
                if let Some(b) = brush {
                    dc.DrawText(&txt_w, &fmt_row, &tr, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Header title.
            if let Some(ref b) = fg_b {
                let title_w: Vec<u16> = self.page.title().encode_utf16().collect();
                let hdr_r = D2D_RECT_F { left: SIDEBAR_W_DIP + 22.0, top: 8.0, right: w - 20.0, bottom: HEADER_H_DIP };
                dc.DrawText(&title_w, &fmt_title, &hdr_r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Content rows.
            for (idx, (label, value)) in rows.iter().enumerate() {
                let ry = HEADER_H_DIP + 18.0 + idx as f32 * ROW_H_DIP;
                let row_r = D2D_RECT_F { left: SIDEBAR_W_DIP + 20.0, top: ry, right: w - 20.0, bottom: ry + ROW_H_DIP - 6.0 };
                if let Some(ref cb) = card_b {
                    dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row_r, radiusX: 8.0, radiusY: 8.0 }, cb);
                }
                if let Some(ref b) = fg_b {
                    let lw: Vec<u16> = label.encode_utf16().collect();
                    let lr = D2D_RECT_F { left: row_r.left + 14.0, top: row_r.top, right: row_r.right - 180.0, bottom: row_r.bottom };
                    dc.DrawText(&lw, &fmt_row, &lr, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                if let Some(ref sb) = sub_b {
                    let vw: Vec<u16> = value.encode_utf16().collect();
                    let vr = D2D_RECT_F { left: row_r.right - 220.0, top: row_r.top, right: row_r.right - 14.0, bottom: row_r.bottom };
                    dc.DrawText(&vw, &fmt_val, &vr, sb, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            if let (Some(note), Some(ab)) = (self.status_note.as_ref(), acc_b.as_ref()) {
                let nw: Vec<u16> = note.encode_utf16().collect();
                let nr = D2D_RECT_F { left: SIDEBAR_W_DIP + 22.0, top: h - 38.0, right: w - 22.0, bottom: h - 10.0 };
                dc.DrawText(&nw, &fmt_val, &nr, ab, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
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
            let h = dip_to_px(WIN_H_DIP, self.display.dpi).max(1) as u32;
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
impl Drop for SettingsWindow {
    fn drop(&mut self) {
        self.destroy_window();
    }
}

#[cfg(windows)]
fn read_clipboard_text(hwnd: Option<windows::Win32::Foundation::HWND>) -> Option<String> {
    // Minimal safe clipboard reader via Win32 user32/kernel32 FFI.
    use core::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(hmem: *mut c_void) -> *const u16;
        fn GlobalUnlock(hmem: *mut c_void) -> i32;
    }
    const CF_UNICODETEXT: u32 = 13;
    let owner = hwnd.map(|h| h.0).unwrap_or(core::ptr::null_mut());
    unsafe {
        if OpenClipboard(owner) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if !handle.is_null() {
            let ptr = GlobalLock(handle);
            let out = if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                let slice = core::slice::from_raw_parts(ptr, len);
                let s = String::from_utf16_lossy(slice).trim().to_string();
                let _ = GlobalUnlock(handle);
                (!s.is_empty()).then_some(s)
            } else {
                None
            };
            out
        } else {
            None
        };
        let _ = CloseClipboard();
        result
    }
}
