//! CLI parsing, single-instance safety, process memory stats, and Win32 system action helpers.

use std::fmt;

/// Parsed command-line options for `macora-shell`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliOptions {
    pub show_help: bool,
    pub show_version: bool,
    pub smoke_test: bool,
    pub exit_after_secs: Option<u64>,
}

impl CliOptions {
    /// Parse options from an iterator of CLI arguments (excluding argv[0]).
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut opts = Self::default();
        let mut iter = args.into_iter();
        while let Some(raw) = iter.next() {
            let arg = raw.as_ref();
            match arg {
                "-h" | "--help" => opts.show_help = true,
                "-V" | "--version" => opts.show_version = true,
                "--smoke-test" => opts.smoke_test = true,
                "--exit-after-secs" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "--exit-after-secs requires a positive integer".to_string())?;
                    let secs: u64 = val
                        .as_ref()
                        .parse()
                        .map_err(|_| format!("invalid --exit-after-secs value: {}", val.as_ref()))?;
                    if secs == 0 {
                        return Err("--exit-after-secs must be >= 1".to_string());
                    }
                    opts.exit_after_secs = Some(secs);
                }
                other if other.starts_with("--exit-after-secs=") => {
                    let val = &other["--exit-after-secs=".len()..];
                    let secs: u64 = val
                        .parse()
                        .map_err(|_| format!("invalid --exit-after-secs value: {val}"))?;
                    if secs == 0 {
                        return Err("--exit-after-secs must be >= 1".to_string());
                    }
                    opts.exit_after_secs = Some(secs);
                }
                unknown => return Err(format!("unknown argument: {unknown}")),
            }
        }
        Ok(opts)
    }

    /// Resolve automatic exit timeout in seconds, if requested.
    pub fn effective_exit_secs(&self) -> Option<u64> {
        if self.exit_after_secs.is_some() {
            self.exit_after_secs
        } else if self.smoke_test {
            Some(3)
        } else {
            None
        }
    }
}

pub fn help_text() -> &'static str {
    "MACORA Desktop Core (macora-shell)
Usage: macora-shell [OPTIONS]

Options:
  --smoke-test             Run for 3 seconds (unless --exit-after-secs is set), log RAM/stats, and exit cleanly
  --exit-after-secs <N>    Exit cleanly after N seconds (N >= 1)
  -V, --version            Print version information and exit
  -h, --help               Print this help text and exit"
}

/// Snapshot of process RAM usage reported by `K32GetProcessMemoryInfo`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryStats {
    pub working_set_bytes: usize,
    pub peak_working_set_bytes: usize,
    pub private_bytes: usize,
}

impl MemoryStats {
    pub fn working_set_mb(self) -> f64 {
        self.working_set_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn peak_working_set_mb(self) -> f64 {
        self.peak_working_set_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn private_mb(self) -> f64 {
        self.private_bytes as f64 / (1024.0 * 1024.0)
    }
}

impl fmt::Display for MemoryStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "WS={:.2} MB (peak {:.2} MB), Private={:.2} MB",
            self.working_set_mb(),
            self.peak_working_set_mb(),
            self.private_mb()
        )
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use macora_windows::window::to_wide_null;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND};
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_D, VK_LWIN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        IsZoomed, MB_ICONINFORMATION, MB_OK, MessageBoxW, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE,
        SW_RESTORE, ShowWindow, WM_CLOSE,
    };
    use windows_core::{BOOL, PCWSTR, w};

    /// RAII named-mutex guard ensuring only one `macora-shell` runs per user session.
    pub struct SingleInstanceGuard {
        handle: HANDLE,
    }

    pub enum InstanceAcquire {
        Primary(SingleInstanceGuard),
        AlreadyRunning,
    }

    impl SingleInstanceGuard {
        pub fn acquire(name: &str) -> Result<InstanceAcquire, String> {
            let wide = to_wide_null(name);
            let handle = unsafe {
                CreateMutexW(None, false, PCWSTR(wide.as_ptr()))
                    .map_err(|e| format!("CreateMutexW({name}) failed: {e}"))?
            };
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Ok(InstanceAcquire::AlreadyRunning);
            }
            Ok(InstanceAcquire::Primary(Self { handle }))
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.handle.0.is_null() {
                    let _ = CloseHandle(self.handle);
                    self.handle = HANDLE::default();
                }
            }
        }
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(
            process: HANDLE,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> BOOL;
    }

    /// Query current process Working Set and Private Commit bytes.
    pub fn query_memory_stats() -> MemoryStats {
        let mut counters = ProcessMemoryCountersEx {
            cb: core::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            let proc_handle = GetCurrentProcess();
            K32GetProcessMemoryInfo(proc_handle, &mut counters, counters.cb).as_bool()
        };
        if ok {
            MemoryStats {
                working_set_bytes: counters.working_set_size,
                peak_working_set_bytes: counters.peak_working_set_size,
                private_bytes: counters.private_usage,
            }
        } else {
            MemoryStats::default()
        }
    }

    /// Read a human-friendly Windows version string from the registry (e.g. `"Windows 11 Build 26100"`).
    pub fn query_os_version_string() -> String {
        let product = read_hklm_string(
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("ProductName"),
        )
        .unwrap_or_else(|| "Windows".to_string());
        let build = read_hklm_string(
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
        )
        .unwrap_or_default();
        let display_ver = read_hklm_string(
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("DisplayVersion"),
        )
        .unwrap_or_default();

        let build_num: u32 = build.parse().unwrap_or(0);
        let friendly_product = if build_num >= 22000 && product.contains("Windows 10") {
            product.replace("Windows 10", "Windows 11")
        } else {
            product
        };

        if !display_ver.is_empty() && !build.is_empty() {
            format!("{friendly_product} {display_ver} (Build {build})")
        } else if !build.is_empty() {
            format!("{friendly_product} (Build {build})")
        } else {
            friendly_product
        }
    }

    fn read_hklm_string(subkey: PCWSTR, value_name: PCWSTR) -> Option<String> {
        let mut size: u32 = 0;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                value_name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if status.0 != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let mut actual_size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                value_name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast::<c_void>()),
                Some(&mut actual_size),
            )
        };
        if status.0 != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn minimize_window(raw_hwnd: isize) {
        if raw_hwnd != 0 {
            unsafe {
                let _ = ShowWindow(HWND(raw_hwnd as *mut c_void), SW_MINIMIZE);
            }
        }
    }

    pub fn toggle_maximize_window(raw_hwnd: isize) {
        if raw_hwnd != 0 {
            let hwnd = HWND(raw_hwnd as *mut c_void);
            unsafe {
                let cmd = if IsZoomed(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = ShowWindow(hwnd, cmd);
            }
        }
    }

    pub fn close_window_politely(raw_hwnd: isize) {
        if raw_hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw_hwnd as *mut c_void)),
                    WM_CLOSE,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }

    /// Trigger Windows Show Desktop (`Win+D`) via documented `SendInput`.
    pub fn show_desktop() {
        let make_key = |vk, flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [
            make_key(VK_LWIN, windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0)),
            make_key(VK_D, windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0)),
            make_key(VK_D, KEYEVENTF_KEYUP),
            make_key(VK_LWIN, KEYEVENTF_KEYUP),
        ];
        unsafe {
            let _ = SendInput(&inputs, core::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn show_info_dialog(owner: Option<HWND>, title: &str, body: &str) {
        let title_w = to_wide_null(title);
        let body_w = to_wide_null(body);
        unsafe {
            let _ = MessageBoxW(
                owner,
                PCWSTR(body_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

#[cfg(windows)]
pub use imp::{
    InstanceAcquire, SingleInstanceGuard, close_window_politely, minimize_window,
    query_memory_stats, query_os_version_string, show_desktop, show_info_dialog,
    toggle_maximize_window,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags() {
        assert_eq!(CliOptions::parse(["--help"]).unwrap().show_help, true);
        assert_eq!(CliOptions::parse(["-V"]).unwrap().show_version, true);

        let smoke = CliOptions::parse(["--smoke-test"]).unwrap();
        assert!(smoke.smoke_test);
        assert_eq!(smoke.effective_exit_secs(), Some(3));

        let timed = CliOptions::parse(["--smoke-test", "--exit-after-secs", "7"]).unwrap();
        assert_eq!(timed.effective_exit_secs(), Some(7));

        let eq = CliOptions::parse(["--exit-after-secs=5"]).unwrap();
        assert_eq!(eq.effective_exit_secs(), Some(5));

        assert!(CliOptions::parse(["--exit-after-secs", "0"]).is_err());
        assert!(CliOptions::parse(["--unknown"]).is_err());
    }
}
