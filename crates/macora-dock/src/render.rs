//! Multi-layered Liquid Glass Direct2D + DirectWrite renderer for the Floating Dock.
//!
//! Optimized for silky 60–120+ FPS on Intel integrated graphics:
//! - Cached solid brushes & gradient brushes rebuilt only on theme change / device-lost
//! - Cached tooltip measurement & fallback glyph `IDWriteTextLayout`s
//! - Reusable scratch buffers (zero per-frame heap allocations during hover waves)
//! - Fast linear filtering while animating; crisp high-quality cubic when settled

#[cfg(windows)]
mod imp {
    use crate::icons::IconCache;
    use crate::layout::{DockLayout, RectF, compute_tooltip_rect};
    use crate::model::DockItem;
    use macora_core::{Rgba, ThemeTokens};
    use macora_windows::graphics::{CompositionSurface, GraphicsContext, to_d2d_color};
    use std::collections::HashMap;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
        D2D1_GRADIENT_STOP,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
        D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
        ID2D1Bitmap1, ID2D1Brush, ID2D1LinearGradientBrush, ID2D1RenderTarget,
        ID2D1SolidColorBrush, ID2D1StrokeStyle,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS,
        DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextFormat, IDWriteTextLayout,
    };
    use windows_numerics::Vector2;

    #[inline]
    fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
        D2D_RECT_F {
            left: r.x,
            top: r.y,
            right: r.right(),
            bottom: r.bottom(),
        }
    }

    #[inline]
    fn to_rounded(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        }
    }

    #[inline]
    fn v2(x: f32, y: f32) -> Vector2 {
        Vector2 { x, y }
    }

    struct DockBrushCache {
        divider: ID2D1SolidColorBrush,
        hover_glow: ID2D1SolidColorBrush,
        icon_shadow: ID2D1SolidColorBrush,
        accent: ID2D1SolidColorBrush,
        accent_glow: ID2D1SolidColorBrush,
        active_indicator: ID2D1SolidColorBrush,
        pill_shadow: [ID2D1SolidColorBrush; 5],
        pill_fill: ID2D1SolidColorBrush,
        pill_sheen: Option<ID2D1LinearGradientBrush>,
        pill_highlight: ID2D1SolidColorBrush,
        pill_border: ID2D1SolidColorBrush,
        trash_bg: Option<ID2D1LinearGradientBrush>,
        trash_body: ID2D1SolidColorBrush,
        trash_stroke: ID2D1SolidColorBrush,
        trash_rib: ID2D1SolidColorBrush,
        trash_lid: ID2D1SolidColorBrush,
        fallback_border: ID2D1SolidColorBrush,
        fallback_text: ID2D1SolidColorBrush,
        tooltip_shadow: ID2D1SolidColorBrush,
        tooltip_fill: ID2D1SolidColorBrush,
        tooltip_border: ID2D1SolidColorBrush,
        text_primary: ID2D1SolidColorBrush,
    }

    struct CachedTooltip {
        label: String,
        width_dip: f32,
        height_dip: f32,
        layout: Option<IDWriteTextLayout>,
    }

    struct CachedFallbackStyle {
        gradient: Option<ID2D1LinearGradientBrush>,
        solid: ID2D1SolidColorBrush,
        glyph: String,
    }

    /// Cached DirectWrite formats, GPU brushes, gradient brushes, and icon bitmaps.
    pub struct DockRenderer {
        pub icons: IconCache,
        tooltip_format: Option<IDWriteTextFormat>,
        glyph_format: Option<IDWriteTextFormat>,
        brushes: Option<DockBrushCache>,
        cached_theme: Option<ThemeTokens>,
        cached_tooltip: Option<CachedTooltip>,
        fallback_styles: HashMap<String, CachedFallbackStyle>,
        scratch_icons: Vec<Option<ID2D1Bitmap1>>,
        scratch_utf16: Vec<u16>,
    }

    impl Default for DockRenderer {
        fn default() -> Self {
            Self {
                icons: IconCache::new(),
                tooltip_format: None,
                glyph_format: None,
                brushes: None,
                cached_theme: None,
                cached_tooltip: None,
                fallback_styles: HashMap::new(),
                scratch_icons: Vec::with_capacity(24),
                scratch_utf16: Vec::with_capacity(128),
            }
        }
    }

    impl DockRenderer {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn clear_caches(&mut self) {
            self.icons.clear();
            self.tooltip_format = None;
            self.glyph_format = None;
            self.brushes = None;
            self.cached_theme = None;
            self.cached_tooltip = None;
            self.fallback_styles.clear();
            self.scratch_icons.clear();
        }

        fn ensure_formats(&mut self, gfx: &GraphicsContext, theme: &ThemeTokens) {
            if self.tooltip_format.is_none() {
                if let Ok(fmt) = gfx.create_text_format(
                    theme.typography.font_family,
                    theme.typography.tooltip_size,
                    500,
                ) {
                    unsafe {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                    self.tooltip_format = Some(fmt);
                }
            }
            if self.glyph_format.is_none() {
                if let Ok(fmt) = gfx.create_text_format(theme.typography.font_family, 20.0, 600) {
                    unsafe {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                    self.glyph_format = Some(fmt);
                }
            }
        }

        fn ensure_brushes(&mut self, gfx: &GraphicsContext, theme: &ThemeTokens) {
            if self.brushes.is_some() && self.cached_theme.as_ref() == Some(theme) {
                return;
            }
            let ctx = &gfx.d2d_context;
            let p = &theme.palette;
            let is_dark = p.is_dark;

            let mk = |c: Rgba| -> Option<ID2D1SolidColorBrush> {
                unsafe { ctx.CreateSolidColorBrush(&to_d2d_color(c), None).ok() }
            };

            let mk_grad2 = |top: Rgba, bot: Rgba| -> Option<ID2D1LinearGradientBrush> {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: to_d2d_color(top),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: to_d2d_color(bot),
                    },
                ];
                unsafe {
                    let col = ID2D1RenderTarget::CreateGradientStopCollection(
                        ctx,
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )
                    .ok()?;
                    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: v2(0.0, 0.0),
                        endPoint: v2(0.0, 1.0),
                    };
                    ctx.CreateLinearGradientBrush(&props, None, &col).ok()
                }
            };

            let (top_sheen, mid_sheen, bot_sheen) = if is_dark {
                (
                    Rgba::from_u8(255, 255, 255, 34),
                    Rgba::from_u8(255, 255, 255, 8),
                    Rgba::from_u8(0, 0, 0, 26),
                )
            } else {
                (
                    Rgba::from_u8(255, 255, 255, 130),
                    Rgba::from_u8(255, 255, 255, 32),
                    Rgba::from_u8(190, 200, 218, 42),
                )
            };
            let pill_sheen = unsafe {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: to_d2d_color(top_sheen),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.45,
                        color: to_d2d_color(mid_sheen),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: to_d2d_color(bot_sheen),
                    },
                ];
                ID2D1RenderTarget::CreateGradientStopCollection(
                    ctx,
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )
                .ok()
                .and_then(|col| {
                    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: v2(0.0, 0.0),
                        endPoint: v2(0.0, 1.0),
                    };
                    ctx.CreateLinearGradientBrush(&props, None, &col).ok()
                })
            };

            let shadow_muls: [f32; 5] = [0.24, 0.17, 0.12, 0.08, 0.045];
            let boost = if is_dark { 1.0 } else { 0.85 };
            let (Some(sh0), Some(sh1), Some(sh2), Some(sh3), Some(sh4)) = (
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * shadow_muls[0] * boost)),
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * shadow_muls[1] * boost)),
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * shadow_muls[2] * boost)),
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * shadow_muls[3] * boost)),
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * shadow_muls[4] * boost)),
            ) else {
                return;
            };

            let (trash_top, trash_bot) = if is_dark {
                (Rgba::from_u8(96, 102, 114, 235), Rgba::from_u8(54, 58, 68, 240))
            } else {
                (Rgba::from_u8(236, 240, 246, 245), Rgba::from_u8(198, 206, 218, 245))
            };

            let (
                Some(divider),
                Some(hover_glow),
                Some(icon_shadow),
                Some(accent),
                Some(accent_glow),
                Some(active_indicator),
                Some(pill_fill),
                Some(pill_highlight),
                Some(pill_border),
                Some(trash_body),
                Some(trash_stroke),
                Some(trash_rib),
                Some(trash_lid),
                Some(fallback_border),
                Some(fallback_text),
                Some(tooltip_shadow),
                Some(tooltip_fill),
                Some(tooltip_border),
                Some(text_primary),
            ) = (
                mk(if is_dark {
                    Rgba::from_u8(255, 255, 255, 48)
                } else {
                    Rgba::from_u8(0, 0, 0, 38)
                }),
                mk(p.hover_fill.with_alpha(if is_dark { 0.16 } else { 0.11 })),
                mk(Rgba::from_u8(0, 0, 0, if is_dark { 58 } else { 30 })),
                mk(p.accent),
                mk(p.accent.with_alpha(0.32)),
                mk(p.active_indicator),
                mk(p.dock_surface),
                mk(p.dock_highlight.with_alpha(if is_dark { 0.34 } else { 0.72 })),
                mk(p.dock_border),
                mk(if is_dark {
                    Rgba::from_u8(222, 228, 238, 235)
                } else {
                    Rgba::from_u8(120, 130, 145, 225)
                }),
                mk(if is_dark {
                    Rgba::from_u8(255, 255, 255, 110)
                } else {
                    Rgba::from_u8(70, 78, 92, 180)
                }),
                mk(if is_dark {
                    Rgba::from_u8(88, 94, 108, 175)
                } else {
                    Rgba::from_u8(232, 236, 244, 210)
                }),
                mk(if is_dark {
                    Rgba::from_u8(240, 244, 250, 250)
                } else {
                    Rgba::from_u8(90, 98, 112, 235)
                }),
                mk(Rgba::from_u8(255, 255, 255, 76)),
                mk(Rgba::from_u8(255, 255, 255, 245)),
                mk(p.dock_shadow.with_alpha(p.dock_shadow.a * 0.45)),
                mk(p.popover_surface),
                mk(p.popover_border),
                mk(p.text_primary),
            ) else {
                return;
            };

            self.brushes = Some(DockBrushCache {
                divider,
                hover_glow,
                icon_shadow,
                accent,
                accent_glow,
                active_indicator,
                pill_shadow: [sh0, sh1, sh2, sh3, sh4],
                pill_fill,
                pill_sheen,
                pill_highlight,
                pill_border,
                trash_bg: mk_grad2(trash_top, trash_bot),
                trash_body,
                trash_stroke,
                trash_rib,
                trash_lid,
                fallback_border,
                fallback_text,
                tooltip_shadow,
                tooltip_fill,
                tooltip_border,
                text_primary,
            });
            self.cached_theme = Some(*theme);
            // Force tooltip re-layout on theme change only if format changed.
            self.cached_tooltip = None;
        }

        fn ensure_fallback_style(
            &mut self,
            gfx: &GraphicsContext,
            item: &DockItem,
        ) -> Option<&CachedFallbackStyle> {
            let key = item
                .fallback_hint
                .as_deref()
                .unwrap_or(&item.label)
                .to_ascii_lowercase();
            if !self.fallback_styles.contains_key(&key) {
                if self.fallback_styles.len() >= 64 {
                    self.fallback_styles.clear();
                }
                let (c_top, c_bot, glyph): (Rgba, Rgba, String) = if key.contains("explorer") {
                    (
                        Rgba::from_u8(56, 178, 255, 255),
                        Rgba::from_u8(16, 108, 224, 255),
                        "FE".to_string(),
                    )
                } else if key.contains("terminal") || key == "wt" {
                    (
                        Rgba::from_u8(52, 56, 66, 255),
                        Rgba::from_u8(20, 22, 28, 255),
                        ">_".to_string(),
                    )
                } else if key.contains("settings") {
                    (
                        Rgba::from_u8(142, 148, 160, 255),
                        Rgba::from_u8(78, 84, 96, 255),
                        "⚙".to_string(),
                    )
                } else if key.contains("notepad") {
                    (
                        Rgba::from_u8(255, 218, 92, 255),
                        Rgba::from_u8(232, 164, 32, 255),
                        "N".to_string(),
                    )
                } else {
                    let hash = item
                        .label
                        .bytes()
                        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
                    let palette = [
                        (Rgba::from_u8(94, 152, 255, 255), Rgba::from_u8(36, 92, 224, 255)),
                        (Rgba::from_u8(120, 214, 148, 255), Rgba::from_u8(34, 168, 92, 255)),
                        (Rgba::from_u8(255, 146, 112, 255), Rgba::from_u8(232, 82, 52, 255)),
                        (Rgba::from_u8(186, 134, 255, 255), Rgba::from_u8(116, 62, 216, 255)),
                    ];
                    let (t, b) = palette[(hash as usize) % palette.len()];
                    let ch = item
                        .label
                        .chars()
                        .next()
                        .unwrap_or('A')
                        .to_ascii_uppercase()
                        .to_string();
                    (t, b, ch)
                };

                let ctx = &gfx.d2d_context;
                let solid = unsafe { ctx.CreateSolidColorBrush(&to_d2d_color(c_top), None).ok()? };
                let gradient = unsafe {
                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: to_d2d_color(c_top),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: to_d2d_color(c_bot),
                        },
                    ];
                    ID2D1RenderTarget::CreateGradientStopCollection(
                        ctx,
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )
                    .ok()
                    .and_then(|col| {
                        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: v2(0.0, 0.0),
                            endPoint: v2(0.0, 1.0),
                        };
                        ctx.CreateLinearGradientBrush(&props, None, &col).ok()
                    })
                };
                self.fallback_styles.insert(
                    key.clone(),
                    CachedFallbackStyle {
                        gradient,
                        solid,
                        glyph,
                    },
                );
            }
            self.fallback_styles.get(&key)
        }

        /// Measure a tooltip pill rectangle for the currently hovered item, caching the DirectWrite
        /// metrics & layout across animation frames so zero text layouts run during hover waves.
        pub fn measure_tooltip_rect(
            &mut self,
            gfx: &GraphicsContext,
            theme: &ThemeTokens,
            layout: &DockLayout,
            items: &[DockItem],
            hovered_index: Option<usize>,
            show_tooltips: bool,
        ) -> Option<RectF> {
            if !show_tooltips {
                return None;
            }
            let idx = hovered_index?;
            let item = items.get(idx)?;
            self.ensure_formats(gfx, theme);

            let needs_measure = self
                .cached_tooltip
                .as_ref()
                .map(|c| c.label != item.label)
                .unwrap_or(true);
            if needs_measure {
                let fmt = self.tooltip_format.as_ref()?;
                self.scratch_utf16.clear();
                self.scratch_utf16.extend(item.label.encode_utf16());
                unsafe {
                    let tl = gfx
                        .dwrite_factory
                        .CreateTextLayout(&self.scratch_utf16, fmt, 320.0, 40.0)
                        .ok()?;
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    tl.GetMetrics(&mut metrics).ok()?;
                    self.cached_tooltip = Some(CachedTooltip {
                        label: item.label.clone(),
                        width_dip: metrics.widthIncludingTrailingWhitespace,
                        height_dip: metrics.height,
                        layout: Some(tl),
                    });
                }
            }

            let cached = self.cached_tooltip.as_ref()?;
            compute_tooltip_rect(layout, idx, cached.width_dip, cached.height_dip)
        }

        /// Render one full Liquid Glass Dock frame to `surface`.
        #[allow(clippy::too_many_arguments)]
        pub fn render_frame(
            &mut self,
            gfx: &GraphicsContext,
            surface: &CompositionSurface,
            dpi: u32,
            theme: &ThemeTokens,
            layout: &DockLayout,
            items: &[DockItem],
            hovered_index: Option<usize>,
            tooltip_rect: Option<RectF>,
            is_animating: bool,
        ) -> Result<(), String> {
            self.ensure_formats(gfx, theme);
            self.ensure_brushes(gfx, theme);

            // Pre-load missing icon bitmaps & fallback styles before entering BeginDraw.
            self.scratch_icons.clear();
            if self.scratch_icons.capacity() < items.len() {
                self.scratch_icons.reserve(items.len() - self.scratch_icons.capacity());
            }
            for item in items {
                let bmp = item
                    .icon_key
                    .as_deref()
                    .and_then(|k| self.icons.get_or_load(gfx, k));
                if !item.is_trash() && bmp.is_none() {
                    let _ = self.ensure_fallback_style(gfx, item);
                }
                self.scratch_icons.push(bmp);
            }

            let Some(brushes) = self.brushes.as_ref() else {
                return Err("Dock brush cache unavailable".to_string());
            };

            let interp_mode = if is_animating {
                D2D1_INTERPOLATION_MODE_LINEAR
            } else {
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
            };

            surface.begin_draw(gfx, dpi).map_err(|e| e.to_string())?;
            let ctx = &gfx.d2d_context;

            unsafe {
                let transparent = D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                };
                ctx.Clear(Some(&transparent));

                // 1. Soft multi-layered outer drop shadow (cached brushes).
                let shadow_layers: [(f32, f32); 5] = [
                    (1.5, 2.0),
                    (3.0, 3.5),
                    (5.0, 5.0),
                    (7.5, 6.5),
                    (10.0, 8.0),
                ];
                for ((spread, y_off), brush) in
                    shadow_layers.iter().zip(brushes.pill_shadow.iter())
                {
                    let r = RectF::new(
                        layout.pill_rect.x - spread,
                        layout.pill_rect.y - spread * 0.4 + y_off,
                        layout.pill_rect.width + spread * 2.0,
                        layout.pill_rect.height + spread * 1.4,
                    );
                    ctx.FillRoundedRectangle(&to_rounded(r, layout.corner_radius + spread * 0.6), brush);
                }

                // 2. Liquid Glass pill fill, vertical sheen, top specular rim & border.
                let pill = layout.pill_rect;
                let radius = layout.corner_radius;
                let pill_rounded = to_rounded(pill, radius);
                ctx.FillRoundedRectangle(&pill_rounded, &brushes.pill_fill);
                if let Some(ref grad) = brushes.pill_sheen {
                    grad.SetStartPoint(v2(pill.x, pill.y));
                    grad.SetEndPoint(v2(pill.x, pill.bottom()));
                    ctx.FillRoundedRectangle(&pill_rounded, grad);
                }
                let rim_inset = radius.min(pill.width * 0.45);
                ctx.DrawLine(
                    v2(pill.x + rim_inset, pill.y + 1.0),
                    v2(pill.right() - rim_inset, pill.y + 1.0),
                    &brushes.pill_highlight,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );
                ctx.DrawRoundedRectangle(
                    &to_rounded(pill.inflate(-0.5, -0.5), radius),
                    &brushes.pill_border,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                // 3. Dividers before running-only apps and Trash.
                for it_layout in &layout.items {
                    if let Some(((x0, y0), (x1, y1))) = it_layout.divider_line {
                        ctx.DrawLine(
                            v2(x0, y0),
                            v2(x1, y1),
                            &brushes.divider,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );
                    }
                }

                // 4. Dock icons + running indicator dots.
                for (i, it_layout) in layout.items.iter().enumerate() {
                    let Some(item) = items.get(i) else {
                        continue;
                    };
                    if hovered_index == Some(i) {
                        let halo = it_layout.icon_rect.inflate(3.0, 3.0);
                        ctx.FillRoundedRectangle(
                            &to_rounded(halo, halo.width * 0.24),
                            &brushes.hover_glow,
                        );
                    }

                    // Soft grounding shadow beneath icon.
                    let shadow_r = RectF::new(
                        it_layout.icon_rect.x + 2.0,
                        it_layout.icon_rect.y + 4.0,
                        it_layout.icon_rect.width - 4.0,
                        it_layout.icon_rect.height - 2.0,
                    );
                    ctx.FillRoundedRectangle(
                        &to_rounded(shadow_r, shadow_r.width * 0.24),
                        &brushes.icon_shadow,
                    );

                    if item.is_trash() {
                        draw_trash_icon(gfx, it_layout.icon_rect, brushes);
                    } else if let Some(ref bmp) = self.scratch_icons[i] {
                        let dst = to_d2d_rect(it_layout.icon_rect);
                        ctx.DrawBitmap(bmp, Some(&dst), 1.0, interp_mode, None, None);
                    } else {
                        let style_key = item
                            .fallback_hint
                            .as_deref()
                            .unwrap_or(&item.label)
                            .to_ascii_lowercase();
                        if let Some(style) = self.fallback_styles.get(&style_key) {
                            let s = it_layout.icon_rect.width.min(it_layout.icon_rect.height);
                            let squircle = it_layout.icon_rect.inflate(-s * 0.04, -s * 0.04);
                            let sr = s * 0.23;
                            if let Some(ref grad) = style.gradient {
                                grad.SetStartPoint(v2(squircle.x, squircle.y));
                                grad.SetEndPoint(v2(squircle.x, squircle.bottom()));
                                ctx.FillRoundedRectangle(&to_rounded(squircle, sr), grad);
                            } else {
                                ctx.FillRoundedRectangle(&to_rounded(squircle, sr), &style.solid);
                            }
                            ctx.DrawRoundedRectangle(
                                &to_rounded(squircle.inflate(-0.5, -0.5), sr),
                                &brushes.fallback_border,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                            if let Some(ref fmt) = self.glyph_format {
                                self.scratch_utf16.clear();
                                self.scratch_utf16.extend(style.glyph.encode_utf16());
                                let dst = to_d2d_rect(squircle);
                                ctx.DrawText(
                                    &self.scratch_utf16,
                                    fmt,
                                    &dst,
                                    &brushes.fallback_text,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP
                                        | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }
                    }

                    if let Some((dx, dy)) = it_layout.indicator_center {
                        let dot_brush = if item.is_foreground {
                            &brushes.accent
                        } else {
                            &brushes.active_indicator
                        };
                        let r = if item.is_foreground { 2.6 } else { 2.1 };
                        if item.is_foreground {
                            ctx.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: v2(dx, dy),
                                    radiusX: r + 2.2,
                                    radiusY: r + 2.2,
                                },
                                &brushes.accent_glow,
                            );
                        }
                        ctx.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: v2(dx, dy),
                                radiusX: r,
                                radiusY: r,
                            },
                            dot_brush,
                        );
                    }
                }

                // 5. Floating tooltip pill (reuses cached DirectWrite layout metrics!).
                if let (Some(idx), Some(tip_rect)) = (hovered_index, tooltip_rect) {
                    if let Some(item) = items.get(idx) {
                        let tip_r = theme.spacing.tooltip_corner_radius;
                        ctx.FillRoundedRectangle(
                            &to_rounded(tip_rect.translate(0.0, 2.0).inflate(1.5, 1.5), tip_r + 1.5),
                            &brushes.tooltip_shadow,
                        );
                        ctx.FillRoundedRectangle(&to_rounded(tip_rect, tip_r), &brushes.tooltip_fill);
                        ctx.DrawRoundedRectangle(
                            &to_rounded(tip_rect.inflate(-0.5, -0.5), tip_r),
                            &brushes.tooltip_border,
                            1.0,
                            None::<&ID2D1StrokeStyle>,
                        );

                        if let Some(ref cached) = self.cached_tooltip {
                            if cached.label == item.label {
                                if let Some(ref tl) = cached.layout {
                                    // Layout was created at max width 320, height 40 — center inside pill.
                                    let ox = tip_rect.x + (tip_rect.width - 320.0) * 0.5;
                                    let oy = tip_rect.y + (tip_rect.height - 40.0) * 0.5;
                                    ctx.DrawTextLayout(
                                        v2(ox, oy),
                                        tl,
                                        &brushes.text_primary,
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    );
                                }
                            }
                        }
                    }
                }
            }

            surface.end_draw_and_present(gfx).map_err(|e| e.to_string())
        }
    }

    unsafe fn draw_trash_icon(
        gfx: &GraphicsContext,
        rect: RectF,
        brushes: &DockBrushCache,
    ) {
        unsafe {
            let ctx = &gfx.d2d_context;
            let s = rect.width.min(rect.height);
            let cx = rect.center_x();
            let top = rect.y + s * 0.08;
            let bot = rect.bottom() - s * 0.06;

            let squircle = rect.inflate(-s * 0.04, -s * 0.04);
            let sr = s * 0.23;
            if let Some(ref grad) = brushes.trash_bg {
                grad.SetStartPoint(v2(squircle.x, squircle.y));
                grad.SetEndPoint(v2(squircle.x, squircle.bottom()));
                ctx.FillRoundedRectangle(&to_rounded(squircle, sr), grad);
            } else {
                ctx.FillRoundedRectangle(&to_rounded(squircle, sr), &brushes.trash_body);
            }

            // Basket body trapezoid via path geometry (uses cached brushes).
            if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    let y0 = top + s * 0.24;
                    let y1 = bot - s * 0.12;
                    let hw_top = s * 0.24;
                    let hw_bot = s * 0.18;
                    sink.BeginFigure(v2(cx - hw_top, y0), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLines(&[
                        v2(cx + hw_top, y0),
                        v2(cx + hw_bot, y1),
                        v2(cx - hw_bot, y1),
                    ]);
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    ctx.FillGeometry(&geom, &brushes.trash_body, None::<&ID2D1Brush>);
                    ctx.DrawGeometry(
                        &geom,
                        &brushes.trash_stroke,
                        (s * 0.032).max(1.0),
                        None::<&ID2D1StrokeStyle>,
                    );
                }
            }

            let y0 = top + s * 0.31;
            let y1 = bot - s * 0.19;
            for offset in [-0.09f32, 0.0, 0.09] {
                ctx.DrawLine(
                    v2(cx + s * offset * 1.15, y0),
                    v2(cx + s * offset * 0.85, y1),
                    &brushes.trash_rib,
                    (s * 0.03).max(1.0),
                    None::<&ID2D1StrokeStyle>,
                );
            }

            let lid = RectF::new(cx - s * 0.27, top + s * 0.17, s * 0.54, (s * 0.06).max(2.5));
            ctx.FillRoundedRectangle(&to_rounded(lid, lid.height * 0.5), &brushes.trash_lid);
            let handle = RectF::new(cx - s * 0.10, top + s * 0.10, s * 0.20, (s * 0.07).max(2.5));
            ctx.DrawRoundedRectangle(
                &to_rounded(handle, 2.0),
                &brushes.trash_lid,
                (s * 0.032).max(1.0),
                None::<&ID2D1StrokeStyle>,
            );
        }
    }
}

#[cfg(windows)]
pub use imp::DockRenderer;
