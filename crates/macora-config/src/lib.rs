//! TOML configuration schema, validation, atomic persistence, and corruption recovery
//! for Project MACORA.
//!
//! Default configuration path: `%APPDATA%\MACORA\config.toml`
//! Default logs directory: `%LOCALAPPDATA%\MACORA\logs`
//! Default cache directory: `%LOCALAPPDATA%\MACORA\cache`

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current configuration schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Errors returned by configuration load/save operations.
#[derive(Debug)]
pub enum ConfigError {
    Io { path: PathBuf, source: std::io::Error },
    Serialize(toml::ser::Error),
    Deserialize(toml::de::Error),
    MissingBaseDir,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "config I/O error at {}: {}", path.display(), source)
            }
            ConfigError::Serialize(err) => write!(f, "failed to serialize config TOML: {err}"),
            ConfigError::Deserialize(err) => write!(f, "failed to parse config TOML: {err}"),
            ConfigError::MissingBaseDir => {
                write!(f, "could not resolve %APPDATA% / config base directory")
            }
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io { source, .. } => Some(source),
            ConfigError::Serialize(err) => Some(err),
            ConfigError::Deserialize(err) => Some(err),
            ConfigError::MissingBaseDir => None,
        }
    }
}

/// Result metadata returned by [`MacoraConfig::load_from`] / [`MacoraConfig::load_default`].
#[derive(Debug, Clone)]
pub struct LoadOutcome {
    pub config: MacoraConfig,
    pub path: PathBuf,
    pub created_default: bool,
    pub recovered_from_corruption: bool,
    pub backup_path: Option<PathBuf>,
}

/// Root MACORA configuration stored at `%APPDATA%\MACORA\config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MacoraConfig {
    pub schema_version: u32,
    pub appearance: AppearanceConfig,
    pub dock: DockConfig,
    pub menu_bar: MenuBarConfig,
    pub siri: SiriConfig,
    pub spotlight: SpotlightConfig,
    pub shortcuts: ShortcutsConfig,
    pub performance: PerformanceConfig,
    pub modules: ModulesConfig,
}

impl Default for MacoraConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            appearance: AppearanceConfig::default(),
            dock: DockConfig::default(),
            menu_bar: MenuBarConfig::default(),
            siri: SiriConfig::default(),
            spotlight: SpotlightConfig::default(),
            shortcuts: ShortcutsConfig::default(),
            performance: PerformanceConfig::default(),
            modules: ModulesConfig::default(),
        }
    }
}

/// Liquid Glass visual preset inspired by modern macOS eras (original MACORA tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GlassPreset {
    #[default]
    GoldenGate,
    Tahoe,
    Sequoia,
    Clear,
    Solid,
}

impl GlassPreset {
    pub const ALL: [GlassPreset; 5] = [
        GlassPreset::GoldenGate,
        GlassPreset::Tahoe,
        GlassPreset::Sequoia,
        GlassPreset::Clear,
        GlassPreset::Solid,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            GlassPreset::GoldenGate => "Golden Gate",
            GlassPreset::Tahoe => "Tahoe",
            GlassPreset::Sequoia => "Sequoia",
            GlassPreset::Clear => "Clear Glass",
            GlassPreset::Solid => "Solid",
        }
    }

    pub const fn default_opacity(self) -> f32 {
        match self {
            GlassPreset::GoldenGate => 0.72,
            GlassPreset::Tahoe => 0.58,
            GlassPreset::Sequoia => 0.80,
            GlassPreset::Clear => 0.42,
            GlassPreset::Solid => 0.96,
        }
    }

    pub const fn default_corner_radius(self) -> f32 {
        match self {
            GlassPreset::GoldenGate => 20.0,
            GlassPreset::Tahoe => 22.0,
            GlassPreset::Sequoia => 16.0,
            GlassPreset::Clear => 22.0,
            GlassPreset::Solid => 14.0,
        }
    }
}

/// AI provider for MACORA Siri assistant (API keys are stored separately via Windows DPAPI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SiriProvider {
    #[default]
    Gemini,
    OpenAi,
    Anthropic,
    Groq,
    Ollama,
    LmStudio,
}

impl SiriProvider {
    pub const ALL: [SiriProvider; 6] = [
        SiriProvider::Gemini,
        SiriProvider::OpenAi,
        SiriProvider::Anthropic,
        SiriProvider::Groq,
        SiriProvider::Ollama,
        SiriProvider::LmStudio,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            SiriProvider::Gemini => "Google Gemini",
            SiriProvider::OpenAi => "OpenAI",
            SiriProvider::Anthropic => "Anthropic Claude",
            SiriProvider::Groq => "Groq",
            SiriProvider::Ollama => "Ollama (Local)",
            SiriProvider::LmStudio => "LM Studio (Local)",
        }
    }

    pub const fn requires_api_key(self) -> bool {
        !matches!(self, SiriProvider::Ollama | SiriProvider::LmStudio)
    }

    pub const fn default_model(self) -> &'static str {
        match self {
            SiriProvider::Gemini => "gemini-2.5-flash",
            SiriProvider::OpenAi => "gpt-4o-mini",
            SiriProvider::Anthropic => "claude-3-5-sonnet-latest",
            SiriProvider::Groq => "llama-3.3-70b-versatile",
            SiriProvider::Ollama => "llama3.2",
            SiriProvider::LmStudio => "local-model",
        }
    }
}

/// Module Siri / AI Assistant configuration (keys are encrypted with DPAPI, never stored here).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiriConfig {
    pub enabled: bool,
    pub provider: SiriProvider,
    pub model: String,
    pub system_prompt: String,
    pub local_endpoint: String,
}

impl Default for SiriConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: SiriProvider::Gemini,
            model: SiriProvider::Gemini.default_model().to_string(),
            system_prompt: "You are a concise, helpful desktop AI assistant inside MACORA on Windows 11.".to_string(),
            local_endpoint: "http://localhost:11434".to_string(),
        }
    }
}

/// Module J — Spotlight Search configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotlightConfig {
    pub enabled: bool,
    pub show_calculator: bool,
    pub show_settings: bool,
    pub show_ask_siri: bool,
}

impl Default for SpotlightConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            show_calculator: true,
            show_settings: true,
            show_ask_siri: true,
        }
    }
}

/// Theme selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Light,
    Dark,
}

/// Appearance and Liquid Glass visual tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub theme: ThemeMode,
    pub accent_color: String,
    pub transparency_effects: bool,
    pub glass_preset: GlassPreset,
    pub glass_tint_opacity: f32,
    pub glass_specular_rim: bool,
    pub glass_border_strength: f32,
    pub glass_system_backdrop: bool,
    pub corner_radius: f32,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            accent_color: "#0A84FF".to_string(),
            transparency_effects: true,
            glass_preset: GlassPreset::GoldenGate,
            glass_tint_opacity: 0.72,
            glass_specular_rim: true,
            glass_border_strength: 1.0,
            glass_system_backdrop: false,
            corner_radius: 20.0,
        }
    }
}

/// Dock edge position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    #[default]
    Bottom,
    Left,
    Right,
}

/// A user-pinned application entry in the Floating Dock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedApp {
    pub name: String,
    /// Executable path, `shell:AppsFolder\...`, or URI (e.g. `ms-settings:`).
    pub target: String,
    #[serde(default)]
    pub args: Option<String>,
    #[serde(default)]
    pub icon_hint: Option<String>,
}

/// Module B — Floating Dock configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockConfig {
    pub enabled: bool,
    pub position: DockPosition,
    pub icon_size: f32,
    pub max_magnification: f32,
    pub magnification_enabled: bool,
    pub magnification_radius: f32,
    pub auto_hide: bool,
    pub show_running_indicators: bool,
    pub show_tooltips: bool,
    pub show_control_center: bool,
    pub show_notifications: bool,
    pub bottom_margin: f32,
    pub padding: f32,
    pub item_spacing: f32,
    pub pinned_apps: Vec<PinnedApp>,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            position: DockPosition::Bottom,
            icon_size: 48.0,
            max_magnification: 1.6,
            magnification_enabled: true,
            magnification_radius: 120.0,
            auto_hide: false,
            show_running_indicators: true,
            show_tooltips: true,
            show_control_center: true,
            show_notifications: true,
            bottom_margin: 8.0,
            padding: 8.0,
            item_spacing: 6.0,
            pinned_apps: vec![
                PinnedApp {
                    name: "File Explorer".to_string(),
                    target: "explorer.exe".to_string(),
                    args: None,
                    icon_hint: Some("explorer".to_string()),
                },
                PinnedApp {
                    name: "Terminal".to_string(),
                    target: "wt.exe".to_string(),
                    args: None,
                    icon_hint: Some("terminal".to_string()),
                },
                PinnedApp {
                    name: "Notepad".to_string(),
                    target: "notepad.exe".to_string(),
                    args: None,
                    icon_hint: Some("notepad".to_string()),
                },
                PinnedApp {
                    name: "Settings".to_string(),
                    target: "ms-settings:".to_string(),
                    args: None,
                    icon_hint: Some("settings".to_string()),
                },
            ],
        }
    }
}

/// Module C — Top Menu Bar configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuBarConfig {
    pub enabled: bool,
    pub height: f32,
    /// Opt-in `SHAppBarMessage` screen reservation on the top edge only.
    pub reserve_screen_space: bool,
    pub show_active_app: bool,
    pub show_clock: bool,
    pub show_seconds: bool,
    pub use_24h_clock: bool,
    pub show_date: bool,
    pub show_battery: bool,
    pub show_volume: bool,
    pub show_network: bool,
    pub use_system_backdrop: bool,
}

impl Default for MenuBarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 28.0,
            reserve_screen_space: false,
            show_active_app: true,
            show_clock: true,
            show_seconds: false,
            use_24h_clock: false,
            show_date: true,
            show_battery: true,
            show_volume: true,
            show_network: false,
            use_system_backdrop: true,
        }
    }
}

/// Global keyboard shortcuts (registered via `RegisterHotKey`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub emergency_exit: String,
    pub spotlight: String,
    pub siri: String,
    pub settings: String,
    pub mission_control: String,
    pub launchpad: String,
    pub control_center: String,
    pub toggle_dock: String,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            emergency_exit: "Ctrl+Alt+Shift+Q".to_string(),
            spotlight: "Ctrl+Space".to_string(),
            siri: "Ctrl+Alt+A".to_string(),
            settings: "Ctrl+Alt+S".to_string(),
            mission_control: "Ctrl+Alt+Up".to_string(),
            launchpad: "Ctrl+Alt+L".to_string(),
            control_center: "Ctrl+Alt+C".to_string(),
            toggle_dock: "Ctrl+Alt+D".to_string(),
        }
    }
}

/// Override policy for reduced motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReducedMotionPolicy {
    /// Follow Windows `SPI_GETCLIENTAREAANIMATION`.
    #[default]
    Auto,
    On,
    Off,
}

/// Override policy for battery-friendly mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BatteryPolicy {
    /// Automatically activate on DC power or Battery Saver.
    #[default]
    Auto,
    On,
    Off,
}

/// Resource budget, power, and animation policy configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceConfig {
    pub reduced_motion: ReducedMotionPolicy,
    pub battery_friendly: BatteryPolicy,
    pub max_icon_cache_mb: usize,
    pub target_fps_cap: u32,
    pub suspend_on_fullscreen: bool,
    pub battery_max_magnification: f32,
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            reduced_motion: ReducedMotionPolicy::Auto,
            battery_friendly: BatteryPolicy::Auto,
            max_icon_cache_mb: 16,
            target_fps_cap: 60,
            suspend_on_fullscreen: true,
            battery_max_magnification: 1.25,
        }
    }
}

/// Enable/disable toggles matching Master Prompt Modules A–J + opt-in startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    /// Module A: MACORA Desktop Core.
    pub core: bool,
    /// Module B: Floating Dock.
    pub dock: bool,
    /// Module C: Top Menu Bar.
    pub menu_bar: bool,
    /// Module D: Launchpad (planned).
    pub launchpad: bool,
    /// Module E: Finder-Inspired File Manager (planned).
    pub finder: bool,
    /// Module F: Control Center (planned).
    pub control_center: bool,
    /// Module G: Mission Control (planned).
    pub mission_control: bool,
    /// Module H: Notification Center (planned, optional feature).
    pub notification_center: bool,
    /// Module I: Desktop Widgets (planned).
    pub widgets: bool,
    /// Module J: Spotlight-Inspired Search (planned).
    pub spotlight: bool,
    /// Opt-in Windows startup registration (`HKCU\...\Run`). Always false by default.
    pub auto_start_opt_in: bool,
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            core: true,
            dock: true,
            menu_bar: true,
            launchpad: false,
            finder: false,
            control_center: false,
            mission_control: false,
            notification_center: false,
            widgets: false,
            spotlight: false,
            auto_start_opt_in: false,
        }
    }
}

impl MacoraConfig {
    /// Clamp numeric values into safe, sane bounds to protect layout and RAM budgets.
    pub fn sanitize(&mut self) {
        self.schema_version = SCHEMA_VERSION;

        self.appearance.glass_tint_opacity = clamp_f32(self.appearance.glass_tint_opacity, 0.1, 1.0);
        self.appearance.glass_border_strength = clamp_f32(self.appearance.glass_border_strength, 0.0, 2.0);
        self.appearance.corner_radius = clamp_f32(self.appearance.corner_radius, 0.0, 36.0);

        self.dock.icon_size = clamp_f32(self.dock.icon_size, 24.0, 96.0);
        self.dock.max_magnification = clamp_f32(self.dock.max_magnification, 1.0, 2.5);
        self.dock.magnification_radius = clamp_f32(self.dock.magnification_radius, 40.0, 320.0);
        self.dock.bottom_margin = clamp_f32(self.dock.bottom_margin, 0.0, 48.0);
        self.dock.padding = clamp_f32(self.dock.padding, 2.0, 24.0);
        self.dock.item_spacing = clamp_f32(self.dock.item_spacing, 0.0, 24.0);

        self.menu_bar.height = clamp_f32(self.menu_bar.height, 20.0, 48.0);

        self.performance.max_icon_cache_mb = self.performance.max_icon_cache_mb.clamp(4, 64);
        self.performance.target_fps_cap = self.performance.target_fps_cap.clamp(15, 240);
        self.performance.battery_max_magnification =
            clamp_f32(self.performance.battery_max_magnification, 1.0, 2.0);
    }

    /// Serialize this configuration to pretty TOML.
    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(ConfigError::Serialize)
    }

    /// Parse a configuration from TOML text and sanitize bounds.
    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let mut cfg: Self = toml::from_str(input).map_err(ConfigError::Deserialize)?;
        cfg.sanitize();
        Ok(cfg)
    }

    /// Load configuration from the default `%APPDATA%\MACORA\config.toml` path.
    pub fn load_default() -> Result<LoadOutcome, ConfigError> {
        let path = default_config_path().ok_or(ConfigError::MissingBaseDir)?;
        Self::load_from(&path)
    }

    /// Load configuration from `path`.
    ///
    /// - If `path` does not exist, creates parent directories and writes defaults atomically.
    /// - If `path` exists but contains invalid TOML, backs it up to a `.bak` sibling file,
    ///   writes clean defaults atomically, and reports `recovered_from_corruption = true`.
    pub fn load_from(path: &Path) -> Result<LoadOutcome, ConfigError> {
        if !path.exists() {
            let defaults = Self::default();
            defaults.save_to(path)?;
            return Ok(LoadOutcome {
                config: defaults,
                path: path.to_path_buf(),
                created_default: true,
                recovered_from_corruption: false,
                backup_path: None,
            });
        }

        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;

        match Self::from_toml_str(&raw) {
            Ok(config) => Ok(LoadOutcome {
                config,
                path: path.to_path_buf(),
                created_default: false,
                recovered_from_corruption: false,
                backup_path: None,
            }),
            Err(parse_err) => {
                let backup_path = backup_corrupt_file(path);
                tracing::warn!(
                    path = %path.display(),
                    backup = ?backup_path,
                    error = %parse_err,
                    "corrupt config TOML detected; backed up and restored defaults"
                );
                let defaults = Self::default();
                defaults.save_to(path)?;
                Ok(LoadOutcome {
                    config: defaults,
                    path: path.to_path_buf(),
                    created_default: false,
                    recovered_from_corruption: true,
                    backup_path,
                })
            }
        }
    }

    /// Atomically save this configuration to the default path.
    pub fn save_default(&self) -> Result<(), ConfigError> {
        let path = default_config_path().ok_or(ConfigError::MissingBaseDir)?;
        self.save_to(&path)
    }

    /// Atomically save this configuration to `path` via a sibling temp file + rename.
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
        }

        let mut sanitized = self.clone();
        sanitized.sanitize();
        let contents = sanitized.to_toml_string()?;

        let tmp_name = format!(
            ".{}.{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.toml"),
            std::process::id()
        );
        let tmp_path = path.with_file_name(tmp_name);

        let write_result = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(contents.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(source) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io {
                path: tmp_path,
                source,
            });
        }

        if let Err(source) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            });
        }

        Ok(())
    }

    /// Reset configuration at the default path back to defaults.
    pub fn restore_defaults() -> Result<Self, ConfigError> {
        let path = default_config_path().ok_or(ConfigError::MissingBaseDir)?;
        Self::restore_defaults_at(&path)
    }

    /// Reset configuration at `path` back to defaults atomically.
    pub fn restore_defaults_at(path: &Path) -> Result<Self, ConfigError> {
        let defaults = Self::default();
        defaults.save_to(path)?;
        Ok(defaults)
    }
}

/// Resolve `%APPDATA%\MACORA` (falling back to `%LOCALAPPDATA%\MACORA` or `$HOME/.config/macora`).
pub fn default_config_dir() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            return Some(PathBuf::from(appdata).join("MACORA"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return Some(PathBuf::from(local).join("MACORA"));
        }
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("macora"))
}

/// Resolve `%APPDATA%\MACORA\config.toml`.
pub fn default_config_path() -> Option<PathBuf> {
    default_config_dir().map(|dir| dir.join("config.toml"))
}

/// Resolve `%LOCALAPPDATA%\MACORA\logs`.
pub fn default_log_dir() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return Some(PathBuf::from(local).join("MACORA").join("logs"));
        }
    }
    default_config_dir().map(|dir| dir.join("logs"))
}

/// Resolve `%LOCALAPPDATA%\MACORA\cache`.
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return Some(PathBuf::from(local).join("MACORA").join("cache"));
        }
    }
    default_config_dir().map(|dir| dir.join("cache"))
}

fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if value.is_nan() {
        return min;
    }
    value.clamp(min, max)
}

fn backup_corrupt_file(path: &Path) -> Option<PathBuf> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let backup = path.with_file_name(format!("{file_name}.corrupt-{ts}.bak"));
    if fs::copy(path, &backup).is_ok() {
        Some(backup)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_config_path(label: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "macora_config_test_{}_{}_{}",
                std::process::id(),
                label,
                id
            ))
            .join("config.toml")
    }

    fn cleanup(path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn default_round_trip() {
        let original = MacoraConfig::default();
        let toml_text = original.to_toml_string().expect("serialize default config");
        let parsed = MacoraConfig::from_toml_str(&toml_text).expect("parse default config");
        assert_eq!(original, parsed);
    }

    #[test]
    fn missing_file_creates_defaults() {
        let path = temp_config_path("missing");
        cleanup(&path);

        let outcome = MacoraConfig::load_from(&path).expect("load creates default");
        assert!(outcome.created_default);
        assert!(!outcome.recovered_from_corruption);
        assert!(outcome.backup_path.is_none());
        assert!(path.exists());
        assert_eq!(outcome.config, MacoraConfig::default());

        cleanup(&path);
    }

    #[test]
    fn partial_toml_preserves_defaults() {
        let raw = r#"
[dock]
icon_size = 56.0
auto_hide = true

[menu_bar]
use_24h_clock = true
"#;
        let cfg = MacoraConfig::from_toml_str(raw).expect("parse partial config");
        assert_eq!(cfg.dock.icon_size, 56.0);
        assert!(cfg.dock.auto_hide);
        assert_eq!(cfg.dock.max_magnification, DockConfig::default().max_magnification);
        assert!(cfg.menu_bar.use_24h_clock);
        assert_eq!(cfg.menu_bar.height, MenuBarConfig::default().height);
        assert!(!cfg.modules.auto_start_opt_in);
    }

    #[test]
    fn corrupt_toml_backs_up_and_restores_defaults() {
        let path = temp_config_path("corrupt");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temp dir");
        }
        fs::write(&path, "this = [not valid toml").expect("write corrupt file");

        let outcome = MacoraConfig::load_from(&path).expect("recover corrupt config");
        assert!(!outcome.created_default);
        assert!(outcome.recovered_from_corruption);
        let backup = outcome.backup_path.expect("backup path created");
        assert!(backup.exists());
        let backup_contents = fs::read_to_string(&backup).expect("read backup");
        assert!(backup_contents.contains("not valid toml"));
        assert_eq!(outcome.config, MacoraConfig::default());

        // Reloading now should succeed cleanly without recovery.
        let second = MacoraConfig::load_from(&path).expect("reload clean config");
        assert!(!second.recovered_from_corruption);
        assert!(!second.created_default);

        cleanup(&path);
    }

    #[test]
    fn sanitize_clamps_out_of_range_values() {
        let mut cfg = MacoraConfig::default();
        cfg.dock.icon_size = 500.0;
        cfg.dock.max_magnification = 0.2;
        cfg.menu_bar.height = 4.0;
        cfg.appearance.glass_tint_opacity = f32::NAN;
        cfg.performance.max_icon_cache_mb = 999;
        cfg.performance.target_fps_cap = 1000;
        cfg.sanitize();

        assert_eq!(cfg.dock.icon_size, 96.0);
        assert_eq!(cfg.dock.max_magnification, 1.0);
        assert_eq!(cfg.menu_bar.height, 20.0);
        assert_eq!(cfg.appearance.glass_tint_opacity, 0.1);
        assert_eq!(cfg.performance.max_icon_cache_mb, 64);
        assert_eq!(cfg.performance.target_fps_cap, 240);
    }

    #[test]
    fn save_overwrite_and_restore_defaults() {
        let path = temp_config_path("restore");
        let mut modified = MacoraConfig::default();
        modified.dock.icon_size = 64.0;
        modified.menu_bar.reserve_screen_space = true;
        modified.save_to(&path).expect("save modified");

        let loaded = MacoraConfig::load_from(&path).expect("load modified");
        assert_eq!(loaded.config.dock.icon_size, 64.0);
        assert!(loaded.config.menu_bar.reserve_screen_space);

        let restored = MacoraConfig::restore_defaults_at(&path).expect("restore defaults");
        assert_eq!(restored, MacoraConfig::default());

        let reloaded = MacoraConfig::load_from(&path).expect("reload restored");
        assert_eq!(reloaded.config, MacoraConfig::default());

        cleanup(&path);
    }
}
