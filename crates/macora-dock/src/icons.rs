//! Native shell icon extraction (`HICON` -> premultiplied BGRA `ID2D1Bitmap1`) with a
//! bounded cache and strict RAII handle cleanup so zero GDI/USER handles leak.

#[cfg(windows)]
mod imp {
    use macora_windows::graphics::GraphicsContext;
    use macora_windows::shell_apps::extract_high_res_icon_handle;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use windows::Win32::Graphics::Direct2D::Common::{D2D1_PIXEL_FORMAT, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D_SIZE_U};
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    /// Maximum cached icon bitmaps (~32x32–48x48 BGRA each -> well under 1 MB VRAM).
    const MAX_CACHED_ICONS: usize = 64;

    struct IconGuard(HICON);
    impl Drop for IconGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DestroyIcon(self.0);
                }
            }
        }
    }

    struct BitmapGuard(HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    /// Bounded FIFO cache of extracted Direct2D icon bitmaps.
    pub struct IconCache {
        entries: HashMap<String, Option<ID2D1Bitmap1>>,
        order: VecDeque<String>,
    }

    impl Default for IconCache {
        fn default() -> Self {
            Self {
                entries: HashMap::new(),
                order: VecDeque::new(),
            }
        }
    }

    impl IconCache {
        pub fn new() -> Self {
            Self::default()
        }

        /// Drop all cached GPU bitmaps (required on D3D/D2D device-lost recovery).
        pub fn clear(&mut self) {
            self.entries.clear();
            self.order.clear();
        }

        /// Look up (or lazily extract & upload) the Direct2D bitmap for `key`.
        pub fn get_or_load(&mut self, gfx: &GraphicsContext, key: &str) -> Option<ID2D1Bitmap1> {
            let norm = key.trim().to_ascii_lowercase();
            if norm.is_empty() {
                return None;
            }
            if let Some(cached) = self.entries.get(&norm) {
                return cached.clone();
            }

            let resolved = resolve_icon_source(key);
            let bitmap = resolved
                .and_then(|src| extract_high_res_icon_handle(&src, 128))
                .and_then(|raw_hicon| {
                    let guard = IconGuard(HICON(raw_hicon as *mut c_void));
                    hicon_to_d2d_bitmap(gfx, guard.0)
                });

            if self.order.len() >= MAX_CACHED_ICONS {
                if let Some(evict) = self.order.pop_front() {
                    self.entries.remove(&evict);
                }
            }
            self.order.push_back(norm.clone());
            self.entries.insert(norm, bitmap.clone());
            bitmap
        }
    }

    /// Resolve common bare Windows executable names when `SHGetFileInfoW` needs a real path.
    fn resolve_icon_source(target: &str) -> Option<String> {
        let trimmed = target.trim().trim_matches('"');
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("ms-") || lower.contains("://") {
            return None;
        }
        if std::path::Path::new(trimmed).exists() || lower.starts_with("shell:") {
            return Some(trimmed.to_string());
        }

        if let Some(windir) = std::env::var_os("WINDIR") {
            let root = std::path::PathBuf::from(windir);
            for candidate in [
                root.join(trimmed),
                root.join("System32").join(trimmed),
                root.join("SysWOW64").join(trimmed),
            ] {
                if candidate.exists() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }

        if lower == "wt.exe" {
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let alias = std::path::PathBuf::from(local)
                    .join("Microsoft")
                    .join("WindowsApps")
                    .join("wt.exe");
                if alias.exists() {
                    return Some(alias.to_string_lossy().into_owned());
                }
            }
        }

        Some(trimmed.to_string())
    }

    /// Convert an `HICON` to a premultiplied BGRA `ID2D1Bitmap1` via GDI `GetIconInfo`/`GetDIBits`.
    fn hicon_to_d2d_bitmap(gfx: &GraphicsContext, hicon: HICON) -> Option<ID2D1Bitmap1> {
        unsafe {
            let mut info = ICONINFO::default();
            if GetIconInfo(hicon, &mut info).is_err() {
                return None;
            }
            let _color_guard = BitmapGuard(info.hbmColor);
            let _mask_guard = BitmapGuard(info.hbmMask);

            let hbm = if !info.hbmColor.0.is_null() {
                info.hbmColor
            } else if !info.hbmMask.0.is_null() {
                info.hbmMask
            } else {
                return None;
            };

            let mut bmp = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(hbm.0),
                core::mem::size_of::<BITMAP>() as i32,
                Some((&mut bmp as *mut BITMAP).cast()),
            );
            if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
                return None;
            }

            let width = bmp.bmWidth as u32;
            let height = if info.hbmColor.0.is_null() {
                // Monochrome icons pack AND+XOR vertically into hbmMask.
                (bmp.bmHeight / 2).max(1) as u32
            } else {
                bmp.bmHeight as u32
            };

            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(if screen_dc.0.is_null() {
                None
            } else {
                Some(screen_dc)
            });
            if !screen_dc.0.is_null() {
                let _ = ReleaseDC(None, screen_dc);
            }
            if mem_dc.0.is_null() {
                return None;
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = GetDIBits(
                mem_dc,
                hbm,
                0,
                height,
                Some(pixels.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );

            // Detect legacy icons whose color bitmap lacks an alpha channel (all A == 0).
            let has_alpha = pixels.chunks_exact(4).any(|px| px[3] != 0);
            if lines > 0 && !has_alpha && !info.hbmMask.0.is_null() && !info.hbmColor.0.is_null() {
                let mut mask_pixels = vec![0u8; pixels.len()];
                let mask_lines = GetDIBits(
                    mem_dc,
                    info.hbmMask,
                    0,
                    height,
                    Some(mask_pixels.as_mut_ptr().cast()),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if mask_lines > 0 {
                    for (px, mk) in pixels.chunks_exact_mut(4).zip(mask_pixels.chunks_exact(4)) {
                        // Mask bit white (non-zero) = transparent, black = opaque.
                        let a = if mk[0] == 0 { 255u8 } else { 0u8 };
                        px[3] = a;
                    }
                }
            }

            let _ = DeleteDC(mem_dc);

            if lines == 0 {
                return None;
            }

            // Convert straight BGRA to premultiplied BGRA for Direct2D.
            for px in pixels.chunks_exact_mut(4) {
                let a = px[3] as u32;
                px[0] = ((px[0] as u32 * a) / 255) as u8;
                px[1] = ((px[1] as u32 * a) / 255) as u8;
                px[2] = ((px[2] as u32 * a) / 255) as u8;
            }

            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                ..Default::default()
            };

            gfx.d2d_context
                .CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(pixels.as_ptr().cast()),
                    width * 4,
                    &props,
                )
                .ok()
        }
    }
}

#[cfg(windows)]
pub use imp::IconCache;
