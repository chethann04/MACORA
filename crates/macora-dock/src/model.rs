//! Pure data model, action enum, and app/window matching for the Floating Dock.

use macora_config::{DockConfig, PinnedApp};
use macora_core::WindowEntry;
use std::collections::HashSet;

/// Actions emitted by user interactions with the Floating Dock.
///
/// The shell host polls these via [`crate::FloatingDock::take_actions`] after dispatching
/// window messages. Immediate shell actions (`Launch`, `ActivateWindow`, `OpenTrash`,
/// `OpenFileLocation`) are also executed directly when `auto_execute_actions` is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    Launch {
        target: String,
        args: Option<String>,
        label: String,
    },
    ActivateWindow(isize),
    OpenTrash,
    ToggleControlCenter,
    OpenNotifications,
    OpenFileLocation(String),
    TogglePin {
        app: PinnedApp,
        pin: bool,
    },
    OpenSettings,
    ExitRequested,
}

/// Kind of entry displayed in the Floating Dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockItemKind {
    Pinned {
        app: PinnedApp,
        running_hwnds: Vec<isize>,
        active_exe_path: Option<String>,
    },
    RunningOnly {
        entry: WindowEntry,
    },
    ControlCenter,
    Notifications,
    Trash,
}

/// A resolved item slot rendered by the Floating Dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockItem {
    /// Stable identifier used to key animations and icon cache entries.
    pub id: String,
    /// Tooltip label (pinned app name or running window title/app name).
    pub label: String,
    pub kind: DockItemKind,
    /// Path or target string used for shell icon extraction.
    pub icon_key: Option<String>,
    /// Optional vector fallback hint (e.g., `"explorer"`, `"terminal"`, `"settings"`).
    pub fallback_hint: Option<String>,
    pub is_running: bool,
    pub is_foreground: bool,
    pub show_divider_before: bool,
}

impl DockItem {
    /// Best available executable path on disk for `"Open File Location"`.
    pub fn file_location_target(&self) -> Option<String> {
        match &self.kind {
            DockItemKind::Pinned {
                app,
                active_exe_path,
                ..
            } => active_exe_path
                .clone()
                .or_else(|| {
                    if is_probably_path_target(&app.target) {
                        Some(app.target.clone())
                    } else {
                        None
                    }
                }),
            DockItemKind::RunningOnly { entry } => entry.exe_path.clone(),
            DockItemKind::ControlCenter | DockItemKind::Notifications | DockItemKind::Trash => None,
        }
    }

    /// Primary running HWND to focus when clicked, if any.
    pub fn primary_hwnd(&self) -> Option<isize> {
        match &self.kind {
            DockItemKind::Pinned { running_hwnds, .. } => running_hwnds.first().copied(),
            DockItemKind::RunningOnly { entry } => Some(entry.hwnd),
            DockItemKind::ControlCenter | DockItemKind::Notifications | DockItemKind::Trash => None,
        }
    }

    pub fn is_pinned(&self) -> bool {
        matches!(self.kind, DockItemKind::Pinned { .. })
    }

    pub fn is_trash(&self) -> bool {
        matches!(self.kind, DockItemKind::Trash)
    }

    pub fn is_system_item(&self) -> bool {
        matches!(
            self.kind,
            DockItemKind::ControlCenter | DockItemKind::Notifications | DockItemKind::Trash
        )
    }
}

/// Canonical Recycle Bin shell target.
pub const TRASH_TARGET: &str = "shell:RecycleBinFolder";

/// Extract a lowercase, extension-less executable or basename for fuzzy matching.
pub fn normalize_exe_stem(input: &str) -> String {
    let trimmed = input.trim().trim_matches('"');
    let after_sep = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed);
    let lower = after_sep.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Returns true if `target` looks like a local filesystem path or executable rather than a URI.
pub fn is_probably_path_target(target: &str) -> bool {
    let t = target.trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("shell:") || lower.starts_with("ms-") || lower.contains("://") {
        return false;
    }
    // Drive path, UNC path, or `.exe`/`.lnk` file name.
    (t.len() >= 3 && t.as_bytes()[1] == b':')
        || t.starts_with("\\\\")
        || lower.ends_with(".exe")
        || lower.ends_with(".lnk")
}

/// Match a running top-level window against a user-pinned Dock entry.
pub fn matches_pinned_app(app: &PinnedApp, entry: &WindowEntry) -> bool {
    let target_lower = app.target.trim().to_ascii_lowercase();
    let target_stem = normalize_exe_stem(&app.target);
    let exe_stem = entry
        .exe_path
        .as_deref()
        .map(normalize_exe_stem)
        .unwrap_or_default();
    let app_stem = normalize_exe_stem(&entry.app_name);

    // Exact full-path match (when pinned target is a full path).
    if let Some(ref exe) = entry.exe_path {
        if exe.eq_ignore_ascii_case(app.target.trim().trim_matches('"')) {
            return true;
        }
    }

    // Known Windows URI / alias mappings.
    if target_lower.starts_with("ms-settings:")
        && (exe_stem == "systemsettings" || app_stem == "systemsettings")
    {
        return true;
    }
    if (target_stem == "wt" || target_stem == "windowsterminal")
        && (exe_stem == "windowsterminal" || exe_stem == "wt" || app_stem == "windowsterminal")
    {
        return true;
    }

    if !target_stem.is_empty() {
        if !exe_stem.is_empty() && exe_stem == target_stem {
            return true;
        }
        if !app_stem.is_empty() && app_stem == target_stem {
            return true;
        }
    }

    // Last resort: match explicit app name when target is a non-path alias/URI.
    !app.name.trim().is_empty()
        && !is_probably_path_target(&app.target)
        && entry.app_name.eq_ignore_ascii_case(app.name.trim())
}

/// Build the ordered list of Dock items:
/// `[Pinned apps...] | [Unpinned running apps (deduped & capped)...] | [Trash]`.
pub fn build_dock_items(
    config: &DockConfig,
    windows: &[WindowEntry],
    max_unpinned: usize,
) -> Vec<DockItem> {
    let mut items = Vec::with_capacity(config.pinned_apps.len() + max_unpinned + 1);
    let mut matched_hwnds = HashSet::new();

    for (idx, app) in config.pinned_apps.iter().enumerate() {
        let mut matched: Vec<&WindowEntry> = windows
            .iter()
            .filter(|w| matches_pinned_app(app, w))
            .collect();

        // Prefer foreground, then non-minimized windows when clicking a running app.
        matched.sort_by_key(|w| (if w.is_foreground { 0u8 } else { 1 }, if w.is_minimized { 1u8 } else { 0 }));

        let running_hwnds: Vec<isize> = matched.iter().map(|w| w.hwnd).collect();
        let is_running = !running_hwnds.is_empty();
        let is_foreground = matched.iter().any(|w| w.is_foreground);
        let active_exe_path = matched.iter().find_map(|w| w.exe_path.clone());

        for w in &matched {
            matched_hwnds.insert(w.hwnd);
        }

        let icon_key = active_exe_path
            .clone()
            .or_else(|| Some(app.target.clone()));

        let fallback_hint = app
            .icon_hint
            .clone()
            .or_else(|| Some(normalize_exe_stem(&app.target)));

        items.push(DockItem {
            id: format!("pin:{idx}:{}", app.target.to_ascii_lowercase()),
            label: app.name.clone(),
            kind: DockItemKind::Pinned {
                app: app.clone(),
                running_hwnds,
                active_exe_path,
            },
            icon_key,
            fallback_hint,
            is_running,
            is_foreground,
            show_divider_before: false,
        });
    }

    // Deduplicate unpinned running windows by executable stem so multiple windows from
    // the same app coalesce into a single Dock icon (matching macOS behavior).
    let mut unpinned_groups: Vec<WindowEntry> = Vec::new();
    let mut group_index: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();

    for w in windows {
        if matched_hwnds.contains(&w.hwnd) {
            continue;
        }
        let key = w
            .exe_path
            .as_deref()
            .map(normalize_exe_stem)
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| normalize_exe_stem(&w.app_name));
        let key = if key.is_empty() {
            format!("hwnd:{}", w.hwnd)
        } else {
            key
        };

        if let Some(&pos) = group_index.get(&key) {
            let cur = &mut unpinned_groups[pos];
            // Prefer foreground or non-minimized window as the representative entry.
            let better = (w.is_foreground && !cur.is_foreground)
                || (w.is_foreground == cur.is_foreground && !w.is_minimized && cur.is_minimized);
            if better {
                *cur = w.clone();
            }
        } else {
            let pos = unpinned_groups.len();
            group_index.insert(key, pos);
            unpinned_groups.push(w.clone());
        }
    }

    let mut added_unpinned = 0usize;
    for entry in unpinned_groups.into_iter().take(max_unpinned) {
        let exe_key = entry
            .exe_path
            .as_deref()
            .map(normalize_exe_stem)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| entry.hwnd.to_string());
        let label = if !entry.app_name.trim().is_empty() {
            entry.app_name.clone()
        } else {
            entry.title.clone()
        };
        let is_foreground = entry.is_foreground;
        let icon_key = entry.exe_path.clone();
        let fallback_hint = Some(exe_key.clone());

        items.push(DockItem {
            id: format!("run:{exe_key}"),
            label,
            kind: DockItemKind::RunningOnly { entry },
            icon_key,
            fallback_hint,
            is_running: true,
            is_foreground,
            show_divider_before: added_unpinned == 0 && !items.is_empty(),
        });
        added_unpinned += 1;
    }

    // System tray-style section in the Dock: Control Center, Notifications, Recycle Bin.
    let mut added_sys = false;
    if config.show_control_center {
        items.push(DockItem {
            id: "sys:control_center".to_string(),
            label: "Control Center".to_string(),
            kind: DockItemKind::ControlCenter,
            icon_key: None,
            fallback_hint: Some("control_center".to_string()),
            is_running: false,
            is_foreground: false,
            show_divider_before: !items.is_empty(),
        });
        added_sys = true;
    }
    if config.show_notifications {
        items.push(DockItem {
            id: "sys:notifications".to_string(),
            label: "Notifications".to_string(),
            kind: DockItemKind::Notifications,
            icon_key: None,
            fallback_hint: Some("notifications".to_string()),
            is_running: false,
            is_foreground: false,
            show_divider_before: !added_sys && !items.is_empty(),
        });
        added_sys = true;
    }

    // Always append Trash / Recycle Bin.
    items.push(DockItem {
        id: "sys:trash".to_string(),
        label: "Recycle Bin".to_string(),
        kind: DockItemKind::Trash,
        icon_key: None,
        fallback_hint: Some("trash".to_string()),
        is_running: false,
        is_foreground: false,
        show_divider_before: !added_sys && !items.is_empty(),
    });

    items
}

/// Build a `PinnedApp` descriptor from a running-only `DockItem`.
pub fn pinned_app_from_entry(entry: &WindowEntry) -> PinnedApp {
    let target = entry
        .exe_path
        .clone()
        .unwrap_or_else(|| entry.app_name.clone());
    let name = if !entry.app_name.trim().is_empty() {
        entry.app_name.clone()
    } else {
        entry.title.clone()
    };
    let hint = entry.exe_path.as_deref().map(normalize_exe_stem);
    PinnedApp {
        name,
        target,
        args: None,
        icon_hint: hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, app_name: &str, exe_path: Option<&str>, fg: bool, min: bool) -> WindowEntry {
        WindowEntry {
            hwnd,
            title: format!("{app_name} Window"),
            app_name: app_name.to_string(),
            exe_path: exe_path.map(str::to_string),
            process_id: hwnd as u32,
            is_foreground: fg,
            is_minimized: min,
        }
    }

    #[test]
    fn matches_pinned_apps_including_aliases() {
        let cfg = DockConfig::default();
        let explorer = win(1, "explorer", Some(r"C:\Windows\explorer.exe"), false, false);
        let terminal = win(
            2,
            "WindowsTerminal",
            Some(r"C:\Program Files\WindowsApps\wt\WindowsTerminal.exe"),
            true,
            false,
        );
        let settings = win(
            3,
            "SystemSettings",
            Some(r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe"),
            false,
            false,
        );

        assert!(matches_pinned_app(&cfg.pinned_apps[0], &explorer));
        assert!(matches_pinned_app(&cfg.pinned_apps[1], &terminal));
        assert!(matches_pinned_app(&cfg.pinned_apps[3], &settings));
        assert!(!matches_pinned_app(&cfg.pinned_apps[2], &explorer));
    }

    #[test]
    fn build_dock_items_groups_unpinned_and_caps() {
        let cfg = DockConfig::default(); // 4 pinned apps
        let windows = vec![
            win(10, "explorer", Some(r"C:\Windows\explorer.exe"), false, false),
            win(11, "chrome", Some(r"C:\Program Files\Google\Chrome\chrome.exe"), false, true),
            win(12, "chrome", Some(r"C:\Program Files\Google\Chrome\chrome.exe"), true, false),
            win(13, "code", Some(r"C:\Users\u\Code.exe"), false, false),
            win(14, "slack", Some(r"C:\Users\u\Slack.exe"), false, false),
        ];

        let items = build_dock_items(&cfg, &windows, 2);
        // 4 pinned + 2 capped unpinned + Control Center + Notifications + Trash = 9
        assert_eq!(items.len(), 9);
        assert!(items[0].is_running);
        assert!(!items[0].is_foreground);
        assert!(!items[1].is_running);
        assert!(items[4].show_divider_before);
        assert_eq!(items[4].id, "run:chrome");
        assert!(items[4].is_foreground, "foreground Chrome window should win dedup");
        assert_eq!(items[5].id, "run:code");
        assert!(!items[5].show_divider_before);
        assert_eq!(items[6].id, "sys:control_center");
        assert!(items[6].show_divider_before);
        assert_eq!(items[7].id, "sys:notifications");
        assert!(items[8].is_trash());
        assert!(!items[8].show_divider_before);
    }

    #[test]
    fn path_target_detection() {
        assert!(is_probably_path_target("notepad.exe"));
        assert!(is_probably_path_target(r"C:\Windows\explorer.exe"));
        assert!(!is_probably_path_target("ms-settings:"));
        assert!(!is_probably_path_target("shell:RecycleBinFolder"));
        assert!(!is_probably_path_target("https://example.com"));
    }
}
