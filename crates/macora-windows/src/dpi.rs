//! Per-Monitor DPI v2 helpers and monitor geometry queries.

use macora_core::DisplayMetrics;

#[inline]
pub fn scale_factor_from_dpi(dpi: u32) -> f32 {
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

#[inline]
pub fn dip_to_px(dip: f32, dpi: u32) -> i32 {
    (dip * scale_factor_from_dpi(dpi)).round() as i32
}

#[inline]
pub fn px_to_dip(px: i32, dpi: u32) -> f32 {
    px as f32 / scale_factor_from_dpi(dpi)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR,
        MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
    };
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
        MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
    };
    use windows_core::PCWSTR;

    pub fn enable_per_monitor_dpi_v2() {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }

    pub fn dpi_for_window(hwnd: HWND) -> u32 {
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            if dpi == 0 { 96 } else { dpi }
        }
    }

    pub fn display_metrics_from_hmonitor(hmonitor: HMONITOR) -> DisplayMetrics {
        unsafe {
            let mut info_ex = MONITORINFOEXW::default();
            info_ex.monitorInfo.cbSize = core::mem::size_of::<MONITORINFOEXW>() as u32;
            let got_ex = GetMonitorInfoW(
                hmonitor,
                (&mut info_ex.monitorInfo as *mut MONITORINFO).cast(),
            )
            .as_bool();

            if !got_ex {
                return DisplayMetrics::default();
            }

            let rc = info_ex.monitorInfo.rcMonitor;
            let work = info_ex.monitorInfo.rcWork;

            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let dpi = if dpi_x == 0 { 96 } else { dpi_x };

            let mut devmode = DEVMODEW::default();
            devmode.dmSize = core::mem::size_of::<DEVMODEW>() as u16;
            let refresh_hz = if EnumDisplaySettingsW(
                PCWSTR(info_ex.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut devmode,
            )
            .as_bool()
                && devmode.dmDisplayFrequency > 1
            {
                devmode.dmDisplayFrequency
            } else {
                60
            };

            DisplayMetrics {
                origin_x: rc.left,
                origin_y: rc.top,
                width_px: rc.right - rc.left,
                height_px: rc.bottom - rc.top,
                work_x: work.left,
                work_y: work.top,
                work_width_px: work.right - work.left,
                work_height_px: work.bottom - work.top,
                dpi,
                scale_factor: scale_factor_from_dpi(dpi),
                refresh_hz,
            }
        }
    }

    pub fn primary_display_metrics() -> DisplayMetrics {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            display_metrics_from_hmonitor(hmon)
        }
    }

    pub fn monitor_metrics_for_window(hwnd: HWND) -> DisplayMetrics {
        unsafe {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            display_metrics_from_hmonitor(hmon)
        }
    }
}

#[cfg(windows)]
pub use imp::{
    display_metrics_from_hmonitor, dpi_for_window, enable_per_monitor_dpi_v2,
    monitor_metrics_for_window, primary_display_metrics,
};

#[cfg(not(windows))]
pub fn enable_per_monitor_dpi_v2() {}
#[cfg(not(windows))]
pub fn primary_display_metrics() -> DisplayMetrics {
    DisplayMetrics::default()
}
