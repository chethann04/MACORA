//! Shared event types, module identifiers (A–J), system snapshots, and thread-safe event bus.

use macora_config::MacoraConfig;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, mpsc};

/// Canonical module identifiers aligned with the MACORA Master Prompt (A–J).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    /// A = MACORA Desktop Core
    Core,
    /// B = Floating Dock
    Dock,
    /// C = Top Menu Bar
    MenuBar,
    /// D = Launchpad
    Launchpad,
    /// E = Finder-Inspired File Manager
    Finder,
    /// F = Control Center
    ControlCenter,
    /// G = Mission Control
    MissionControl,
    /// H = Notification Center
    NotificationCenter,
    /// I = Desktop Widgets
    Widgets,
    /// J = Spotlight-Inspired Search
    Spotlight,
}

impl ModuleId {
    pub const fn code(self) -> char {
        match self {
            ModuleId::Core => 'A',
            ModuleId::Dock => 'B',
            ModuleId::MenuBar => 'C',
            ModuleId::Launchpad => 'D',
            ModuleId::Finder => 'E',
            ModuleId::ControlCenter => 'F',
            ModuleId::MissionControl => 'G',
            ModuleId::NotificationCenter => 'H',
            ModuleId::Widgets => 'I',
            ModuleId::Spotlight => 'J',
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            ModuleId::Core => "MACORA Desktop Core",
            ModuleId::Dock => "Floating Dock",
            ModuleId::MenuBar => "Top Menu Bar",
            ModuleId::Launchpad => "Launchpad",
            ModuleId::Finder => "Finder-Inspired File Manager",
            ModuleId::ControlCenter => "Control Center",
            ModuleId::MissionControl => "Mission Control",
            ModuleId::NotificationCenter => "Notification Center",
            ModuleId::Widgets => "Desktop Widgets",
            ModuleId::Spotlight => "Spotlight-Inspired Search",
        }
    }
}

/// Runtime lifecycle state for a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleState {
    Disabled,
    Starting,
    Running,
    Degraded(String),
    Stopped,
    Faulted(String),
}

/// Snapshot of system AC/battery state from `GetSystemPowerStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerSnapshot {
    pub on_ac: bool,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub battery_saver: bool,
}

/// Snapshot of default audio render endpoint volume and mute state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioSnapshot {
    pub volume_scalar: f32,
    pub muted: bool,
    pub available: bool,
}

impl Default for AudioSnapshot {
    fn default() -> Self {
        Self {
            volume_scalar: 0.0,
            muted: false,
            available: false,
        }
    }
}

/// Snapshot of live Wi-Fi connection status via Windows Native Wi-Fi API (`wlanapi`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkSnapshot {
    pub adapter_present: bool,
    pub connected: bool,
    pub ssid: Option<String>,
    pub signal_percent: Option<u8>,
}

/// Snapshot of live Bluetooth radio and connected device count via `bluetoothapis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BluetoothSnapshot {
    pub radio_present: bool,
    pub enabled: bool,
    pub connected_devices: u32,
}

/// Snapshot of built-in display brightness via WMI (`root\WMI`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BrightnessSnapshot {
    pub available: bool,
    pub level_percent: u8,
}

/// Monitor geometry and DPI metrics in physical pixels + scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayMetrics {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width_px: i32,
    pub height_px: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width_px: i32,
    pub work_height_px: i32,
    pub dpi: u32,
    pub scale_factor: f32,
    pub refresh_hz: u32,
}

impl Default for DisplayMetrics {
    fn default() -> Self {
        Self {
            origin_x: 0,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            work_x: 0,
            work_y: 0,
            work_width_px: 1920,
            work_height_px: 1020,
            dpi: 96,
            scale_factor: 1.0,
            refresh_hz: 60,
        }
    }
}

/// Summary of an eligible top-level application window for Dock / Menu Bar / Mission Control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    pub hwnd: isize,
    pub title: String,
    pub app_name: String,
    pub exe_path: Option<String>,
    pub process_id: u32,
    pub is_foreground: bool,
    pub is_minimized: bool,
}

/// Typed shell events routed from background watchers, hotkeys, and Win32 messages.
#[derive(Debug, Clone)]
pub enum ShellEvent {
    ForegroundChanged(Option<WindowEntry>),
    WindowsUpdated(Vec<WindowEntry>),
    PowerChanged(PowerSnapshot),
    AudioChanged(AudioSnapshot),
    NetworkChanged(NetworkSnapshot),
    BluetoothChanged(BluetoothSnapshot),
    BrightnessChanged(BrightnessSnapshot),
    DisplayChanged(DisplayMetrics),
    DpiChanged { hwnd: isize, dpi: u32, scale_factor: f32 },
    ThemeChanged { system_dark: bool, system_transparency: bool },
    FullscreenChanged(bool),
    ConfigReloaded(Box<MacoraConfig>),
    HotkeyPressed(String),
    ToggleModule(ModuleId),
    RequestReloadConfig,
    RequestOpenConfigFile,
    RequestQuit,
}

type WakeupFn = Arc<dyn Fn() + Send + Sync>;

/// Cheaply cloneable sender half of the MACORA event bus.
#[derive(Clone)]
pub struct EventSender {
    tx: mpsc::Sender<ShellEvent>,
    wakeup: Option<WakeupFn>,
}

impl EventSender {
    pub fn send(&self, event: ShellEvent) -> bool {
        let sent = self.tx.send(event).is_ok();
        if sent {
            if let Some(ref wake) = self.wakeup {
                wake();
            }
        }
        sent
    }
}

/// Lock-free single-consumer event bus with an optional wakeup hook (e.g. `PostMessageW`).
pub struct EventBus {
    tx: mpsc::Sender<ShellEvent>,
    rx: mpsc::Receiver<ShellEvent>,
    wakeup: Option<WakeupFn>,
}

impl EventBus {
    pub fn new(wakeup: Option<WakeupFn>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, wakeup }
    }

    pub fn sender(&self) -> EventSender {
        EventSender {
            tx: self.tx.clone(),
            wakeup: self.wakeup.clone(),
        }
    }

    pub fn try_recv(&self) -> Option<ShellEvent> {
        self.rx.try_recv().ok()
    }

    pub fn drain(&self) -> Vec<ShellEvent> {
        let mut events = Vec::new();
        while let Ok(evt) = self.rx.try_recv() {
            events.push(evt);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn module_codes_match_master_prompt() {
        assert_eq!(ModuleId::Core.code(), 'A');
        assert_eq!(ModuleId::Dock.code(), 'B');
        assert_eq!(ModuleId::MenuBar.code(), 'C');
        assert_eq!(ModuleId::Launchpad.code(), 'D');
        assert_eq!(ModuleId::Finder.code(), 'E');
        assert_eq!(ModuleId::ControlCenter.code(), 'F');
        assert_eq!(ModuleId::MissionControl.code(), 'G');
        assert_eq!(ModuleId::NotificationCenter.code(), 'H');
        assert_eq!(ModuleId::Widgets.code(), 'I');
        assert_eq!(ModuleId::Spotlight.code(), 'J');
    }

    #[test]
    fn event_bus_invokes_wakeup_and_drains() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = Arc::clone(&wakes);
        let bus = EventBus::new(Some(Arc::new(move || {
            wakes_clone.fetch_add(1, Ordering::Relaxed);
        })));
        let tx = bus.sender();
        assert!(tx.send(ShellEvent::RequestReloadConfig));
        assert!(tx.send(ShellEvent::RequestQuit));
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert_eq!(bus.drain().len(), 2);
        assert!(bus.try_recv().is_none());
    }
}
