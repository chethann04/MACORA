//! Multi-layered Liquid Glass Direct2D + DirectWrite renderer for the Floating Dock.

#[cfg(windows)]
mod imp {
    use crate::icons::IconCache;
    use crate::layout::{DockLayout, RectF, compute_tooltip_rect};
    use crate::model::DockItem;
    use macora_core::{Rgba, ThemeTokens};
    use macora_windows::graphics::{CompositionSurface, GraphicsContext, to_d2d_color};
    use macora_windows::window::to_wide_null;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
        D2D1_GRADIENT_STOP,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
        D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1Brush, ID2D1StrokeStyle,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS,
        DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextFormat,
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

    /// Cached DirectWrite formats and extracted icon bitmaps owned by `FloatingDock`.
    pub struct DockRenderer {
        pub icons: IconCache,
        tooltip_format: Option<IDWriteTextFormat>,
        glyph_format: Option<IDWriteTextFormat>,
    }

    impl Default for DockRenderer {
        fn default() -> Self {
            Self {
                icons: IconCache::new(),
                tooltip_format: None,
                glyph_format: None,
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
                if let Ok(fmt) =
                    gfx.create_text_format(theme.typography.font_family, 20.0, 600)
                {
                    unsafe {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                    self.glyph_format = Some(fmt);
                }
            }
        }

        /// Measure a tooltip pill rectangle for the currently hovered item, if any.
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
            let fmt = self.tooltip_format.as_ref()?;
            let wide = to_wide_null(&item.label);
            let len = wide.len().saturating_sub(1);
            unsafe {
                let text_layout = gfx
                    .dwrite_factory
                    .CreateTextLayout(&wide[..len], fmt, 320.0, 40.0)
                    .ok()?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                text_layout.GetMetrics(&mut metrics).ok()?;
                compute_tooltip_rect(layout, idx, metrics.widthIncludingTrailingWhitespace, metrics.height)
            }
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
        ) -> Result<(), String> {
            self.ensure_formats(gfx, theme);

            // Pre-load missing icon bitmaps before entering BeginDraw.
            let mut resolved_icons = Vec::with_capacity(items.len());
            for item in items {
                let bmp = item
                    .icon_key
                    .as_deref()
                    .and_then(|k| self.icons.get_or_load(gfx, k));
                resolved_icons.push(bmp);
            }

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

                // 1. Soft multi-layered outer drop shadow behind the glass pill.
                self.draw_drop_shadow(ctx, layout.pill_rect, layout.corner_radius, theme.palette.dock_shadow, theme.palette.is_dark);

                // 2. Multi-layered Liquid Glass pill fill, vertical sheen, top specular rim & border.
                self.draw_glass_pill(ctx, layout.pill_rect, layout.corner_radius, theme);

                // 3. Dividers before running-only apps and Trash.
                let div_color = if theme.palette.is_dark {
                    Rgba::from_u8(255, 255, 255, 48)
                } else {
                    Rgba::from_u8(0, 0, 0, 38)
                };
                if let Ok(div_brush) = ctx.CreateSolidColorBrush(&to_d2d_color(div_color), None) {
                    for it_layout in &layout.items {
                        if let Some(((x0, y0), (x1, y1))) = it_layout.divider_line {
                            ctx.DrawLine(
                                v2(x0, y0),
                                v2(x1, y1),
                                &div_brush,
                                1.0,
                                None::<&ID2D1StrokeStyle>,
                            );
                        }
                    }
                }

                // 4. Dock icons + running indicator dots.
                for (i, it_layout) in layout.items.iter().enumerate() {
                    let Some(item) = items.get(i) else {
                        continue;
                    };
                    let is_hovered = hovered_index == Some(i);

                    if is_hovered {
                        let glow = theme.palette.hover_fill.with_alpha(if theme.palette.is_dark { 0.16 } else { 0.11 });
                        if let Ok(brush) = ctx.CreateSolidColorBrush(&to_d2d_color(glow), None) {
                            let halo = it_layout.icon_rect.inflate(3.0, 3.0);
                            ctx.FillRoundedRectangle(
                                &to_rounded(halo, halo.width * 0.24),
                                &brush,
                            );
                        }
                    }

                    // Soft grounding shadow beneath icon.
                    let shadow_r = RectF::new(
                        it_layout.icon_rect.x + 2.0,
                        it_layout.icon_rect.y + 4.0,
                        it_layout.icon_rect.width - 4.0,
                        it_layout.icon_rect.height - 2.0,
                    );
                    if let Ok(sh_brush) = ctx.CreateSolidColorBrush(
                        &to_d2d_color(Rgba::from_u8(0, 0, 0, if theme.palette.is_dark { 58 } else { 30 })),
                        None,
                    ) {
                        ctx.FillRoundedRectangle(
                            &to_rounded(shadow_r, shadow_r.width * 0.24),
                            &sh_brush,
                        );
                    }

                    if item.is_trash() {
                        self.draw_trash_icon(gfx, it_layout.icon_rect, theme.palette.is_dark);
                    } else if let Some(ref bmp) = resolved_icons[i] {
                        let dst = to_d2d_rect(it_layout.icon_rect);
                        ctx.DrawBitmap(
                            bmp,
                            Some(&dst),
                            1.0,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    } else {
                        self.draw_fallback_icon(gfx, it_layout.icon_rect, item, theme);
                    }

                    if let Some((dx, dy)) = it_layout.indicator_center {
                        let dot_color = if item.is_foreground {
                            theme.palette.accent
                        } else {
                            theme.palette.active_indicator
                        };
                        let r = if item.is_foreground { 2.6 } else { 2.1 };
                        if item.is_foreground {
                            if let Ok(glow_brush) = ctx.CreateSolidColorBrush(
                                &to_d2d_color(dot_color.with_alpha(0.32)),
                                None,
                            ) {
                                ctx.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: v2(dx, dy),
                                        radiusX: r + 2.2,
                                        radiusY: r + 2.2,
                                    },
                                    &glow_brush,
                                );
                            }
                        }
                        if let Ok(dot_brush) =
                            ctx.CreateSolidColorBrush(&to_d2d_color(dot_color), None)
                        {
                            ctx.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: v2(dx, dy),
                                    radiusX: r,
                                    radiusY: r,
                                },
                                &dot_brush,
                            );
                        }
                    }
                }

                // 5. Floating tooltip pill above/beside the hovered icon.
                if let (Some(idx), Some(tip_rect)) = (hovered_index, tooltip_rect) {
                    if let Some(item) = items.get(idx) {
                        self.draw_tooltip(gfx, tip_rect, &item.label, theme);
                    }
                }
            }

            surface.end_draw_and_present(gfx).map_err(|e| e.to_string())
        }

        unsafe fn draw_drop_shadow(
            &self,
            ctx: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
            pill: RectF,
            radius: f32,
            shadow_color: Rgba,
            is_dark: bool,
        ) {
            let layers: [(f32, f32, f32); 5] = [
                (1.5, 2.0, 0.24),
                (3.0, 3.5, 0.17),
                (5.0, 5.0, 0.12),
                (7.5, 6.5, 0.08),
                (10.0, 8.0, 0.045),
            ];
            let boost = if is_dark { 1.0 } else { 0.85 };
            for (spread, y_off, alpha_mul) in layers {
                let r = RectF::new(
                    pill.x - spread,
                    pill.y - spread * 0.4 + y_off,
                    pill.width + spread * 2.0,
                    pill.height + spread * 1.4,
                );
                let col = shadow_color.with_alpha(shadow_color.a * alpha_mul * boost);
                unsafe {
                    if let Ok(brush) = ctx.CreateSolidColorBrush(&to_d2d_color(col), None) {
                        ctx.FillRoundedRectangle(
                            &to_rounded(r, radius + spread * 0.6),
                            &brush,
                        );
                    }
                }
            }
        }

        unsafe fn draw_glass_pill(
            &self,
            ctx: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
            pill: RectF,
            radius: f32,
            theme: &ThemeTokens,
        ) {
            unsafe {
                // Base translucent tint fill.
                if let Ok(fill) = ctx.CreateSolidColorBrush(&to_d2d_color(theme.palette.dock_surface), None) {
                    ctx.FillRoundedRectangle(&to_rounded(pill, radius), &fill);
                }

                // Vertical Liquid Glass sheen gradient.
                let (top_sheen, mid_sheen, bot_sheen) = if theme.palette.is_dark {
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
                if let Ok(col_stops) =
                    ctx.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                {
                    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: v2(pill.x, pill.y),
                        endPoint: v2(pill.x, pill.bottom()),
                    };
                    if let Ok(grad) = ctx.CreateLinearGradientBrush(&props, None, &col_stops) {
                        ctx.FillRoundedRectangle(&to_rounded(pill, radius), &grad);
                    }
                }

                // Crisp 1px top inner specular highlight rim.
                let rim_inset = radius.min(pill.width * 0.45);
                if let Ok(hi) = ctx.CreateSolidColorBrush(
                    &to_d2d_color(theme.palette.dock_highlight.with_alpha(if theme.palette.is_dark { 0.34 } else { 0.72 })),
                    None,
                ) {
                    ctx.DrawLine(
                        v2(pill.x + rim_inset, pill.y + 1.0),
                        v2(pill.right() - rim_inset, pill.y + 1.0),
                        &hi,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                }

                // Delicate outer glass border.
                if let Ok(border) = ctx.CreateSolidColorBrush(&to_d2d_color(theme.palette.dock_border), None) {
                    ctx.DrawRoundedRectangle(
                        &to_rounded(pill.inflate(-0.5, -0.5), radius),
                        &border,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                }
            }
        }

        unsafe fn draw_trash_icon(
            &self,
            gfx: &GraphicsContext,
            rect: RectF,
            is_dark: bool,
        ) {
            unsafe {
                let ctx = &gfx.d2d_context;
                let s = rect.width.min(rect.height);
                let cx = rect.center_x();
                let top = rect.y + s * 0.08;
                let bot = rect.bottom() - s * 0.06;

                // Soft frosted squircle base badge so the Trash icon balances app icons.
                let bg_top = if is_dark {
                    Rgba::from_u8(96, 102, 114, 235)
                } else {
                    Rgba::from_u8(236, 240, 246, 245)
                };
                let bg_bot = if is_dark {
                    Rgba::from_u8(54, 58, 68, 240)
                } else {
                    Rgba::from_u8(198, 206, 218, 245)
                };
                self.fill_gradient_squircle(ctx, rect.inflate(-s * 0.04, -s * 0.04), s * 0.23, bg_top, bg_bot);

                // Basket body trapezoid via path geometry.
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

                            let body_col = if is_dark {
                                Rgba::from_u8(222, 228, 238, 235)
                            } else {
                                Rgba::from_u8(120, 130, 145, 225)
                            };
                            if let Ok(brush) = ctx.CreateSolidColorBrush(&to_d2d_color(body_col), None) {
                                ctx.FillGeometry(&geom, &brush, None::<&ID2D1Brush>);
                            }
                            let stroke_col = if is_dark {
                                Rgba::from_u8(255, 255, 255, 110)
                            } else {
                                Rgba::from_u8(70, 78, 92, 180)
                            };
                            if let Ok(stroke) = ctx.CreateSolidColorBrush(&to_d2d_color(stroke_col), None) {
                                ctx.DrawGeometry(&geom, &stroke, (s * 0.032).max(1.0), None::<&ID2D1StrokeStyle>);
                            }
                    }
                }

                // Vertical ribs inside the basket.
                let rib_col = if is_dark {
                    Rgba::from_u8(88, 94, 108, 175)
                } else {
                    Rgba::from_u8(232, 236, 244, 210)
                };
                if let Ok(rib) = ctx.CreateSolidColorBrush(&to_d2d_color(rib_col), None) {
                    let y0 = top + s * 0.31;
                    let y1 = bot - s * 0.19;
                    for offset in [-0.09f32, 0.0, 0.09] {
                        ctx.DrawLine(
                            v2(cx + s * offset * 1.15, y0),
                            v2(cx + s * offset * 0.85, y1),
                            &rib,
                            (s * 0.03).max(1.0),
                            None::<&ID2D1StrokeStyle>,
                        );
                    }
                }

                // Lid bar + handle.
                let lid_col = if is_dark {
                    Rgba::from_u8(240, 244, 250, 250)
                } else {
                    Rgba::from_u8(90, 98, 112, 235)
                };
                if let Ok(lid_brush) = ctx.CreateSolidColorBrush(&to_d2d_color(lid_col), None) {
                    let lid = RectF::new(cx - s * 0.27, top + s * 0.17, s * 0.54, (s * 0.06).max(2.5));
                    ctx.FillRoundedRectangle(&to_rounded(lid, lid.height * 0.5), &lid_brush);
                    let handle = RectF::new(cx - s * 0.10, top + s * 0.10, s * 0.20, (s * 0.07).max(2.5));
                    ctx.DrawRoundedRectangle(&to_rounded(handle, 2.0), &lid_brush, (s * 0.032).max(1.0), None::<&ID2D1StrokeStyle>);
                }
            }
        }

        unsafe fn draw_fallback_icon(
            &self,
            gfx: &GraphicsContext,
            rect: RectF,
            item: &DockItem,
            theme: &ThemeTokens,
        ) {
            unsafe {
                let ctx = &gfx.d2d_context;
                let s = rect.width.min(rect.height);
                let hint = item
                    .fallback_hint
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase();

                let (c_top, c_bot, glyph): (Rgba, Rgba, String) = if hint.contains("explorer") {
                    (
                        Rgba::from_u8(56, 178, 255, 255),
                        Rgba::from_u8(16, 108, 224, 255),
                        "FE".to_string(),
                    )
                } else if hint.contains("terminal") || hint == "wt" {
                    (
                        Rgba::from_u8(52, 56, 66, 255),
                        Rgba::from_u8(20, 22, 28, 255),
                        ">_".to_string(),
                    )
                } else if hint.contains("settings") {
                    (
                        Rgba::from_u8(142, 148, 160, 255),
                        Rgba::from_u8(78, 84, 96, 255),
                        "⚙".to_string(),
                    )
                } else if hint.contains("notepad") {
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

                let squircle = rect.inflate(-s * 0.04, -s * 0.04);
                self.fill_gradient_squircle(ctx, squircle, s * 0.23, c_top, c_bot);

                if let Ok(border) = ctx.CreateSolidColorBrush(&to_d2d_color(Rgba::from_u8(255, 255, 255, 76)), None) {
                    ctx.DrawRoundedRectangle(
                        &to_rounded(squircle.inflate(-0.5, -0.5), s * 0.23),
                        &border,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                }

                if let Some(ref fmt) = self.glyph_format {
                    let wide = to_wide_null(&glyph);
                    let len = wide.len().saturating_sub(1);
                    if let Ok(tl) = gfx.dwrite_factory.CreateTextLayout(
                        &wide[..len],
                        fmt,
                        squircle.width,
                        squircle.height,
                    ) {
                        if let Ok(brush) = ctx.CreateSolidColorBrush(
                            &to_d2d_color(Rgba::from_u8(255, 255, 255, 245)),
                            None,
                        ) {
                            ctx.DrawTextLayout(
                                v2(squircle.x, squircle.y),
                                &tl,
                                &brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                }
                let _ = theme;
            }
        }

        unsafe fn fill_gradient_squircle(
            &self,
            ctx: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
            rect: RectF,
            radius: f32,
            top: Rgba,
            bottom: Rgba,
        ) {
            unsafe {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: to_d2d_color(top),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: to_d2d_color(bottom),
                    },
                ];
                if let Ok(col) = ctx.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: v2(rect.x, rect.y),
                        endPoint: v2(rect.x, rect.bottom()),
                    };
                    if let Ok(brush) = ctx.CreateLinearGradientBrush(&props, None, &col) {
                        ctx.FillRoundedRectangle(&to_rounded(rect, radius), &brush);
                        return;
                    }
                }
                if let Ok(solid) = ctx.CreateSolidColorBrush(&to_d2d_color(top), None) {
                    ctx.FillRoundedRectangle(&to_rounded(rect, radius), &solid);
                }
            }
        }

        unsafe fn draw_tooltip(
            &self,
            gfx: &GraphicsContext,
            rect: RectF,
            text: &str,
            theme: &ThemeTokens,
        ) {
            unsafe {
                let ctx = &gfx.d2d_context;
                let radius = theme.spacing.tooltip_corner_radius;

                // Soft shadow under tooltip pill.
                let sh_col = theme.palette.dock_shadow.with_alpha(theme.palette.dock_shadow.a * 0.45);
                if let Ok(sh_brush) = ctx.CreateSolidColorBrush(&to_d2d_color(sh_col), None) {
                    ctx.FillRoundedRectangle(
                        &to_rounded(rect.translate(0.0, 2.0).inflate(1.5, 1.5), radius + 1.5),
                        &sh_brush,
                    );
                }

                if let Ok(fill) =
                    ctx.CreateSolidColorBrush(&to_d2d_color(theme.palette.popover_surface), None)
                {
                    ctx.FillRoundedRectangle(&to_rounded(rect, radius), &fill);
                }
                if let Ok(border) =
                    ctx.CreateSolidColorBrush(&to_d2d_color(theme.palette.popover_border), None)
                {
                    ctx.DrawRoundedRectangle(
                        &to_rounded(rect.inflate(-0.5, -0.5), radius),
                        &border,
                        1.0,
                        None::<&ID2D1StrokeStyle>,
                    );
                }

                if let Some(ref fmt) = self.tooltip_format {
                    let wide = to_wide_null(text);
                    let len = wide.len().saturating_sub(1);
                    if let Ok(tl) = gfx
                        .dwrite_factory
                        .CreateTextLayout(&wide[..len], fmt, rect.width, rect.height)
                    {
                        if let Ok(brush) =
                            ctx.CreateSolidColorBrush(&to_d2d_color(theme.palette.text_primary), None)
                        {
                            ctx.DrawTextLayout(
                                v2(rect.x, rect.y),
                                &tl,
                                &brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::DockRenderer;
