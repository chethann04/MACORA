//! Native Liquid Glass Siri AI Assistant overlay (Ctrl+Alt+A).
//!
//! Sends requests asynchronously on a worker thread via Windows WinHTTP + DPAPI-encrypted
//! API keys so the UI stays 100% responsive and zero Chromium/Electron is ever spawned.

pub mod client;

pub use client::{clear_api_key, has_saved_api_key, load_api_key, save_api_key, send_prompt_blocking};

use macora_config::SiriConfig;
use macora_core::{DisplayMetrics, ThemeTokens};
use macora_windows::dpi::{dip_to_px, px_to_dip};
use std::sync::mpsc;

pub const SIRI_WINDOW_CLASS: &str = "MACORA.SiriOverlay";
const WIN_W_DIP: f32 = 540.0;
const WIN_H_BASE_DIP: f32 = 76.0;
const WIN_H_EXPANDED_DIP: f32 = 248.0;
const PAD_DIP: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiriAction {
    OpenSettings,
    Dismiss,
}

pub struct SiriOverlay {
    cfg: SiriConfig,
    theme: ThemeTokens,
    display: DisplayMetrics,
    query: String,
    response: Option<String>,
    error: Option<String>,
    thinking: bool,
    visible: bool,
    dirty: bool,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
    pending_actions: Vec<SiriAction>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
}

impl SiriOverlay {
    pub fn new(cfg: SiriConfig, theme: ThemeTokens, display: DisplayMetrics) -> Self {
        Self {
            cfg,
            theme,
            display,
            query: String::new(),
            response: None,
            error: None,
            thinking: false,
            visible: false,
            dirty: true,
            rx: None,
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

    pub fn is_thinking(&self) -> bool {
        self.thinking
    }

    pub fn take_actions(&mut self) -> Vec<SiriAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn sync_config(&mut self, cfg: SiriConfig, theme: ThemeTokens, display: DisplayMetrics) {
        self.cfg = cfg;
        self.theme = theme;
        self.display = display;
        self.dirty = true;
    }

    /// Poll worker thread result; returns `true` if UI needs repainting.
    pub fn poll_response(&mut self) -> bool {
        let result = match self.rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(res) => Some(res),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("AI request worker disconnected".to_string()))
                }
            },
            None => None,
        };
        if let Some(res) = result {
            self.rx = None;
            self.thinking = false;
            match res {
                Ok(text) => {
                    self.response = Some(text);
                    self.error = None;
                }
                Err(err) => {
                    self.error = Some(err);
                    self.response = None;
                }
            }
            self.dirty = true;
            #[cfg(windows)]
            self.resize_to_content(None);
            return true;
        }
        false
    }

    pub fn ask(&mut self, prompt: String) {
        let trimmed = prompt.trim().to_string();
        if trimmed.is_empty() || self.thinking {
            return;
        }
        self.query = trimmed.clone();
        self.response = None;
        self.error = None;
        self.thinking = true;
        self.dirty = true;

        let cfg = self.cfg.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let res = send_prompt_blocking(&cfg, &trimmed);
            let _ = tx.send(res);
        });
    }

    fn desired_height_dip(&self) -> f32 {
        if self.response.is_some() || self.error.is_some() || self.thinking {
            WIN_H_EXPANDED_DIP
        } else {
            WIN_H_BASE_DIP
        }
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

        register_window_class(SIRI_WINDOW_CLASS, wnd_proc)?;
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(WIN_H_BASE_DIP, self.display.dpi).max(1);
        let mut spec = WindowSpec::shell_overlay(SIRI_WINDOW_CLASS, "MACORA Siri", 0, 0, w, h);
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
    fn resize_to_content(&mut self, gfx: Option<&macora_windows::graphics::GraphicsContext>) {
        let Some(hwnd) = self.hwnd else { return };
        let w = dip_to_px(WIN_W_DIP, self.display.dpi).max(1);
        let h = dip_to_px(self.desired_height_dip(), self.display.dpi).max(1);
        let x = self.display.origin_x + (self.display.width_px - w) / 2;
        let y = self.display.origin_y + dip_to_px(44.0, self.display.dpi);
        macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        if let (Some(gfx), Some(surf)) = (gfx, self.surface.as_mut()) {
            let _ = surf.resize(gfx, w as u32, h as u32, self.display.dpi);
        }
    }

    #[cfg(windows)]
    pub fn show(&mut self, gfx: &macora_windows::graphics::GraphicsContext, initial_prompt: Option<String>) {
        let Some(hwnd) = self.hwnd else { return };
        self.visible = true;
        self.dirty = true;
        if let Some(p) = initial_prompt {
            self.ask(p);
        }
        self.resize_to_content(Some(gfx));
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
        _lparam: isize,
    ) -> Option<isize> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_ACTIVATE, WM_CHAR, WM_KEYDOWN};
        match msg {
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) == 0 && self.visible {
                    self.pending_actions.push(SiriAction::Dismiss);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                match wparam {
                    0x1B => { // Esc
                        self.pending_actions.push(SiriAction::Dismiss);
                    }
                    0x0D => { // Enter
                        let q = self.query.clone();
                        self.ask(q);
                        self.resize_to_content(Some(gfx));
                        let _ = self.render_if_dirty(gfx);
                    }
                    0x08 => { // Backspace
                        if !self.thinking {
                            self.query.pop();
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_CHAR => {
                if !self.thinking {
                    if let Some(ch) = char::from_u32(wparam as u32) {
                        if !ch.is_control() {
                            self.query.push(ch);
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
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
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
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

        let fmt_in = gfx.create_text_format(self.theme.typography.font_family, 14.5, 500)?;
        let fmt_body = gfx.create_text_format(self.theme.typography.font_family, 12.5, 400)?;
        unsafe {
            let _ = fmt_in.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = fmt_in.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt_in.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt_body.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = fmt_body.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }

        surface.begin_draw(gfx, self.display.dpi)?;
        let dc = &gfx.d2d_context;
        unsafe {
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
            dc.Clear(Some(&clear));

            // Shadow + Liquid Glass surface (zero blur on text/icons!).
            if let Ok(sh) = dc.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(0, 0, 0, 68)), None) {
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: card.left - 4.0, top: card.top, right: card.right + 4.0, bottom: card.bottom + 6.0 },
                        radiusX: radius + 3.0,
                        radiusY: radius + 3.0,
                    },
                    &sh,
                );
            }
            if let Ok(fill) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.popover_surface), None) {
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card, radiusX: radius, radiusY: radius }, &fill);
            }
            // Subtle glowing iridescent rim while thinking, crisp glass border otherwise.
            let rim_col = if self.thinking {
                self.theme.palette.accent.with_alpha(0.92)
            } else {
                self.theme.palette.popover_border
            };
            if let Ok(border) = dc.CreateSolidColorBrush(&to_d2d_color(rim_col), None) {
                dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: card, radiusX: radius, radiusY: radius },
                    &border,
                    if self.thinking { 2.0 } else { 1.0 },
                    None::<&ID2D1StrokeStyle>,
                );
            }

            // Crisp Siri AI orb glyph on left.
            let mut pt = D2D1_ELLIPSE::default().point;
            pt.x = card.left + 28.0;
            pt.y = card.top + 26.0;
            if let Ok(orb) = dc.CreateSolidColorBrush(&to_d2d_color(self.theme.palette.accent), None) {
                dc.FillEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 11.0, radiusY: 11.0 }, &orb);
            }
            if let Ok(orb2) = dc.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(191, 90, 242, 185)), None) {
                pt.x += 2.2;
                pt.y -= 1.8;
                dc.FillEllipse(&D2D1_ELLIPSE { point: pt, radiusX: 6.5, radiusY: 6.5 }, &orb2);
            }

            // Input query text or crisp placeholder.
            let (display_q, q_col) = if self.query.is_empty() {
                (
                    format!("Ask {}… (Enter to send, Esc to close)", self.cfg.provider.display_name()),
                    self.theme.palette.text_secondary,
                )
            } else {
                (self.query.clone(), self.theme.palette.text_primary)
            };
            let q_rect = D2D_RECT_F {
                left: card.left + 50.0,
                top: card.top + 8.0,
                right: card.right - 16.0,
                bottom: card.top + 44.0,
            };
            let q_w: Vec<u16> = display_q.encode_utf16().collect();
            if let Ok(br) = dc.CreateSolidColorBrush(&to_d2d_color(q_col), None) {
                dc.DrawText(&q_w, &fmt_in, &q_rect, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Response / thinking / error area.
            let body_opt = if self.thinking {
                Some(("Thinking…".to_string(), self.theme.palette.text_secondary))
            } else if let Some(ref err) = self.error {
                Some((err.clone(), self.theme.palette.danger))
            } else {
                self.response.as_ref().map(|r| (r.clone(), self.theme.palette.text_primary))
            };
            if let Some((body_text, body_col)) = body_opt {
                let body_rect = D2D_RECT_F {
                    left: card.left + 18.0,
                    top: card.top + 56.0,
                    right: card.right - 18.0,
                    bottom: card.bottom - 14.0,
                };
                let b_w: Vec<u16> = body_text.encode_utf16().collect();
                if let Ok(br) = dc.CreateSolidColorBrush(&to_d2d_color(body_col), None) {
                    dc.DrawText(&b_w, &fmt_body, &body_rect, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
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
impl Drop for SiriOverlay {
    fn drop(&mut self) {
        self.destroy_window();
    }
}
