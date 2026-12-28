//! Global hotkey parser and RAII `RegisterHotKey` guard.
//!
//! Uses documented `RegisterHotKey` / `UnregisterHotKey` with zero low-level keyboard hooks.

use crate::error::WinError;

/// Parsed modifier mask + Win32 virtual key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
}

const MOD_ALT_BIT: u32 = 0x0001;
const MOD_CONTROL_BIT: u32 = 0x0002;
const MOD_SHIFT_BIT: u32 = 0x0004;
const MOD_WIN_BIT: u32 = 0x0008;
const MOD_NOREPEAT_BIT: u32 = 0x4000;

/// Parse shortcuts such as `"Ctrl+Alt+Shift+Q"`, `"Alt+Space"`, or `"Ctrl+Alt+Up"`.
pub fn parse_hotkey(spec: &str) -> Result<ParsedHotkey, WinError> {
    let mut modifiers = MOD_NOREPEAT_BIT;
    let mut vk: Option<u32> = None;

    for raw in spec.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match raw.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL_BIT,
            "alt" => modifiers |= MOD_ALT_BIT,
            "shift" => modifiers |= MOD_SHIFT_BIT,
            "win" | "super" | "meta" => modifiers |= MOD_WIN_BIT,
            "space" => vk = Some(0x20),
            "up" => vk = Some(0x26),
            "down" => vk = Some(0x28),
            "left" => vk = Some(0x25),
            "right" => vk = Some(0x27),
            "tab" => vk = Some(0x09),
            "enter" | "return" => vk = Some(0x0D),
            "esc" | "escape" => vk = Some(0x1B),
            key if key.len() == 1 => {
                let ch = key.bytes().next().unwrap().to_ascii_uppercase();
                if ch.is_ascii_alphanumeric() {
                    vk = Some(ch as u32);
                } else {
                    return Err(WinError::InvalidArgument(format!("unsupported hotkey key: {raw}")));
                }
            }
            key if key.starts_with('f') => {
                let num: u32 = key[1..]
                    .parse()
                    .map_err(|_| WinError::InvalidArgument(format!("invalid function key: {raw}")))?;
                if (1..=24).contains(&num) {
                    vk = Some(0x70 + (num - 1));
                } else {
                    return Err(WinError::InvalidArgument(format!("function key out of range: {raw}")));
                }
            }
            other => {
                return Err(WinError::InvalidArgument(format!("unknown hotkey token: {other}")));
            }
        }
    }

    let vk = vk.ok_or_else(|| WinError::InvalidArgument(format!("missing key in hotkey: {spec}")))?;
    Ok(ParsedHotkey { modifiers, vk })
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
    };

    /// RAII registration for a global hotkey. Automatically unregisters on `Drop`.
    pub struct HotkeyGuard {
        hwnd: Option<HWND>,
        id: i32,
        pub spec: String,
    }

    impl HotkeyGuard {
        pub fn register(hwnd: Option<HWND>, id: i32, spec: &str) -> Result<Self, WinError> {
            let parsed = parse_hotkey(spec)?;
            unsafe {
                RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(parsed.modifiers), parsed.vk)
                    .map_err(|_| WinError::HotKeyUnavailable(spec.to_string()))?;
            }
            Ok(Self {
                hwnd,
                id,
                spec: spec.to_string(),
            })
        }

        pub fn id(&self) -> i32 {
            self.id
        }
    }

    impl Drop for HotkeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, self.id);
            }
        }
    }
}

#[cfg(windows)]
pub use imp::HotkeyGuard;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_emergency_exit_hotkey() {
        let parsed = parse_hotkey("Ctrl+Alt+Shift+Q").expect("valid hotkey");
        assert_eq!(parsed.vk, b'Q' as u32);
        assert_ne!(parsed.modifiers & MOD_CONTROL_BIT, 0);
        assert_ne!(parsed.modifiers & MOD_ALT_BIT, 0);
        assert_ne!(parsed.modifiers & MOD_SHIFT_BIT, 0);
        assert_ne!(parsed.modifiers & MOD_NOREPEAT_BIT, 0);
    }

    #[test]
    fn parses_special_keys_and_rejects_bad_specs() {
        assert_eq!(parse_hotkey("Alt+Space").unwrap().vk, 0x20);
        assert_eq!(parse_hotkey("Ctrl+Alt+Up").unwrap().vk, 0x26);
        assert_eq!(parse_hotkey("Ctrl+F12").unwrap().vk, 0x7B);
        assert!(parse_hotkey("Ctrl+Alt").is_err());
        assert!(parse_hotkey("Ctrl+UnknownKey").is_err());
    }
}
