//! Project MACORA shell daemon entrypoint (Module A orchestrator).
//!
//! Scaffold entrypoint: initializes crash-safe logging, Per-Monitor DPI v2, TOML config,
//! theme tokens, and motion policies. Full Win32 message loop, tray icon, global hotkeys,
//! Dock, and Menu Bar wiring are implemented by the shell integration worker.

use macora_config::MacoraConfig;
use macora_core::{
    EffectiveMotionPolicy, MacoraModule, ModuleId, ModuleRegistry, ModuleState, SystemMotionState,
    ThemeTokens, init_logging,
};
use macora_dock::FloatingDock;
use macora_menubar::TopMenuBar;
use macora_windows::{dpi, dwm, power};

fn main() {
    let _log_guard = init_logging("info");
    dpi::enable_per_monitor_dpi_v2();

    let outcome = match MacoraConfig::load_default() {
        Ok(o) => o,
        Err(err) => {
            tracing::error!(error = %err, "failed to load config; using in-memory defaults");
            macora_config::LoadOutcome {
                config: MacoraConfig::default(),
                path: std::path::PathBuf::from("config.toml"),
                created_default: false,
                recovered_from_corruption: false,
                backup_path: None,
            }
        }
    };

    let config = outcome.config;
    let display = dpi::primary_display_metrics();
    let power_state = power::query_power_status();
    let theme = ThemeTokens::resolve(
        &config.appearance,
        dwm::system_prefers_dark(),
        dwm::system_transparency_enabled(),
    );
    let motion = EffectiveMotionPolicy::resolve(
        &config.performance,
        SystemMotionState {
            prefers_reduced_motion: dwm::system_prefers_reduced_motion(),
            on_battery: !power_state.on_ac,
            battery_saver: power_state.battery_saver,
        },
        display.refresh_hz,
    );

    let mut registry = ModuleRegistry::new();
    registry.set_state(ModuleId::Core, ModuleState::Running);

    let mut dock = FloatingDock::new(&config, theme, motion, display);
    let mut menubar = TopMenuBar::new(&config, theme, display);

    tracing::info!(
        config_path = %outcome.path.display(),
        created_default = outcome.created_default,
        recovered_from_corruption = outcome.recovered_from_corruption,
        width_px = display.width_px,
        height_px = display.height_px,
        dpi = display.dpi,
        refresh_hz = display.refresh_hz,
        on_ac = power_state.on_ac,
        dark_mode = theme.palette.is_dark,
        reduced_motion = motion.reduced_motion,
        battery_friendly = motion.battery_friendly,
        dock_id = %dock.id().code(),
        menubar_id = %menubar.id().code(),
        "MACORA shell scaffold initialized"
    );

    if config.modules.dock && config.dock.enabled {
        let _ = dock.start(&config);
        registry.set_state(ModuleId::Dock, dock.state());
    }
    if config.modules.menu_bar && config.menu_bar.enabled {
        let _ = menubar.start(&config);
        registry.set_state(ModuleId::MenuBar, menubar.state());
    }

    menubar.stop();
    dock.stop();
}
