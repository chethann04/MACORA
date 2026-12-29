//! Documented Windows 11 integration wrappers for Project MACORA.
//!
//! Safety principles:
//! - Standard user mode only; never terminates, patches, or injects into `explorer.exe`.
//! - Uses documented Win32/COM/DWM/D2D/DWrite/DComp/AppBar/Shell/Audio/Power APIs.
//! - Cleans up AppBars, tray icons, hotkeys, and WinEvent hooks automatically via `Drop`.

pub mod appbar;
pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod dpapi;
pub mod dpi;
pub mod dwm;
pub mod error;
pub mod graphics;
pub mod hooks;
pub mod hotkey;
pub mod http;
pub mod network;
pub mod power;
pub mod shell_apps;
pub mod tray;
pub mod window;

pub use error::WinError;
