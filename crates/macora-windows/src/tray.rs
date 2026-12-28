//! MACORA system tray icon (`Shell_NotifyIconW`) with `"TaskbarCreated"` recovery.

#[cfg(windows)]
mod imp {
    use crate::error::WinError;
    use crate::window::to_wide_null;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW,
        MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, RegisterWindowMessageW,
        SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu,
    };
    use windows_core::{PCWSTR, w};

    /// Register the standard Explorer restart notification message `"TaskbarCreated"`.
    pub fn register_taskbar_created_message() -> u32 {
        unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
    }

    /// Item descriptor for [`show_context_menu`].
    #[derive(Debug, Clone, Copy)]
    pub enum MenuItem<'a> {
        Action { id: u32, label: &'a str, checked: bool },
        Separator,
    }

    /// RAII wrapper for MACORA's own system tray icon. Automatically deleted on `Drop`.
    pub struct TrayIcon {
        data: NOTIFYICONDATAW,
        added: bool,
    }

    impl TrayIcon {
        pub fn new(hwnd: HWND, icon_id: u32, callback_msg: u32, tooltip: &str) -> Result<Self, WinError> {
            let hicon = unsafe { LoadIconW(None, IDI_APPLICATION)? };
            let mut data = NOTIFYICONDATAW {
                cbSize: core::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: icon_id,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: callback_msg,
                hIcon: hicon,
                ..Default::default()
            };
            copy_tooltip(&mut data.szTip, tooltip);

            let mut tray = Self { data, added: false };
            tray.readd()?;
            Ok(tray)
        }

        pub fn readd(&mut self) -> Result<(), WinError> {
            let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data).as_bool() };
            if ok {
                self.added = true;
                Ok(())
            } else {
                Err(WinError::api("Shell_NotifyIconW(NIM_ADD)", "returned FALSE"))
            }
        }

        pub fn update_tooltip(&mut self, tooltip: &str) {
            copy_tooltip(&mut self.data.szTip, tooltip);
            self.data.uFlags = NIF_TIP;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
            }
            self.data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        }

        pub fn remove(&mut self) {
            if !self.added {
                return;
            }
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            }
            self.added = false;
        }
    }

    impl Drop for TrayIcon {
        fn drop(&mut self) {
            self.remove();
        }
    }

    /// Display a native Win32 popup context menu at the cursor and return the selected item ID.
    pub fn show_context_menu(hwnd: HWND, items: &[MenuItem<'_>]) -> Option<u32> {
        unsafe {
            let hmenu = CreatePopupMenu().ok()?;
            for item in items {
                match *item {
                    MenuItem::Separator => {
                        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
                    }
                    MenuItem::Action { id, label, checked } => {
                        let label_w = to_wide_null(label);
                        let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
                        let _ = AppendMenuW(hmenu, flags, id as usize, PCWSTR(label_w.as_ptr()));
                    }
                }
            }

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                hmenu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            if selected.0 > 0 {
                Some(selected.0 as u32)
            } else {
                None
            }
        }
    }

    fn copy_tooltip(dst: &mut [u16; 128], text: &str) {
        dst.fill(0);
        for (slot, unit) in dst.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }
}

#[cfg(windows)]
pub use imp::{MenuItem, TrayIcon, register_taskbar_created_message, show_context_menu};
