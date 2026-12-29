//! Typed actions emitted by the Top Menu Bar and pure-Rust dropdown menu builders.

use crate::layout::{ClockSnapshot, MenuItemId, format_active_app_name};
use macora_core::{AudioSnapshot, BluetoothSnapshot, NetworkSnapshot, PowerSnapshot, WindowEntry};

/// High-level action emitted when the user selects a Top Menu Bar item.
/// Drained via `TopMenuBar::take_actions()` by `macora-shell`.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuBarAction {
    ToggleTheme,
    ToggleReducedMotion,
    ReloadConfig,
    OpenConfigFolder,
    OpenSettings,
    OpenUrlOrShell(String),
    SetVolume(f32),
    AdjustVolumeDelta(f32),
    ToggleMute,
    WindowMinimize(isize),
    WindowMaximize(isize),
    WindowClose(isize),
    ShowDesktop,
    OpenControlCenter,
    ToggleControlCenter { anchor_x_px: i32, anchor_bottom_px: i32 },
    ToggleVolumePopover { anchor_x_px: i32, anchor_bottom_px: i32 },
    OpenAbout,
    ExitRequested,
}

/// Pure-Rust descriptor for a native Win32 popup dropdown menu item.
#[derive(Debug, Clone, PartialEq)]
pub enum DropdownItem {
    Action {
        id: u32,
        label: String,
        checked: bool,
        action: MenuBarAction,
    },
    Info {
        label: String,
    },
    Separator,
}

/// Context needed to construct truthful, live dropdown menus.
pub struct MenuContext<'a> {
    pub foreground: Option<&'a WindowEntry>,
    pub power: PowerSnapshot,
    pub audio: AudioSnapshot,
    pub network: &'a NetworkSnapshot,
    pub bluetooth: BluetoothSnapshot,
    pub clock: &'a ClockSnapshot,
    pub is_dark: bool,
}

/// Build the dropdown menu items for a clicked Top Menu Bar element.
/// Every enabled entry maps to a real, working `MenuBarAction` (no dead stubs).
pub fn build_dropdown_items(item: MenuItemId, ctx: &MenuContext<'_>) -> Vec<DropdownItem> {
    let mut items = Vec::new();
    let mut next_id: u32 = 1;
    let mut push_action =
        |list: &mut Vec<DropdownItem>, label: &str, checked: bool, action: MenuBarAction| {
            let id = next_id;
            next_id += 1;
            list.push(DropdownItem::Action {
                id,
                label: label.to_string(),
                checked,
                action,
            });
        };

    match item {
        MenuItemId::Logo => {
            push_action(&mut items, "About MACORA", false, MenuBarAction::OpenAbout);
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Reload Config",
                false,
                MenuBarAction::ReloadConfig,
            );
            let theme_label = if ctx.is_dark {
                "Switch to Light Appearance"
            } else {
                "Switch to Dark Appearance"
            };
            push_action(&mut items, theme_label, false, MenuBarAction::ToggleTheme);
            push_action(
                &mut items,
                "Toggle Reduced Motion",
                false,
                MenuBarAction::ToggleReducedMotion,
            );
            push_action(
                &mut items,
                "Open Config Folder",
                false,
                MenuBarAction::OpenConfigFolder,
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Windows Settings",
                false,
                MenuBarAction::OpenSettings,
            );
            push_action(
                &mut items,
                "Task Manager",
                false,
                MenuBarAction::OpenUrlOrShell("taskmgr.exe".to_string()),
            );
            items.push(DropdownItem::Separator);
            push_action(&mut items, "Exit MACORA", false, MenuBarAction::ExitRequested);
        }

        MenuItemId::ActiveApp => {
            let app_label = format_active_app_name(ctx.foreground, 40);
            items.push(DropdownItem::Info { label: app_label });
            items.push(DropdownItem::Separator);
            if let Some(win) = ctx.foreground {
                push_action(
                    &mut items,
                    "Minimize Window",
                    false,
                    MenuBarAction::WindowMinimize(win.hwnd),
                );
                push_action(
                    &mut items,
                    "Maximize / Restore",
                    false,
                    MenuBarAction::WindowMaximize(win.hwnd),
                );
                items.push(DropdownItem::Separator);
                push_action(
                    &mut items,
                    "Close Window",
                    false,
                    MenuBarAction::WindowClose(win.hwnd),
                );
                items.push(DropdownItem::Separator);
            }
            push_action(&mut items, "Show Desktop", false, MenuBarAction::ShowDesktop);
        }

        MenuItemId::File => {
            push_action(
                &mut items,
                "Open File Explorer",
                false,
                MenuBarAction::OpenUrlOrShell("explorer.exe".to_string()),
            );
            push_action(
                &mut items,
                "Open Terminal",
                false,
                MenuBarAction::OpenUrlOrShell("wt.exe".to_string()),
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Open Config Folder",
                false,
                MenuBarAction::OpenConfigFolder,
            );
            push_action(
                &mut items,
                "Reload Config",
                false,
                MenuBarAction::ReloadConfig,
            );
            if let Some(win) = ctx.foreground {
                items.push(DropdownItem::Separator);
                push_action(
                    &mut items,
                    "Close Active Window",
                    false,
                    MenuBarAction::WindowClose(win.hwnd),
                );
            }
        }

        MenuItemId::Edit => {
            push_action(
                &mut items,
                "Open Config Folder",
                false,
                MenuBarAction::OpenConfigFolder,
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Clipboard Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:clipboard".to_string()),
            );
            push_action(
                &mut items,
                "Typing Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:typing".to_string()),
            );
            push_action(
                &mut items,
                "Personalization…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:personalization".to_string()),
            );
        }

        MenuItemId::View => {
            push_action(
                &mut items,
                "Toggle Light / Dark",
                ctx.is_dark,
                MenuBarAction::ToggleTheme,
            );
            push_action(
                &mut items,
                "Toggle Reduced Motion",
                false,
                MenuBarAction::ToggleReducedMotion,
            );
            push_action(
                &mut items,
                "Open Control Center",
                false,
                MenuBarAction::OpenControlCenter,
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Display Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:display".to_string()),
            );
            push_action(
                &mut items,
                "Personalization…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:personalization".to_string()),
            );
        }

        MenuItemId::Window => {
            if let Some(win) = ctx.foreground {
                push_action(
                    &mut items,
                    "Minimize Active",
                    false,
                    MenuBarAction::WindowMinimize(win.hwnd),
                );
                push_action(
                    &mut items,
                    "Maximize / Restore Active",
                    false,
                    MenuBarAction::WindowMaximize(win.hwnd),
                );
                push_action(
                    &mut items,
                    "Close Active",
                    false,
                    MenuBarAction::WindowClose(win.hwnd),
                );
                items.push(DropdownItem::Separator);
            }
            push_action(&mut items, "Show Desktop", false, MenuBarAction::ShowDesktop);
            push_action(
                &mut items,
                "Task Manager",
                false,
                MenuBarAction::OpenUrlOrShell("taskmgr.exe".to_string()),
            );
        }

        MenuItemId::Battery => {
            let status = format_power_status(ctx.power);
            items.push(DropdownItem::Info { label: status });
            if ctx.power.battery_saver {
                items.push(DropdownItem::Info {
                    label: "Battery Saver is Active".to_string(),
                });
            }
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Windows Power Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:powersleep".to_string()),
            );
        }

        MenuItemId::Volume => {
            let pct = (ctx.audio.volume_scalar.clamp(0.0, 1.0) * 100.0).round() as i32;
            let status = if !ctx.audio.available {
                "No default audio device".to_string()
            } else if ctx.audio.muted {
                format!("Output: Muted ({pct}%)")
            } else {
                format!("Output Volume: {pct}%")
            };
            items.push(DropdownItem::Info { label: status });
            if ctx.audio.available {
                items.push(DropdownItem::Separator);
                let mute_label = if ctx.audio.muted { "Unmute" } else { "Mute" };
                push_action(
                    &mut items,
                    mute_label,
                    ctx.audio.muted,
                    MenuBarAction::ToggleMute,
                );
                items.push(DropdownItem::Separator);
                for level in [25u8, 50, 75, 100] {
                    let is_current = !ctx.audio.muted && (pct - level as i32).abs() <= 4;
                    push_action(
                        &mut items,
                        &format!("{level}%"),
                        is_current,
                        MenuBarAction::SetVolume(level as f32 / 100.0),
                    );
                }
            }
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Sound Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:sound".to_string()),
            );
        }

        MenuItemId::Network => {
            let status = if !ctx.network.adapter_present {
                "No Wi-Fi adapter detected".to_string()
            } else if ctx.network.connected {
                match (ctx.network.ssid.as_deref(), ctx.network.signal_percent) {
                    (Some(ssid), Some(sig)) => format!("Wi-Fi: {ssid} ({sig}%)"),
                    (Some(ssid), None) => format!("Wi-Fi: {ssid} (Connected)"),
                    (None, Some(sig)) => format!("Wi-Fi: Connected ({sig}%)"),
                    (None, None) => "Wi-Fi: Connected".to_string(),
                }
            } else {
                "Wi-Fi: Disconnected".to_string()
            };
            items.push(DropdownItem::Info { label: status });
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Wi-Fi Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:network-wifi".to_string()),
            );
            push_action(
                &mut items,
                "Network & Internet…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:network-status".to_string()),
            );
        }

        MenuItemId::Bluetooth => {
            let status = if !ctx.bluetooth.radio_present {
                "Bluetooth: No adapter detected".to_string()
            } else if ctx.bluetooth.connected_devices > 0 {
                format!(
                    "Bluetooth: On ({} connected)",
                    ctx.bluetooth.connected_devices
                )
            } else if ctx.bluetooth.enabled {
                "Bluetooth: On (No devices connected)".to_string()
            } else {
                "Bluetooth: Off".to_string()
            };
            items.push(DropdownItem::Info { label: status });
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Bluetooth Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:bluetooth".to_string()),
            );
        }

        MenuItemId::Notifications => {
            push_action(
                &mut items,
                "Open Notification Center",
                false,
                MenuBarAction::OpenUrlOrShell("ms-actioncenter:".to_string()),
            );
            push_action(
                &mut items,
                "Notification Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:notifications".to_string()),
            );
        }

        MenuItemId::ControlCenter => {
            push_action(
                &mut items,
                "Open Control Center",
                false,
                MenuBarAction::OpenControlCenter,
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Toggle Light / Dark",
                ctx.is_dark,
                MenuBarAction::ToggleTheme,
            );
            push_action(
                &mut items,
                "Toggle Reduced Motion",
                false,
                MenuBarAction::ToggleReducedMotion,
            );
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Windows Settings…",
                false,
                MenuBarAction::OpenSettings,
            );
        }

        MenuItemId::Clock => {
            items.push(DropdownItem::Info {
                label: ctx.clock.format_full_date(),
            });
            items.push(DropdownItem::Separator);
            push_action(
                &mut items,
                "Date & Time Settings…",
                false,
                MenuBarAction::OpenUrlOrShell("ms-settings:dateandtime".to_string()),
            );
        }
    }

    items
}

fn format_power_status(power: PowerSnapshot) -> String {
    match (power.on_ac, power.battery_percent, power.charging) {
        (true, Some(pct), true) => format!("Charging — {pct}% (AC Power)"),
        (true, Some(pct), false) => format!("AC Power — {pct}%"),
        (false, Some(pct), _) => format!("On Battery — {pct}%"),
        (true, None, _) => "AC Power (Desktop)".to_string(),
        (false, None, _) => "Power Status Unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropdowns_contain_real_actions() {
        let clock = ClockSnapshot::default();
        let win = WindowEntry {
            hwnd: 99,
            title: "Doc".into(),
            app_name: "notepad".into(),
            exe_path: None,
            process_id: 10,
            is_foreground: true,
            is_minimized: false,
        };
        let net = NetworkSnapshot {
            adapter_present: true,
            connected: true,
            ssid: Some("TestNet".into()),
            signal_percent: Some(85),
        };
        let bt = BluetoothSnapshot {
            radio_present: true,
            enabled: true,
            connected_devices: 1,
        };
        let ctx = MenuContext {
            foreground: Some(&win),
            power: PowerSnapshot {
                on_ac: true,
                battery_percent: Some(80),
                charging: true,
                battery_saver: false,
            },
            audio: AudioSnapshot {
                volume_scalar: 0.5,
                muted: false,
                available: true,
            },
            network: &net,
            bluetooth: bt,
            clock: &clock,
            is_dark: true,
        };

        let logo = build_dropdown_items(MenuItemId::Logo, &ctx);
        assert!(logo.iter().any(|i| matches!(i, DropdownItem::Action { action: MenuBarAction::ExitRequested, .. })));

        let window = build_dropdown_items(MenuItemId::Window, &ctx);
        assert!(window.iter().any(|i| matches!(i, DropdownItem::Action { action: MenuBarAction::WindowMinimize(99), .. })));
        assert!(window.iter().any(|i| matches!(i, DropdownItem::Action { action: MenuBarAction::ShowDesktop, .. })));

        let volume = build_dropdown_items(MenuItemId::Volume, &ctx);
        assert!(volume.iter().any(|i| matches!(i, DropdownItem::Action { action: MenuBarAction::ToggleMute, .. })));
        assert!(volume.iter().any(|i| matches!(i, DropdownItem::Action { action: MenuBarAction::SetVolume(v), checked: true, .. } if (*v - 0.5).abs() < 1e-4)));
    }
}
