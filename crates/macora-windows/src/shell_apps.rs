//! Application launching (`ShellExecuteExW`), Start Menu `.lnk` discovery, and icon extraction.

use std::path::PathBuf;

/// Metadata for a discovered desktop application shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredApp {
    pub name: String,
    pub target: String,
    pub icon_path: Option<PathBuf>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::error::WinError;
    use crate::window::to_wide_null;
    use std::path::Path;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonPrograms, FOLDERID_Programs, KNOWN_FOLDER_FLAG, SHELLEXECUTEINFOW,
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGetFileInfoW,
        SHGetKnownFolderPath, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{HICON, PrivateExtractIconsW, SW_SHOWNORMAL};
    use windows_core::{PCWSTR, w};

    /// Launch an executable, `.lnk` shortcut, `shell:AppsFolder\<AUMID>`, or URI (`ms-settings:`).
    pub fn launch_target(target: &str, args: Option<&str>) -> Result<(), WinError> {
        let target_w = to_wide_null(target);
        let args_w = args.map(to_wide_null);

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: core::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            lpVerb: w!("open"),
            lpFile: PCWSTR(target_w.as_ptr()),
            lpParameters: args_w
                .as_ref()
                .map(|b| PCWSTR(b.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };

        unsafe {
            ShellExecuteExW(&mut sei)
                .map_err(|e| WinError::api("ShellExecuteExW", format!("{target}: {e}")))
        }
    }

    pub fn open_path_in_default_app(path: &Path) -> Result<(), WinError> {
        let s = path.to_string_lossy();
        launch_target(&s, None)
    }

    /// Extract a high-resolution `HICON` (e.g. 128×128 or 256×256) via `PrivateExtractIconsW`,
    /// falling back to `SHGetFileInfoW` (`SHGFI_LARGEICON`) for `.lnk`/`shell:` targets.
    /// Caller owns the handle and must call `DestroyIcon` if non-zero.
    pub fn extract_high_res_icon_handle(path_or_target: &str, size_px: i32) -> Option<isize> {
        let mut buf = [0u16; 260];
        let encoded: Vec<u16> = path_or_target.encode_utf16().collect();
        if !encoded.is_empty() && encoded.len() < buf.len() {
            buf[..encoded.len()].copy_from_slice(&encoded);
            let mut hicon = [HICON::default()];
            let mut icon_id: u32 = 0;
            let count = unsafe {
                PrivateExtractIconsW(
                    &buf,
                    0,
                    size_px,
                    size_px,
                    Some(&mut hicon),
                    Some(&mut icon_id),
                    0,
                )
            };
            if count > 0 && count != u32::MAX && !hicon[0].0.is_null() {
                return Some(hicon[0].0 as isize);
            }
        }
        extract_shell_icon_handle(path_or_target, true)
    }

    /// Lock the current Windows session via documented `LockWorkStation()`.
    pub fn lock_workstation() -> Result<(), WinError> {
        unsafe {
            windows::Win32::System::Shutdown::LockWorkStation()
                .map_err(|e| WinError::api("LockWorkStation", e.to_string()))
        }
    }

    /// Extract an `HICON` handle via `SHGetFileInfoW` (caller owns and must `DestroyIcon` if non-zero).
    pub fn extract_shell_icon_handle(path_or_target: &str, large: bool) -> Option<isize> {
        let wide = to_wide_null(path_or_target);
        let mut sfi = SHFILEINFOW::default();
        let flags = SHGFI_ICON | if large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
        let res = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut sfi),
                core::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            )
        };
        if res != 0 && !sfi.hIcon.0.is_null() {
            Some(sfi.hIcon.0 as isize)
        } else {
            None
        }
    }

    /// Enumerate Start Menu `.lnk` entries from both user and common Programs folders.
    /// Safe to run on a background thread; never crawls the entire drive.
    pub fn discover_start_menu_apps() -> Vec<DiscoveredApp> {
        let mut apps = Vec::new();
        for folder_id in [&FOLDERID_Programs, &FOLDERID_CommonPrograms] {
            if let Some(dir) = known_folder_path(folder_id) {
                collect_lnk_recursive(&dir, 0, &mut apps);
            }
        }
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
        apps
    }

    fn known_folder_path(rfid: *const windows_core::GUID) -> Option<PathBuf> {
        unsafe {
            let pwstr = SHGetKnownFolderPath(rfid, KNOWN_FOLDER_FLAG(0), None).ok()?;
            let path_str = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0.cast()));
            path_str.map(PathBuf::from)
        }
    }

    fn collect_lnk_recursive(dir: &Path, depth: u8, out: &mut Vec<DiscoveredApp>) {
        if depth > 4 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_lnk_recursive(&path, depth + 1, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false)
            {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    out.push(DiscoveredApp {
                        name: stem.to_string(),
                        target: path.to_string_lossy().into_owned(),
                        icon_path: Some(path),
                    });
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::{
    discover_start_menu_apps, extract_high_res_icon_handle, extract_shell_icon_handle,
    launch_target, lock_workstation, open_path_in_default_app,
};
