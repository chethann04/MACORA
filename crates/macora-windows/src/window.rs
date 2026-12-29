//! Safe-ish Win32 window creation, positioning, enumeration, and activation helpers.

use macora_core::{DisplayMetrics, WindowEntry};

/// Encode a UTF-8 string as a null-terminated UTF-16 buffer for Win32 `*W` APIs.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Specification for creating a Tier 1 MACORA shell chrome window (`WS_POPUP` + `WS_EX_NOREDIRECTIONBITMAP`).
#[derive(Debug, Clone)]
pub struct WindowSpec<'a> {
    pub class_name: &'a str,
    pub title: &'a str,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub topmost: bool,
    pub no_activate: bool,
    pub tool_window: bool,
    pub no_redirection_bitmap: bool,
}

impl<'a> WindowSpec<'a> {
    pub fn shell_overlay(class_name: &'a str, title: &'a str, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            class_name,
            title,
            x,
            y,
            width,
            height,
            topmost: true,
            no_activate: true,
            tool_window: true,
            no_redirection_bitmap: true,
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::dwm::is_window_cloaked;
    use crate::error::WinError;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
        GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, HWND_TOPMOST, IsIconic,
        IsWindowVisible, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
        ShowWindow, WINDOW_EX_STYLE, WNDCLASSEXW, WNDPROC, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
        WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    use windows_core::{BOOL, PCWSTR, PWSTR};

    unsafe extern "system" fn default_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Register a window class for a MACORA Tier 1 shell window.
    pub fn register_window_class(class_name: &str, wnd_proc: WNDPROC) -> Result<(), WinError> {
        let wide = to_wide_null(class_name);
        unsafe {
            let hmodule = GetModuleHandleW(PCWSTR::null())?;
            let hinstance = HINSTANCE(hmodule.0);
            let wc = WNDCLASSEXW {
                cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: wnd_proc.or(Some(default_wnd_proc)),
                hInstance: hinstance,
                lpszClassName: PCWSTR(wide.as_ptr()),
                ..Default::default()
            };
            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                // Class may already be registered in this process; treat non-fatal cautiously.
                tracing::debug!(class = class_name, "RegisterClassExW returned 0 (possibly already registered)");
            }
            Ok(())
        }
    }

    /// Create a top-level Win32 window matching `spec` with optional `lpCreateParams` pointer.
    pub fn create_shell_window(
        spec: &WindowSpec<'_>,
        user_data: *const c_void,
    ) -> Result<HWND, WinError> {
        let class_w = to_wide_null(spec.class_name);
        let title_w = to_wide_null(spec.title);

        let mut ex_style = WINDOW_EX_STYLE(0);
        if spec.no_redirection_bitmap {
            ex_style |= WS_EX_NOREDIRECTIONBITMAP;
        }
        if spec.tool_window {
            ex_style |= WS_EX_TOOLWINDOW;
        }
        if spec.no_activate {
            ex_style |= WS_EX_NOACTIVATE;
        }
        if spec.topmost {
            ex_style |= WS_EX_TOPMOST;
        }

        unsafe {
            let hmodule = GetModuleHandleW(PCWSTR::null())?;
            let hinstance = HINSTANCE(hmodule.0);
            let hwnd = CreateWindowExW(
                ex_style,
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                spec.x,
                spec.y,
                spec.width.max(1),
                spec.height.max(1),
                None,
                None,
                Some(hinstance),
                if user_data.is_null() {
                    None
                } else {
                    Some(user_data)
                },
            )?;
            Ok(hwnd)
        }
    }

    pub fn show_no_activate(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn hide_window(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    pub fn set_window_bounds(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, topmost: bool) {
        unsafe {
            let insert_after = if topmost { Some(HWND_TOPMOST) } else { None };
            let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            if !topmost {
                flags |= SWP_NOZORDER;
            }
            let _ = SetWindowPos(hwnd, insert_after, x, y, width.max(1), height.max(1), flags);
        }
    }

    pub fn ensure_topmost(hwnd: HWND) {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn destroy_window_safe(hwnd: HWND) {
        unsafe {
            if !hwnd.0.is_null() {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    pub fn get_window_text(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, &mut buf);
            if copied <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }

    pub fn get_process_image_path(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 1024];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if ok && size > 0 {
                Some(String::from_utf16_lossy(&buf[..size as usize]))
            } else {
                None
            }
        }
    }

    fn derive_app_name(exe_path: Option<&str>, title: &str) -> String {
        if let Some(path) = exe_path {
            if let Some(stem) = std::path::Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                if !stem.is_empty() {
                    return stem.to_string();
                }
            }
        }
        title.to_string()
    }

    fn build_window_entry(hwnd: HWND, fg_hwnd: HWND) -> Option<WindowEntry> {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || is_window_cloaked(hwnd) {
                return None;
            }
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let is_tool = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
            let is_app = (ex_style & WS_EX_APPWINDOW.0) != 0;
            let has_owner = GetWindow(hwnd, GW_OWNER).map(|h| !h.0.is_null()).unwrap_or(false);

            if (is_tool || has_owner) && !is_app {
                return None;
            }

            let title = get_window_text(hwnd);
            if title.trim().is_empty() {
                return None;
            }

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let exe_path = get_process_image_path(pid);
            let app_name = derive_app_name(exe_path.as_deref(), &title);

            Some(WindowEntry {
                hwnd: hwnd.0 as isize,
                title,
                app_name,
                exe_path,
                process_id: pid,
                is_foreground: hwnd == fg_hwnd,
                is_minimized: IsIconic(hwnd).as_bool(),
            })
        }
    }

    struct EnumState {
        fg_hwnd: HWND,
        entries: Vec<WindowEntry>,
        self_pid: u32,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let state = &mut *(lparam.0 as *mut EnumState);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == state.self_pid {
                return BOOL(1);
            }
            if let Some(entry) = build_window_entry(hwnd, state.fg_hwnd) {
                state.entries.push(entry);
            }
            BOOL(1)
        }
    }

    /// Enumerate visible, non-cloaked, non-tool top-level application windows (excluding MACORA itself).
    pub fn enumerate_taskbar_windows() -> Vec<WindowEntry> {
        unsafe {
            let mut state = EnumState {
                fg_hwnd: GetForegroundWindow(),
                entries: Vec::new(),
                self_pid: std::process::id(),
            };
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM((&mut state as *mut EnumState) as isize),
            );
            state.entries
        }
    }

    /// Query the current foreground application window, if valid and not MACORA itself.
    pub fn foreground_window_entry() -> Option<WindowEntry> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid == std::process::id() {
                return None;
            }
            let title = get_window_text(fg);
            if title.trim().is_empty() {
                return None;
            }
            let exe_path = get_process_image_path(pid);
            let app_name = derive_app_name(exe_path.as_deref(), &title);
            Some(WindowEntry {
                hwnd: fg.0 as isize,
                title,
                app_name,
                exe_path,
                process_id: pid,
                is_foreground: true,
                is_minimized: IsIconic(fg).as_bool(),
            })
        }
    }

    /// Restore (if minimized) and bring a target top-level window to the foreground.
    pub fn activate_or_restore_window(hwnd_raw: isize) -> Result<(), WinError> {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() {
                Ok(())
            } else {
                Err(WinError::api("SetForegroundWindow", "activation declined by OS"))
            }
        }
    }

    /// Heuristic check whether the foreground window occupies the full monitor bounds.
    pub fn is_foreground_fullscreen(display: &DisplayMetrics) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid == std::process::id() {
                return false;
            }
            let mut rect = RECT::default();
            if GetWindowRect(fg, &mut rect).is_err() {
                return false;
            }
            let covers = rect.left <= display.origin_x
                && rect.top <= display.origin_y
                && rect.right >= display.origin_x + display.width_px
                && rect.bottom >= display.origin_y + display.height_px;
            if !covers {
                return false;
            }
            // Exclude desktop shell window (WorkerW / Progman) via simple title/exe filter.
            let title = get_window_text(fg);
            if title == "Program Manager" {
                return false;
            }
            true
        }
    }
}

#[cfg(windows)]
pub use imp::{
    activate_or_restore_window, create_shell_window, destroy_window_safe, ensure_topmost,
    enumerate_taskbar_windows, foreground_window_entry, get_process_image_path, get_window_text,
    hide_window, is_foreground_fullscreen, register_window_class, set_window_bounds,
    show_no_activate,
};
