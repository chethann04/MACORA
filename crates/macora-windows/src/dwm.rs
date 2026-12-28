//! Documented DWM window attributes, cloaking checks, and Windows appearance queries.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    None,
    Mica,
    Acrylic,
    Tabbed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CornerPreference {
    Default,
    DoNotRound,
    Round,
    RoundSmall,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::error::WinError;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
        DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT,
        DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DwmGetWindowAttribute,
        DwmSetWindowAttribute,
    };
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows_core::w;

    /// Apply documented `DWMWA_SYSTEMBACKDROP_TYPE` (Windows 11 Build 22621+).
    pub fn apply_backdrop(hwnd: HWND, kind: BackdropKind) -> Result<(), WinError> {
        let value: DWM_SYSTEMBACKDROP_TYPE = match kind {
            BackdropKind::None => DWMSBT_NONE,
            BackdropKind::Mica => DWMSBT_MAINWINDOW,
            BackdropKind::Acrylic => DWMSBT_TRANSIENTWINDOW,
            BackdropKind::Tabbed => DWMSBT_TABBEDWINDOW,
        };
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&value as *const DWM_SYSTEMBACKDROP_TYPE).cast::<c_void>(),
                core::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
            .map_err(|e| WinError::api("DwmSetWindowAttribute(SYSTEMBACKDROP_TYPE)", e))
        }
    }

    /// Apply documented `DWMWA_WINDOW_CORNER_PREFERENCE`.
    pub fn apply_corner_preference(hwnd: HWND, pref: CornerPreference) -> Result<(), WinError> {
        let value: DWM_WINDOW_CORNER_PREFERENCE = match pref {
            CornerPreference::Default => DWMWCP_DEFAULT,
            CornerPreference::DoNotRound => DWMWCP_DONOTROUND,
            CornerPreference::Round => DWMWCP_ROUND,
            CornerPreference::RoundSmall => DWMWCP_ROUNDSMALL,
        };
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&value as *const DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
                core::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
            .map_err(|e| WinError::api("DwmSetWindowAttribute(CORNER_PREFERENCE)", e))
        }
    }

    /// Return true if `hwnd` is cloaked by DWM (e.g., hidden UWP host or inactive Virtual Desktop).
    pub fn is_window_cloaked(hwnd: HWND) -> bool {
        let mut cloaked: u32 = 0;
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                core::mem::size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
        }
    }

    /// Query actual visible frame bounds excluding invisible resize borders.
    pub fn extended_frame_bounds(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
        let mut rect = RECT::default();
        unsafe {
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut rect as *mut RECT).cast::<c_void>(),
                core::mem::size_of::<RECT>() as u32,
            )
            .is_ok()
            {
                Some((rect.left, rect.top, rect.right, rect.bottom))
            } else {
                None
            }
        }
    }

    fn read_personalize_dword(value_name: windows_core::PCWSTR) -> Option<u32> {
        let mut data: u32 = 0;
        let mut size: u32 = core::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                value_name,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut data as *mut u32).cast::<c_void>()),
                Some(&mut size),
            )
        };
        if status.0 == 0 { Some(data) } else { None }
    }

    /// Returns `true` if Windows app theme is currently Dark mode.
    pub fn system_prefers_dark() -> bool {
        read_personalize_dword(w!("AppsUseLightTheme"))
            .map(|v| v == 0)
            .unwrap_or(true)
    }

    /// Returns `true` if Windows Transparency Effects are enabled.
    pub fn system_transparency_enabled() -> bool {
        read_personalize_dword(w!("EnableTransparency"))
            .map(|v| v != 0)
            .unwrap_or(true)
    }

    /// Returns `true` if Windows client area animations are disabled (Reduced Motion).
    pub fn system_prefers_reduced_motion() -> bool {
        let mut enabled: i32 = 1;
        unsafe {
            if SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut enabled as *mut i32).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
            {
                enabled == 0
            } else {
                false
            }
        }
    }
}

#[cfg(windows)]
pub use imp::{
    apply_backdrop, apply_corner_preference, extended_frame_bounds, is_window_cloaked,
    system_prefers_dark, system_prefers_reduced_motion, system_transparency_enabled,
};

#[cfg(not(windows))]
pub fn system_prefers_dark() -> bool {
    true
}
#[cfg(not(windows))]
pub fn system_transparency_enabled() -> bool {
    true
}
#[cfg(not(windows))]
pub fn system_prefers_reduced_motion() -> bool {
    false
}
