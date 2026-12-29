//! Direct2D + DirectWrite Liquid Glass renderer for the Top Menu Bar.

#[cfg(windows)]
mod imp {
    use crate::layout::{MenuBarLayout, MenuItemId, RectDip, estimate_text_width_dip};
    use macora_core::{
        AudioSnapshot, BluetoothSnapshot, NetworkSnapshot, PowerSnapshot, Rgba, ThemeTokens,
    };
    use macora_windows::error::WinError;
    use macora_windows::graphics::{CompositionSurface, GraphicsContext, to_d2d_color};
    use macora_windows::window::to_wide_null;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D_SIZE_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
        D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
        D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
        D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
        ID2D1Brush, ID2D1Factory, ID2D1PathGeometry1, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    };
    use windows_core::Interface;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
        DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextFormat,
    };

    /// Construct a `windows_numerics::Vector2` without adding `windows-numerics` as a direct crate dep.
    macro_rules! v2 {
        ($x:expr, $y:expr) => {{
            let mut p = D2D1_ELLIPSE::default().point;
            p.x = $x;
            p.y = $y;
            p
        }};
    }

    struct BrushCache {
        surface: ID2D1SolidColorBrush,
        top_highlight: ID2D1SolidColorBrush,
        border: ID2D1SolidColorBrush,
        hover: ID2D1SolidColorBrush,
        active: ID2D1SolidColorBrush,
        text_primary: ID2D1SolidColorBrush,
        text_secondary: ID2D1SolidColorBrush,
        icon: ID2D1SolidColorBrush,
        icon_muted: ID2D1SolidColorBrush,
        accent: ID2D1SolidColorBrush,
        success: ID2D1SolidColorBrush,
        warning: ID2D1SolidColorBrush,
        danger: ID2D1SolidColorBrush,
    }

    /// GPU resource owner for Top Menu Bar Direct2D / DirectWrite drawing.
    pub struct MenuBarRenderer {
        text_regular: IDWriteTextFormat,
        text_bold: IDWriteTextFormat,
        text_small: IDWriteTextFormat,
        round_stroke: ID2D1StrokeStyle,
        brushes: Option<BrushCache>,
        cached_theme: Option<ThemeTokens>,
        font_size: f32,
        cached_logo: Option<(f32, f32, ID2D1PathGeometry1, ID2D1PathGeometry1)>,
        cached_speaker: Option<(f32, f32, ID2D1PathGeometry1)>,
        scratch_utf16: Vec<u16>,
    }

    impl MenuBarRenderer {
        pub fn new(gfx: &GraphicsContext, theme: &ThemeTokens) -> Result<Self, WinError> {
            let family = theme.typography.font_family;
            let size = theme.typography.menubar_size;

            let text_regular = gfx.create_text_format(family, size, 500)?;
            let text_bold = gfx.create_text_format(family, size, 700)?;
            let text_small = gfx.create_text_format(family, (size - 1.2).max(10.5), 500)?;

            unsafe {
                for fmt in [&text_regular, &text_bold, &text_small] {
                    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                }
                let _ = text_small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            }

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 2.0,
                ..Default::default()
            };
            let base_factory: ID2D1Factory = gfx.d2d_factory.cast()?;
            let round_stroke = unsafe { base_factory.CreateStrokeStyle(&stroke_props, None)? };

            let mut renderer = Self {
                text_regular,
                text_bold,
                text_small,
                round_stroke,
                brushes: None,
                cached_theme: None,
                font_size: size,
                cached_logo: None,
                cached_speaker: None,
                scratch_utf16: Vec::with_capacity(128),
            };
            renderer.ensure_brushes(gfx, theme)?;
            Ok(renderer)
        }

        fn ensure_brushes(
            &mut self,
            gfx: &GraphicsContext,
            theme: &ThemeTokens,
        ) -> Result<(), WinError> {
            if self.brushes.is_some() && self.cached_theme.as_ref() == Some(theme) {
                return Ok(());
            }

            let mk = |c: Rgba| -> Result<ID2D1SolidColorBrush, WinError> {
                let col = to_d2d_color(c);
                Ok(unsafe { gfx.d2d_context.CreateSolidColorBrush(&col, None)? })
            };

            let p = &theme.palette;
            let top_hl = if p.is_dark {
                Rgba::from_u8(255, 255, 255, 22)
            } else {
                Rgba::from_u8(255, 255, 255, 165)
            };
            let active_fill = if p.is_dark {
                Rgba::from_u8(255, 255, 255, 48)
            } else {
                Rgba::from_u8(0, 0, 0, 30)
            };

            self.brushes = Some(BrushCache {
                surface: mk(p.menubar_surface)?,
                top_highlight: mk(top_hl)?,
                border: mk(p.menubar_border)?,
                hover: mk(p.hover_fill)?,
                active: mk(active_fill)?,
                text_primary: mk(p.text_primary)?,
                text_secondary: mk(p.text_secondary)?,
                icon: mk(p.icon_tint)?,
                icon_muted: mk(p.icon_tint.with_alpha(0.35))?,
                accent: mk(p.accent)?,
                success: mk(p.success)?,
                warning: mk(p.warning)?,
                danger: mk(p.danger)?,
            });
            self.cached_theme = Some(*theme);
            Ok(())
        }

        /// Measure crisp DirectWrite advance width in DIPs for accurate pill sizing.
        pub fn measure_text_width(&mut self, gfx: &GraphicsContext, text: &str, bold: bool) -> f32 {
            if text.is_empty() {
                return 0.0;
            }
            let fmt = if bold {
                &self.text_bold
            } else {
                &self.text_regular
            };
            self.scratch_utf16.clear();
            self.scratch_utf16.extend(text.encode_utf16());
            unsafe {
                if let Ok(layout) =
                    gfx.dwrite_factory
                        .CreateTextLayout(&self.scratch_utf16, fmt, 2000.0, 64.0)
                {
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut metrics).is_ok() {
                        return metrics.widthIncludingTrailingWhitespace;
                    }
                }
            }
            estimate_text_width_dip(text, self.font_size, bold)
        }

        /// Draw one Liquid Glass menu bar frame onto `surface`.
        #[allow(clippy::too_many_arguments)]
        pub fn render(
            &mut self,
            gfx: &GraphicsContext,
            surface: &CompositionSurface,
            layout: &MenuBarLayout,
            dpi: u32,
            theme: &ThemeTokens,
            hovered: Option<MenuItemId>,
            active: Option<MenuItemId>,
            power: PowerSnapshot,
            audio: AudioSnapshot,
            network: &NetworkSnapshot,
            bluetooth: BluetoothSnapshot,
        ) -> Result<(), WinError> {
            self.ensure_brushes(gfx, theme)?;
            // Pre-cache logo & speaker geometries outside BeginDraw if positions changed.
            for item in &layout.items {
                match item.id {
                    MenuItemId::Logo => {
                        let cx = item.rect.x + item.rect.width * 0.5;
                        let cy = item.rect.y + item.rect.height * 0.5;
                        let need = self
                            .cached_logo
                            .as_ref()
                            .map(|(px, py, _, _)| (*px - cx).abs() > 0.01 || (*py - cy).abs() > 0.01)
                            .unwrap_or(true);
                        if need {
                            if let (Ok(outer), Ok(inner)) = (
                                create_diamond_geom(gfx, cx, cy, 6.2),
                                create_diamond_geom(gfx, cx, cy - 0.6, 2.3),
                            ) {
                                self.cached_logo = Some((cx, cy, outer, inner));
                            }
                        }
                    }
                    MenuItemId::Volume => {
                        let cy = item.rect.y + item.rect.height * 0.5;
                        let ix = if item.label.is_empty() {
                            item.rect.x + item.rect.width * 0.5 - 6.0
                        } else {
                            item.rect.x + 6.0
                        };
                        let need = self
                            .cached_speaker
                            .as_ref()
                            .map(|(px, py, _)| (*px - ix).abs() > 0.01 || (*py - cy).abs() > 0.01)
                            .unwrap_or(true);
                        if need {
                            if let Ok(geom) = create_speaker_geom(gfx, ix, cy) {
                                self.cached_speaker = Some((ix, cy, geom));
                            }
                        }
                    }
                    _ => {}
                }
            }
            let Some(brushes) = self.brushes.as_ref() else {
                return Ok(());
            };

            let w = layout.width_dip;
            let h = layout.height_dip;
            let dc = &gfx.d2d_context;

            surface.begin_draw(gfx, dpi)?;
            unsafe {
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
                dc.Clear(Some(&clear));

                // Full-width Liquid Glass surface fill.
                let bar_rect = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                };
                dc.FillRectangle(&bar_rect, &brushes.surface);

                // Subtle specular top edge sheen.
                dc.DrawLine(
                    v2!(0.0, 0.5),
                    v2!(w, 0.5),
                    &brushes.top_highlight,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                // Crisp bottom hairline border.
                dc.DrawLine(
                    v2!(0.0, h - 0.5),
                    v2!(w, h - 0.5),
                    &brushes.border,
                    1.0,
                    None::<&ID2D1StrokeStyle>,
                );

                for item in &layout.items {
                    let is_active = active == Some(item.id);
                    let is_hover = hovered == Some(item.id);
                    if is_active || is_hover {
                        let pill = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: item.rect.x,
                                top: item.rect.y,
                                right: item.rect.right(),
                                bottom: item.rect.bottom(),
                            },
                            radiusX: 6.0,
                            radiusY: 6.0,
                        };
                        let brush = if is_active {
                            &brushes.active
                        } else {
                            &brushes.hover
                        };
                        dc.FillRoundedRectangle(&pill, brush);
                    }

                    match item.id {
                        MenuItemId::Logo => {
                            let icon_brush = if is_active {
                                &brushes.accent
                            } else {
                                &brushes.icon
                            };
                            draw_macora_logo(
                                gfx,
                                item.rect,
                                self.cached_logo.as_ref().map(|(_, _, o, i)| (o, i)),
                                icon_brush,
                                &brushes.accent,
                                is_hover,
                            );
                        }
                        MenuItemId::ActiveApp
                        | MenuItemId::File
                        | MenuItemId::Edit
                        | MenuItemId::View
                        | MenuItemId::Window
                        | MenuItemId::Clock => {
                            let fmt = if item.bold {
                                &self.text_bold
                            } else {
                                &self.text_regular
                            };
                            let text_rect = D2D_RECT_F {
                                left: item.rect.x + 9.0,
                                top: item.rect.y,
                                right: item.rect.right() - 7.0,
                                bottom: item.rect.bottom(),
                            };
                            draw_text(dc, &item.label, fmt, &text_rect, &brushes.text_primary);
                        }
                        MenuItemId::Battery => {
                            draw_battery(
                                dc,
                                item.rect,
                                power,
                                &self.text_small,
                                &brushes.icon,
                                &brushes.text_secondary,
                                &brushes.success,
                                &brushes.warning,
                                &brushes.danger,
                                &self.round_stroke,
                            );
                        }
                        MenuItemId::Volume => {
                            draw_volume(
                                gfx,
                                item.rect,
                                &item.label,
                                self.cached_speaker.as_ref().map(|(_, _, g)| g),
                                audio,
                                &self.text_small,
                                &brushes.icon,
                                &brushes.text_secondary,
                                &self.round_stroke,
                            );
                        }
                        MenuItemId::Network => {
                            draw_wifi_icon(
                                gfx,
                                item.rect,
                                network,
                                &brushes.icon,
                                &brushes.icon_muted,
                                &self.round_stroke,
                            );
                        }
                        MenuItemId::Bluetooth => {
                            let bt_brush = if bluetooth.connected_devices > 0 {
                                &brushes.accent
                            } else if bluetooth.enabled {
                                &brushes.icon
                            } else {
                                &brushes.icon_muted
                            };
                            draw_bluetooth_icon(dc, item.rect, bt_brush, &self.round_stroke);
                        }
                        MenuItemId::Notifications => {
                            draw_bell_icon(gfx, item.rect, &brushes.icon, &self.round_stroke);
                        }
                        MenuItemId::ControlCenter => {
                            draw_control_center_icon(
                                dc,
                                item.rect,
                                &brushes.icon,
                                &brushes.surface,
                            );
                        }
                    }
                }
            }

            surface.end_draw_and_present(gfx)
        }
    }

    unsafe fn draw_text(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: &D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
        if text.is_empty() {
            return;
        }
        let wide = to_wide_null(text);
        let len = wide.len().saturating_sub(1);
        unsafe {
            dc.DrawText(
                &wide[..len],
                fmt,
                rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Stylized geometric MACORA mark: sleek faceted diamond prism with a crisp inner glint.
    unsafe fn draw_macora_logo(
        gfx: &GraphicsContext,
        rect: RectDip,
        cached: Option<(&ID2D1PathGeometry1, &ID2D1PathGeometry1)>,
        brush: &ID2D1SolidColorBrush,
        accent: &ID2D1SolidColorBrush,
        hovered: bool,
    ) {
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        if let Some((outer, inner)) = cached {
            unsafe {
                gfx.d2d_context.FillGeometry(outer, brush, None::<&ID2D1Brush>);
                if hovered {
                    let dot = D2D1_ELLIPSE {
                        point: v2!(cx, cy - 0.4),
                        radiusX: 1.5,
                        radiusY: 1.5,
                    };
                    gfx.d2d_context.FillEllipse(&dot, accent);
                } else {
                    gfx.d2d_context
                        .DrawGeometry(inner, accent, 0.9, None::<&ID2D1StrokeStyle>);
                }
            }
        }
    }

    fn create_speaker_geom(
        gfx: &GraphicsContext,
        ix: f32,
        cy: f32,
    ) -> Result<ID2D1PathGeometry1, WinError> {
        unsafe {
            let geom = gfx.d2d_factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(v2!(ix, cy - 2.3), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(v2!(ix + 2.8, cy - 2.3));
            sink.AddLine(v2!(ix + 6.0, cy - 5.0));
            sink.AddLine(v2!(ix + 6.0, cy + 5.0));
            sink.AddLine(v2!(ix + 2.8, cy + 2.3));
            sink.AddLine(v2!(ix, cy + 2.3));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(geom)
        }
    }

    fn create_diamond_geom(
        gfx: &GraphicsContext,
        cx: f32,
        cy: f32,
        r: f32,
    ) -> Result<ID2D1PathGeometry1, WinError> {
        unsafe {
            let geom = gfx.d2d_factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(v2!(cx, cy - r), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(v2!(cx + r * 0.92, cy - r * 0.12));
            sink.AddLine(v2!(cx, cy + r));
            sink.AddLine(v2!(cx - r * 0.92, cy - r * 0.12));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(geom)
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_battery(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        rect: RectDip,
        power: PowerSnapshot,
        text_fmt: &IDWriteTextFormat,
        icon_brush: &ID2D1SolidColorBrush,
        text_brush: &ID2D1SolidColorBrush,
        success_brush: &ID2D1SolidColorBrush,
        warning_brush: &ID2D1SolidColorBrush,
        danger_brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let Some(pct) = power.battery_percent else {
            return;
        };
        let cy = rect.y + rect.height * 0.5;
        let bx = rect.x + 5.0;
        let bw = 19.0;
        let bh = 10.5;
        let by = cy - bh * 0.5;

        // Battery outer shell.
        let shell = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: bx,
                top: by,
                right: bx + bw,
                bottom: by + bh,
            },
            radiusX: 2.6,
            radiusY: 2.6,
        };
        unsafe {
            dc.DrawRoundedRectangle(&shell, icon_brush, 1.15, None::<&ID2D1StrokeStyle>);

            // Positive terminal nub on right side.
            let nub = D2D_RECT_F {
                left: bx + bw + 1.0,
                top: cy - 2.1,
                right: bx + bw + 2.6,
                bottom: cy + 2.1,
            };
            dc.FillRectangle(&nub, icon_brush);

            // Inner charge fill bar.
            let frac = (pct.min(100) as f32) / 100.0;
            let inner_max_w = bw - 3.6;
            let fill_w = (inner_max_w * frac).max(if pct > 0 { 1.5 } else { 0.0 });
            let fill_brush = if power.charging {
                success_brush
            } else if pct <= 10 {
                danger_brush
            } else if pct <= 20 || power.battery_saver {
                warning_brush
            } else {
                icon_brush
            };
            let fill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx + 1.8,
                    top: by + 1.8,
                    right: bx + 1.8 + fill_w,
                    bottom: by + bh - 1.8,
                },
                radiusX: 1.2,
                radiusY: 1.2,
            };
            dc.FillRoundedRectangle(&fill, fill_brush);

            // Crisp charging bolt overlay when actively charging.
            if power.charging {
                let lx = bx + bw * 0.5;
                dc.DrawLine(v2!(lx + 1.0, by - 1.0), v2!(lx - 1.6, cy + 0.3), text_brush, 1.3, stroke);
                dc.DrawLine(v2!(lx - 1.6, cy + 0.3), v2!(lx + 1.6, cy - 0.3), text_brush, 1.3, stroke);
                dc.DrawLine(v2!(lx + 1.6, cy - 0.3), v2!(lx - 1.0, by + bh + 1.0), text_brush, 1.3, stroke);
            }

            // Percentage readout right of the battery shell.
            let label = format!("{pct}%");
            let text_rect = D2D_RECT_F {
                left: bx + bw + 4.5,
                top: rect.y,
                right: rect.right() - 5.0,
                bottom: rect.bottom(),
            };
            draw_text(dc, &label, text_fmt, &text_rect, text_brush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_volume(
        gfx: &GraphicsContext,
        rect: RectDip,
        label: &str,
        cached_speaker: Option<&ID2D1PathGeometry1>,
        audio: AudioSnapshot,
        text_fmt: &IDWriteTextFormat,
        icon_brush: &ID2D1SolidColorBrush,
        text_brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let dc = &gfx.d2d_context;
        let cy = rect.y + rect.height * 0.5;
        let ix = if label.is_empty() {
            rect.x + rect.width * 0.5 - 6.0
        } else {
            rect.x + 6.0
        };

        // Speaker cone trapezoid (cached geometry).
        unsafe {
            if let Some(geom) = cached_speaker {
                dc.FillGeometry(geom, icon_brush, None::<&ID2D1Brush>);
            }

            if !audio.available || audio.muted || audio.volume_scalar <= 0.005 {
                // Mute cross next to speaker.
                dc.DrawLine(
                    v2!(ix + 8.5, cy - 2.8),
                    v2!(ix + 13.5, cy + 2.2),
                    icon_brush,
                    1.35,
                    stroke,
                );
                dc.DrawLine(
                    v2!(ix + 13.5, cy - 2.8),
                    v2!(ix + 8.5, cy + 2.2),
                    icon_brush,
                    1.35,
                    stroke,
                );
            } else {
                // Proportional sound wave arcs (1 = low, 2 = mid, 3 = high).
                let waves = if audio.volume_scalar > 0.66 {
                    3
                } else if audio.volume_scalar > 0.30 {
                    2
                } else {
                    1
                };
                for idx in 0..waves {
                    let r = 2.8 + (idx as f32) * 2.3;
                    draw_arc(gfx, ix + 7.2, cy - r * 0.8, ix + 7.2, cy + r * 0.8, r, icon_brush, stroke, 1.2);
                }
            }

            if !label.is_empty() {
                let text_rect = D2D_RECT_F {
                    left: ix + 17.5,
                    top: rect.y,
                    right: rect.right() - 5.0,
                    bottom: rect.bottom(),
                };
                draw_text(dc, label, text_fmt, &text_rect, text_brush);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_arc(
        gfx: &GraphicsContext,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
        stroke_width: f32,
    ) {
        unsafe {
            if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(v2!(x0, y0), D2D1_FIGURE_BEGIN_HOLLOW);
                    let seg = D2D1_ARC_SEGMENT {
                        point: v2!(x1, y1),
                        size: D2D_SIZE_F {
                            width: radius,
                            height: radius,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    };
                    sink.AddArc(&seg);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    gfx.d2d_context.DrawGeometry(&geom, brush, stroke_width, stroke);
                }
            }
        }
    }

    /// Authentic macOS Wi-Fi glyph: smooth concentric curved arcs scaled by live signal quality.
    unsafe fn draw_wifi_icon(
        gfx: &GraphicsContext,
        rect: RectDip,
        network: &NetworkSnapshot,
        brush: &ID2D1SolidColorBrush,
        muted_brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let dc = &gfx.d2d_context;
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5 + 4.4;
        let bars = if !network.connected {
            0
        } else {
            match network.signal_percent.unwrap_or(100) {
                0..=25 => 1,
                26..=60 => 2,
                _ => 3,
            }
        };

        unsafe {
            let dot = D2D1_ELLIPSE {
                point: v2!(cx, cy),
                radiusX: 1.35,
                radiusY: 1.35,
            };
            dc.FillEllipse(&dot, if bars >= 1 { brush } else { muted_brush });

            // 3 concentric circular wave arcs (authentic ~96° fan sweep).
            let radii = [3.6f32, 6.5, 9.4];
            let angle = 0.78f32; // ~45 deg from vertical
            for (idx, r) in radii.iter().enumerate() {
                let x0 = cx - r * angle.sin();
                let y0 = cy - r * angle.cos();
                let x1 = cx + r * angle.sin();
                let y1 = cy - r * angle.cos();
                let arc_brush = if (idx as u8) < bars { brush } else { muted_brush };
                draw_arc(gfx, x0, y0, x1, y1, *r, arc_brush, stroke, 1.35);
            }

            if !network.connected {
                dc.DrawLine(
                    v2!(cx - 6.8, cy - 8.2),
                    v2!(cx + 6.8, cy + 1.8),
                    brush,
                    1.35,
                    stroke,
                );
            }
        }
    }

    unsafe fn draw_bluetooth_icon(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        rect: RectDip,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        unsafe {
            dc.DrawLine(v2!(cx, cy - 5.8), v2!(cx, cy + 5.8), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx, cy - 5.8), v2!(cx + 3.4, cy - 2.9), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx + 3.4, cy - 2.9), v2!(cx - 3.0, cy + 2.7), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx, cy + 5.8), v2!(cx + 3.4, cy + 2.9), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx + 3.4, cy + 2.9), v2!(cx - 3.0, cy - 2.7), brush, 1.25, stroke);
        }
    }

    /// Refined macOS-style notification bell dome silhouette.
    unsafe fn draw_bell_icon(
        gfx: &GraphicsContext,
        rect: RectDip,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let dc = &gfx.d2d_context;
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        unsafe {
            if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(v2!(cx - 4.8, cy + 2.7), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(v2!(cx - 3.9, cy - 2.1));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: v2!(cx + 3.9, cy - 2.1),
                        size: D2D_SIZE_F {
                            width: 3.9,
                            height: 3.9,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(v2!(cx + 4.8, cy + 2.7));
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    dc.DrawGeometry(&geom, brush, 1.25, stroke);
                }
            }
            // Top finial dot.
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2!(cx, cy - 6.3),
                    radiusX: 0.9,
                    radiusY: 0.9,
                },
                brush,
            );
            // Flared base brim.
            dc.DrawLine(v2!(cx - 5.9, cy + 2.9), v2!(cx + 5.9, cy + 2.9), brush, 1.35, stroke);
            // Clapper.
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2!(cx, cy + 5.1),
                    radiusX: 1.35,
                    radiusY: 1.35,
                },
                brush,
            );
        }
    }

    /// Classic macOS Control Center dual toggle-slider glyph.
    unsafe fn draw_control_center_icon(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        rect: RectDip,
        icon_brush: &ID2D1SolidColorBrush,
        surface_brush: &ID2D1SolidColorBrush,
    ) {
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        let pill_w = 13.0;
        let pill_h = 5.4;
        let left = cx - pill_w * 0.5;

        unsafe {
            // Top toggle pill (outline) with knob on right.
            let top_pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left,
                    top: cy - 6.0,
                    right: left + pill_w,
                    bottom: cy - 6.0 + pill_h,
                },
                radiusX: pill_h * 0.5,
                radiusY: pill_h * 0.5,
            };
            dc.DrawRoundedRectangle(&top_pill, icon_brush, 1.15, None::<&ID2D1StrokeStyle>);
            let top_knob = D2D1_ELLIPSE {
                point: v2!(left + pill_w - 2.9, cy - 6.0 + pill_h * 0.5),
                radiusX: 2.0,
                radiusY: 2.0,
            };
            dc.FillEllipse(&top_knob, icon_brush);

            // Bottom toggle pill (filled) with knob cutout on left.
            let bot_pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left,
                    top: cy + 0.6,
                    right: left + pill_w,
                    bottom: cy + 0.6 + pill_h,
                },
                radiusX: pill_h * 0.5,
                radiusY: pill_h * 0.5,
            };
            dc.FillRoundedRectangle(&bot_pill, icon_brush);
            let bot_knob = D2D1_ELLIPSE {
                point: v2!(left + 2.9, cy + 0.6 + pill_h * 0.5),
                radiusX: 1.9,
                radiusY: 1.9,
            };
            dc.FillEllipse(&bot_knob, surface_brush);
        }
    }
}

#[cfg(windows)]
pub use imp::MenuBarRenderer;
