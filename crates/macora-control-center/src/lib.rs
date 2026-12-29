//! Module F — Native Liquid Glass Control Center & Compact Volume Popover.
//!
//! All controls map directly to real Windows APIs (WASAPI audio, WMI display brightness,
//! Native Wi-Fi status, Bluetooth radio/device status, Power status, Theme/Motion config,
//! and `LockWorkStation`). Auto-dismisses cleanly on click-outside (`WA_INACTIVE`) or `Esc`.

pub mod layout;
#[cfg(windows)]
mod render;

pub use layout::{
    CC_SHADOW_PAD_DIP, CC_WIN_HEIGHT_DIP, CC_WIN_WIDTH_DIP, ControlCenterAction,
    ControlCenterHit, ControlCenterLayout, RectF, VP_SHADOW_PAD_DIP, VP_WIN_HEIGHT_DIP,
    VP_WIN_WIDTH_DIP, VolumePopoverHit, VolumePopoverLayout, clamp_popover_origin,
    compute_control_center_layout, compute_volume_popover_layout, slider_value_from_x,
};

use macora_core::{
    AudioSnapshot, BluetoothSnapshot, BrightnessSnapshot, DisplayMetrics, NetworkSnapshot,
    PowerSnapshot, ThemeTokens,
};
use macora_windows::dpi::{dip_to_px, px_to_dip};

pub const CONTROL_CENTER_CLASS: &str = "MACORA.ControlCenter";
pub const VOLUME_POPOVER_CLASS: &str = "MACORA.VolumePopover";

#[cfg(windows)]
const WM_MOUSELEAVE: u32 = 0x02A3;
#[cfg(windows)]
const VK_ESCAPE_CODE: usize = 0x1B;

/// Floating macOS-inspired Control Center panel.
pub struct ControlCenter {
    theme: ThemeTokens,
    display: DisplayMetrics,
    network: NetworkSnapshot,
    bluetooth: BluetoothSnapshot,
    power: PowerSnapshot,
    audio: AudioSnapshot,
    brightness: BrightnessSnapshot,
    reduced_motion: bool,
    layout: ControlCenterLayout,
    hovered: Option<ControlCenterHit>,
    dragging: Option<ControlCenterHit>,
    visible: bool,
    tracking_leave: bool,
    dirty: bool,
    pending_actions: Vec<ControlCenterAction>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
    #[cfg(windows)]
    renderer: Option<render::PopoverRenderer>,
}

impl ControlCenter {
    pub fn new(theme: ThemeTokens, display: DisplayMetrics) -> Self {
        Self {
            theme,
            display,
            network: NetworkSnapshot::default(),
            bluetooth: BluetoothSnapshot::default(),
            power: PowerSnapshot::default(),
            audio: AudioSnapshot::default(),
            brightness: BrightnessSnapshot::default(),
            reduced_motion: false,
            layout: compute_control_center_layout(),
            hovered: None,
            dragging: None,
            visible: false,
            tracking_leave: false,
            dirty: true,
            pending_actions: Vec::new(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
            #[cfg(windows)]
            renderer: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn take_actions(&mut self) -> Vec<ControlCenterAction> {
        std::mem::take(&mut self.pending_actions)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_state(
        &mut self,
        theme: ThemeTokens,
        display: DisplayMetrics,
        network: NetworkSnapshot,
        bluetooth: BluetoothSnapshot,
        power: PowerSnapshot,
        audio: AudioSnapshot,
        brightness: BrightnessSnapshot,
        reduced_motion: bool,
    ) {
        self.theme = theme;
        self.display = display;
        self.network = network;
        self.bluetooth = bluetooth;
        self.power = power;
        self.audio = audio;
        self.brightness = brightness;
        self.reduced_motion = reduced_motion;
        self.dirty = true;
    }

    pub fn set_audio(&mut self, audio: AudioSnapshot) {
        self.audio = audio;
        self.dirty = true;
    }

    pub fn set_brightness(&mut self, brightness: BrightnessSnapshot) {
        self.brightness = brightness;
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

        register_window_class(CONTROL_CENTER_CLASS, wnd_proc)?;
        let w = dip_to_px(CC_WIN_WIDTH_DIP, self.display.dpi).max(1);
        let h = dip_to_px(CC_WIN_HEIGHT_DIP, self.display.dpi).max(1);
        let mut spec = WindowSpec::shell_overlay(CONTROL_CENTER_CLASS, "MACORA Control Center", 0, 0, w, h);
        // Allow WA_INACTIVE click-outside dismissal while keeping out of Alt+Tab/taskbar.
        spec.no_activate = false;
        let hwnd = create_shell_window(&spec, user_data)?;
        self.surface = Some(CompositionSurface::new(gfx, hwnd, w as u32, h as u32, self.display.dpi)?);
        self.renderer = Some(render::PopoverRenderer::new(gfx, &self.theme)?);
        self.hwnd = Some(hwnd);
        Ok(hwnd)
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.hwnd
    }

    #[cfg(windows)]
    pub fn show_at(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        anchor_right_px: i32,
        anchor_bottom_px: i32,
    ) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let w = dip_to_px(CC_WIN_WIDTH_DIP, self.display.dpi).max(1);
        let h = dip_to_px(CC_WIN_HEIGHT_DIP, self.display.dpi).max(1);
        let pad_px = dip_to_px(CC_SHADOW_PAD_DIP, self.display.dpi);
        let (x, y) = clamp_popover_origin(
            anchor_right_px,
            anchor_bottom_px,
            w,
            h,
            self.display.origin_x,
            self.display.origin_y,
            self.display.origin_x + self.display.width_px,
            self.display.origin_y + self.display.height_px,
            pad_px,
        );
        macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        if let Some(ref mut surf) = self.surface {
            let _ = surf.resize(gfx, w as u32, h as u32, self.display.dpi);
        }
        self.visible = true;
        self.hovered = None;
        self.dragging = None;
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
        self.hovered = None;
        self.dragging = None;
        self.tracking_leave = false;
        if let Some(hwnd) = self.hwnd {
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            macora_windows::window::hide_window(hwnd);
        }
    }

    #[cfg(windows)]
    pub fn render_if_dirty(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
    ) -> Result<bool, macora_windows::WinError> {
        if !self.dirty || !self.visible {
            return Ok(false);
        }
        let (Some(surface), Some(renderer)) = (self.surface.as_ref(), self.renderer.as_mut()) else {
            return Ok(false);
        };
        renderer.render_control_center(
            gfx,
            surface,
            self.display.dpi,
            &self.theme,
            &self.layout,
            self.hovered,
            &self.network,
            self.bluetooth,
            self.power,
            self.audio,
            self.brightness,
            self.reduced_motion,
        )?;
        self.dirty = false;
        Ok(true)
    }

    #[cfg(windows)]
    pub fn handle_message(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        };
        let hwnd = self.hwnd?;
        let pt_dip = |lp: isize| {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            (px_to_dip(x, self.display.dpi), px_to_dip(y, self.display.dpi))
        };

        match msg {
            WM_ACTIVATE => {
                // WA_INACTIVE == 0: auto-dismiss when clicking anywhere outside the panel.
                if (wparam & 0xFFFF) == 0 && self.visible {
                    self.pending_actions.push(ControlCenterAction::Dismiss);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                if wparam == VK_ESCAPE_CODE {
                    self.pending_actions.push(ControlCenterAction::Dismiss);
                    return Some(0);
                }
                None
            }
            WM_MOUSEMOVE => {
                if !self.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        if TrackMouseEvent(&mut tme).is_ok() {
                            self.tracking_leave = true;
                        }
                    }
                }
                let (x, y) = pt_dip(lparam);
                if let Some(drag) = self.dragging {
                    match drag {
                        ControlCenterHit::BrightnessSlider => {
                            let val = (slider_value_from_x(self.layout.brightness_track, x) * 100.0)
                                .round() as u8;
                            if val != self.brightness.level_percent {
                                self.brightness.level_percent = val;
                                self.pending_actions.push(ControlCenterAction::SetBrightness(val));
                                self.dirty = true;
                            }
                        }
                        ControlCenterHit::VolumeSlider => {
                            let val = slider_value_from_x(self.layout.volume_track, x);
                            self.audio.volume_scalar = val;
                            self.audio.muted = false;
                            self.pending_actions.push(ControlCenterAction::SetVolume(val));
                            self.dirty = true;
                        }
                        _ => {}
                    }
                    let _ = self.render_if_dirty(gfx);
                    return Some(0);
                }
                let hit = layout::hit_test_control_center(&self.layout, x, y, self.brightness.available);
                if hit != self.hovered {
                    self.hovered = hit;
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                if self.dragging.is_none() && self.hovered.take().is_some() {
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as i16;
                let dir = if delta > 0 { 1.0f32 } else if delta < 0 { -1.0 } else { 0.0 };
                if dir == 0.0 {
                    return Some(0);
                }
                match self.hovered {
                    Some(ControlCenterHit::VolumeSlider | ControlCenterHit::VolumeMuteBtn) => {
                        let next = (self.audio.volume_scalar + dir * 0.04).clamp(0.0, 1.0);
                        self.audio.volume_scalar = next;
                        self.audio.muted = false;
                        self.pending_actions.push(ControlCenterAction::SetVolume(next));
                        self.dirty = true;
                        let _ = self.render_if_dirty(gfx);
                        return Some(0);
                    }
                    Some(ControlCenterHit::BrightnessSlider) if self.brightness.available => {
                        let next = (self.brightness.level_percent as f32 + dir * 5.0).round().clamp(0.0, 100.0) as u8;
                        self.brightness.level_percent = next;
                        self.pending_actions.push(ControlCenterAction::SetBrightness(next));
                        self.dirty = true;
                        let _ = self.render_if_dirty(gfx);
                        return Some(0);
                    }
                    _ => {}
                }
                None
            }
            WM_LBUTTONDOWN => {
                let (x, y) = pt_dip(lparam);
                if let Some(hit) = layout::hit_test_control_center(&self.layout, x, y, self.brightness.available) {
                    match hit {
                        ControlCenterHit::BrightnessSlider => {
                            self.dragging = Some(hit);
                            unsafe { let _ = SetCapture(hwnd); }
                            let val = (slider_value_from_x(self.layout.brightness_track, x) * 100.0)
                                .round() as u8;
                            self.brightness.level_percent = val;
                            self.pending_actions.push(ControlCenterAction::SetBrightness(val));
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                        ControlCenterHit::VolumeSlider => {
                            self.dragging = Some(hit);
                            unsafe { let _ = SetCapture(hwnd); }
                            let val = slider_value_from_x(self.layout.volume_track, x);
                            self.audio.volume_scalar = val;
                            self.audio.muted = false;
                            self.pending_actions.push(ControlCenterAction::SetVolume(val));
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                        ControlCenterHit::VolumeMuteBtn => {
                            self.pending_actions.push(ControlCenterAction::ToggleMute);
                        }
                        ControlCenterHit::ThemeTile => {
                            self.pending_actions.push(ControlCenterAction::ToggleTheme);
                        }
                        ControlCenterHit::MotionBtn => {
                            self.pending_actions.push(ControlCenterAction::ToggleReducedMotion);
                        }
                        ControlCenterHit::WifiRow => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:network-wifi".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                        ControlCenterHit::BluetoothRow => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:bluetooth".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                        ControlCenterHit::BatteryTile => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:powersleep".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                        ControlCenterHit::BrightnessSettingsBtn => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:display".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                        ControlCenterHit::LockBtn => {
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                            self.pending_actions.push(ControlCenterAction::LockScreen);
                        }
                        ControlCenterHit::SettingsBtn => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                    }
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.dragging.take().is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                Some(0)
            }
            _ => None,
        }
    }

    #[cfg(windows)]
    pub fn handle_device_lost(&mut self) {
        self.surface = None;
        self.renderer = None;
        self.dirty = true;
    }

    #[cfg(windows)]
    pub fn rebuild_graphics(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        if let Some(hwnd) = self.hwnd {
            let w = dip_to_px(CC_WIN_WIDTH_DIP, self.display.dpi).max(1) as u32;
            let h = dip_to_px(CC_WIN_HEIGHT_DIP, self.display.dpi).max(1) as u32;
            self.surface = macora_windows::graphics::CompositionSurface::new(gfx, hwnd, w, h, self.display.dpi).ok();
            self.renderer = render::PopoverRenderer::new(gfx, &self.theme).ok();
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
        self.renderer = None;
        if let Some(hwnd) = self.hwnd.take() {
            macora_windows::window::destroy_window_safe(hwnd);
        }
    }
}

#[cfg(windows)]
impl Drop for ControlCenter {
    fn drop(&mut self) {
        self.destroy_window();
    }
}

/// Sleek compact Volume slider popover anchored directly under the Menu Bar Volume icon.
pub struct VolumePopover {
    theme: ThemeTokens,
    display: DisplayMetrics,
    audio: AudioSnapshot,
    layout: VolumePopoverLayout,
    hovered: Option<VolumePopoverHit>,
    dragging: bool,
    visible: bool,
    tracking_leave: bool,
    dirty: bool,
    pending_actions: Vec<ControlCenterAction>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
    #[cfg(windows)]
    renderer: Option<render::PopoverRenderer>,
}

impl VolumePopover {
    pub fn new(theme: ThemeTokens, display: DisplayMetrics) -> Self {
        Self {
            theme,
            display,
            audio: AudioSnapshot::default(),
            layout: compute_volume_popover_layout(),
            hovered: None,
            dragging: false,
            visible: false,
            tracking_leave: false,
            dirty: true,
            pending_actions: Vec::new(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
            #[cfg(windows)]
            renderer: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn take_actions(&mut self) -> Vec<ControlCenterAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn sync_state(&mut self, theme: ThemeTokens, display: DisplayMetrics, audio: AudioSnapshot) {
        self.theme = theme;
        self.display = display;
        self.audio = audio;
        self.dirty = true;
    }

    pub fn set_audio(&mut self, audio: AudioSnapshot) {
        self.audio = audio;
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

        register_window_class(VOLUME_POPOVER_CLASS, wnd_proc)?;
        let w = dip_to_px(VP_WIN_WIDTH_DIP, self.display.dpi).max(1);
        let h = dip_to_px(VP_WIN_HEIGHT_DIP, self.display.dpi).max(1);
        let mut spec = WindowSpec::shell_overlay(VOLUME_POPOVER_CLASS, "MACORA Volume", 0, 0, w, h);
        spec.no_activate = false;
        let hwnd = create_shell_window(&spec, user_data)?;
        self.surface = Some(CompositionSurface::new(gfx, hwnd, w as u32, h as u32, self.display.dpi)?);
        self.renderer = Some(render::PopoverRenderer::new(gfx, &self.theme)?);
        self.hwnd = Some(hwnd);
        Ok(hwnd)
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.hwnd
    }

    #[cfg(windows)]
    pub fn show_at(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        anchor_right_px: i32,
        anchor_bottom_px: i32,
    ) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let w = dip_to_px(VP_WIN_WIDTH_DIP, self.display.dpi).max(1);
        let h = dip_to_px(VP_WIN_HEIGHT_DIP, self.display.dpi).max(1);
        let pad_px = dip_to_px(VP_SHADOW_PAD_DIP, self.display.dpi);
        let (x, y) = clamp_popover_origin(
            anchor_right_px,
            anchor_bottom_px,
            w,
            h,
            self.display.origin_x,
            self.display.origin_y,
            self.display.origin_x + self.display.width_px,
            self.display.origin_y + self.display.height_px,
            pad_px,
        );
        macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        if let Some(ref mut surf) = self.surface {
            let _ = surf.resize(gfx, w as u32, h as u32, self.display.dpi);
        }
        self.visible = true;
        self.hovered = None;
        self.dragging = false;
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
        self.hovered = None;
        self.dragging = false;
        self.tracking_leave = false;
        if let Some(hwnd) = self.hwnd {
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            macora_windows::window::hide_window(hwnd);
        }
    }

    #[cfg(windows)]
    pub fn render_if_dirty(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
    ) -> Result<bool, macora_windows::WinError> {
        if !self.dirty || !self.visible {
            return Ok(false);
        }
        let (Some(surface), Some(renderer)) = (self.surface.as_ref(), self.renderer.as_mut()) else {
            return Ok(false);
        };
        renderer.render_volume_popover(
            gfx,
            surface,
            self.display.dpi,
            &self.theme,
            &self.layout,
            self.hovered,
            self.audio,
        )?;
        self.dirty = false;
        Ok(true)
    }

    #[cfg(windows)]
    pub fn handle_message(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        };
        let hwnd = self.hwnd?;
        let pt_dip = |lp: isize| {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            (px_to_dip(x, self.display.dpi), px_to_dip(y, self.display.dpi))
        };

        match msg {
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) == 0 && self.visible {
                    self.pending_actions.push(ControlCenterAction::Dismiss);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                if wparam == VK_ESCAPE_CODE {
                    self.pending_actions.push(ControlCenterAction::Dismiss);
                    return Some(0);
                }
                None
            }
            WM_MOUSEMOVE => {
                if !self.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        if TrackMouseEvent(&mut tme).is_ok() {
                            self.tracking_leave = true;
                        }
                    }
                }
                let (x, y) = pt_dip(lparam);
                if self.dragging {
                    let val = slider_value_from_x(self.layout.slider_track, x);
                    self.audio.volume_scalar = val;
                    self.audio.muted = false;
                    self.pending_actions.push(ControlCenterAction::SetVolume(val));
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                    return Some(0);
                }
                let hit = layout::hit_test_volume_popover(&self.layout, x, y);
                if hit != self.hovered {
                    self.hovered = hit;
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                if !self.dragging && self.hovered.take().is_some() {
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as i16;
                let dir = if delta > 0 { 1.0f32 } else if delta < 0 { -1.0 } else { 0.0 };
                if dir != 0.0 {
                    let next = (self.audio.volume_scalar + dir * 0.04).clamp(0.0, 1.0);
                    self.audio.volume_scalar = next;
                    self.audio.muted = false;
                    self.pending_actions.push(ControlCenterAction::SetVolume(next));
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = pt_dip(lparam);
                if let Some(hit) = layout::hit_test_volume_popover(&self.layout, x, y) {
                    match hit {
                        VolumePopoverHit::Slider => {
                            self.dragging = true;
                            unsafe { let _ = SetCapture(hwnd); }
                            let val = slider_value_from_x(self.layout.slider_track, x);
                            self.audio.volume_scalar = val;
                            self.audio.muted = false;
                            self.pending_actions.push(ControlCenterAction::SetVolume(val));
                            self.dirty = true;
                            let _ = self.render_if_dirty(gfx);
                        }
                        VolumePopoverHit::MuteBtn => {
                            self.pending_actions.push(ControlCenterAction::ToggleMute);
                        }
                        VolumePopoverHit::SettingsLink => {
                            self.pending_actions.push(ControlCenterAction::OpenUrlOrShell("ms-settings:sound".into()));
                            self.pending_actions.push(ControlCenterAction::Dismiss);
                        }
                    }
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.dragging {
                    self.dragging = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                Some(0)
            }
            _ => None,
        }
    }

    #[cfg(windows)]
    pub fn handle_device_lost(&mut self) {
        self.surface = None;
        self.renderer = None;
        self.dirty = true;
    }

    #[cfg(windows)]
    pub fn rebuild_graphics(&mut self, gfx: &macora_windows::graphics::GraphicsContext) {
        if let Some(hwnd) = self.hwnd {
            let w = dip_to_px(VP_WIN_WIDTH_DIP, self.display.dpi).max(1) as u32;
            let h = dip_to_px(VP_WIN_HEIGHT_DIP, self.display.dpi).max(1) as u32;
            self.surface = macora_windows::graphics::CompositionSurface::new(gfx, hwnd, w, h, self.display.dpi).ok();
            self.renderer = render::PopoverRenderer::new(gfx, &self.theme).ok();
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
        self.renderer = None;
        if let Some(hwnd) = self.hwnd.take() {
            macora_windows::window::destroy_window_safe(hwnd);
        }
    }
}

#[cfg(windows)]
impl Drop for VolumePopover {
    fn drop(&mut self) {
        self.destroy_window();
    }
}
