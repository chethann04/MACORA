//! Single shared D3D11 + Direct2D + DirectWrite + DirectComposition graphics device
//! and per-HWND transparent composition surfaces (`WS_EX_NOREDIRECTIONBITMAP`).

use macora_core::Rgba;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::error::WinError;
    use crate::window::to_wide_null;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
        D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory,
        ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1Image,
    };
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    };
    use windows::Win32::Graphics::DirectComposition::{
        DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
        IDWriteTextFormat,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
        DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
        IDXGIAdapter, IDXGIDevice, IDXGIDevice1, IDXGIFactory2, IDXGIOutput, IDXGISurface,
        IDXGISwapChain1,
    };
    use windows::Win32::Foundation::HMODULE;
    use windows_core::{HRESULT, Interface, PCWSTR};

    #[inline]
    pub fn to_d2d_color(c: Rgba) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }

    #[inline]
    pub fn is_device_lost_hr(hr: HRESULT) -> bool {
        hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET
    }

    /// Shared GPU/Direct2D/DirectWrite/DirectComposition context owned by `macora-shell`.
    /// Sharing one device across Dock + Menu Bar minimizes shared Intel iGPU RAM usage.
    pub struct GraphicsContext {
        pub d3d_device: ID3D11Device,
        pub d3d_context: ID3D11DeviceContext,
        pub dxgi_device: IDXGIDevice,
        pub dxgi_factory: IDXGIFactory2,
        pub d2d_factory: ID2D1Factory1,
        pub d2d_device: ID2D1Device,
        pub d2d_context: ID2D1DeviceContext,
        pub dwrite_factory: IDWriteFactory,
        pub dcomp_device: IDCompositionDevice,
    }

    impl GraphicsContext {
        pub fn new() -> Result<Self, WinError> {
            unsafe {
                let feature_levels = [
                    D3D_FEATURE_LEVEL_11_1,
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ];
                // Single-threaded flag skips D3D11 internal mutex overhead on our STA UI thread.
                let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED;

                let mut device_opt: Option<ID3D11Device> = None;
                let mut ctx_opt: Option<ID3D11DeviceContext> = None;

                let hw_res = D3D11CreateDevice(
                    None::<&IDXGIAdapter>,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    flags,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device_opt),
                    None,
                    Some(&mut ctx_opt),
                );
                if hw_res.is_err() {
                    tracing::warn!("hardware D3D11 device creation failed; falling back to WARP");
                    D3D11CreateDevice(
                        None::<&IDXGIAdapter>,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        flags,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device_opt),
                        None,
                        Some(&mut ctx_opt),
                    )?;
                }

                let d3d_device = device_opt
                    .ok_or_else(|| WinError::api("D3D11CreateDevice", "missing device"))?;
                let d3d_context = ctx_opt
                    .ok_or_else(|| WinError::api("D3D11CreateDevice", "missing context"))?;

                let dxgi_device: IDXGIDevice = d3d_device.cast()?;
                // Cap queued frames at 1 so rapid mouse hover never lags behind stale buffers.
                if let Ok(dxgi_device1) = dxgi_device.cast::<IDXGIDevice1>() {
                    let _ = dxgi_device1.SetMaximumFrameLatency(1);
                }
                let dxgi_adapter = dxgi_device.GetAdapter()?;
                let dxgi_factory: IDXGIFactory2 = dxgi_adapter.GetParent()?;

                let d2d_factory: ID2D1Factory1 =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
                let d2d_context =
                    d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

                let dwrite_factory: IDWriteFactory =
                    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;

                Ok(Self {
                    d3d_device,
                    d3d_context,
                    dxgi_device,
                    dxgi_factory,
                    d2d_factory,
                    d2d_device,
                    d2d_context,
                    dwrite_factory,
                    dcomp_device,
                })
            }
        }

        pub fn create_text_format(
            &self,
            font_family: &str,
            size_dip: f32,
            weight: u16,
        ) -> Result<IDWriteTextFormat, WinError> {
            let family_w = to_wide_null(font_family);
            let locale_w = to_wide_null("en-us");
            unsafe {
                let fmt = self.dwrite_factory.CreateTextFormat(
                    PCWSTR(family_w.as_ptr()),
                    None::<&IDWriteFontCollection>,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size_dip,
                    PCWSTR(locale_w.as_ptr()),
                )?;
                Ok(fmt)
            }
        }

        pub fn commit(&self) -> Result<(), WinError> {
            unsafe { Ok(self.dcomp_device.Commit()?) }
        }
    }

    /// Per-HWND DirectComposition premultiplied-alpha swapchain surface bound to Direct2D.
    pub struct CompositionSurface {
        pub swapchain: IDXGISwapChain1,
        pub target: IDCompositionTarget,
        pub visual: IDCompositionVisual,
        pub target_bitmap: Option<ID2D1Bitmap1>,
        pub width_px: u32,
        pub height_px: u32,
    }

    impl CompositionSurface {
        pub fn new(
            gfx: &GraphicsContext,
            hwnd: HWND,
            width_px: u32,
            height_px: u32,
            dpi: u32,
        ) -> Result<Self, WinError> {
            let w = width_px.max(1);
            let h = height_px.max(1);

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };

            unsafe {
                let swapchain = gfx.dxgi_factory.CreateSwapChainForComposition(
                    &gfx.d3d_device,
                    &desc,
                    None::<&IDXGIOutput>,
                )?;
                let target = gfx.dcomp_device.CreateTargetForHwnd(hwnd, true)?;
                let visual = gfx.dcomp_device.CreateVisual()?;
                visual.SetContent(&swapchain)?;
                target.SetRoot(&visual)?;
                gfx.dcomp_device.Commit()?;

                let mut surface = Self {
                    swapchain,
                    target,
                    visual,
                    target_bitmap: None,
                    width_px: w,
                    height_px: h,
                };
                surface.rebuild_target_bitmap(gfx, dpi)?;
                Ok(surface)
            }
        }

        pub fn resize(
            &mut self,
            gfx: &GraphicsContext,
            width_px: u32,
            height_px: u32,
            dpi: u32,
        ) -> Result<(), WinError> {
            let w = width_px.max(1);
            let h = height_px.max(1);
            if w == self.width_px && h == self.height_px && self.target_bitmap.is_some() {
                return Ok(());
            }
            unsafe {
                gfx.d2d_context.SetTarget(None::<&ID2D1Image>);
                self.target_bitmap = None;
                self.swapchain
                    .ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG_NONE)?;
                self.width_px = w;
                self.height_px = h;
                self.rebuild_target_bitmap(gfx, dpi)?;
            }
            Ok(())
        }

        fn rebuild_target_bitmap(&mut self, gfx: &GraphicsContext, dpi: u32) -> Result<(), WinError> {
            unsafe {
                let dxgi_surface: IDXGISurface = self.swapchain.GetBuffer(0)?;
                let dpi_f = if dpi == 0 { 96.0 } else { dpi as f32 };
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi_f,
                    dpiY: dpi_f,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                let bitmap = gfx
                    .d2d_context
                    .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props))?;
                self.target_bitmap = Some(bitmap);
                Ok(())
            }
        }

        /// Bind this surface to `gfx.d2d_context` and begin a Direct2D draw frame.
        pub fn begin_draw(&self, gfx: &GraphicsContext, dpi: u32) -> Result<(), WinError> {
            let bitmap = self
                .target_bitmap
                .as_ref()
                .ok_or_else(|| WinError::api("begin_draw", "missing target bitmap"))?;
            let dpi_f = if dpi == 0 { 96.0 } else { dpi as f32 };
            unsafe {
                gfx.d2d_context.SetTarget(bitmap);
                gfx.d2d_context.SetDpi(dpi_f, dpi_f);
                gfx.d2d_context.BeginDraw();
            }
            Ok(())
        }

        /// End the Direct2D draw frame, present non-blockingly for DComp, and commit.
        /// Frame cadence is driven by dirty gating / our high-res waitable timer, while
        /// `SetMaximumFrameLatency(1)` prevents runaway buffering without stalling input.
        pub fn end_draw_and_present(&self, gfx: &GraphicsContext) -> Result<(), WinError> {
            unsafe {
                gfx.d2d_context.EndDraw(None, None)?;
                gfx.d2d_context.SetTarget(None::<&ID2D1Image>);
                self.swapchain.Present(0, DXGI_PRESENT(0)).ok()?;
                gfx.dcomp_device.Commit()?;
            }
            Ok(())
        }
    }

    const DXGI_SWAP_CHAIN_FLAG_NONE: windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG =
        windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0);
}

#[cfg(windows)]
pub use imp::{CompositionSurface, GraphicsContext, is_device_lost_hr, to_d2d_color};
