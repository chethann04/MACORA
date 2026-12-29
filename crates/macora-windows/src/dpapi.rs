//! Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) encrypted secret storage.
//!
//! Encrypts user API keys tied to the current Windows user account so secrets are NEVER
//! stored in plaintext inside `config.toml` or diagnostic logs.

use std::path::Path;

#[cfg(windows)]
pub fn save_secret_dpapi(path: &Path, secret: &str) -> Result<(), String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    use windows_core::w;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }

    let bytes = secret.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptProtectData(
            &in_blob,
            w!("MACORA Secret"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("CryptProtectData failed: {e}"))?;

        let slice = core::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let write_res = std::fs::write(path, slice).map_err(|e| e.to_string());
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(out_blob.pbData.cast())));
        write_res
    }
}

#[cfg(windows)]
pub fn load_secret_dpapi(path: &Path) -> Option<String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let data = std::fs::read(path).ok()?;
    if data.is_empty() {
        return None;
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .ok()?;
        let slice = core::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let res = String::from_utf8(slice.to_vec()).ok();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(out_blob.pbData.cast())));
        res.filter(|s| !s.is_empty())
    }
}

pub fn delete_secret(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(not(windows))]
pub fn save_secret_dpapi(_path: &Path, _secret: &str) -> Result<(), String> {
    Err("DPAPI requires Windows".to_string())
}

#[cfg(not(windows))]
pub fn load_secret_dpapi(_path: &Path) -> Option<String> {
    None
}
