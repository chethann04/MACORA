//! Module C — Top Menu Bar (Tier 1 Native Win32 + Direct2D + DirectComposition).
//!
//! Full-width macOS Liquid Glass strip pinned to the top edge of the active monitor.
//! Renders live active application name, real action dropdowns, battery status,
//! volume control, network/control-center shortcuts, and an event-aligned clock.

pub mod actions;
pub mod layout;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod render;

pub use actions::{DropdownItem, MenuBarAction, MenuContext, build_dropdown_items};
pub use layout::{
    ClockSnapshot, MenuBarItem, MenuBarLayout, MenuItemId, RectDip, compute_layout,
    estimate_text_width_dip, format_active_app_name, truncate_ellipsis,
};

use macora_config::{MacoraConfig, MenuBarConfig};
use macora_core::{
    AudioSnapshot, BluetoothSnapshot, DisplayMetrics, MacoraModule, ModuleId, ModuleState,
    NetworkSnapshot, PowerSnapshot, ShellEvent, ThemeTokens, WindowEntry,
};
use macora_windows::dpi::{dip_to_px, px_to_dip};

/// Win32 timer ID for the event-aligned Top Menu Bar clock.
pub const CLOCK_TIMER_ID: usize = 0x4D41_0001;

/// Win32 callback message used by `SHAppBarMessage` when reserving top screen space.
pub const APPBAR_CALLBACK_MSG: u32 = 0x8101; // WM_APP + 0x101

/// Win32 `WM_MOUSELEAVE` constant (avoids needing `Win32_UI_Controls`).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Default Win32 window class name for the Top Menu Bar.
pub const MENUBAR_WINDOW_CLASS: &str = "MACORA.TopMenuBar";

/// Top Menu Bar module controller and Win32/Direct2D/DirectComposition surface.
pub struct TopMenuBar {
    state: ModuleState,
    config: MenuBarConfig,
    theme: ThemeTokens,
    display: DisplayMetrics,
    foreground: Option<WindowEntry>,
    power: PowerSnapshot,
    audio: AudioSnapshot,
    network: NetworkSnapshot,
    bluetooth: BluetoothSnapshot,
    clock: ClockSnapshot,
    last_clock_text: String,
    layout: MenuBarLayout,
    hovered_item: Option<MenuItemId>,
    active_item: Option<MenuItemId>,
    fullscreen_hidden: bool,
    tracking_mouse_leave: bool,
    dirty: bool,
    pending_actions: Vec<MenuBarAction>,

    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
    #[cfg(windows)]
    renderer: Option<render::MenuBarRenderer>,
    #[cfg(windows)]
    appbar: Option<macora_windows::appbar::AppBarRegistration>,
}

impl TopMenuBar {
    pub fn new(config: &MacoraConfig, theme: ThemeTokens, display: DisplayMetrics) -> Self {
        let clock = ClockSnapshot::now();
        let last_clock_text = clock.format_bar_text(
            config.menu_bar.use_24h_clock,
            config.menu_bar.show_seconds,
            config.menu_bar.show_date,
        );
        let mut bar = Self {
            state: ModuleState::Stopped,
            config: config.menu_bar.clone(),
            theme,
            display,
            foreground: None,
            power: PowerSnapshot::default(),
            audio: AudioSnapshot::default(),
            network: NetworkSnapshot::default(),
            bluetooth: BluetoothSnapshot::default(),
            clock,
            last_clock_text,
            layout: MenuBarLayout::default(),
            hovered_item: None,
            active_item: None,
            fullscreen_hidden: false,
            tracking_mouse_leave: false,
            dirty: true,
            pending_actions: Vec::new(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
            #[cfg(windows)]
            renderer: None,
            #[cfg(windows)]
            appbar: None,
        };
        bar.recompute_layout_fallback();
        bar
    }

    /// Create the native Win32/DirectComposition Top Menu Bar window and bind GPU resources.
    #[cfg(windows)]
    pub fn init_window(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        class_name: &str,
        wnd_proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
        user_data: *const core::ffi::c_void,
    ) -> Result<windows::Win32::Foundation::HWND, macora_windows::WinError> {
        use macora_windows::appbar::AppBarRegistration;
        use macora_windows::dwm::{BackdropKind, apply_backdrop};
        use macora_windows::graphics::CompositionSurface;
        use macora_windows::window::{WindowSpec, create_shell_window, register_window_class, show_no_activate};

        register_window_class(class_name, wnd_proc)?;

        let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
        let spec = WindowSpec::shell_overlay(
            class_name,
            "MACORA Menu Bar",
            self.display.origin_x,
            self.display.origin_y,
            self.display.width_px,
            height_px,
        );
        let hwnd = create_shell_window(&spec, user_data)?;
        self.hwnd = Some(hwnd);

        // Optional Windows 11 system backdrop (safe no-op if unavailable on older builds).
        let backdrop = if self.config.use_system_backdrop && self.theme.transparency_enabled {
            BackdropKind::Acrylic
        } else {
            BackdropKind::None
        };
        let _ = apply_backdrop(hwnd, backdrop);

        // Opt-in top-edge screen space reservation only when explicitly configured.
        if self.config.reserve_screen_space && !self.fullscreen_hidden {
            match AppBarRegistration::register_top(
                hwnd,
                APPBAR_CALLBACK_MSG,
                &self.display,
                height_px,
            ) {
                Ok((reg, rc)) => {
                    self.appbar = Some(reg);
                    macora_windows::window::set_window_bounds(
                        hwnd,
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        true,
                    );
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to register top AppBar; continuing as overlay");
                }
            }
        }

        let surface = CompositionSurface::new(
            gfx,
            hwnd,
            self.display.width_px.max(1) as u32,
            height_px as u32,
            self.display.dpi,
        )?;
        let renderer = render::MenuBarRenderer::new(gfx, &self.theme)?;
        self.surface = Some(surface);
        self.renderer = Some(renderer);

        self.clock = ClockSnapshot::now();
        self.last_clock_text = self.format_clock_text();
        self.schedule_clock_timer();
        self.dirty = true;

        if self.config.enabled && !self.fullscreen_hidden {
            show_no_activate(hwnd);
            let _ = self.render_if_dirty(gfx);
        }

        Ok(hwnd)
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.hwnd
    }

    pub fn update_theme(&mut self, theme: ThemeTokens) {
        if self.theme != theme {
            self.theme = theme;
            self.dirty = true;
            #[cfg(windows)]
            if let Some(hwnd) = self.hwnd {
                let backdrop = if self.config.use_system_backdrop && self.theme.transparency_enabled {
                    macora_windows::dwm::BackdropKind::Acrylic
                } else {
                    macora_windows::dwm::BackdropKind::None
                };
                let _ = macora_windows::dwm::apply_backdrop(hwnd, backdrop);
            }
        }
    }

    pub fn update_display(&mut self, display: DisplayMetrics) {
        if self.display == display {
            return;
        }
        self.display = display;
        self.recompute_layout_fallback();
        self.dirty = true;

        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
            let (x, y, w, h) = if let Some(ref mut appbar) = self.appbar {
                match appbar.update_top_position(&self.display, height_px) {
                    Ok(rc) => (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
                    Err(_) => (
                        self.display.origin_x,
                        self.display.origin_y,
                        self.display.width_px,
                        height_px,
                    ),
                }
            } else {
                (
                    self.display.origin_x,
                    self.display.origin_y,
                    self.display.width_px,
                    height_px,
                )
            };
            macora_windows::window::set_window_bounds(hwnd, x, y, w, h, true);
        }
    }

    pub fn update_foreground(&mut self, window: Option<WindowEntry>) {
        if self.foreground != window {
            self.foreground = window;
            self.recompute_layout_fallback();
            self.dirty = true;
        }
    }

    pub fn update_power(&mut self, power: PowerSnapshot) {
        if self.power != power {
            self.power = power;
            self.recompute_layout_fallback();
            self.dirty = true;
        }
    }

    pub fn update_audio(&mut self, audio: AudioSnapshot) {
        let same_available = self.audio.available == audio.available;
        let same_muted = self.audio.muted == audio.muted;
        let same_pct = (self.audio.volume_scalar * 100.0).round() as i32
            == (audio.volume_scalar * 100.0).round() as i32;
        if !(same_available && same_muted && same_pct) {
            self.audio = audio;
            self.recompute_layout_fallback();
            self.dirty = true;
        }
    }

    pub fn update_network(&mut self, network: NetworkSnapshot) {
        if self.network != network {
            self.network = network;
            self.dirty = true;
        }
    }

    pub fn update_bluetooth(&mut self, bluetooth: BluetoothSnapshot) {
        if self.bluetooth != bluetooth {
            self.bluetooth = bluetooth;
            self.dirty = true;
        }
    }

    pub fn set_active_popover(&mut self, item: Option<MenuItemId>) {
        if self.active_item != item {
            self.active_item = item;
            self.dirty = true;
        }
    }

    /// Event-aligned clock timer callback. Returns `true` if the bar needs redrawing.
    pub fn on_timer(&mut self, timer_id: usize) -> bool {
        if timer_id != CLOCK_TIMER_ID {
            return false;
        }
        self.clock = ClockSnapshot::now();
        let next_text = self.format_clock_text();
        let changed = next_text != self.last_clock_text;
        if changed {
            self.last_clock_text = next_text;
            self.recompute_layout_fallback();
            self.dirty = true;
        }
        #[cfg(windows)]
        self.schedule_clock_timer();
        changed
    }

    /// Hide or restore the Top Menu Bar when a fullscreen application takes over.
    /// Cleanly removes AppBar reservation while hidden so the desktop never reserves dead space.
    pub fn set_fullscreen_hidden(&mut self, hidden: bool) {
        if self.fullscreen_hidden == hidden {
            return;
        }
        self.fullscreen_hidden = hidden;
        self.hovered_item = None;
        self.active_item = None;

        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            if hidden {
                if let Some(mut reg) = self.appbar.take() {
                    reg.remove();
                }
                macora_windows::window::hide_window(hwnd);
            } else if self.config.enabled {
                self.sync_appbar_registration();
                macora_windows::window::show_no_activate(hwnd);
                macora_windows::window::ensure_topmost(hwnd);
                self.dirty = true;
            }
        }
    }

    /// Drain all queued actions emitted by user clicks in the Top Menu Bar.
    pub fn take_actions(&mut self) -> Vec<MenuBarAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Handle a Win32 window message routed from `macora-shell`'s `wnd_proc`.
    #[cfg(windows)]
    pub fn handle_message(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        msg: u32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> Option<windows::Win32::Foundation::LRESULT> {
        use windows::Win32::Foundation::LRESULT;
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER,
        };

        match msg {
            WM_MOUSEMOVE => {
                let x_px = (lparam.0 & 0xFFFF) as i16 as i32;
                let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                self.request_mouse_leave_tracking();
                let x_dip = px_to_dip(x_px, self.display.dpi);
                let y_dip = px_to_dip(y_px, self.display.dpi);
                let hit = self.layout.hit_test(x_dip, y_dip);
                if hit != self.hovered_item {
                    self.hovered_item = hit;
                    self.dirty = true;
                }
                let _ = self.render_if_dirty(gfx);
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse_leave = false;
                if self.hovered_item.take().is_some() {
                    self.dirty = true;
                    let _ = self.render_if_dirty(gfx);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                // Smooth scroll-wheel volume adjustment directly over the Volume icon!
                if self.hovered_item == Some(MenuItemId::Volume) {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                    let step = if delta > 0 { 0.04 } else if delta < 0 { -0.04 } else { 0.0 };
                    if step != 0.0 {
                        self.pending_actions.push(MenuBarAction::AdjustVolumeDelta(step));
                    }
                    return Some(LRESULT(0));
                }
                None
            }
            WM_LBUTTONDOWN => {
                let x_px = (lparam.0 & 0xFFFF) as i16 as i32;
                let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let x_dip = px_to_dip(x_px, self.display.dpi);
                let y_dip = px_to_dip(y_px, self.display.dpi);
                if let Some(hit) = self.layout.hit_test(x_dip, y_dip) {
                    match hit {
                        MenuItemId::ControlCenter => {
                            if let Some(item) = self.layout.find_item(hit) {
                                let anchor_x_px = self.display.origin_x
                                    + dip_to_px(item.rect.right(), self.display.dpi);
                                let anchor_bottom_px = self.display.origin_y
                                    + dip_to_px(self.config.height, self.display.dpi);
                                self.pending_actions.push(MenuBarAction::ToggleControlCenter {
                                    anchor_x_px,
                                    anchor_bottom_px,
                                });
                            }
                        }
                        MenuItemId::Volume => {
                            if let Some(item) = self.layout.find_item(hit) {
                                let anchor_x_px = self.display.origin_x
                                    + dip_to_px(item.rect.right(), self.display.dpi);
                                let anchor_bottom_px = self.display.origin_y
                                    + dip_to_px(self.config.height, self.display.dpi);
                                self.pending_actions.push(MenuBarAction::ToggleVolumePopover {
                                    anchor_x_px,
                                    anchor_bottom_px,
                                });
                            }
                        }
                        _ => self.handle_item_click(gfx, hit),
                    }
                }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let x_px = (lparam.0 & 0xFFFF) as i16 as i32;
                let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let x_dip = px_to_dip(x_px, self.display.dpi);
                let y_dip = px_to_dip(y_px, self.display.dpi);
                if let Some(hit @ (MenuItemId::Volume | MenuItemId::ControlCenter)) =
                    self.layout.hit_test(x_dip, y_dip)
                {
                    self.handle_item_click(gfx, hit);
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                if self.on_timer(wparam.0) {
                    let _ = self.render_if_dirty(gfx);
                }
                Some(LRESULT(0))
            }
            APPBAR_CALLBACK_MSG => {
                // ABN_POSCHANGED == 1: reposition cleanly without resize-fighting loops.
                if wparam.0 == 1 {
                    let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
                    if let (Some(hwnd), Some(appbar)) = (self.hwnd, self.appbar.as_mut()) {
                        if let Ok(rc) = appbar.update_top_position(&self.display, height_px) {
                            macora_windows::window::set_window_bounds(
                                hwnd,
                                rc.left,
                                rc.top,
                                rc.right - rc.left,
                                rc.bottom - rc.top,
                                true,
                            );
                        }
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    /// Re-render and present ONLY when hover state, theme, size, or live snapshots changed.
    #[cfg(windows)]
    pub fn render_if_dirty(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
    ) -> Result<bool, macora_windows::WinError> {
        if !self.dirty || !self.config.enabled || self.fullscreen_hidden {
            return Ok(false);
        }
        let (Some(surface), Some(renderer)) = (self.surface.as_mut(), self.renderer.as_mut()) else {
            return Ok(false);
        };

        let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
        surface.resize(gfx, self.display.width_px.max(1) as u32, height_px as u32, self.display.dpi)?;

        let width_dip = px_to_dip(self.display.width_px.max(1), self.display.dpi);
        let height_dip = px_to_dip(height_px, self.display.dpi);
        let layout = compute_layout(
            width_dip,
            height_dip,
            &self.config,
            self.foreground.as_ref(),
            self.power,
            self.audio,
            &self.clock,
            |text, bold| renderer.measure_text_width(gfx, text, bold),
        );
        self.layout = layout;

        renderer.render(
            gfx,
            surface,
            &self.layout,
            self.display.dpi,
            &self.theme,
            self.hovered_item,
            self.active_item,
            self.power,
            self.audio,
            &self.network,
            self.bluetooth,
        )?;
        self.dirty = false;
        Ok(true)
    }

    /// Recreate DirectComposition surface and Direct2D renderer after device-lost recovery.
    #[cfg(windows)]
    pub fn rebuild_graphics(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
    ) -> Result<(), macora_windows::WinError> {
        let Some(hwnd) = self.hwnd else {
            return Ok(());
        };
        self.surface = None;
        self.renderer = None;
        let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
        self.surface = Some(macora_windows::graphics::CompositionSurface::new(
            gfx,
            hwnd,
            self.display.width_px.max(1) as u32,
            height_px as u32,
            self.display.dpi,
        )?);
        self.renderer = Some(render::MenuBarRenderer::new(gfx, &self.theme)?);
        self.dirty = true;
        let _ = self.render_if_dirty(gfx);
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn is_fullscreen_hidden(&self) -> bool {
        self.fullscreen_hidden
    }

    pub fn layout(&self) -> &MenuBarLayout {
        &self.layout
    }

    pub fn config(&self) -> &MenuBarConfig {
        &self.config
    }

    pub fn theme(&self) -> &ThemeTokens {
        &self.theme
    }

    pub fn display(&self) -> &DisplayMetrics {
        &self.display
    }

    pub fn foreground(&self) -> Option<&WindowEntry> {
        self.foreground.as_ref()
    }

    pub fn power(&self) -> PowerSnapshot {
        self.power
    }

    pub fn audio(&self) -> AudioSnapshot {
        self.audio
    }

    pub fn clock(&self) -> ClockSnapshot {
        self.clock
    }

    fn format_clock_text(&self) -> String {
        self.clock.format_bar_text(
            self.config.use_24h_clock,
            self.config.show_seconds,
            self.config.show_date,
        )
    }

    fn recompute_layout_fallback(&mut self) {
        let width_dip = px_to_dip(self.display.width_px.max(1), self.display.dpi);
        let height_dip = self.config.height.max(20.0);
        let font_size = self.theme.typography.menubar_size;
        self.layout = compute_layout(
            width_dip,
            height_dip,
            &self.config,
            self.foreground.as_ref(),
            self.power,
            self.audio,
            &self.clock,
            |text, bold| estimate_text_width_dip(text, font_size, bold),
        );
    }

    #[cfg(windows)]
    fn handle_item_click(
        &mut self,
        gfx: &macora_windows::graphics::GraphicsContext,
        item_id: MenuItemId,
    ) {
        let (Some(hwnd), Some(item)) = (self.hwnd, self.layout.find_item(item_id).cloned()) else {
            return;
        };

        self.active_item = Some(item_id);
        self.dirty = true;
        let _ = self.render_if_dirty(gfx);

        let ctx = MenuContext {
            foreground: self.foreground.as_ref(),
            power: self.power,
            audio: self.audio,
            network: &self.network,
            bluetooth: self.bluetooth,
            clock: &self.clock,
            is_dark: self.theme.palette.is_dark,
        };
        let menu_items = build_dropdown_items(item_id, &ctx);

        let anchor_x_dip = if item.align_right {
            item.rect.right()
        } else {
            item.rect.x
        };
        let screen_x = self.display.origin_x + dip_to_px(anchor_x_dip, self.display.dpi);
        let screen_y = self.display.origin_y + dip_to_px(self.config.height, self.display.dpi);

        if let Some(action) =
            menu::show_dropdown_menu(hwnd, screen_x, screen_y, item.align_right, &menu_items)
        {
            self.pending_actions.push(action);
        }

        self.active_item = None;
        self.hovered_item = None;
        self.dirty = true;
        let _ = self.render_if_dirty(gfx);
    }

    #[cfg(windows)]
    fn request_mouse_leave_tracking(&mut self) {
        if self.tracking_mouse_leave {
            return;
        }
        let Some(hwnd) = self.hwnd else {
            return;
        };
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
        };
        let mut tme = TRACKMOUSEEVENT {
            cbSize: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            if TrackMouseEvent(&mut tme).is_ok() {
                self.tracking_mouse_leave = true;
            }
        }
    }

    #[cfg(windows)]
    fn schedule_clock_timer(&self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let delay_ms = self.clock.ms_until_next_tick(self.config.show_seconds);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(hwnd),
                CLOCK_TIMER_ID,
                delay_ms,
                None,
            );
        }
    }

    #[cfg(windows)]
    fn kill_clock_timer(&self) {
        if let Some(hwnd) = self.hwnd {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(hwnd),
                    CLOCK_TIMER_ID,
                );
            }
        }
    }

    #[cfg(windows)]
    fn sync_appbar_registration(&mut self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let height_px = dip_to_px(self.config.height, self.display.dpi).max(20);
        if self.config.reserve_screen_space && self.config.enabled && !self.fullscreen_hidden {
            if let Some(ref mut reg) = self.appbar {
                if let Ok(rc) = reg.update_top_position(&self.display, height_px) {
                    macora_windows::window::set_window_bounds(
                        hwnd,
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        true,
                    );
                }
            } else if let Ok((reg, rc)) = macora_windows::appbar::AppBarRegistration::register_top(
                hwnd,
                APPBAR_CALLBACK_MSG,
                &self.display,
                height_px,
            ) {
                self.appbar = Some(reg);
                macora_windows::window::set_window_bounds(
                    hwnd,
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    true,
                );
            }
        } else if let Some(mut reg) = self.appbar.take() {
            reg.remove();
            macora_windows::window::set_window_bounds(
                hwnd,
                self.display.origin_x,
                self.display.origin_y,
                self.display.width_px,
                height_px,
                true,
            );
        }
    }

    #[cfg(windows)]
    fn teardown_window(&mut self) {
        self.kill_clock_timer();
        if let Some(mut reg) = self.appbar.take() {
            reg.remove();
        }
        self.surface = None;
        self.renderer = None;
        if let Some(hwnd) = self.hwnd.take() {
            macora_windows::window::destroy_window_safe(hwnd);
        }
    }
}

#[cfg(windows)]
impl Drop for TopMenuBar {
    fn drop(&mut self) {
        self.teardown_window();
    }
}

impl MacoraModule for TopMenuBar {
    fn id(&self) -> ModuleId {
        ModuleId::MenuBar
    }

    fn state(&self) -> ModuleState {
        self.state.clone()
    }

    fn start(&mut self, config: &MacoraConfig) -> Result<(), String> {
        self.config = config.menu_bar.clone();
        self.recompute_layout_fallback();
        self.dirty = true;
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            self.sync_appbar_registration();
            self.schedule_clock_timer();
            if self.config.enabled && !self.fullscreen_hidden {
                macora_windows::window::show_no_activate(hwnd);
            } else {
                macora_windows::window::hide_window(hwnd);
            }
        }
        self.state = if self.config.enabled {
            ModuleState::Running
        } else {
            ModuleState::Disabled
        };
        Ok(())
    }

    fn stop(&mut self) {
        #[cfg(windows)]
        self.teardown_window();
        self.state = ModuleState::Stopped;
    }

    fn on_config_updated(&mut self, config: &MacoraConfig) {
        if self.config != config.menu_bar {
            self.config = config.menu_bar.clone();
            self.last_clock_text = self.format_clock_text();
            self.recompute_layout_fallback();
            self.dirty = true;
            #[cfg(windows)]
            {
                self.sync_appbar_registration();
                self.schedule_clock_timer();
                if let Some(hwnd) = self.hwnd {
                    if self.config.enabled && !self.fullscreen_hidden {
                        macora_windows::window::show_no_activate(hwnd);
                    } else {
                        macora_windows::window::hide_window(hwnd);
                    }
                }
            }
            self.state = if self.config.enabled {
                ModuleState::Running
            } else {
                ModuleState::Disabled
            };
        }
    }

    fn on_event(&mut self, event: &ShellEvent) {
        match event {
            ShellEvent::ForegroundChanged(win) => self.update_foreground(win.clone()),
            ShellEvent::PowerChanged(power) => self.update_power(*power),
            ShellEvent::AudioChanged(audio) => self.update_audio(*audio),
            ShellEvent::NetworkChanged(net) => self.update_network(net.clone()),
            ShellEvent::BluetoothChanged(bt) => self.update_bluetooth(*bt),
            ShellEvent::DisplayChanged(display) => self.update_display(*display),
            ShellEvent::FullscreenChanged(hidden) => self.set_fullscreen_hidden(*hidden),
            _ => {}
        }
    }

    fn handle_device_lost(&mut self) {
        #[cfg(windows)]
        {
            self.surface = None;
            self.renderer = None;
        }
        self.dirty = true;
    }
}
