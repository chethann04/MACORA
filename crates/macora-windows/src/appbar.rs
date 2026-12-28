//! Opt-in top-edge AppBar registration via `SHAppBarMessage`.
//!
//! Safety rule: MACORA only reserves space on the **top** edge (`ABE_TOP`) when explicitly
//! enabled by the user, avoiding resize-fighting loops with the bottom Windows taskbar.

#[cfg(windows)]
mod imp {
    use crate::error::WinError;
    use macora_core::DisplayMetrics;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::Shell::{
        ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage,
    };

    /// RAII AppBar registration. Automatically calls `ABM_REMOVE` on `Drop`.
    pub struct AppBarRegistration {
        hwnd: HWND,
        callback_msg: u32,
        active: bool,
    }

    impl AppBarRegistration {
        pub fn register_top(
            hwnd: HWND,
            callback_msg: u32,
            display: &DisplayMetrics,
            height_px: i32,
        ) -> Result<(Self, RECT), WinError> {
            let mut abd = APPBARDATA {
                cbSize: core::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uCallbackMessage: callback_msg,
                uEdge: ABE_TOP,
                ..Default::default()
            };

            let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
            if registered == 0 {
                return Err(WinError::api("SHAppBarMessage(ABM_NEW)", "returned 0"));
            }

            let mut reg = Self {
                hwnd,
                callback_msg,
                active: true,
            };
            let rect = reg.update_top_position(display, height_px)?;
            Ok((reg, rect))
        }

        pub fn update_top_position(
            &mut self,
            display: &DisplayMetrics,
            height_px: i32,
        ) -> Result<RECT, WinError> {
            let h = height_px.max(1);
            let mut abd = APPBARDATA {
                cbSize: core::mem::size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                uCallbackMessage: self.callback_msg,
                uEdge: ABE_TOP,
                rc: RECT {
                    left: display.origin_x,
                    top: display.origin_y,
                    right: display.origin_x + display.width_px,
                    bottom: display.origin_y + h,
                },
                ..Default::default()
            };

            unsafe {
                SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                abd.rc.bottom = abd.rc.top + h;
                SHAppBarMessage(ABM_SETPOS, &mut abd);
            }
            Ok(abd.rc)
        }

        pub fn remove(&mut self) {
            if !self.active {
                return;
            }
            let mut abd = APPBARDATA {
                cbSize: core::mem::size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                ..Default::default()
            };
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            self.active = false;
        }
    }

    impl Drop for AppBarRegistration {
        fn drop(&mut self) {
            self.remove();
        }
    }
}

#[cfg(windows)]
pub use imp::AppBarRegistration;
