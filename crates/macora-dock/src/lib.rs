//! Module B — Floating Dock (Tier 1 Native Win32 + Direct2D + DirectComposition).
//!
//! Daily-usable macOS Golden Gate / Liquid Glass floating dock with:
//! - Per-Monitor DPI v2 positioning above the Windows taskbar (`work_area`)
//! - Multi-layered Liquid Glass pill, drop shadow, specular rim, dividers, tooltips
//! - Native shell icon extraction (`HICON` -> premultiplied BGRA `ID2D1Bitmap1`) with bounded cache
//! - Cosine-wave hover magnification driven by per-icon `Spring1D` timers that stop at 0% idle CPU
//! - Strict click-through outside the dock pill & magnified icons via `SetWindowRgn` + `WM_NCHITTEST`
//! - Auto-hide edge trigger strip & fullscreen hide support
//! - Running indicators, window grouping, launch/focus actions, and native right-click context menu

pub mod icons;
pub mod layout;
pub mod model;
pub mod render;

pub use layout::{DockItemLayout, DockLayout, DockRegionSpec, RectF, WindowPlacement};
pub use model::{DockAction, DockItem, DockItemKind, TRASH_TARGET};

use layout::{
    compute_base_centers, compute_layout, compute_max_unpinned, compute_region_spec,
    compute_target_scales, compute_window_placement, hit_test_item, is_cursor_in_dock,
};
use macora_config::{DockConfig, DockPosition, MacoraConfig};
use macora_core::{
    DisplayMetrics, EffectiveMotionPolicy, MacoraModule, ModuleId, ModuleState, ShellEvent,
    Spring1D, ThemeTokens, WindowEntry,
};
use model::{build_dock_items, pinned_app_from_entry};
use std::collections::HashMap;
use std::time::Instant;

/// Win32 window class name for the Floating Dock overlay.
pub const DOCK_WINDOW_CLASS: &str = "MACORA_FloatingDock";

/// Win32 timer ID driving Dock spring animations (killed immediately when settled).
pub const DOCK_ANIM_TIMER_ID: usize = 0xD0C4_0001;

#[cfg(windows)]
const WM_MOUSELEAVE_CODE: u32 = 0x02A3;

/// Floating Dock module controller and Win32/D2D/DComp overlay surface.
pub struct FloatingDock {
    state: ModuleState,
    dock_config: DockConfig,
    theme: ThemeTokens,
    motion: EffectiveMotionPolicy,
    display: DisplayMetrics,
    windows: Vec<WindowEntry>,
    items: Vec<DockItem>,
    springs: HashMap<String, Spring1D>,
    hide_spring: Spring1D,
    layout: DockLayout,
    placement: Option<WindowPlacement>,
    cursor_local_dip: Option<(f32, f32)>,
    hovered_index: Option<usize>,
    mouse_tracking: bool,
    pointer_inside_dock: bool,
    fullscreen_hidden: bool,
    timer_active: bool,
    last_tick: Option<Instant>,
    last_region: Option<DockRegionSpec>,
    dirty: bool,
    scales_buf: Vec<f32>,
    /// When true, `macora-shell` drives animation frames via a high-resolution waitable timer
    /// instead of coarse `SetTimer` (avoids 15.625 ms rounding jitter).
    pub use_external_frame_clock: bool,
    pending_actions: Vec<DockAction>,
    /// When true (default), clicking icons immediately launches/activates targets in addition
    /// to recording the `DockAction` in `take_actions()`.
    pub auto_execute_actions: bool,
    in_menu: bool,
    in_wndproc: bool,
    #[cfg(windows)]
    hwnd: Option<isize>,
    #[cfg(windows)]
    surface: Option<macora_windows::graphics::CompositionSurface>,
    #[cfg(windows)]
    renderer: render::DockRenderer,
}

impl FloatingDock {
    pub fn new(
        config: &MacoraConfig,
        theme: ThemeTokens,
        motion: EffectiveMotionPolicy,
        display: DisplayMetrics,
    ) -> Self {
        let hide_init = if config.dock.auto_hide { 1.0 } else { 0.0 };
        let mut dock = Self {
            state: ModuleState::Stopped,
            dock_config: config.dock.clone(),
            theme,
            motion,
            display,
            windows: Vec::new(),
            items: Vec::new(),
            springs: HashMap::new(),
            hide_spring: Spring1D::dock_hide(hide_init),
            layout: DockLayout::default(),
            placement: None,
            cursor_local_dip: None,
            hovered_index: None,
            mouse_tracking: false,
            pointer_inside_dock: false,
            fullscreen_hidden: false,
            timer_active: false,
            last_tick: None,
            last_region: None,
            dirty: true,
            scales_buf: Vec::with_capacity(24),
            use_external_frame_clock: false,
            pending_actions: Vec::new(),
            auto_execute_actions: true,
            in_menu: false,
            in_wndproc: false,
            #[cfg(windows)]
            hwnd: None,
            #[cfg(windows)]
            surface: None,
            #[cfg(windows)]
            renderer: render::DockRenderer::new(),
        };
        dock.rebuild_items_and_layout();
        dock
    }

    pub fn update_theme(&mut self, theme: ThemeTokens) {
        if self.theme != theme {
            self.theme = theme;
            self.dirty = true;
            self.recompute_layout();
        }
    }

    pub fn update_motion(&mut self, motion: EffectiveMotionPolicy) {
        if self.motion != motion {
            self.motion = motion;
            self.dirty = true;
            self.update_spring_targets();
            self.recompute_layout();
        }
    }

    pub fn update_display(&mut self, display: DisplayMetrics) {
        if self.display != display {
            self.display = display;
            self.dirty = true;
            self.rebuild_items_and_layout();
            #[cfg(windows)]
            self.sync_window_placement_and_surface(None);
        }
    }

    pub fn update_windows(&mut self, windows: Vec<WindowEntry>) {
        if self.windows != windows {
            self.windows = windows;
            self.dirty = true;
            self.rebuild_items_and_layout();
        }
    }

    pub fn update_config(&mut self, config: &MacoraConfig) {
        let prev_auto_hide = self.dock_config.auto_hide;
        self.dock_config = config.dock.clone();
        if prev_auto_hide != self.dock_config.auto_hide {
            self.hide_spring.target = if self.dock_config.auto_hide && !self.pointer_inside_dock {
                1.0
            } else {
                0.0
            };
            if !self.motion.allows_continuous_animation() {
                self.hide_spring.snap_to_target();
            }
        }
        self.dirty = true;
        self.rebuild_items_and_layout();
    }

    pub fn set_fullscreen_hidden(&mut self, hidden: bool) {
        if self.fullscreen_hidden == hidden {
            return;
        }
        self.fullscreen_hidden = hidden;
        #[cfg(windows)]
        if let Some(raw_hwnd) = self.hwnd {
            let hwnd = windows::Win32::Foundation::HWND(raw_hwnd as *mut core::ffi::c_void);
            if hidden {
                self.kill_anim_timer();
                macora_windows::window::hide_window(hwnd);
            } else {
                macora_windows::window::show_no_activate(hwnd);
                macora_windows::window::ensure_topmost(hwnd);
                self.last_region = None;
            }
        }
    }

    /// Drain queued actions emitted by Dock interactions since the last poll.
    pub fn take_actions(&mut self) -> Vec<DockAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn theme(&self) -> &ThemeTokens {
        &self.theme
    }

    pub fn motion(&self) -> &EffectiveMotionPolicy {
        &self.motion
    }

    pub fn display(&self) -> &DisplayMetrics {
        &self.display
    }

    pub fn windows(&self) -> &[WindowEntry] {
        &self.windows
    }

    pub fn items(&self) -> &[DockItem] {
        &self.items
    }

    pub fn layout(&self) -> &DockLayout {
        &self.layout
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn needs_animation_frame(&self) -> bool {
        !self.fullscreen_hidden
            && self.motion.allows_continuous_animation()
            && (self.is_animating() || (self.dirty && self.pointer_inside_dock))
    }

    pub fn is_animating(&self) -> bool {
        let hide_moving = !self.hide_spring.is_settled(0.004);
        let icons_moving = self
            .items
            .iter()
            .filter_map(|i| self.springs.get(&i.id))
            .any(|s| !s.is_settled(0.003));
        hide_moving || icons_moving
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<isize> {
        self.hwnd
    }

    /// Rebuild items, prune stale springs, recompute placement & layout.
    fn rebuild_items_and_layout(&mut self) {
        let max_unpinned =
            compute_max_unpinned(&self.dock_config, &self.display, self.dock_config.pinned_apps.len());
        self.items = build_dock_items(&self.dock_config, &self.windows, max_unpinned);

        // Keep existing springs for continuity; prune removed items.
        let active_ids: std::collections::HashSet<&str> =
            self.items.iter().map(|i| i.id.as_str()).collect();
        self.springs.retain(|id, _| active_ids.contains(id.as_str()));
        for item in &self.items {
            self.springs
                .entry(item.id.clone())
                .or_insert_with(|| Spring1D::dock_scale(1.0));
        }

        let placement =
            compute_window_placement(&self.dock_config, &self.display, &self.motion, &self.items);
        self.placement = Some(placement);
        self.update_spring_targets();
        self.recompute_layout();
    }

    fn update_spring_targets(&mut self) {
        let placement = self
            .placement
            .unwrap_or_else(|| compute_window_placement(&self.dock_config, &self.display, &self.motion, &self.items));
        let window_main = match self.dock_config.position {
            DockPosition::Bottom => placement.width_dip,
            DockPosition::Left | DockPosition::Right => placement.height_dip,
        };
        let cursor_main = if self.pointer_inside_dock && !self.is_effectively_auto_hidden() {
            self.cursor_local_dip.map(|(x, y)| match self.dock_config.position {
                DockPosition::Bottom => x,
                DockPosition::Left | DockPosition::Right => y,
            })
        } else {
            None
        };
        let base_centers = compute_base_centers(&self.dock_config, &self.items, window_main);
        let targets = compute_target_scales(&base_centers, cursor_main, &self.dock_config, &self.motion);

        for (item, target) in self.items.iter().zip(targets.into_iter()) {
            let spring = self
                .springs
                .entry(item.id.clone())
                .or_insert_with(|| Spring1D::dock_scale(1.0));
            spring.target = target;
            if !self.motion.allows_continuous_animation() {
                spring.snap_to_target();
            }
        }
    }

    fn is_effectively_auto_hidden(&self) -> bool {
        self.dock_config.auto_hide && self.hide_spring.value > 0.72
    }

    fn fill_current_scales(&mut self) {
        self.scales_buf.clear();
        if self.scales_buf.capacity() < self.items.len() {
            self.scales_buf
                .reserve(self.items.len() - self.scales_buf.capacity());
        }
        for item in &self.items {
            let s = self.springs.get(&item.id).map(|sp| sp.value).unwrap_or(1.0);
            self.scales_buf.push(s);
        }
    }

    fn recompute_layout(&mut self) {
        let placement = self
            .placement
            .unwrap_or_else(|| compute_window_placement(&self.dock_config, &self.display, &self.motion, &self.items));
        self.fill_current_scales();
        self.layout = compute_layout(
            &self.dock_config,
            &self.items,
            &self.scales_buf,
            placement.width_dip,
            placement.height_dip,
            self.theme.spacing.dock_corner_radius,
            self.hide_spring.value.clamp(0.0, 1.0),
        );
        self.hovered_index = if self.pointer_inside_dock && !self.is_effectively_auto_hidden() {
            self.cursor_local_dip
                .and_then(|(x, y)| hit_test_item(&self.layout, x, y))
        } else {
            None
        };
    }

    fn step_animations(&mut self, dt_secs: f32) -> bool {
        let mut moving = false;
        if !self.motion.allows_continuous_animation() {
            self.hide_spring.snap_to_target();
            for item in &self.items {
                if let Some(s) = self.springs.get_mut(&item.id) {
                    s.snap_to_target();
                }
            }
            self.recompute_layout();
            return false;
        }

        if self.hide_spring.step(dt_secs, 0.004) {
            moving = true;
        }
        for item in &self.items {
            if let Some(s) = self.springs.get_mut(&item.id) {
                if s.step(dt_secs, 0.003) {
                    moving = true;
                }
            }
        }
        self.recompute_layout();
        moving
    }

    fn activate_item(&mut self, index: usize) {
        let Some(item) = self.items.get(index).cloned() else {
            return;
        };
        match item.kind {
            model::DockItemKind::Pinned {
                app, running_hwnds, ..
            } => {
                if let Some(hwnd) = running_hwnds.first().copied() {
                    let action = DockAction::ActivateWindow(hwnd);
                    #[cfg(windows)]
                    if self.auto_execute_actions {
                        let _ = macora_windows::window::activate_or_restore_window(hwnd);
                    }
                    self.pending_actions.push(action);
                } else {
                    let action = DockAction::Launch {
                        target: app.target.clone(),
                        args: app.args.clone(),
                        label: app.name.clone(),
                    };
                    #[cfg(windows)]
                    if self.auto_execute_actions {
                        let _ = macora_windows::shell_apps::launch_target(
                            &app.target,
                            app.args.as_deref(),
                        );
                    }
                    self.pending_actions.push(action);
                }
            }
            model::DockItemKind::RunningOnly { entry } => {
                let action = DockAction::ActivateWindow(entry.hwnd);
                #[cfg(windows)]
                if self.auto_execute_actions {
                    let _ = macora_windows::window::activate_or_restore_window(entry.hwnd);
                }
                self.pending_actions.push(action);
            }
            model::DockItemKind::ControlCenter => {
                self.pending_actions.push(DockAction::ToggleControlCenter);
            }
            model::DockItemKind::Notifications => {
                #[cfg(windows)]
                if self.auto_execute_actions {
                    let _ = macora_windows::shell_apps::launch_target("ms-actioncenter:", None);
                }
                self.pending_actions.push(DockAction::OpenNotifications);
            }
            model::DockItemKind::Trash => {
                #[cfg(windows)]
                if self.auto_execute_actions {
                    let _ = macora_windows::shell_apps::launch_target(TRASH_TARGET, None);
                }
                self.pending_actions.push(DockAction::OpenTrash);
            }
        }
    }

    fn execute_or_queue_action(&mut self, action: DockAction) {
        #[cfg(windows)]
        if self.auto_execute_actions {
            match &action {
                DockAction::Launch { target, args, .. } => {
                    let _ = macora_windows::shell_apps::launch_target(target, args.as_deref());
                }
                DockAction::ActivateWindow(hwnd) => {
                    let _ = macora_windows::window::activate_or_restore_window(*hwnd);
                }
                DockAction::OpenTrash => {
                    let _ = macora_windows::shell_apps::launch_target(TRASH_TARGET, None);
                }
                DockAction::ToggleControlCenter => {}
                DockAction::OpenNotifications => {
                    let _ = macora_windows::shell_apps::launch_target("ms-actioncenter:", None);
                }
                DockAction::OpenFileLocation(path) => {
                    let arg = format!("/select,\"{path}\"");
                    let _ = macora_windows::shell_apps::launch_target("explorer.exe", Some(&arg));
                }
                DockAction::TogglePin { .. }
                | DockAction::OpenSettings
                | DockAction::ExitRequested => {}
            }
        }
        self.pending_actions.push(action);
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use macora_windows::dpi::{monitor_metrics_for_window, px_to_dip};
    use macora_windows::graphics::{CompositionSurface, GraphicsContext};
    use macora_windows::tray::{MenuItem, show_context_menu};
    use macora_windows::window::{
        WindowSpec, create_shell_window, destroy_window_safe, ensure_topmost, hide_window,
        register_window_class, set_window_bounds, show_no_activate,
    };
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRoundRectRgn, DeleteObject, HGDIOBJ, RGN_OR, ScreenToClient, SetWindowRgn,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWLP_USERDATA, HTCLIENT, HTNOWHERE, IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW,
        SetCursor, SetTimer, SetWindowLongPtrW, WM_CANCELMODE, WM_DESTROY, WM_DISPLAYCHANGE,
        WM_DPICHANGED, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR,
        WM_TIMER,
    };

    const MENU_OPEN_FOCUS: u32 = 1001;
    const MENU_NEW_INSTANCE: u32 = 1002;
    const MENU_OPEN_LOCATION: u32 = 1003;
    const MENU_TOGGLE_PIN: u32 = 1004;
    const MENU_SETTINGS: u32 = 1005;
    const MENU_EXIT: u32 = 1006;

    impl FloatingDock {
        /// Create the Win32 `WS_EX_NOREDIRECTIONBITMAP` Floating Dock window and bind its
        /// DirectComposition swapchain surface to the shared `GraphicsContext`.
        pub fn init_window(
            &mut self,
            gfx: &GraphicsContext,
            wnd_proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
        ) -> Result<isize, String> {
            self.rebuild_items_and_layout();
            let placement = self
                .placement
                .ok_or_else(|| "missing dock window placement".to_string())?;

            register_window_class(DOCK_WINDOW_CLASS, wnd_proc).map_err(|e| e.to_string())?;

            let spec = WindowSpec::shell_overlay(
                DOCK_WINDOW_CLASS,
                "MACORA Dock",
                placement.x_px,
                placement.y_px,
                placement.width_px,
                placement.height_px,
            );
            let hwnd = create_shell_window(&spec, core::ptr::null()).map_err(|e| e.to_string())?;
            let surface = CompositionSurface::new(
                gfx,
                hwnd,
                placement.width_px as u32,
                placement.height_px as u32,
                self.display.dpi,
            )
            .map_err(|e| e.to_string())?;

            self.hwnd = Some(hwnd.0 as isize);
            self.surface = Some(surface);
            self.state = ModuleState::Running;
            self.last_region = None;

            if !self.fullscreen_hidden {
                show_no_activate(hwnd);
                ensure_topmost(hwnd);
            } else {
                hide_window(hwnd);
            }

            let _ = self.render(gfx);
            Ok(hwnd.0 as isize)
        }

        /// Store a raw pointer to `self` in the HWND's `GWLP_USERDATA` slot.
        /// Caller must ensure `self` lives at a stable address (e.g. `Box<FloatingDock>`) until
        /// `destroy_window()` completes.
        pub fn attach_user_data(&self) {
            if let Some(raw) = self.hwnd {
                unsafe {
                    SetWindowLongPtrW(
                        HWND(raw as *mut c_void),
                        GWLP_USERDATA,
                        (self as *const Self) as isize,
                    );
                }
            }
        }

        /// Detach `GWLP_USERDATA`, stop timers, drop DComp surface, and destroy the HWND.
        pub fn destroy_window(&mut self) {
            self.kill_anim_timer();
            self.surface = None;
            self.renderer.clear_caches();
            if let Some(raw) = self.hwnd.take() {
                let hwnd = HWND(raw as *mut c_void);
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                destroy_window_safe(hwnd);
            }
            self.last_region = None;
            self.state = ModuleState::Stopped;
        }

        /// Synchronize HWND bounds and swapchain size with the latest `DisplayMetrics` / item count.
        pub fn sync_window_placement_and_surface(&mut self, gfx: Option<&GraphicsContext>) {
            let Some(raw) = self.hwnd else {
                return;
            };
            let placement = compute_window_placement(
                &self.dock_config,
                &self.display,
                &self.motion,
                &self.items,
            );
            self.placement = Some(placement);
            self.recompute_layout();

            let hwnd = HWND(raw as *mut c_void);
            if !self.fullscreen_hidden {
                set_window_bounds(
                    hwnd,
                    placement.x_px,
                    placement.y_px,
                    placement.width_px,
                    placement.height_px,
                    true,
                );
            }
            if let (Some(gfx), Some(surface)) = (gfx, self.surface.as_mut()) {
                let _ = surface.resize(
                    gfx,
                    placement.width_px as u32,
                    placement.height_px as u32,
                    self.display.dpi,
                );
                self.last_region = None;
                let _ = self.render(gfx);
            }
        }

        /// Recreate DComp surface and clear cached GPU icon bitmaps after `DXGI_ERROR_DEVICE_REMOVED/RESET`.
        pub fn handle_device_lost_with_gfx(&mut self, gfx: &GraphicsContext) {
            self.renderer.clear_caches();
            if let Some(raw) = self.hwnd {
                let placement = compute_window_placement(
                    &self.dock_config,
                    &self.display,
                    &self.motion,
                    &self.items,
                );
                self.placement = Some(placement);
                let hwnd = HWND(raw as *mut c_void);
                if let Ok(surface) = CompositionSurface::new(
                    gfx,
                    hwnd,
                    placement.width_px as u32,
                    placement.height_px as u32,
                    self.display.dpi,
                ) {
                    self.surface = Some(surface);
                    self.last_region = None;
                    let _ = self.render(gfx);
                }
            }
        }

        /// Render only when state, layout, hover, or animation actually changed.
        pub fn render_if_dirty(&mut self, gfx: &GraphicsContext) -> Result<bool, String> {
            if !self.dirty || self.fullscreen_hidden {
                return Ok(false);
            }
            self.render(gfx)?;
            Ok(true)
        }

        /// Advance spring physics using an external high-resolution frame clock (called by
        /// `macora-shell`). Returns `true` if another frame is still needed.
        pub fn step_animation_frame(&mut self, gfx: &GraphicsContext) -> bool {
            let now = Instant::now();
            let dt = self
                .last_tick
                .map(|prev| now.duration_since(prev).as_secs_f32())
                .unwrap_or_else(|| self.motion.frame_interval_us() as f32 / 1_000_000.0)
                .clamp(0.001, 0.05);
            self.last_tick = Some(now);

            let still_moving = self.step_animations(dt);
            self.dirty = true;
            let _ = self.render(gfx);
            if !still_moving {
                self.last_tick = None;
                // Snap HRGN back tight once hover animation settles!
                self.apply_optimal_region(None);
            }
            still_moving
        }

        fn apply_optimal_region(&mut self, tooltip_rect: Option<RectF>) {
            let Some(raw) = self.hwnd else {
                return;
            };
            // While actively hovering or animating, use one stable expanded envelope covering
            // full wave + tooltip headroom so SetWindowRgn does NOT thrash DWM at 60 FPS!
            let spec = if (self.pointer_inside_dock || self.is_animating())
                && !self.is_effectively_auto_hidden()
            {
                let max_scale = self
                    .motion
                    .effective_max_magnification(self.dock_config.max_magnification);
                let extra = ((max_scale - 1.0) * self.dock_config.icon_size).max(0.0);
                let hover_pad = if self.dock_config.show_tooltips {
                    extra + 42.0
                } else {
                    extra + 14.0
                };
                let pill = self.layout.pill_rect;
                let expanded = match self.dock_config.position {
                    DockPosition::Bottom => RectF::new(
                        0.0,
                        (pill.y - hover_pad).max(0.0),
                        self.layout.window_width_dip,
                        self.layout.window_height_dip - (pill.y - hover_pad).max(0.0),
                    ),
                    DockPosition::Left => RectF::new(
                        0.0,
                        0.0,
                        (pill.right() + hover_pad).min(self.layout.window_width_dip),
                        self.layout.window_height_dip,
                    ),
                    DockPosition::Right => {
                        let left = (pill.x - hover_pad).max(0.0);
                        RectF::new(
                            left,
                            0.0,
                            self.layout.window_width_dip - left,
                            self.layout.window_height_dip,
                        )
                    }
                };
                DockRegionSpec {
                    rects: vec![layout::RegionRectPx {
                        left: macora_windows::dpi::dip_to_px(expanded.x, self.display.dpi).max(0),
                        top: macora_windows::dpi::dip_to_px(expanded.y, self.display.dpi).max(0),
                        right: macora_windows::dpi::dip_to_px(expanded.right(), self.display.dpi)
                            .min(macora_windows::dpi::dip_to_px(
                                self.layout.window_width_dip,
                                self.display.dpi,
                            )),
                        bottom: macora_windows::dpi::dip_to_px(expanded.bottom(), self.display.dpi)
                            .min(macora_windows::dpi::dip_to_px(
                                self.layout.window_height_dip,
                                self.display.dpi,
                            )),
                        radius_px: macora_windows::dpi::dip_to_px(
                            self.layout.corner_radius,
                            self.display.dpi,
                        )
                        .max(0),
                    }],
                }
            } else {
                compute_region_spec(
                    &self.layout,
                    tooltip_rect,
                    self.display.dpi,
                    self.is_effectively_auto_hidden(),
                )
            };

            if self.last_region.as_ref() != Some(&spec) {
                self.apply_window_region(HWND(raw as *mut c_void), &spec);
                self.last_region = Some(spec);
            }
        }

        /// Render the current Dock state and update the OS click-through `HRGN` if changed.
        /// Automatically resizes the overlay HWND and swapchain when item count or display changed.
        pub fn render(&mut self, gfx: &GraphicsContext) -> Result<(), String> {
            let Some(raw) = self.hwnd else {
                return Ok(());
            };
            if let (Some(placement), Some(surface)) = (self.placement, self.surface.as_mut()) {
                let target_w = placement.width_px.max(1) as u32;
                let target_h = placement.height_px.max(1) as u32;
                if (surface.width_px != target_w || surface.height_px != target_h)
                    && !self.fullscreen_hidden
                {
                    let hwnd = HWND(raw as *mut c_void);
                    set_window_bounds(
                        hwnd,
                        placement.x_px,
                        placement.y_px,
                        placement.width_px,
                        placement.height_px,
                        true,
                    );
                    let _ = surface.resize(gfx, target_w, target_h, self.display.dpi);
                    self.last_region = None;
                }
            }
            let Some(surface) = self.surface.as_ref() else {
                return Ok(());
            };
            if self.fullscreen_hidden {
                return Ok(());
            }
            let tooltip_rect = if self.is_effectively_auto_hidden() {
                None
            } else {
                self.renderer.measure_tooltip_rect(
                    gfx,
                    &self.theme,
                    &self.layout,
                    &self.items,
                    self.hovered_index,
                    self.dock_config.show_tooltips,
                )
            };

            let animating = self.is_animating();
            self.renderer.render_frame(
                gfx,
                surface,
                self.display.dpi,
                &self.theme,
                &self.layout,
                &self.items,
                self.hovered_index,
                tooltip_rect,
                animating,
            )?;
            self.dirty = false;

            self.apply_optimal_region(tooltip_rect);
            Ok(())
        }

        fn apply_window_region(&self, hwnd: HWND, spec: &DockRegionSpec) {
            let Some(first) = spec.rects.first() else {
                return;
            };
            unsafe {
                let combined = CreateRoundRectRgn(
                    first.left,
                    first.top,
                    first.right,
                    first.bottom,
                    first.radius_px * 2,
                    first.radius_px * 2,
                );
                if combined.0.is_null() {
                    return;
                }
                for rect in spec.rects.iter().skip(1) {
                    let next = CreateRoundRectRgn(
                        rect.left,
                        rect.top,
                        rect.right,
                        rect.bottom,
                        rect.radius_px * 2,
                        rect.radius_px * 2,
                    );
                    if !next.0.is_null() {
                        let _ = CombineRgn(Some(combined), Some(combined), Some(next), RGN_OR);
                        let _ = DeleteObject(HGDIOBJ(next.0));
                    }
                }
                // On success, Windows takes ownership of `combined`; only delete on failure (0).
                if SetWindowRgn(hwnd, Some(combined), false) == 0 {
                    let _ = DeleteObject(HGDIOBJ(combined.0));
                }
            }
        }

        fn ensure_anim_timer(&mut self) {
            if self.use_external_frame_clock
                || self.timer_active
                || !self.motion.allows_continuous_animation()
            {
                return;
            }
            if let Some(raw) = self.hwnd {
                let interval = self.motion.frame_interval_ms().max(8);
                unsafe {
                    if SetTimer(Some(HWND(raw as *mut c_void)), DOCK_ANIM_TIMER_ID, interval, None)
                        != 0
                    {
                        self.timer_active = true;
                        self.last_tick = Some(Instant::now());
                    }
                }
            }
        }

        pub(crate) fn kill_anim_timer(&mut self) {
            if !self.timer_active {
                return;
            }
            if let Some(raw) = self.hwnd {
                unsafe {
                    let _ = KillTimer(Some(HWND(raw as *mut c_void)), DOCK_ANIM_TIMER_ID);
                }
            }
            self.timer_active = false;
            self.last_tick = None;
        }

        /// Advance spring animations for `DOCK_ANIM_TIMER_ID`, re-render, and kill the timer
        /// immediately once all springs converge to 0% idle CPU.
        pub fn on_timer(&mut self, gfx: &GraphicsContext, timer_id: usize) -> bool {
            if timer_id != DOCK_ANIM_TIMER_ID {
                return false;
            }
            let now = Instant::now();
            let dt = self
                .last_tick
                .map(|prev| now.duration_since(prev).as_secs_f32())
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            self.last_tick = Some(now);

            let still_moving = self.step_animations(dt);
            let _ = self.render(gfx);
            if !still_moving {
                self.kill_anim_timer();
            }
            true
        }

        fn track_mouse_leave(&mut self, hwnd: HWND) {
            if self.mouse_tracking {
                return;
            }
            let mut tme = TRACKMOUSEEVENT {
                cbSize: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                if TrackMouseEvent(&mut tme).is_ok() {
                    self.mouse_tracking = true;
                }
            }
        }

        fn point_from_lparam(lparam: isize) -> (i32, i32) {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            (x, y)
        }

        /// Dispatch a Win32 message destined for the Dock overlay HWND.
        /// Returns `Some(lresult)` when handled, or `None` to delegate to `DefWindowProcW`.
        pub fn handle_message(
            &mut self,
            gfx: &GraphicsContext,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> Option<isize> {
            if self.in_wndproc {
                return None;
            }
            let Some(raw) = self.hwnd else {
                return None;
            };
            self.in_wndproc = true;
            let hwnd = HWND(raw as *mut c_void);
            let result = self.handle_message_inner(gfx, hwnd, msg, wparam, lparam);
            self.in_wndproc = false;
            result
        }

        fn handle_message_inner(
            &mut self,
            gfx: &GraphicsContext,
            hwnd: HWND,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> Option<isize> {
            match msg {
                WM_NCHITTEST => {
                    let (sx, sy) = Self::point_from_lparam(lparam);
                    let mut pt = POINT { x: sx, y: sy };
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut pt);
                    }
                    let lx = px_to_dip(pt.x, self.display.dpi);
                    let ly = px_to_dip(pt.y, self.display.dpi);
                    if is_cursor_in_dock(&self.layout, lx, ly, self.is_effectively_auto_hidden()) {
                        Some(HTCLIENT as isize)
                    } else {
                        Some(HTNOWHERE as isize)
                    }
                }
                WM_SETCURSOR => {
                    let cursor = if self.hovered_index.is_some() {
                        IDC_HAND
                    } else {
                        IDC_ARROW
                    };
                    unsafe {
                        if let Ok(hcur) = LoadCursorW(None, cursor) {
                            SetCursor(Some(hcur));
                        }
                    }
                    Some(1)
                }
                WM_MOUSEMOVE => {
                    if self.in_menu {
                        return Some(0);
                    }
                    self.track_mouse_leave(hwnd);
                    let (cx, cy) = Self::point_from_lparam(lparam);
                    let lx = px_to_dip(cx, self.display.dpi);
                    let ly = px_to_dip(cy, self.display.dpi);
                    self.cursor_local_dip = Some((lx, ly));

                    let was_inside = self.pointer_inside_dock;
                    let inside =
                        is_cursor_in_dock(&self.layout, lx, ly, self.is_effectively_auto_hidden());
                    self.pointer_inside_dock = inside;

                    if self.dock_config.auto_hide {
                        self.hide_spring.target = if inside { 0.0 } else { 1.0 };
                    }
                    self.update_spring_targets();
                    self.dirty = true;

                    if !self.motion.allows_continuous_animation() {
                        // Reduced motion: snap immediately with zero timer frames.
                        self.recompute_layout();
                        let _ = self.render(gfx);
                    } else if was_inside || inside {
                        // Update hovered item / tooltip state without blocking WM_MOUSEMOVE on GPU Present.
                        self.recompute_layout();
                        if !self.use_external_frame_clock {
                            self.ensure_anim_timer();
                        }
                    }
                    Some(0)
                }
                WM_MOUSELEAVE_CODE | WM_CANCELMODE => {
                    self.mouse_tracking = false;
                    if self.in_menu {
                        return Some(0);
                    }
                    self.pointer_inside_dock = false;
                    self.cursor_local_dip = None;
                    self.hovered_index = None;
                    if self.dock_config.auto_hide {
                        self.hide_spring.target = 1.0;
                    }
                    self.update_spring_targets();
                    self.dirty = true;
                    if !self.motion.allows_continuous_animation() {
                        self.recompute_layout();
                        let _ = self.render(gfx);
                    } else if self.is_animating() {
                        if !self.use_external_frame_clock {
                            self.ensure_anim_timer();
                        }
                    } else {
                        self.recompute_layout();
                        let _ = self.render(gfx);
                    }
                    Some(0)
                }
                WM_LBUTTONUP => {
                    if self.in_menu {
                        return Some(0);
                    }
                    let (cx, cy) = Self::point_from_lparam(lparam);
                    let lx = px_to_dip(cx, self.display.dpi);
                    let ly = px_to_dip(cy, self.display.dpi);
                    if let Some(idx) = hit_test_item(&self.layout, lx, ly) {
                        self.activate_item(idx);
                    }
                    Some(0)
                }
                WM_RBUTTONUP => {
                    let (cx, cy) = Self::point_from_lparam(lparam);
                    let lx = px_to_dip(cx, self.display.dpi);
                    let ly = px_to_dip(cy, self.display.dpi);
                    let hit = hit_test_item(&self.layout, lx, ly);
                    self.open_item_context_menu(hwnd, hit);
                    Some(0)
                }
                WM_TIMER => {
                    if self.on_timer(gfx, wparam) {
                        Some(0)
                    } else {
                        None
                    }
                }
                WM_DISPLAYCHANGE | WM_DPICHANGED => {
                    let metrics = monitor_metrics_for_window(hwnd);
                    self.update_display(metrics);
                    self.sync_window_placement_and_surface(Some(gfx));
                    Some(0)
                }
                WM_DESTROY => {
                    self.kill_anim_timer();
                    self.hwnd = None;
                    self.surface = None;
                    self.state = ModuleState::Stopped;
                    Some(0)
                }
                _ => None,
            }
        }

        fn open_item_context_menu(&mut self, hwnd: HWND, item_index: Option<usize>) {
            let item = item_index.and_then(|i| self.items.get(i).cloned());
            let mut menu: Vec<MenuItem<'_>> = Vec::new();

            let open_label = match item.as_ref() {
                Some(it) if it.is_trash() => "Open Recycle Bin",
                Some(it) if it.is_running => "Focus Window",
                Some(_) => "Open",
                None => "",
            };
            let has_item = item.is_some();
            let is_pinned = item.as_ref().map(|i| i.is_pinned()).unwrap_or(false);
            let is_sys = item.as_ref().map(|i| i.is_system_item()).unwrap_or(false);
            let file_loc = item.as_ref().and_then(|i| i.file_location_target());
            let file_exists = file_loc
                .as_deref()
                .map(|p| std::path::Path::new(p).exists())
                .unwrap_or(false);

            if has_item {
                menu.push(MenuItem::Action {
                    id: MENU_OPEN_FOCUS,
                    label: open_label,
                    checked: false,
                });
                if is_pinned {
                    menu.push(MenuItem::Action {
                        id: MENU_NEW_INSTANCE,
                        label: "New Instance",
                        checked: false,
                    });
                }
                if file_exists {
                    menu.push(MenuItem::Action {
                        id: MENU_OPEN_LOCATION,
                        label: "Open File Location",
                        checked: false,
                    });
                }
                if !is_sys {
                    menu.push(MenuItem::Separator);
                    menu.push(MenuItem::Action {
                        id: MENU_TOGGLE_PIN,
                        label: if is_pinned {
                            "Remove from Dock"
                        } else {
                            "Pin to Dock"
                        },
                        checked: false,
                    });
                }
                menu.push(MenuItem::Separator);
            }

            menu.push(MenuItem::Action {
                id: MENU_SETTINGS,
                label: "MACORA Settings...",
                checked: false,
            });
            menu.push(MenuItem::Action {
                id: MENU_EXIT,
                label: "Exit MACORA",
                checked: false,
            });

            self.in_menu = true;
            let chosen = show_context_menu(hwnd, &menu);
            self.in_menu = false;

            let Some(cmd) = chosen else {
                return;
            };
            match cmd {
                MENU_OPEN_FOCUS => {
                    if let Some(idx) = item_index {
                        self.activate_item(idx);
                    }
                }
                MENU_NEW_INSTANCE => {
                    if let Some(model::DockItemKind::Pinned { app, .. }) =
                        item.as_ref().map(|i| &i.kind)
                    {
                        self.execute_or_queue_action(DockAction::Launch {
                            target: app.target.clone(),
                            args: app.args.clone(),
                            label: app.name.clone(),
                        });
                    }
                }
                MENU_OPEN_LOCATION => {
                    if let Some(path) = file_loc {
                        self.execute_or_queue_action(DockAction::OpenFileLocation(path));
                    }
                }
                MENU_TOGGLE_PIN => {
                    if let Some(it) = item {
                        match it.kind {
                            model::DockItemKind::Pinned { app, .. } => {
                                self.execute_or_queue_action(DockAction::TogglePin {
                                    app,
                                    pin: false,
                                });
                            }
                            model::DockItemKind::RunningOnly { entry } => {
                                self.execute_or_queue_action(DockAction::TogglePin {
                                    app: pinned_app_from_entry(&entry),
                                    pin: true,
                                });
                            }
                            model::DockItemKind::ControlCenter
                            | model::DockItemKind::Notifications
                            | model::DockItemKind::Trash => {}
                        }
                    }
                }
                MENU_SETTINGS => self.pending_actions.push(DockAction::OpenSettings),
                MENU_EXIT => self.pending_actions.push(DockAction::ExitRequested),
                _ => {}
            }
        }
    }
}

#[cfg(windows)]
impl Drop for FloatingDock {
    fn drop(&mut self) {
        self.destroy_window();
    }
}

impl MacoraModule for FloatingDock {
    fn id(&self) -> ModuleId {
        ModuleId::Dock
    }

    fn state(&self) -> ModuleState {
        self.state.clone()
    }

    fn start(&mut self, config: &MacoraConfig) -> Result<(), String> {
        self.update_config(config);
        self.state = ModuleState::Running;
        Ok(())
    }

    fn stop(&mut self) {
        #[cfg(windows)]
        self.destroy_window();
        self.state = ModuleState::Stopped;
    }

    fn on_config_updated(&mut self, config: &MacoraConfig) {
        self.update_config(config);
        #[cfg(windows)]
        self.sync_window_placement_and_surface(None);
    }

    fn on_event(&mut self, event: &ShellEvent) {
        match event {
            ShellEvent::WindowsUpdated(list) => self.update_windows(list.clone()),
            ShellEvent::DisplayChanged(display) => self.update_display(*display),
            ShellEvent::FullscreenChanged(full) => self.set_fullscreen_hidden(*full),
            ShellEvent::ConfigReloaded(cfg) => self.on_config_updated(cfg),
            _ => {}
        }
    }
}
