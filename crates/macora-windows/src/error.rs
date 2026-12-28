//! Error type for `macora-windows`.

use std::fmt;

#[derive(Debug, Clone)]
pub enum WinError {
    Api { context: &'static str, message: String },
    HotKeyUnavailable(String),
    InvalidArgument(String),
    Unsupported(String),
}

impl WinError {
    pub fn api(context: &'static str, err: impl fmt::Display) -> Self {
        Self::Api {
            context,
            message: err.to_string(),
        }
    }
}

impl fmt::Display for WinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WinError::Api { context, message } => write!(f, "{context}: {message}"),
            WinError::HotKeyUnavailable(spec) => {
                write!(f, "hotkey already registered or unavailable: {spec}")
            }
            WinError::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            WinError::Unsupported(msg) => write!(f, "unsupported on this system: {msg}"),
        }
    }
}

impl std::error::Error for WinError {}

#[cfg(windows)]
impl From<windows_core::Error> for WinError {
    fn from(err: windows_core::Error) -> Self {
        Self::Api {
            context: "Win32/COM call failed",
            message: err.to_string(),
        }
    }
}
