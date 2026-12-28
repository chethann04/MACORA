//! Native Win32 dropdown popup menu helper anchored below Top Menu Bar items.

#[cfg(windows)]
pub fn show_dropdown_menu(
    hwnd: windows::Win32::Foundation::HWND,
    screen_x: i32,
    screen_y: i32,
    align_right: bool,
    items: &[crate::actions::DropdownItem],
) -> Option<crate::actions::MenuBarAction> {
    use crate::actions::DropdownItem;
    use macora_windows::window::to_wide_null;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, MF_CHECKED, MF_DISABLED, MF_GRAYED,
        MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW, SetForegroundWindow, TPM_LEFTALIGN,
        TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_TOPALIGN, TrackPopupMenu, WM_NULL,
    };
    use windows_core::PCWSTR;

    unsafe {
        let hmenu = CreatePopupMenu().ok()?;
        for item in items {
            match item {
                DropdownItem::Separator => {
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
                }
                DropdownItem::Info { label } => {
                    let label_w = to_wide_null(label);
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING | MF_GRAYED | MF_DISABLED,
                        0,
                        PCWSTR(label_w.as_ptr()),
                    );
                }
                DropdownItem::Action {
                    id,
                    label,
                    checked,
                    ..
                } => {
                    let label_w = to_wide_null(label);
                    let flags = MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
                    let _ = AppendMenuW(hmenu, flags, *id as usize, PCWSTR(label_w.as_ptr()));
                }
            }
        }

        // Standard Win32 KB135788 pattern so clicking outside dismisses the popup menu cleanly.
        let _ = SetForegroundWindow(hwnd);
        let align_flag = if align_right {
            TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        let selected = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_TOPALIGN | align_flag,
            screen_x,
            screen_y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);

        let picked_id = selected.0 as u32;
        if picked_id == 0 {
            return None;
        }
        items.iter().find_map(|item| match item {
            DropdownItem::Action { id, action, .. } if *id == picked_id => Some(action.clone()),
            _ => None,
        })
    }
}
