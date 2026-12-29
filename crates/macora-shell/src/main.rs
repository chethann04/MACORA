//! Project MACORA Desktop Core (`macora-shell`, Module A orchestrator).
//!
//! Coordinates the single shared D3D11/D2D/DWrite/DComp device, Floating Dock (Module B),
//! Top Menu Bar (Module C), system tray icon, global hotkeys, WinEvent hooks, config
//! persistence, theme/DPI/power/audio reactions, device-lost recovery, and graceful exit.

mod sys;

use macora_config::{
    MacoraConfig, PinnedApp, ReducedMotionPolicy, ThemeMode, default_config_dir,
    default_config_path,
};
use macora_control_center::{ControlCenter, ControlCenterAction, VolumePopover};
use macora_settings::{SettingsAction, SettingsWindow};
use macora_siri::{SiriAction, SiriOverlay};
use macora_spotlight::{SpotlightAction, SpotlightOverlay};
use macora_core::{
    AudioSnapshot, BluetoothSnapshot, BrightnessSnapshot, DisplayMetrics, EffectiveMotionPolicy,
    MacoraModule, ModuleId, ModuleRegistry, ModuleState, NetworkSnapshot, PowerSnapshot,
    SystemMotionState, ThemeTokens, WindowEntry, init_logging,
};
use macora_dock::{DockAction, FloatingDock};
use macora_menubar::{MENUBAR_WINDOW_CLASS, MenuBarAction, MenuItemId, TopMenuBar};
use macora_windows::{
    audio, bluetooth, brightness, dpi, dwm, graphics, hooks, hotkey, network, power, shell_apps,
    tray, window,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;

use sys::CliOptions;

const SINGLE_INSTANCE_MUTEX: &str = r"Local\MACORA.Shell.SingleInstance";
const CONTROLLER_WINDOW_CLASS: &str = "MACORA.ShellController";

const TRAY_ICON_ID: u32 = 1;
const HOTKEY_ID_EMERGENCY_EXIT: i32 = 1;
const HOTKEY_ID_TOGGLE_DOCK: i32 = 2;
const HOTKEY_ID_SPOTLIGHT: i32 = 3;
const HOTKEY_ID_SIRI: i32 = 4;
const HOTKEY_ID_SETTINGS: i32 = 5;

// Custom controller window messages (`WM_APP` range).
const WM_MACORA_TRAY: u32 = 0x8000 + 1;
const WM_MACORA_WINEVENT: u32 = 0x8000 + 2;
const WM_MACORA_DRAIN_ACTIONS: u32 = 0x8000 + 3;
const WM_MACORA_DEVICE_LOST: u32 = 0x8000 + 4;

// Controller timers.
const TIMER_WINEVENT_DEBOUNCE: usize = 1;
const TIMER_HOUSEKEEPING: usize = 2;
const TIMER_SMOKE_EXIT: usize = 3;
const TIMER_SIRI_POLL: usize = 4;

const WINEVENT_DEBOUNCE_MS: u32 = 50;
const HOUSEKEEPING_INTERVAL_MS: u32 = 15_000;
const MAX_DEVICE_LOST_RECOVERIES: u32 = 5;

// Tray context menu command IDs.
const TRAY_CMD_TOGGLE_DOCK: u32 = 1;
const TRAY_CMD_TOGGLE_MENUBAR: u32 = 2;
const TRAY_CMD_TOGGLE_THEME: u32 = 3;
const TRAY_CMD_RELOAD_CONFIG: u32 = 4;
const TRAY_CMD_OPEN_CONFIG_DIR: u32 = 5;
const TRAY_CMD_ABOUT: u32 = 6;
const TRAY_CMD_EXIT: u32 = 7;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match CliOptions::parse(args) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("error: {err}\n\n{}", sys::help_text());
            std::process::exit(2);
        }
    };

    if opts.show_help {
        println!("{}", sys::help_text());
        return;
    }
    if opts.show_version {
        println!("macora-shell {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    #[cfg(windows)]
    if let Err(err) = win_shell::run(opts) {
        tracing::error!(error = %err, "MACORA shell exited with error");
        eprintln!("macora-shell error: {err}");
        std::process::exit(1);
    }

    #[cfg(not(windows))]
    {
        let _ = opts;
        eprintln!("macora-shell requires Windows (Win32 / DirectComposition).");
    }
}

#[cfg(windows)]
mod win_shell {
    use super::*;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW,
        INFINITE, SetWaitableTimer, TIMER_ALL_ACCESS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA,
        GetMessageW, GetWindowLongPtrW, HWND_MESSAGE, KillTimer, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC,
        PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, QS_ALLINPUT, SetTimer,
        SetWindowLongPtrW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
        WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_POWERBROADCAST, WM_QUIT, WM_RBUTTONUP,
        WM_SETTINGCHANGE, WM_TIMER,
    };
    use std::time::{Duration, Instant};
    use windows_core::PCWSTR;

    struct TimerHandleGuard(HANDLE);
    impl Drop for TimerHandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CancelWaitableTimer(self.0);
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn arm_waitable_timer(timer: HANDLE, delay_us: u64) -> bool {
        // Negative relative due time in 100-ns units; lperiod = 0 (one-shot, no runaway spam).
        let due_100ns = -((delay_us.max(1_000) as i64).saturating_mul(10));
        unsafe { SetWaitableTimer(timer, &due_100ns, 0, None, None, false).is_ok() }
    }

    struct ShellState {
        opts: CliOptions,
        config: MacoraConfig,
        config_path: PathBuf,
        display: DisplayMetrics,
        power: PowerSnapshot,
        network: NetworkSnapshot,
        bluetooth_state: BluetoothSnapshot,
        brightness_ctrl: Option<brightness::BrightnessController>,
        brightness_state: BrightnessSnapshot,
        audio_state: AudioSnapshot,
        audio_ctrl: Option<audio::AudioController>,
        theme: ThemeTokens,
        motion: EffectiveMotionPolicy,
        windows: Vec<WindowEntry>,
        foreground: Option<WindowEntry>,
        fullscreen: bool,
        dock_user_visible: bool,
        menubar_user_visible: bool,
        registry: ModuleRegistry,
        gfx: Option<graphics::GraphicsContext>,
        controller_hwnd: HWND,
        menubar: TopMenuBar,
        dock: FloatingDock,
        control_center: ControlCenter,
        volume_popover: VolumePopover,
        siri: SiriOverlay,
        spotlight: SpotlightOverlay,
        settings: SettingsWindow,
        siri_poll_active: bool,
        tray: Option<tray::TrayIcon>,
        hotkeys: Vec<hotkey::HotkeyGuard>,
        hook_guard: Option<hooks::WinEventHookGuard>,
        taskbar_created_msg: u32,
        drain_queued: bool,
        device_lost_queued: bool,
        device_lost_recoveries: u32,
        shutting_down: bool,
        exit_logged: bool,
    }

    pub fn run(opts: CliOptions) -> Result<(), String> {
        // 1. Per-Monitor DPI v2 BEFORE any window creation or display metrics query.
        dpi::enable_per_monitor_dpi_v2();

        // 2. Crash-safe rolling log + panic hook (takes tracing EnvFilter, not crate name).
        let _log_guard = init_logging("info");

        // 3. Single-instance safety check.
        let _instance = match sys::SingleInstanceGuard::acquire(SINGLE_INSTANCE_MUTEX)? {
            sys::InstanceAcquire::Primary(guard) => guard,
            sys::InstanceAcquire::AlreadyRunning => {
                tracing::warn!("another macora-shell instance is already running; exiting cleanly");
                eprintln!("MACORA is already running in this session.");
                return Ok(());
            }
        };

        // 4. STA COM initialization for Core Audio & Shell APIs.
        let _com_guard = audio::ComGuard::init_sta();

        // 5. Load TOML configuration with corruption backup & safe defaults fallback.
        let outcome = match MacoraConfig::load_default() {
            Ok(o) => o,
            Err(err) => {
                tracing::error!(error = %err, "failed to load config; using in-memory defaults");
                macora_config::LoadOutcome {
                    config: MacoraConfig::default(),
                    path: default_config_path().unwrap_or_else(|| PathBuf::from("config.toml")),
                    created_default: false,
                    recovered_from_corruption: false,
                    backup_path: None,
                }
            }
        };
        if outcome.created_default {
            tracing::info!(path = %outcome.path.display(), "created default MACORA configuration");
        }
        if outcome.recovered_from_corruption {
            tracing::warn!(
                path = %outcome.path.display(),
                backup = ?outcome.backup_path,
                "config was corrupted and recovered from defaults"
            );
        }

        let config = outcome.config;
        let config_path = outcome.path;

        // 6. Query initial system state.
        let display = dpi::primary_display_metrics();
        let system_dark = dwm::system_prefers_dark();
        let system_transparency = dwm::system_transparency_enabled();
        let system_reduced_motion = dwm::system_prefers_reduced_motion();
        let power_state = power::query_power_status();
        let net_state = network::query_wifi_status();
        let bt_state = bluetooth::query_bluetooth_status();
        let brightness_ctrl = Some(brightness::BrightnessController::new());
        let brightness_state = brightness_ctrl
            .as_ref()
            .map(|c| c.snapshot())
            .unwrap_or_default();
        let audio_ctrl = match audio::AudioController::open_default() {
            Ok(ctrl) => Some(ctrl),
            Err(err) => {
                tracing::warn!(error = %err, "default audio endpoint unavailable; volume controls degraded");
                None
            }
        };
        let audio_state = audio_ctrl.as_ref().map(|c| c.snapshot()).unwrap_or_default();
        let initial_windows = window::enumerate_taskbar_windows();
        let initial_fg = window::foreground_window_entry();
        let initial_fullscreen = window::is_foreground_fullscreen(&display);

        let theme = ThemeTokens::resolve(&config.appearance, system_dark, system_transparency);
        let motion = EffectiveMotionPolicy::resolve(
            &config.performance,
            SystemMotionState {
                prefers_reduced_motion: system_reduced_motion,
                on_battery: !power_state.on_ac,
                battery_saver: power_state.battery_saver,
            },
            display.refresh_hz,
        );

        let mut registry = ModuleRegistry::new();
        registry.set_state(ModuleId::Core, ModuleState::Running);

        // 7. Create one shared D3D11/D2D/DWrite/DComp device across all modules.
        let gfx = graphics::GraphicsContext::new()
            .map_err(|e| format!("failed to initialize shared GraphicsContext: {e}"))?;

        let taskbar_created_msg = tray::register_taskbar_created_message();

        let dock_user_visible = config.modules.dock && config.dock.enabled;
        let menubar_user_visible = config.modules.menu_bar && config.menu_bar.enabled;

        let mut menubar = TopMenuBar::new(&config, theme, display);
        menubar.update_foreground(initial_fg.clone());
        menubar.update_power(power_state);
        menubar.update_audio(audio_state);
        menubar.update_network(net_state.clone());
        menubar.update_bluetooth(bt_state);
        menubar.set_fullscreen_hidden(initial_fullscreen || !menubar_user_visible);

        let mut dock = FloatingDock::new(&config, theme, motion, display);
        dock.update_windows(initial_windows.clone());
        dock.set_fullscreen_hidden(initial_fullscreen || !dock_user_visible);

        let mut control_center = ControlCenter::new(theme, display);
        control_center.sync_state(
            theme,
            display,
            net_state.clone(),
            bt_state,
            power_state,
            audio_state,
            brightness_state,
            motion.reduced_motion,
        );
        let mut volume_popover = VolumePopover::new(theme, display);
        volume_popover.sync_state(theme, display, audio_state);

        let siri = SiriOverlay::new(config.siri.clone(), theme, display);
        let mut spotlight = SpotlightOverlay::new(config.spotlight.clone(), theme, display);
        spotlight.set_apps(shell_apps::discover_start_menu_apps());
        let settings = SettingsWindow::new(config.clone(), theme, display);

        let state = Rc::new(RefCell::new(ShellState {
            opts: opts.clone(),
            config,
            config_path,
            display,
            power: power_state,
            network: net_state,
            bluetooth_state: bt_state,
            brightness_ctrl,
            brightness_state,
            audio_state,
            audio_ctrl,
            theme,
            motion,
            windows: initial_windows,
            foreground: initial_fg,
            fullscreen: initial_fullscreen,
            dock_user_visible,
            menubar_user_visible,
            registry,
            gfx: Some(gfx),
            controller_hwnd: HWND::default(),
            menubar,
            dock,
            control_center,
            volume_popover,
            siri,
            spotlight,
            settings,
            siri_poll_active: false,
            tray: None,
            hotkeys: Vec::new(),
            hook_guard: None,
            taskbar_created_msg,
            drain_queued: false,
            device_lost_queued: false,
            device_lost_recoveries: 0,
            shutting_down: false,
            exit_logged: false,
        }));

        let state_ptr = Rc::as_ptr(&state) as *const c_void;

        // 8. Register and create hidden message-only controller window.
        window::register_window_class(CONTROLLER_WINDOW_CLASS, Some(controller_wnd_proc))
            .map_err(|e| format!("register controller class failed: {e}"))?;
        let controller_hwnd = create_message_only_window(CONTROLLER_WINDOW_CLASS, state_ptr)
            .map_err(|e| format!("create message-only controller window failed: {e}"))?;

        {
            let mut st = state.borrow_mut();
            st.controller_hwnd = controller_hwnd;

            // System tray icon.
            match tray::TrayIcon::new(
                controller_hwnd,
                TRAY_ICON_ID,
                WM_MACORA_TRAY,
                "MACORA Desktop Companion",
            ) {
                Ok(t) => st.tray = Some(t),
                Err(err) => {
                    tracing::warn!(error = %err, "failed to create system tray icon; continuing");
                }
            }

            // Global hotkeys (non-fatal if already taken by another app).
            register_hotkeys(&mut st);

            // Low-frequency housekeeping timer (15s fallback refresh for power/audio/theme).
            unsafe {
                let _ = SetTimer(
                    Some(controller_hwnd),
                    TIMER_HOUSEKEEPING,
                    HOUSEKEEPING_INTERVAL_MS,
                    None,
                );
            }

            // Optional smoke-test / timed exit timer.
            if let Some(secs) = opts.effective_exit_secs() {
                let ms = (secs.saturating_mul(1000)).min(u32::MAX as u64) as u32;
                unsafe {
                    let _ = SetTimer(Some(controller_hwnd), TIMER_SMOKE_EXIT, ms, None);
                }
            }

            // Initialize Top Menu Bar (Module C).
            if st.menubar_user_visible {
                init_menubar_window(&mut st, state_ptr);
            } else {
                st.registry.set_state(ModuleId::MenuBar, ModuleState::Disabled);
            }

            // Initialize Floating Dock (Module B).
            if st.dock_user_visible {
                init_dock_window(&mut st, state_ptr);
            } else {
                st.registry.set_state(ModuleId::Dock, ModuleState::Disabled);
            }

            // Initialize Control Center (Module F) and compact Volume popover (hidden until clicked).
            {
                let st_ref = &mut *st;
                if let Some(ref gfx) = st_ref.gfx {
                    match st_ref.control_center.init_window(gfx, Some(control_center_wnd_proc), state_ptr) {
                        Ok(hwnd) => {
                            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize); }
                            st_ref.registry.set_state(ModuleId::ControlCenter, ModuleState::Running);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "failed to init Control Center window");
                        }
                    }
                    if let Ok(hwnd) = st_ref.volume_popover.init_window(gfx, Some(volume_popover_wnd_proc), state_ptr) {
                        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize); }
                    }
                    if let Ok(hwnd) = st_ref.siri.init_window(gfx, Some(siri_wnd_proc), state_ptr) {
                        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize); }
                    }
                    if let Ok(hwnd) = st_ref.spotlight.init_window(gfx, Some(spotlight_wnd_proc), state_ptr) {
                        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize); }
                        st_ref.registry.set_state(ModuleId::Spotlight, ModuleState::Running);
                    }
                    if let Ok(hwnd) = st_ref.settings.init_window(gfx, Some(settings_wnd_proc), state_ptr) {
                        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize); }
                    }
                }
            }

            // Install out-of-context WinEvent hooks (only forward relevant window events).
            let target_raw = controller_hwnd.0 as isize;
            let hook_guard = hooks::WinEventHookGuard::install(move |event, hwnd| {
                if !is_relevant_win_event(event) {
                    return;
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(target_raw as *mut c_void)),
                        WM_MACORA_WINEVENT,
                        WPARAM(event as usize),
                        LPARAM(hwnd),
                    );
                }
            });
            if !hook_guard.is_active() {
                tracing::warn!("WinEvent hooks did not activate; relying on housekeeping fallback");
            }
            st.hook_guard = Some(hook_guard);

            let mem = sys::query_memory_stats();
            let menubar_ok = st.menubar.hwnd().is_some();
            let dock_ok = st.dock.hwnd().is_some();
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                os = %sys::query_os_version_string(),
                config_path = %st.config_path.display(),
                width_px = st.display.width_px,
                height_px = st.display.height_px,
                dpi = st.display.dpi,
                refresh_hz = st.display.refresh_hz,
                dark_mode = st.theme.palette.is_dark,
                reduced_motion = st.motion.reduced_motion,
                battery_friendly = st.motion.battery_friendly,
                on_ac = st.power.on_ac,
                battery_pct = ?st.power.battery_percent,
                audio_available = st.audio_state.available,
                audio_pct = (st.audio_state.volume_scalar * 100.0).round() as i32,
                windows = st.windows.len(),
                fullscreen = st.fullscreen,
                menubar_active = menubar_ok,
                dock_active = dock_ok,
                ws_mb = format_args!("{:.2}", mem.working_set_mb()),
                private_mb = format_args!("{:.2}", mem.private_mb()),
                "MACORA Desktop Core started"
            );

            if opts.smoke_test || opts.effective_exit_secs().is_some() {
                println!(
                    "MACORA startup: {} | display={}x{}@{}Hz dpi={} | menubar={} dock={} | windows={} | dark={} | ac={} | audio={} ({:.0}%)",
                    mem,
                    st.display.width_px,
                    st.display.height_px,
                    st.display.refresh_hz,
                    st.display.dpi,
                    menubar_ok,
                    dock_ok,
                    st.windows.len(),
                    st.theme.palette.is_dark,
                    st.power.on_ac,
                    st.audio_state.available,
                    st.audio_state.volume_scalar * 100.0
                );
            }
        }

        // 9. Win32 STA message loop with high-resolution waitable timer frame pacing
        //    (active ONLY while the Dock is animating -> 0.0% idle CPU & zero global timer penalty).
        let frame_timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .ok()
            .map(TimerHandleGuard)
        };
        if frame_timer.is_some() {
            state.borrow_mut().dock.use_external_frame_clock = true;
            tracing::info!("high-resolution waitable timer enabled for animation pacing");
        } else {
            tracing::warn!("high-res waitable timer unavailable; falling back to SetTimer");
        }

        let mut msg = MSG::default();
        let mut timer_armed = false;
        let mut next_deadline: Option<Instant> = None;

        'main_loop: loop {
            let wants_frame = {
                let st = state.borrow();
                !st.shutting_down && st.dock_user_visible && st.dock.needs_animation_frame()
            };

            if let Some(ref timer) = frame_timer {
                if wants_frame && !timer_armed {
                    let interval_us = {
                        let st = state.borrow();
                        st.motion.frame_interval_us().max(4_000)
                    };
                    let now = Instant::now();
                    let target = next_deadline
                        .filter(|&d| d > now)
                        .unwrap_or_else(|| now + Duration::from_micros(1_000));
                    let wait_us = target.duration_since(now).as_micros().max(1_000) as u64;
                    if arm_waitable_timer(timer.0, wait_us.min(interval_us)) {
                        timer_armed = true;
                        next_deadline = Some(target);
                    }
                } else if !wants_frame && timer_armed {
                    unsafe {
                        let _ = CancelWaitableTimer(timer.0);
                    }
                    timer_armed = false;
                    next_deadline = None;
                }
            }

            let timer_fired = if let (Some(timer), true) = (&frame_timer, timer_armed) {
                let wait_res = unsafe {
                    MsgWaitForMultipleObjectsEx(
                        Some(&[timer.0]),
                        INFINITE,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    )
                };
                if wait_res == WAIT_OBJECT_0 {
                    timer_armed = false;
                    true
                } else if wait_res == windows::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                    false
                } else {
                    false
                }
            } else {
                // Completely idle: sleep deep in kernel via GetMessageW (0% CPU).
                let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                if ret.0 <= 0 {
                    if ret.0 == -1 {
                        tracing::error!("GetMessageW returned -1; exiting message loop");
                    }
                    break 'main_loop;
                }
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                false
            };

            // Coalesce all queued input/paint/timer messages before advancing animation.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                if msg.message == WM_QUIT {
                    break 'main_loop;
                }
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            if timer_fired {
                let (still_moving, interval_us) = {
                    let mut st = state.borrow_mut();
                    let interval = st.motion.frame_interval_us().max(4_000);
                    if st.shutting_down || !st.dock_user_visible {
                        (false, interval)
                    } else {
                        let st_ref = &mut *st;
                        let moving = if let Some(ref gfx) = st_ref.gfx {
                            st_ref.dock.step_animation_frame(gfx)
                        } else {
                            false
                        };
                        check_device_lost(&mut st);
                        (moving, interval)
                    }
                };
                if still_moving {
                    if let Some(ref timer) = frame_timer {
                        let now = Instant::now();
                        let step = Duration::from_micros(interval_us);
                        let deadline = match next_deadline {
                            Some(prev) if prev + step > now => prev + step,
                            _ => now + step,
                        };
                        let wait_us = deadline.duration_since(now).as_micros().max(1_000) as u64;
                        if arm_waitable_timer(timer.0, wait_us) {
                            timer_armed = true;
                            next_deadline = Some(deadline);
                        }
                    }
                } else {
                    next_deadline = None;
                }
            }
        }

        drop(frame_timer);

        // 10. Guaranteed teardown order (even if exited directly via WM_QUIT).
        teardown(&state);
        Ok(())
    }

    fn is_relevant_win_event(event: u32) -> bool {
        matches!(
            event,
            hooks::WIN_EVENT_FOREGROUND
                | hooks::WIN_EVENT_DESTROY
                | hooks::WIN_EVENT_SHOW
                | hooks::WIN_EVENT_HIDE
                | hooks::WIN_EVENT_NAMECHANGE
        )
    }

    fn create_message_only_window(
        class_name: &str,
        user_data: *const c_void,
    ) -> Result<HWND, macora_windows::WinError> {
        let class_w = window::to_wide_null(class_name);
        let title_w = window::to_wide_null("MACORA Controller");
        unsafe {
            let hmodule = GetModuleHandleW(PCWSTR::null())?;
            let hinstance = HINSTANCE(hmodule.0);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                Some(user_data),
            )?;
            Ok(hwnd)
        }
    }

    fn register_hotkeys(st: &mut ShellState) {
        st.hotkeys.clear();
        let specs = [
            (
                HOTKEY_ID_EMERGENCY_EXIT,
                st.config.shortcuts.emergency_exit.clone(),
                "emergency_exit",
            ),
            (
                HOTKEY_ID_TOGGLE_DOCK,
                st.config.shortcuts.toggle_dock.clone(),
                "toggle_dock",
            ),
            (
                HOTKEY_ID_SPOTLIGHT,
                st.config.shortcuts.spotlight.clone(),
                "spotlight",
            ),
            (
                HOTKEY_ID_SIRI,
                st.config.shortcuts.siri.clone(),
                "siri",
            ),
            (
                HOTKEY_ID_SETTINGS,
                st.config.shortcuts.settings.clone(),
                "settings",
            ),
        ];
        for (id, spec, label) in specs {
            if spec.trim().is_empty() {
                continue;
            }
            match hotkey::HotkeyGuard::register(Some(st.controller_hwnd), id, &spec) {
                Ok(guard) => {
                    tracing::info!(hotkey = label, spec = %spec, "registered global hotkey");
                    st.hotkeys.push(guard);
                }
                Err(err) => {
                    tracing::warn!(hotkey = label, spec = %spec, error = %err, "global hotkey unavailable");
                }
            }
        }
    }

    fn init_menubar_window(st: &mut ShellState, state_ptr: *const c_void) {
        if st.menubar.hwnd().is_some() {
            return;
        }
        let Some(ref gfx) = st.gfx else {
            return;
        };
        let mut cfg = st.config.clone();
        cfg.menu_bar.enabled = st.menubar_user_visible;
        let _ = st.menubar.start(&cfg);
        match st.menubar.init_window(
            gfx,
            MENUBAR_WINDOW_CLASS,
            Some(menubar_wnd_proc),
            state_ptr,
        ) {
            Ok(hwnd) => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
                }
                st.registry.set_state(ModuleId::MenuBar, ModuleState::Running);
                if st.fullscreen || !st.menubar_user_visible {
                    st.menubar.set_fullscreen_hidden(true);
                }
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to initialize Top Menu Bar window");
                st.registry
                    .set_state(ModuleId::MenuBar, ModuleState::Degraded(err.to_string()));
            }
        }
    }

    fn init_dock_window(st: &mut ShellState, state_ptr: *const c_void) {
        if st.dock.hwnd().is_some() {
            return;
        }
        let Some(ref gfx) = st.gfx else {
            return;
        };
        let _ = st.dock.start(&st.config);
        match st.dock.init_window(gfx, Some(dock_wnd_proc)) {
            Ok(raw_hwnd) => {
                // Use our uniform Rc<RefCell<ShellState>> pointer instead of dock.attach_user_data().
                unsafe {
                    SetWindowLongPtrW(
                        HWND(raw_hwnd as *mut c_void),
                        GWLP_USERDATA,
                        state_ptr as isize,
                    );
                }
                st.registry.set_state(ModuleId::Dock, ModuleState::Running);
                if st.fullscreen || !st.dock_user_visible {
                    st.dock.set_fullscreen_hidden(true);
                }
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to initialize Floating Dock window");
                st.registry
                    .set_state(ModuleId::Dock, ModuleState::Degraded(err.to_string()));
            }
        }
    }

    fn schedule_drain_actions(st: &mut ShellState) {
        if st.drain_queued || st.shutting_down {
            return;
        }
        st.drain_queued = true;
        unsafe {
            let _ = PostMessageW(
                Some(st.controller_hwnd),
                WM_MACORA_DRAIN_ACTIONS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn check_device_lost(st: &mut ShellState) {
        if st.device_lost_queued || st.shutting_down {
            return;
        }
        let is_lost = match st.gfx.as_ref() {
            Some(gfx) => match unsafe { gfx.d3d_device.GetDeviceRemovedReason() } {
                Ok(()) => false,
                Err(err) => graphics::is_device_lost_hr(err.code()),
            },
            None => false,
        };
        if is_lost {
            st.device_lost_queued = true;
            unsafe {
                let _ = PostMessageW(
                    Some(st.controller_hwnd),
                    WM_MACORA_DEVICE_LOST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn render_both_if_possible(st: &mut ShellState) {
        let mut had_error = false;
        if let Some(ref gfx) = st.gfx {
            if st.menubar.hwnd().is_some() && st.menubar_user_visible && !st.fullscreen {
                if let Err(err) = st.menubar.render_if_dirty(gfx) {
                    tracing::warn!(error = %err, "menubar render failed");
                    had_error = true;
                }
            }
            if st.dock.hwnd().is_some() && st.dock_user_visible && !st.fullscreen {
                if let Err(err) = st.dock.render_if_dirty(gfx) {
                    tracing::warn!(error = %err, "dock render failed");
                    had_error = true;
                }
            }
        }
        if had_error {
            check_device_lost(st);
        }
    }

    fn recover_device_lost(state: &RefCell<ShellState>) {
        let mut st = state.borrow_mut();
        st.device_lost_queued = false;
        if st.shutting_down {
            return;
        }
        if st.device_lost_recoveries >= MAX_DEVICE_LOST_RECOVERIES {
            tracing::error!("device-lost recovery limit reached; continuing degraded");
            st.registry.set_state(
                ModuleId::Core,
                ModuleState::Degraded("GPU device lost repeatedly".to_string()),
            );
            return;
        }
        st.device_lost_recoveries += 1;
        tracing::warn!(
            attempt = st.device_lost_recoveries,
            "DXGI device lost detected; recreating shared GraphicsContext and surfaces"
        );

        st.menubar.handle_device_lost();
        st.dock.handle_device_lost();
        st.control_center.handle_device_lost();
        st.volume_popover.handle_device_lost();
        st.siri.handle_device_lost();
        st.spotlight.handle_device_lost();
        st.settings.handle_device_lost();
        st.gfx = None;

        match graphics::GraphicsContext::new() {
            Ok(new_gfx) => {
                if st.menubar.hwnd().is_some() {
                    if let Err(err) = st.menubar.rebuild_graphics(&new_gfx) {
                        tracing::error!(error = %err, "menubar rebuild_graphics failed");
                    }
                }
                if st.dock.hwnd().is_some() {
                    st.dock.handle_device_lost_with_gfx(&new_gfx);
                }
                st.control_center.rebuild_graphics(&new_gfx);
                st.volume_popover.rebuild_graphics(&new_gfx);
                st.siri.rebuild_graphics(&new_gfx);
                st.spotlight.rebuild_graphics(&new_gfx);
                st.settings.rebuild_graphics(&new_gfx);
                st.gfx = Some(new_gfx);
                st.registry.set_state(ModuleId::Core, ModuleState::Running);
                tracing::info!("device-lost recovery succeeded");
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to recreate GraphicsContext during recovery");
                st.registry.set_state(
                    ModuleId::Core,
                    ModuleState::Faulted(format!("GraphicsContext recovery failed: {err}")),
                );
            }
        }
    }

    fn refresh_windows_and_fullscreen(st: &mut ShellState) {
        let windows = window::enumerate_taskbar_windows();
        let fg = window::foreground_window_entry();
        let fullscreen = if st.config.performance.suspend_on_fullscreen {
            window::is_foreground_fullscreen(&st.display)
        } else {
            false
        };

        let windows_changed = windows != st.windows;
        let fg_changed = fg != st.foreground;
        let fs_changed = fullscreen != st.fullscreen;

        if windows_changed {
            st.windows = windows.clone();
            st.dock.update_windows(windows);
        }
        if fg_changed {
            st.foreground = fg.clone();
            st.menubar.update_foreground(fg);
        }
        if fs_changed {
            st.fullscreen = fullscreen;
            st.menubar
                .set_fullscreen_hidden(fullscreen || !st.menubar_user_visible);
            st.dock
                .set_fullscreen_hidden(fullscreen || !st.dock_user_visible);
            tracing::debug!(fullscreen, "fullscreen suspension updated");
        }

        if windows_changed || fg_changed || fs_changed {
            render_both_if_possible(st);
        }
    }

    fn refresh_environment_snapshots(st: &mut ShellState, check_display: bool) {
        let mut changed = false;

        if check_display {
            let display = dpi::primary_display_metrics();
            if display != st.display {
                st.display = display;
                st.menubar.update_display(display);
                st.dock.update_display(display);
                if let Some(ref gfx) = st.gfx {
                    st.dock.sync_window_placement_and_surface(Some(gfx));
                }
                changed = true;
            }
        }

        let power_state = power::query_power_status();
        if power_state != st.power {
            st.power = power_state;
            st.menubar.update_power(power_state);
            changed = true;
        }

        let net_state = network::query_wifi_status();
        if net_state != st.network {
            st.network = net_state.clone();
            st.menubar.update_network(net_state);
            changed = true;
        }

        let bt_state = bluetooth::query_bluetooth_status();
        if bt_state != st.bluetooth_state {
            st.bluetooth_state = bt_state;
            st.menubar.update_bluetooth(bt_state);
            changed = true;
        }

        let br_state = st
            .brightness_ctrl
            .as_ref()
            .map(|c| c.snapshot())
            .unwrap_or_default();
        if br_state != st.brightness_state {
            st.brightness_state = br_state;
            changed = true;
        }

        let audio_state = st
            .audio_ctrl
            .as_ref()
            .map(|c| c.snapshot())
            .unwrap_or_default();
        if audio_state.available != st.audio_state.available
            || audio_state.muted != st.audio_state.muted
            || (audio_state.volume_scalar * 100.0).round() as i32
                != (st.audio_state.volume_scalar * 100.0).round() as i32
        {
            st.audio_state = audio_state;
            st.menubar.update_audio(audio_state);
            changed = true;
        }

        let new_theme = ThemeTokens::resolve(
            &st.config.appearance,
            dwm::system_prefers_dark(),
            dwm::system_transparency_enabled(),
        );
        if new_theme != st.theme {
            st.theme = new_theme;
            st.menubar.update_theme(new_theme);
            st.dock.update_theme(new_theme);
            changed = true;
        }

        let new_motion = EffectiveMotionPolicy::resolve(
            &st.config.performance,
            SystemMotionState {
                prefers_reduced_motion: dwm::system_prefers_reduced_motion(),
                on_battery: !st.power.on_ac,
                battery_saver: st.power.battery_saver,
            },
            st.display.refresh_hz,
        );
        if new_motion != st.motion {
            st.motion = new_motion;
            st.dock.update_motion(new_motion);
            changed = true;
        }

        if changed {
            sync_popovers(st);
            render_both_if_possible(st);
        }
    }

    fn sync_popovers(st: &mut ShellState) {
        st.control_center.sync_state(
            st.theme,
            st.display,
            st.network.clone(),
            st.bluetooth_state,
            st.power,
            st.audio_state,
            st.brightness_state,
            st.motion.reduced_motion,
        );
        st.volume_popover
            .sync_state(st.theme, st.display, st.audio_state);
        st.siri
            .sync_config(st.config.siri.clone(), st.theme, st.display);
        st.spotlight.sync_state(
            st.config.spotlight.clone(),
            st.theme,
            st.display,
            st.windows.clone(),
        );
        let mem = sys::query_memory_stats().to_string();
        let os = sys::query_os_version_string();
        st.settings
            .sync(st.config.clone(), st.theme, st.display, mem, os);
    }

    fn open_macora_settings(st: &mut ShellState) {
        sync_popovers(st);
        let st_ref = &mut *st;
        if let Some(ref gfx) = st_ref.gfx {
            st_ref.settings.show(gfx);
        }
    }

    fn toggle_spotlight(st: &mut ShellState) {
        if !st.config.spotlight.enabled {
            return;
        }
        sync_popovers(st);
        if st.spotlight.is_visible() {
            st.spotlight.hide();
        } else {
            let st_ref = &mut *st;
            if let Some(ref gfx) = st_ref.gfx {
                st_ref.spotlight.show(gfx);
            }
        }
    }

    fn open_siri(st: &mut ShellState, prompt: Option<String>) {
        if !st.config.siri.enabled {
            return;
        }
        sync_popovers(st);
        let st_ref = &mut *st;
        if let Some(ref gfx) = st_ref.gfx {
            st_ref.siri.show(gfx, prompt);
        }
        if st.siri.is_thinking() && !st.siri_poll_active {
            st.siri_poll_active = true;
            unsafe {
                let _ = SetTimer(Some(st.controller_hwnd), TIMER_SIRI_POLL, 100, None);
            }
        }
    }

    fn apply_live_config(state: &RefCell<ShellState>, next: MacoraConfig) {
        {
            let mut st = state.borrow_mut();
            st.config = next;
            save_config_logged(&st.config);
            let new_theme = ThemeTokens::resolve(
                &st.config.appearance,
                dwm::system_prefers_dark(),
                dwm::system_transparency_enabled(),
            );
            let new_motion = EffectiveMotionPolicy::resolve(
                &st.config.performance,
                SystemMotionState {
                    prefers_reduced_motion: dwm::system_prefers_reduced_motion(),
                    on_battery: !st.power.on_ac,
                    battery_saver: st.power.battery_saver,
                },
                st.display.refresh_hz,
            );
            st.theme = new_theme;
            st.motion = new_motion;
            st.dock_user_visible = st.config.modules.dock && st.config.dock.enabled;
            st.menubar_user_visible = st.config.modules.menu_bar && st.config.menu_bar.enabled;
            let cfg_clone = st.config.clone();
            st.menubar.update_theme(new_theme);
            st.menubar.on_config_updated(&cfg_clone);
            st.dock.update_theme(new_theme);
            st.dock.update_motion(new_motion);
            st.dock.update_config(&cfg_clone);
            sync_popovers(&mut st);
            let st_ref = &mut *st;
            if let Some(ref gfx) = st_ref.gfx {
                let _ = st_ref.control_center.render_if_dirty(gfx);
                let _ = st_ref.volume_popover.render_if_dirty(gfx);
                let _ = st_ref.siri.render_if_dirty(gfx);
                let _ = st_ref.spotlight.render_if_dirty(gfx);
                let _ = st_ref.settings.render_if_dirty(gfx);
            }
        }
        apply_module_visibility(state);
    }

    fn apply_volume_scalar(st: &mut ShellState, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        if let Some(ref ctrl) = st.audio_ctrl {
            if let Err(err) = ctrl.set_volume_scalar(clamped) {
                tracing::warn!(error = %err, "failed to set volume");
            }
            if clamped > 0.0 && ctrl.snapshot().muted {
                let _ = ctrl.set_mute(false);
            }
            let snap = ctrl.snapshot();
            st.audio_state = snap;
            st.menubar.update_audio(snap);
            st.control_center.set_audio(snap);
            st.volume_popover.set_audio(snap);
            if let Some(ref gfx) = st.gfx {
                let _ = st.menubar.render_if_dirty(gfx);
                let _ = st.control_center.render_if_dirty(gfx);
                let _ = st.volume_popover.render_if_dirty(gfx);
            }
        }
    }

    fn toggle_mute_all(st: &mut ShellState) {
        if let Some(ref ctrl) = st.audio_ctrl {
            if let Err(err) = ctrl.toggle_mute() {
                tracing::warn!(error = %err, "failed to toggle mute");
            }
            let snap = ctrl.snapshot();
            st.audio_state = snap;
            st.menubar.update_audio(snap);
            st.control_center.set_audio(snap);
            st.volume_popover.set_audio(snap);
            if let Some(ref gfx) = st.gfx {
                let _ = st.menubar.render_if_dirty(gfx);
                let _ = st.control_center.render_if_dirty(gfx);
                let _ = st.volume_popover.render_if_dirty(gfx);
            }
        }
    }

    fn set_brightness_all(st: &mut ShellState, percent: u8) {
        if let Some(ref ctrl) = st.brightness_ctrl {
            if let Err(err) = ctrl.set_brightness(percent) {
                tracing::warn!(error = %err, "failed to set brightness");
            } else {
                st.brightness_state = BrightnessSnapshot {
                    available: true,
                    level_percent: percent.min(100),
                };
                st.control_center.set_brightness(st.brightness_state);
            }
        }
    }

    fn apply_module_visibility(state: &RefCell<ShellState>) {
        let state_ptr = state as *const RefCell<ShellState> as *const c_void;
        let mut st = state.borrow_mut();

        let fullscreen = st.fullscreen;
        if st.menubar_user_visible {
            if st.menubar.hwnd().is_none() {
                init_menubar_window(&mut st, state_ptr);
            }
            let mut cfg = st.config.clone();
            cfg.menu_bar.enabled = true;
            st.menubar.on_config_updated(&cfg);
            st.menubar.set_fullscreen_hidden(fullscreen);
        } else {
            let mut cfg = st.config.clone();
            cfg.menu_bar.enabled = false;
            st.menubar.on_config_updated(&cfg);
            st.menubar.set_fullscreen_hidden(true);
        }

        if st.dock_user_visible {
            if st.dock.hwnd().is_none() {
                init_dock_window(&mut st, state_ptr);
            }
            st.dock.set_fullscreen_hidden(fullscreen);
        } else {
            st.dock.set_fullscreen_hidden(true);
        }

        render_both_if_possible(&mut st);
    }

    fn toggle_dock_visibility(state: &RefCell<ShellState>) {
        {
            let mut st = state.borrow_mut();
            st.dock_user_visible = !st.dock_user_visible;
            tracing::info!(visible = st.dock_user_visible, "toggled Dock visibility");
        }
        apply_module_visibility(state);
    }

    fn toggle_menubar_visibility(state: &RefCell<ShellState>) {
        {
            let mut st = state.borrow_mut();
            st.menubar_user_visible = !st.menubar_user_visible;
            tracing::info!(
                visible = st.menubar_user_visible,
                "toggled Menu Bar visibility"
            );
        }
        apply_module_visibility(state);
    }

    fn save_config_logged(config: &MacoraConfig) {
        if let Err(err) = config.save_default() {
            tracing::warn!(error = %err, "failed to persist config.toml");
        }
    }

    fn toggle_theme(state: &RefCell<ShellState>) {
        let mut st = state.borrow_mut();
        let next_mode = if st.theme.palette.is_dark {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        st.config.appearance.theme = next_mode;
        save_config_logged(&st.config);

        let new_theme = ThemeTokens::resolve(
            &st.config.appearance,
            dwm::system_prefers_dark(),
            dwm::system_transparency_enabled(),
        );
        st.theme = new_theme;
        st.menubar.update_theme(new_theme);
        st.dock.update_theme(new_theme);
        sync_popovers(&mut st);
        {
            let st_ref = &mut *st;
            if let Some(ref gfx) = st_ref.gfx {
                let _ = st_ref.control_center.render_if_dirty(gfx);
                let _ = st_ref.volume_popover.render_if_dirty(gfx);
            }
        }
        render_both_if_possible(&mut st);
        tracing::info!(theme = ?next_mode, "toggled appearance theme");
    }

    fn toggle_reduced_motion(state: &RefCell<ShellState>) {
        let mut st = state.borrow_mut();
        let currently_reduced = st.motion.reduced_motion;
        st.config.performance.reduced_motion = if currently_reduced {
            ReducedMotionPolicy::Off
        } else {
            ReducedMotionPolicy::On
        };
        save_config_logged(&st.config);

        let new_motion = EffectiveMotionPolicy::resolve(
            &st.config.performance,
            SystemMotionState {
                prefers_reduced_motion: dwm::system_prefers_reduced_motion(),
                on_battery: !st.power.on_ac,
                battery_saver: st.power.battery_saver,
            },
            st.display.refresh_hz,
        );
        st.motion = new_motion;
        st.dock.update_motion(new_motion);
        sync_popovers(&mut st);
        {
            let st_ref = &mut *st;
            if let Some(ref gfx) = st_ref.gfx {
                let _ = st_ref.control_center.render_if_dirty(gfx);
            }
        }
        render_both_if_possible(&mut st);
        tracing::info!(reduced_motion = new_motion.reduced_motion, "toggled reduced motion");
    }

    fn reload_config(state: &RefCell<ShellState>) {
        let outcome = match MacoraConfig::load_default() {
            Ok(o) => o,
            Err(err) => {
                tracing::error!(error = %err, "failed to reload config.toml");
                return;
            }
        };
        if outcome.recovered_from_corruption {
            tracing::warn!(
                backup = ?outcome.backup_path,
                "config reload recovered from corrupt TOML"
            );
        }

        {
            let mut st = state.borrow_mut();
            st.config = outcome.config;
            st.config_path = outcome.path;
            st.dock_user_visible = st.config.modules.dock && st.config.dock.enabled;
            st.menubar_user_visible = st.config.modules.menu_bar && st.config.menu_bar.enabled;

            let cfg_clone = st.config.clone();
            st.menubar.on_config_updated(&cfg_clone);
            st.dock.on_config_updated(&cfg_clone);
            register_hotkeys(&mut st);
            refresh_environment_snapshots(&mut st, true);
        }
        apply_module_visibility(state);
        tracing::info!("reloaded MACORA configuration");
    }

    fn open_config_folder() {
        if let Some(dir) = default_config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            if let Err(err) = shell_apps::open_path_in_default_app(&dir) {
                tracing::warn!(path = %dir.display(), error = %err, "failed to open config folder");
            }
        }
    }

    fn open_about_dialog(state: &RefCell<ShellState>) {
        let (owner, body) = {
            let st = state.borrow();
            let mem = sys::query_memory_stats();
            let os = sys::query_os_version_string();
            let menubar_status = if st.menubar.hwnd().is_some() && st.menubar_user_visible {
                "Active"
            } else {
                "Hidden / Disabled"
            };
            let dock_status = if st.dock.hwnd().is_some() && st.dock_user_visible {
                "Active"
            } else {
                "Hidden / Disabled"
            };
            let text = format!(
                "MACORA Desktop Core v{}\n\
                 Native Win32 + Direct2D + DirectComposition\n\n\
                 OS: {}\n\
                 Display: {}x{} @ {} Hz ({} DPI, {:.0}%)\n\
                 Memory: {}\n\n\
                 Modules:\n\
                 • A — Desktop Core: Running\n\
                 • B — Floating Dock: {}\n\
                 • C — Top Menu Bar: {}\n\n\
                 Config: {}\n\
                 Emergency Exit: {}",
                env!("CARGO_PKG_VERSION"),
                os,
                st.display.width_px,
                st.display.height_px,
                st.display.refresh_hz,
                st.display.dpi,
                st.display.scale_factor * 100.0,
                mem,
                dock_status,
                menubar_status,
                st.config_path.display(),
                st.config.shortcuts.emergency_exit
            );
            (Some(st.controller_hwnd), text)
        };
        sys::show_info_dialog(owner, "About MACORA", &body);
    }

    fn request_exit(state: &RefCell<ShellState>) {
        if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                return;
            }
            st.shutting_down = true;
            let hwnd = st.controller_hwnd;
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn drain_and_route_actions(state: &RefCell<ShellState>) {
        let (menu_actions, dock_actions, cc_actions, vp_actions, siri_actions, spot_actions, set_actions) = {
            let mut st = state.borrow_mut();
            st.drain_queued = false;
            (
                st.menubar.take_actions(),
                st.dock.take_actions(),
                st.control_center.take_actions(),
                st.volume_popover.take_actions(),
                st.siri.take_actions(),
                st.spotlight.take_actions(),
                st.settings.take_actions(),
            )
        };

        for action in menu_actions {
            match action {
                MenuBarAction::ToggleTheme => toggle_theme(state),
                MenuBarAction::ToggleReducedMotion => toggle_reduced_motion(state),
                MenuBarAction::ReloadConfig => reload_config(state),
                MenuBarAction::OpenConfigFolder => open_config_folder(),
                MenuBarAction::OpenSettings => {
                    let mut st = state.borrow_mut();
                    open_macora_settings(&mut st);
                }
                MenuBarAction::OpenUrlOrShell(target) => {
                    if let Err(err) = shell_apps::launch_target(&target, None) {
                        tracing::warn!(target = %target, error = %err, "failed to launch shell target");
                    }
                }
                MenuBarAction::SetVolume(level) => {
                    let mut st = state.borrow_mut();
                    apply_volume_scalar(&mut st, level);
                }
                MenuBarAction::AdjustVolumeDelta(delta) => {
                    let mut st = state.borrow_mut();
                    let next = (st.audio_state.volume_scalar + delta).clamp(0.0, 1.0);
                    apply_volume_scalar(&mut st, next);
                }
                MenuBarAction::ToggleMute => {
                    let mut st = state.borrow_mut();
                    toggle_mute_all(&mut st);
                }
                MenuBarAction::WindowMinimize(hwnd) => sys::minimize_window(hwnd),
                MenuBarAction::WindowMaximize(hwnd) => sys::toggle_maximize_window(hwnd),
                MenuBarAction::WindowClose(hwnd) => sys::close_window_politely(hwnd),
                MenuBarAction::ShowDesktop => sys::show_desktop(),
                MenuBarAction::OpenControlCenter => {
                    if let Err(err) =
                        shell_apps::launch_target("ms-actioncenter:controlcenter", None)
                    {
                        tracing::warn!(error = %err, "failed to open Windows Quick Settings");
                    }
                }
                MenuBarAction::ToggleControlCenter {
                    anchor_x_px,
                    anchor_bottom_px,
                } => {
                    let mut st = state.borrow_mut();
                    st.volume_popover.hide();
                    if st.control_center.is_visible() {
                        st.control_center.hide();
                        st.menubar.set_active_popover(None);
                    } else {
                        refresh_environment_snapshots(&mut st, false);
                        sync_popovers(&mut st);
                        let st_ref = &mut *st;
                        if let Some(ref gfx) = st_ref.gfx {
                            st_ref.control_center.show_at(gfx, anchor_x_px, anchor_bottom_px);
                            st_ref.menubar.set_active_popover(Some(MenuItemId::ControlCenter));
                            let _ = st_ref.menubar.render_if_dirty(gfx);
                        }
                    }
                }
                MenuBarAction::ToggleVolumePopover {
                    anchor_x_px,
                    anchor_bottom_px,
                } => {
                    let mut st = state.borrow_mut();
                    st.control_center.hide();
                    if st.volume_popover.is_visible() {
                        st.volume_popover.hide();
                        st.menubar.set_active_popover(None);
                    } else {
                        refresh_environment_snapshots(&mut st, false);
                        sync_popovers(&mut st);
                        let st_ref = &mut *st;
                        if let Some(ref gfx) = st_ref.gfx {
                            st_ref.volume_popover.show_at(gfx, anchor_x_px, anchor_bottom_px);
                            st_ref.menubar.set_active_popover(Some(MenuItemId::Volume));
                            let _ = st_ref.menubar.render_if_dirty(gfx);
                        }
                    }
                }
                MenuBarAction::OpenAbout => open_about_dialog(state),
                MenuBarAction::ExitRequested => request_exit(state),
            }
        }

        for action in cc_actions {
            route_control_center_action(state, action, true);
        }
        for action in vp_actions {
            route_control_center_action(state, action, false);
        }

        for action in dock_actions {
            match action {
                // `FloatingDock::auto_execute_actions` defaults to true; do NOT double-execute!
                DockAction::Launch { target, label, .. } => {
                    tracing::debug!(label = %label, target = %target, "dock launched target");
                }
                DockAction::ActivateWindow(hwnd) => {
                    tracing::debug!(hwnd, "dock activated window");
                }
                DockAction::OpenTrash => {
                    tracing::debug!("dock opened Recycle Bin");
                }
                DockAction::ToggleControlCenter => {
                    let mut st = state.borrow_mut();
                    let anchor_x = st.display.origin_x + st.display.work_width_px - 24;
                    let anchor_y = st.display.work_y + st.display.work_height_px - 420;
                    st.volume_popover.hide();
                    if st.control_center.is_visible() {
                        st.control_center.hide();
                    } else {
                        refresh_environment_snapshots(&mut st, false);
                        sync_popovers(&mut st);
                        let st_ref = &mut *st;
                        if let Some(ref gfx) = st_ref.gfx {
                            st_ref.control_center.show_at(gfx, anchor_x, anchor_y);
                        }
                    }
                }
                DockAction::OpenNotifications => {
                    tracing::debug!("dock opened Windows Notification Center");
                }
                DockAction::OpenFileLocation(path) => {
                    tracing::debug!(path = %path, "dock opened file location");
                }
                DockAction::TogglePin { app, pin } => {
                    apply_dock_pin_change(state, app, pin);
                }
                DockAction::OpenSettings => {
                    let mut st = state.borrow_mut();
                    open_macora_settings(&mut st);
                }
                DockAction::ExitRequested => request_exit(state),
            }
        }

        for action in siri_actions {
            match action {
                SiriAction::OpenSettings => {
                    let mut st = state.borrow_mut();
                    open_macora_settings(&mut st);
                }
                SiriAction::Dismiss => {
                    state.borrow_mut().siri.hide();
                }
            }
        }

        for action in spot_actions {
            match action {
                SpotlightAction::Launch { target } => {
                    let _ = shell_apps::launch_target(&target, None);
                }
                SpotlightAction::FocusWindow(hwnd) => {
                    let _ = window::activate_or_restore_window(hwnd);
                }
                SpotlightAction::OpenMacoraSettings => {
                    let mut st = state.borrow_mut();
                    open_macora_settings(&mut st);
                }
                SpotlightAction::AskSiri(prompt) => {
                    let mut st = state.borrow_mut();
                    open_siri(&mut st, Some(prompt));
                }
                SpotlightAction::CopyText(txt) => {
                    tracing::info!(result = %txt, "spotlight calculation result");
                }
                SpotlightAction::Dismiss => {
                    state.borrow_mut().spotlight.hide();
                }
            }
        }

        for action in set_actions {
            match action {
                SettingsAction::ConfigChanged(next) => apply_live_config(state, *next),
                SettingsAction::RestoreDefaults => apply_live_config(state, MacoraConfig::default()),
                SettingsAction::OpenConfigFolder => open_config_folder(),
                SettingsAction::OpenLogsFolder => {
                    if let Some(dir) = macora_config::default_log_dir() {
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = shell_apps::open_path_in_default_app(&dir);
                    }
                }
                SettingsAction::OpenSiri => {
                    let mut st = state.borrow_mut();
                    open_siri(&mut st, None);
                }
                SettingsAction::OpenSpotlight => {
                    let mut st = state.borrow_mut();
                    toggle_spotlight(&mut st);
                }
                SettingsAction::ExitMacora => request_exit(state),
                SettingsAction::StatusMessage(msg) => {
                    tracing::info!(message = %msg, "settings status");
                }
            }
        }
    }

    fn route_control_center_action(
        state: &RefCell<ShellState>,
        action: ControlCenterAction,
        from_cc: bool,
    ) {
        match action {
            ControlCenterAction::ToggleTheme => toggle_theme(state),
            ControlCenterAction::ToggleReducedMotion => toggle_reduced_motion(state),
            ControlCenterAction::SetVolume(level) => {
                let mut st = state.borrow_mut();
                apply_volume_scalar(&mut st, level);
            }
            ControlCenterAction::ToggleMute => {
                let mut st = state.borrow_mut();
                toggle_mute_all(&mut st);
            }
            ControlCenterAction::SetBrightness(pct) => {
                let mut st = state.borrow_mut();
                set_brightness_all(&mut st, pct);
            }
            ControlCenterAction::OpenUrlOrShell(target) => {
                if let Err(err) = shell_apps::launch_target(&target, None) {
                    tracing::warn!(target = %target, error = %err, "failed to launch target");
                }
            }
            ControlCenterAction::LockScreen => {
                if let Err(err) = shell_apps::lock_workstation() {
                    tracing::warn!(error = %err, "failed to lock workstation");
                }
            }
            ControlCenterAction::Dismiss => {
                let mut st = state.borrow_mut();
                if from_cc {
                    st.control_center.hide();
                } else {
                    st.volume_popover.hide();
                }
                if !st.control_center.is_visible() && !st.volume_popover.is_visible() {
                    st.menubar.set_active_popover(None);
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        let _ = st_ref.menubar.render_if_dirty(gfx);
                    }
                }
            }
        }
    }

    fn apply_dock_pin_change(state: &RefCell<ShellState>, app: PinnedApp, pin: bool) {
        let mut st = state.borrow_mut();
        let target_norm = app.target.trim().to_ascii_lowercase();
        let mut changed = false;
        if pin {
            let exists = st
                .config
                .dock
                .pinned_apps
                .iter()
                .any(|p| p.target.trim().to_ascii_lowercase() == target_norm);
            if !exists {
                st.config.dock.pinned_apps.push(app);
                changed = true;
            }
        } else {
            let before = st.config.dock.pinned_apps.len();
            st.config
                .dock
                .pinned_apps
                .retain(|p| p.target.trim().to_ascii_lowercase() != target_norm);
            changed = st.config.dock.pinned_apps.len() != before;
        }
        if changed {
            save_config_logged(&st.config);
            let cfg_clone = st.config.clone();
            st.dock.update_config(&cfg_clone);
            render_both_if_possible(&mut st);
        }
    }

    fn open_tray_menu(state: &RefCell<ShellState>) {
        let (hwnd, dock_vis, bar_vis, is_dark) = {
            let st = state.borrow();
            (
                st.controller_hwnd,
                st.dock_user_visible,
                st.menubar_user_visible,
                st.theme.palette.is_dark,
            )
        };
        let items = [
            tray::MenuItem::Action {
                id: TRAY_CMD_TOGGLE_DOCK,
                label: if dock_vis { "Hide Dock" } else { "Show Dock" },
                checked: dock_vis,
            },
            tray::MenuItem::Action {
                id: TRAY_CMD_TOGGLE_MENUBAR,
                label: if bar_vis {
                    "Hide Menu Bar"
                } else {
                    "Show Menu Bar"
                },
                checked: bar_vis,
            },
            tray::MenuItem::Separator,
            tray::MenuItem::Action {
                id: TRAY_CMD_TOGGLE_THEME,
                label: "Toggle Light / Dark",
                checked: is_dark,
            },
            tray::MenuItem::Action {
                id: TRAY_CMD_RELOAD_CONFIG,
                label: "Reload Config",
                checked: false,
            },
            tray::MenuItem::Action {
                id: TRAY_CMD_OPEN_CONFIG_DIR,
                label: "Open Config Folder",
                checked: false,
            },
            tray::MenuItem::Separator,
            tray::MenuItem::Action {
                id: TRAY_CMD_ABOUT,
                label: "About MACORA",
                checked: false,
            },
            tray::MenuItem::Action {
                id: TRAY_CMD_EXIT,
                label: "Exit MACORA",
                checked: false,
            },
        ];

        let chosen = tray::show_context_menu(hwnd, &items);
        // KB135788: ensure tray popup menu dismisses cleanly when clicking outside.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }

        match chosen {
            Some(TRAY_CMD_TOGGLE_DOCK) => toggle_dock_visibility(state),
            Some(TRAY_CMD_TOGGLE_MENUBAR) => toggle_menubar_visibility(state),
            Some(TRAY_CMD_TOGGLE_THEME) => toggle_theme(state),
            Some(TRAY_CMD_RELOAD_CONFIG) => reload_config(state),
            Some(TRAY_CMD_OPEN_CONFIG_DIR) => open_config_folder(),
            Some(TRAY_CMD_ABOUT) => open_about_dialog(state),
            Some(TRAY_CMD_EXIT) => request_exit(state),
            _ => {}
        }
    }

    fn teardown(state: &RefCell<ShellState>) {
        let mut st = state.borrow_mut();
        st.shutting_down = true;

        if !st.exit_logged {
            st.exit_logged = true;
            let mem = sys::query_memory_stats();
            tracing::info!(
                ws_mb = format_args!("{:.2}", mem.working_set_mb()),
                peak_ws_mb = format_args!("{:.2}", mem.peak_working_set_mb()),
                private_mb = format_args!("{:.2}", mem.private_mb()),
                "MACORA Desktop Core shutting down"
            );
            if st.opts.smoke_test || st.opts.effective_exit_secs().is_some() {
                println!("MACORA shutdown: {} | exit=ok", mem);
            }
        }

        // 1. Stop WinEvent hooks so no new window notifications arrive.
        st.hook_guard.take();

        // 2. Kill controller timers.
        if !st.controller_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(st.controller_hwnd), TIMER_WINEVENT_DEBOUNCE);
                let _ = KillTimer(Some(st.controller_hwnd), TIMER_HOUSEKEEPING);
                let _ = KillTimer(Some(st.controller_hwnd), TIMER_SMOKE_EXIT);
            }
        }

        // 3. Unregister global hotkeys.
        st.hotkeys.clear();

        // 4. Remove tray icon.
        st.tray.take();

        // 5. Detach GWLP_USERDATA and destroy module windows (removes AppBar cleanly).
        if let Some(raw) = st.dock.hwnd() {
            unsafe {
                SetWindowLongPtrW(HWND(raw as *mut c_void), GWLP_USERDATA, 0);
            }
        }
        st.dock.stop();
        st.registry.set_state(ModuleId::Dock, ModuleState::Stopped);

        if let Some(hwnd) = st.menubar.hwnd() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
        }
        st.menubar.stop();
        st.registry.set_state(ModuleId::MenuBar, ModuleState::Stopped);

        // 6. Destroy hidden message-only controller window.
        let ctrl = st.controller_hwnd;
        st.controller_hwnd = HWND::default();
        if !ctrl.0.is_null() {
            unsafe {
                SetWindowLongPtrW(ctrl, GWLP_USERDATA, 0);
            }
            window::destroy_window_safe(ctrl);
        }

        if let Some(hwnd) = st.control_center.hwnd() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
        }
        st.control_center.destroy_window();
        st.registry
            .set_state(ModuleId::ControlCenter, ModuleState::Stopped);

        if let Some(hwnd) = st.volume_popover.hwnd() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
        }
        st.volume_popover.destroy_window();

        if let Some(hwnd) = st.siri.hwnd() {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); }
        }
        st.siri.destroy_window();

        if let Some(hwnd) = st.spotlight.hwnd() {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); }
        }
        st.spotlight.destroy_window();
        st.registry.set_state(ModuleId::Spotlight, ModuleState::Stopped);

        if let Some(hwnd) = st.settings.hwnd() {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); }
        }
        st.settings.destroy_window();

        // 7. Release shared GPU context, WMI brightness, and Core Audio before ComGuard drops.
        st.gfx.take();
        st.brightness_ctrl.take();
        st.audio_ctrl.take();
        st.registry.set_state(ModuleId::Core, ModuleState::Stopped);
    }

    unsafe fn state_from_hwnd(hwnd: HWND) -> Option<&'static RefCell<ShellState>> {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        if ptr == 0 {
            None
        } else {
            Some(unsafe { &*(ptr as *const RefCell<ShellState>) })
        }
    }

    unsafe fn store_create_params(hwnd: HWND, lparam: LPARAM) {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let lp = unsafe { (*cs).lpCreateParams };
            if !lp.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp as isize);
                }
            }
        }
    }

    unsafe extern "system" fn controller_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }

        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };

        // Handle Explorer TaskbarCreated broadcast to re-register tray icon.
        let taskbar_created = state
            .try_borrow()
            .ok()
            .map(|st| st.taskbar_created_msg)
            .unwrap_or(0);
        if taskbar_created != 0 && msg == taskbar_created {
            if let Ok(mut st) = state.try_borrow_mut() {
                if let Some(ref mut t) = st.tray {
                    if let Err(err) = t.readd() {
                        tracing::warn!(error = %err, "failed to re-add tray icon after TaskbarCreated");
                    } else {
                        tracing::info!("re-registered MACORA tray icon after TaskbarCreated");
                    }
                }
            }
            return LRESULT(0);
        }

        match msg {
            WM_MACORA_TRAY => {
                let notify_msg = (lparam.0 & 0xFFFF) as u32;
                if matches!(notify_msg, WM_RBUTTONUP | WM_CONTEXTMENU) {
                    open_tray_menu(state);
                }
                LRESULT(0)
            }
            WM_MACORA_WINEVENT => {
                unsafe {
                    let _ = SetTimer(
                        Some(hwnd),
                        TIMER_WINEVENT_DEBOUNCE,
                        WINEVENT_DEBOUNCE_MS,
                        None,
                    );
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_WINEVENT_DEBOUNCE => {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_WINEVENT_DEBOUNCE);
                        }
                        if let Ok(mut st) = state.try_borrow_mut() {
                            refresh_windows_and_fullscreen(&mut st);
                        }
                    }
                    TIMER_HOUSEKEEPING => {
                        if let Ok(mut st) = state.try_borrow_mut() {
                            refresh_environment_snapshots(&mut st, false);
                            refresh_windows_and_fullscreen(&mut st);
                        }
                    }
                    TIMER_SMOKE_EXIT => {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_SMOKE_EXIT);
                        }
                        tracing::info!("smoke-test / timed-exit timer fired; initiating clean shutdown");
                        request_exit(state);
                    }
                    TIMER_SIRI_POLL => {
                        if let Ok(mut st) = state.try_borrow_mut() {
                            let updated = st.siri.poll_response();
                            if updated {
                                let st_ref = &mut *st;
                                if let Some(ref gfx) = st_ref.gfx {
                                    let _ = st_ref.siri.render_if_dirty(gfx);
                                }
                            }
                            if !st.siri.is_thinking() {
                                st.siri_poll_active = false;
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), TIMER_SIRI_POLL);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                match wparam.0 as i32 {
                    HOTKEY_ID_EMERGENCY_EXIT => {
                        tracing::info!("emergency exit hotkey pressed");
                        request_exit(state);
                    }
                    HOTKEY_ID_TOGGLE_DOCK => toggle_dock_visibility(state),
                    HOTKEY_ID_SPOTLIGHT => {
                        if let Ok(mut st) = state.try_borrow_mut() {
                            toggle_spotlight(&mut st);
                        }
                    }
                    HOTKEY_ID_SIRI => {
                        if let Ok(mut st) = state.try_borrow_mut() {
                            if st.siri.is_visible() {
                                st.siri.hide();
                            } else {
                                open_siri(&mut st, None);
                            }
                        }
                    }
                    HOTKEY_ID_SETTINGS => {
                        if let Ok(mut st) = state.try_borrow_mut() {
                            open_macora_settings(&mut st);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if let Ok(mut st) = state.try_borrow_mut() {
                    refresh_environment_snapshots(&mut st, true);
                    refresh_windows_and_fullscreen(&mut st);
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                if let Ok(mut st) = state.try_borrow_mut() {
                    refresh_environment_snapshots(&mut st, true);
                }
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                let code = wparam.0 as u32;
                if matches!(code, PBT_APMPOWERSTATUSCHANGE | PBT_APMRESUMEAUTOMATIC) {
                    if let Ok(mut st) = state.try_borrow_mut() {
                        refresh_environment_snapshots(&mut st, false);
                    }
                }
                LRESULT(1)
            }
            WM_MACORA_DRAIN_ACTIONS => {
                drain_and_route_actions(state);
                LRESULT(0)
            }
            WM_MACORA_DEVICE_LOST => {
                recover_device_lost(state);
                LRESULT(0)
            }
            WM_CLOSE => {
                // Defer teardown to the top of `run()` after the message loop exits,
                // guaranteeing no active WndProc frame or RefCell borrow during destruction.
                if let Ok(mut st) = state.try_borrow_mut() {
                    st.shutting_down = true;
                }
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn menubar_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };

        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref.menubar.handle_message(gfx, msg, wparam, lparam)
                    } else {
                        None
                    }
                };
                if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONUP | windows::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL) {
                    schedule_drain_actions(&mut st);
                }
                if matches!(msg, WM_LBUTTONDOWN | WM_TIMER) {
                    check_device_lost(&mut st);
                }
                res
            }
        } else {
            None
        };

        match handled {
            Some(lr) => lr,
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn dock_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };

        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref
                            .dock
                            .handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                if matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP) {
                    schedule_drain_actions(&mut st);
                }
                if matches!(msg, WM_LBUTTONUP | WM_TIMER) {
                    check_device_lost(&mut st);
                }
                res
            }
        } else {
            None
        };

        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn control_center_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref
                            .control_center
                            .handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                schedule_drain_actions(&mut st);
                res
            }
        } else {
            None
        };
        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn volume_popover_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref
                            .volume_popover
                            .handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                schedule_drain_actions(&mut st);
                res
            }
        } else {
            None
        };
        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn siri_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref.siri.handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                if st.siri.is_thinking() && !st.siri_poll_active {
                    st.siri_poll_active = true;
                    unsafe {
                        let _ = SetTimer(Some(st.controller_hwnd), TIMER_SIRI_POLL, 100, None);
                    }
                }
                schedule_drain_actions(&mut st);
                res
            }
        } else {
            None
        };
        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn spotlight_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref.spotlight.handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                schedule_drain_actions(&mut st);
                res
            }
        } else {
            None
        };
        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    unsafe extern "system" fn settings_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            unsafe { store_create_params(hwnd, lparam) };
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let Some(state) = (unsafe { state_from_hwnd(hwnd) }) else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        let handled = if let Ok(mut st) = state.try_borrow_mut() {
            if st.shutting_down {
                None
            } else {
                let res = {
                    let st_ref = &mut *st;
                    if let Some(ref gfx) = st_ref.gfx {
                        st_ref.settings.handle_message(gfx, msg, wparam.0, lparam.0)
                    } else {
                        None
                    }
                };
                schedule_drain_actions(&mut st);
                res
            }
        } else {
            None
        };
        match handled {
            Some(lr) => LRESULT(lr),
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}
