//! Liquid Glass Direct2D + DirectWrite renderer for Control Center & Volume Popover.

#[cfg(windows)]
mod imp {
    use crate::layout::{
        ControlCenterHit, ControlCenterLayout, RectF, VolumePopoverHit, VolumePopoverLayout,
        slider_knob_center_x,
    };
    use macora_core::{
        AudioSnapshot, BluetoothSnapshot, BrightnessSnapshot, NetworkSnapshot, PowerSnapshot, Rgba,
        ThemeTokens,
    };
    use macora_windows::error::WinError;
    use macora_windows::graphics::{CompositionSurface, GraphicsContext, to_d2d_color};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D_SIZE_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
        D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
        D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
        D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
        ID2D1Brush, ID2D1DeviceContext, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextFormat,
    };
    use windows_core::Interface;

    macro_rules! v2 {
        ($x:expr, $y:expr) => {{
            let mut p = D2D1_ELLIPSE::default().point;
            p.x = $x;
            p.y = $y;
            p
        }};
    }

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
    fn to_rounded(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(r),
            radiusX: rad,
            radiusY: rad,
        }
    }

    struct PopoverBrushes {
        shadow: [ID2D1SolidColorBrush; 3],
        card_fill: ID2D1SolidColorBrush,
        card_border: ID2D1SolidColorBrush,
        card_hi: ID2D1SolidColorBrush,
        tile_fill: ID2D1SolidColorBrush,
        tile_hover: ID2D1SolidColorBrush,
        tile_border: ID2D1SolidColorBrush,
        circle_off: ID2D1SolidColorBrush,
        accent: ID2D1SolidColorBrush,
        white: ID2D1SolidColorBrush,
        text_primary: ID2D1SolidColorBrush,
        text_secondary: ID2D1SolidColorBrush,
        track_bg: ID2D1SolidColorBrush,
        track_fill: ID2D1SolidColorBrush,
        knob: ID2D1SolidColorBrush,
        knob_border: ID2D1SolidColorBrush,
        success: ID2D1SolidColorBrush,
        warning: ID2D1SolidColorBrush,
        danger: ID2D1SolidColorBrush,
    }

    pub struct PopoverRenderer {
        fmt_title: IDWriteTextFormat,
        fmt_body: IDWriteTextFormat,
        fmt_sub: IDWriteTextFormat,
        fmt_center: IDWriteTextFormat,
        fmt_right: IDWriteTextFormat,
        round_stroke: ID2D1StrokeStyle,
        brushes: Option<PopoverBrushes>,
        cached_theme: Option<ThemeTokens>,
        scratch_w: Vec<u16>,
    }

    impl PopoverRenderer {
        pub fn new(gfx: &GraphicsContext, theme: &ThemeTokens) -> Result<Self, WinError> {
            let fam = theme.typography.font_family;
            let fmt_title = gfx.create_text_format(fam, 12.5, 600)?;
            let fmt_body = gfx.create_text_format(fam, 12.0, 500)?;
            let fmt_sub = gfx.create_text_format(fam, 10.5, 400)?;
            let fmt_center = gfx.create_text_format(fam, 11.0, 500)?;
            let fmt_right = gfx.create_text_format(fam, 11.0, 500)?;

            unsafe {
                for f in [&fmt_title, &fmt_body, &fmt_sub, &fmt_center, &fmt_right] {
                    let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                }
                let _ = fmt_title.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = fmt_body.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = fmt_sub.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = fmt_center.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = fmt_right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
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

            let mut r = Self {
                fmt_title,
                fmt_body,
                fmt_sub,
                fmt_center,
                fmt_right,
                round_stroke,
                brushes: None,
                cached_theme: None,
                scratch_w: Vec::with_capacity(96),
            };
            r.ensure_brushes(gfx, theme)?;
            Ok(r)
        }

        fn ensure_brushes(
            &mut self,
            gfx: &GraphicsContext,
            theme: &ThemeTokens,
        ) -> Result<(), WinError> {
            if self.brushes.is_some() && self.cached_theme.as_ref() == Some(theme) {
                return Ok(());
            }
            let dc = &gfx.d2d_context;
            let mk = |c: Rgba| -> Result<ID2D1SolidColorBrush, WinError> {
                Ok(unsafe { dc.CreateSolidColorBrush(&to_d2d_color(c), None)? })
            };
            let p = &theme.palette;
            let is_dark = p.is_dark;
            let tile_fill = if is_dark {
                Rgba::from_u8(255, 255, 255, 18)
            } else {
                Rgba::from_u8(255, 255, 255, 148)
            };
            let tile_hover = if is_dark {
                Rgba::from_u8(255, 255, 255, 34)
            } else {
                Rgba::from_u8(255, 255, 255, 210)
            };
            let tile_border = if is_dark {
                Rgba::from_u8(255, 255, 255, 26)
            } else {
                Rgba::from_u8(0, 0, 0, 20)
            };
            let circle_off = if is_dark {
                Rgba::from_u8(255, 255, 255, 38)
            } else {
                Rgba::from_u8(0, 0, 0, 24)
            };
            let track_bg = if is_dark {
                Rgba::from_u8(255, 255, 255, 34)
            } else {
                Rgba::from_u8(0, 0, 0, 22)
            };
            let track_fill = if is_dark {
                Rgba::from_u8(245, 248, 255, 245)
            } else {
                p.accent
            };
            let card_fill = if is_dark {
                Rgba::from_u8(32, 34, 42, 232)
            } else {
                Rgba::from_u8(242, 245, 252, 238)
            };
            let card_hi = if is_dark {
                Rgba::from_u8(255, 255, 255, 52)
            } else {
                Rgba::from_u8(255, 255, 255, 210)
            };

            self.brushes = Some(PopoverBrushes {
                shadow: [
                    mk(Rgba::from_u8(0, 0, 0, if is_dark { 58 } else { 32 }))?,
                    mk(Rgba::from_u8(0, 0, 0, if is_dark { 36 } else { 20 }))?,
                    mk(Rgba::from_u8(0, 0, 0, if is_dark { 18 } else { 10 }))?,
                ],
                card_fill: mk(card_fill)?,
                card_border: mk(p.popover_border)?,
                card_hi: mk(card_hi)?,
                tile_fill: mk(tile_fill)?,
                tile_hover: mk(tile_hover)?,
                tile_border: mk(tile_border)?,
                circle_off: mk(circle_off)?,
                accent: mk(p.accent)?,
                white: mk(Rgba::from_u8(255, 255, 255, 250))?,
                text_primary: mk(p.text_primary)?,
                text_secondary: mk(p.text_secondary)?,
                track_bg: mk(track_bg)?,
                track_fill: mk(track_fill)?,
                knob: mk(Rgba::from_u8(255, 255, 255, 255))?,
                knob_border: mk(Rgba::from_u8(0, 0, 0, 42))?,
                success: mk(p.success)?,
                warning: mk(p.warning)?,
                danger: mk(p.danger)?,
            });
            self.cached_theme = Some(*theme);
            Ok(())
        }

        #[allow(clippy::too_many_arguments)]
        pub fn render_control_center(
            &mut self,
            gfx: &GraphicsContext,
            surface: &CompositionSurface,
            dpi: u32,
            theme: &ThemeTokens,
            layout: &ControlCenterLayout,
            hovered: Option<ControlCenterHit>,
            network: &NetworkSnapshot,
            bluetooth: BluetoothSnapshot,
            power: PowerSnapshot,
            audio: AudioSnapshot,
            brightness: BrightnessSnapshot,
            reduced_motion: bool,
        ) -> Result<(), WinError> {
            self.ensure_brushes(gfx, theme)?;
            let Some(b) = self.brushes.as_ref() else {
                return Ok(());
            };
            let dc = &gfx.d2d_context;

            surface.begin_draw(gfx, dpi)?;
            unsafe {
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
                dc.Clear(Some(&clear));

                // Soft glass shadow + main rounded card.
                draw_card_shell(dc, layout.card, 18.0, b);

                // Connectivity tile (Wi-Fi + Bluetooth).
                draw_tile_bg(dc, layout.connectivity_tile, 14.0, false, b);
                if hovered == Some(ControlCenterHit::WifiRow) {
                    dc.FillRoundedRectangle(&to_rounded(layout.wifi_row, 10.0), &b.tile_hover);
                }
                if hovered == Some(ControlCenterHit::BluetoothRow) {
                    dc.FillRoundedRectangle(&to_rounded(layout.bluetooth_row, 10.0), &b.tile_hover);
                }

                // Wi-Fi row.
                let w_cx = layout.wifi_row.x + 20.0;
                let w_cy = layout.wifi_row.center_y();
                let w_badge = if network.connected { &b.accent } else { &b.circle_off };
                dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(w_cx, w_cy), radiusX: 14.0, radiusY: 14.0 }, w_badge);
                draw_wifi_glyph(
                    gfx,
                    w_cx,
                    w_cy + 3.8,
                    network.connected,
                    if network.connected { &b.white } else { &b.text_primary },
                    &self.round_stroke,
                );
                let wifi_sub = if !network.adapter_present {
                    "No adapter".to_string()
                } else if network.connected {
                    match (network.ssid.as_deref(), network.signal_percent) {
                        (Some(s), Some(p)) => format!("{s} · {p}%"),
                        (Some(s), None) => s.to_string(),
                        (None, Some(p)) => format!("Connected · {p}%"),
                        (None, None) => "Connected".to_string(),
                    }
                } else {
                    "Not connected".to_string()
                };
                draw_text(dc, "Wi-Fi", &self.fmt_title, RectF::new(layout.wifi_row.x + 41.0, layout.wifi_row.y + 8.0, layout.wifi_row.width - 45.0, 18.0), &b.text_primary, &mut self.scratch_w);
                draw_text(dc, &wifi_sub, &self.fmt_sub, RectF::new(layout.wifi_row.x + 41.0, layout.wifi_row.y + 24.0, layout.wifi_row.width - 45.0, 18.0), &b.text_secondary, &mut self.scratch_w);

                // Bluetooth row.
                let bt_cx = layout.bluetooth_row.x + 20.0;
                let bt_cy = layout.bluetooth_row.center_y();
                let bt_on = bluetooth.radio_present && bluetooth.enabled;
                let bt_badge = if bluetooth.connected_devices > 0 || bt_on {
                    &b.accent
                } else {
                    &b.circle_off
                };
                dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(bt_cx, bt_cy), radiusX: 14.0, radiusY: 14.0 }, bt_badge);
                draw_bt_glyph(
                    dc,
                    bt_cx,
                    bt_cy,
                    if bt_on { &b.white } else { &b.text_primary },
                    &self.round_stroke,
                );
                let bt_sub = if !bluetooth.radio_present {
                    "Unavailable".to_string()
                } else if bluetooth.connected_devices > 0 {
                    format!("{} connected", bluetooth.connected_devices)
                } else if bluetooth.enabled {
                    "On".to_string()
                } else {
                    "Off".to_string()
                };
                draw_text(dc, "Bluetooth", &self.fmt_title, RectF::new(layout.bluetooth_row.x + 41.0, layout.bluetooth_row.y + 8.0, layout.bluetooth_row.width - 45.0, 18.0), &b.text_primary, &mut self.scratch_w);
                draw_text(dc, &bt_sub, &self.fmt_sub, RectF::new(layout.bluetooth_row.x + 41.0, layout.bluetooth_row.y + 24.0, layout.bluetooth_row.width - 45.0, 18.0), &b.text_secondary, &mut self.scratch_w);

                // Appearance toggle tile.
                draw_tile_bg(dc, layout.theme_tile, 14.0, hovered == Some(ControlCenterHit::ThemeTile), b);
                let t_cx = layout.theme_tile.x + 23.0;
                let t_cy = layout.theme_tile.center_y();
                dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(t_cx, t_cy), radiusX: 13.5, radiusY: 13.5 }, if theme.palette.is_dark { &b.accent } else { &b.circle_off });
                if theme.palette.is_dark {
                    draw_moon_glyph(dc, t_cx, t_cy, &b.white, &b.accent);
                } else {
                    draw_sun_glyph(dc, t_cx, t_cy, 4.2, &b.text_primary, &self.round_stroke);
                }
                draw_text(dc, "Appearance", &self.fmt_title, RectF::new(layout.theme_tile.x + 43.0, layout.theme_tile.y + 11.0, layout.theme_tile.width - 50.0, 18.0), &b.text_primary, &mut self.scratch_w);
                draw_text(dc, if theme.palette.is_dark { "Dark Mode" } else { "Light Mode" }, &self.fmt_sub, RectF::new(layout.theme_tile.x + 43.0, layout.theme_tile.y + 28.0, layout.theme_tile.width - 50.0, 18.0), &b.text_secondary, &mut self.scratch_w);

                // Battery tile.
                draw_tile_bg(dc, layout.battery_tile, 14.0, hovered == Some(ControlCenterHit::BatteryTile), b);
                let bat_cx = layout.battery_tile.x + 23.0;
                let bat_cy = layout.battery_tile.center_y();
                let bat_fill_brush = if power.charging {
                    &b.success
                } else if power.battery_percent.unwrap_or(100) <= 15 {
                    &b.danger
                } else if power.battery_saver {
                    &b.warning
                } else {
                    &b.circle_off
                };
                dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(bat_cx, bat_cy), radiusX: 13.5, radiusY: 13.5 }, bat_fill_brush);
                draw_battery_mini(dc, bat_cx, bat_cy, power, if power.charging { &b.white } else { &b.text_primary });
                let bat_title = power
                    .battery_percent
                    .map(|p| format!("Battery · {p}%"))
                    .unwrap_or_else(|| "AC Power".to_string());
                let bat_sub = if power.charging {
                    "Charging"
                } else if power.battery_saver {
                    "Battery Saver"
                } else if power.on_ac {
                    "Plugged in"
                } else {
                    "On battery"
                };
                draw_text(dc, &bat_title, &self.fmt_title, RectF::new(layout.battery_tile.x + 43.0, layout.battery_tile.y + 11.0, layout.battery_tile.width - 50.0, 18.0), &b.text_primary, &mut self.scratch_w);
                draw_text(dc, bat_sub, &self.fmt_sub, RectF::new(layout.battery_tile.x + 43.0, layout.battery_tile.y + 28.0, layout.battery_tile.width - 50.0, 18.0), &b.text_secondary, &mut self.scratch_w);

                // Display Brightness slider card.
                draw_tile_bg(dc, layout.brightness_card, 14.0, hovered == Some(ControlCenterHit::BrightnessSettingsBtn), b);
                draw_text(dc, "Display", &self.fmt_title, RectF::new(layout.brightness_card.x + 12.0, layout.brightness_card.y + 7.0, 120.0, 18.0), &b.text_primary, &mut self.scratch_w);
                if brightness.available {
                    let pct_s = format!("{}%", brightness.level_percent);
                    draw_text(dc, &pct_s, &self.fmt_right, RectF::new(layout.brightness_card.right() - 62.0, layout.brightness_card.y + 7.0, 50.0, 18.0), &b.text_secondary, &mut self.scratch_w);
                    draw_pill_slider(dc, layout.brightness_track, brightness.level_percent as f32 / 100.0, b);
                    draw_sun_glyph(
                        dc,
                        layout.brightness_track.x + 11.0,
                        layout.brightness_track.center_y(),
                        3.6,
                        if theme.palette.is_dark { &b.card_fill } else { &b.white },
                        &self.round_stroke,
                    );
                } else {
                    draw_text(dc, "Managed by Windows — Open Display Settings", &self.fmt_sub, RectF::new(layout.brightness_card.x + 12.0, layout.brightness_card.y + 30.0, layout.brightness_card.width - 24.0, 22.0), &b.text_secondary, &mut self.scratch_w);
                }

                // Sound / Volume slider card.
                draw_tile_bg(dc, layout.volume_card, 14.0, false, b);
                draw_text(dc, "Sound", &self.fmt_title, RectF::new(layout.volume_card.x + 12.0, layout.volume_card.y + 7.0, 120.0, 18.0), &b.text_primary, &mut self.scratch_w);
                let vol_pct = (audio.volume_scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
                let vol_txt = if !audio.available {
                    "No device".to_string()
                } else if audio.muted {
                    "Muted".to_string()
                } else {
                    format!("{vol_pct}%")
                };
                draw_text(dc, &vol_txt, &self.fmt_right, RectF::new(layout.volume_card.right() - 74.0, layout.volume_card.y + 7.0, 62.0, 18.0), &b.text_secondary, &mut self.scratch_w);
                if hovered == Some(ControlCenterHit::VolumeMuteBtn) {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(layout.volume_mute_btn.center_x(), layout.volume_mute_btn.center_y()), radiusX: 13.0, radiusY: 13.0 }, &b.tile_hover);
                }
                draw_speaker_glyph(gfx, layout.volume_mute_btn.center_x() - 4.0, layout.volume_mute_btn.center_y(), audio, &b.text_primary, &self.round_stroke);
                let effective_vol = if audio.muted { 0.0 } else { audio.volume_scalar };
                draw_pill_slider(dc, layout.volume_track, effective_vol, b);

                // Bottom quick action pills.
                let motion_active = reduced_motion;
                draw_action_pill(
                    dc,
                    layout.motion_btn,
                    if motion_active { "Reduced" } else { "Smooth" },
                    hovered == Some(ControlCenterHit::MotionBtn),
                    motion_active,
                    &self.fmt_center,
                    b,
                );
                draw_action_pill(
                    dc,
                    layout.lock_btn,
                    "Lock",
                    hovered == Some(ControlCenterHit::LockBtn),
                    false,
                    &self.fmt_center,
                    b,
                );
                draw_action_pill(
                    dc,
                    layout.settings_btn,
                    "Settings",
                    hovered == Some(ControlCenterHit::SettingsBtn),
                    false,
                    &self.fmt_center,
                    b,
                );
            }

            surface.end_draw_and_present(gfx)
        }

        #[allow(clippy::too_many_arguments)]
        pub fn render_volume_popover(
            &mut self,
            gfx: &GraphicsContext,
            surface: &CompositionSurface,
            dpi: u32,
            theme: &ThemeTokens,
            layout: &VolumePopoverLayout,
            hovered: Option<VolumePopoverHit>,
            audio: AudioSnapshot,
        ) -> Result<(), WinError> {
            self.ensure_brushes(gfx, theme)?;
            let Some(b) = self.brushes.as_ref() else {
                return Ok(());
            };
            let dc = &gfx.d2d_context;

            surface.begin_draw(gfx, dpi)?;
            unsafe {
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                let clear = to_d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0));
                dc.Clear(Some(&clear));

                draw_card_shell(dc, layout.card, 16.0, b);
                draw_text(dc, "Sound", &self.fmt_title, RectF::new(layout.card.x + 14.0, layout.card.y + 10.0, 120.0, 18.0), &b.text_primary, &mut self.scratch_w);
                let pct = (audio.volume_scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
                let txt = if !audio.available {
                    "No device".to_string()
                } else if audio.muted {
                    "Muted".to_string()
                } else {
                    format!("{pct}%")
                };
                draw_text(dc, &txt, &self.fmt_right, RectF::new(layout.card.right() - 78.0, layout.card.y + 10.0, 64.0, 18.0), &b.text_secondary, &mut self.scratch_w);

                if hovered == Some(VolumePopoverHit::MuteBtn) {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(layout.mute_btn.center_x(), layout.mute_btn.center_y()), radiusX: 13.0, radiusY: 13.0 }, &b.tile_hover);
                }
                draw_speaker_glyph(gfx, layout.mute_btn.center_x() - 4.0, layout.mute_btn.center_y(), audio, &b.text_primary, &self.round_stroke);
                draw_pill_slider(dc, layout.slider_track, if audio.muted { 0.0 } else { audio.volume_scalar }, b);

                if hovered == Some(VolumePopoverHit::SettingsLink) {
                    dc.FillRoundedRectangle(&to_rounded(layout.settings_link, 6.0), &b.tile_hover);
                }
                draw_text(dc, "Sound Settings…", &self.fmt_body, RectF::new(layout.settings_link.x + 6.0, layout.settings_link.y, layout.settings_link.width - 12.0, layout.settings_link.height), &b.text_primary, &mut self.scratch_w);
            }

            surface.end_draw_and_present(gfx)
        }
    }

    unsafe fn draw_card_shell(
        dc: &ID2D1DeviceContext,
        card: RectF,
        radius: f32,
        b: &PopoverBrushes,
    ) {
        unsafe {
            for (idx, (spread, dy)) in [(2.0f32, 2.0f32), (4.5, 4.0), (8.0, 6.0)].iter().enumerate() {
                let r = RectF::new(
                    card.x - spread,
                    card.y - spread * 0.4 + dy,
                    card.width + spread * 2.0,
                    card.height + spread * 1.4,
                );
                dc.FillRoundedRectangle(&to_rounded(r, radius + spread * 0.5), &b.shadow[idx]);
            }
            dc.FillRoundedRectangle(&to_rounded(card, radius), &b.card_fill);
            dc.DrawLine(
                v2!(card.x + radius, card.y + 1.0),
                v2!(card.right() - radius, card.y + 1.0),
                &b.card_hi,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );
            dc.DrawRoundedRectangle(
                &to_rounded(card.inflate(-0.5, -0.5), radius),
                &b.card_border,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );
        }
    }

    unsafe fn draw_tile_bg(
        dc: &ID2D1DeviceContext,
        rect: RectF,
        radius: f32,
        hovered: bool,
        b: &PopoverBrushes,
    ) {
        unsafe {
            dc.FillRoundedRectangle(
                &to_rounded(rect, radius),
                if hovered { &b.tile_hover } else { &b.tile_fill },
            );
            dc.DrawRoundedRectangle(
                &to_rounded(rect.inflate(-0.5, -0.5), radius),
                &b.tile_border,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );
        }
    }

    unsafe fn draw_pill_slider(
        dc: &ID2D1DeviceContext,
        track: RectF,
        value: f32,
        b: &PopoverBrushes,
    ) {
        let r = track.height * 0.5;
        let knob_cx = slider_knob_center_x(track, value);
        let fill_w = (knob_cx + r - track.x).clamp(track.height, track.width);
        let fill_rect = RectF::new(track.x, track.y, fill_w, track.height);
        unsafe {
            dc.FillRoundedRectangle(&to_rounded(track, r), &b.track_bg);
            dc.DrawRoundedRectangle(&to_rounded(track.inflate(-0.5, -0.5), r), &b.tile_border, 1.0, None::<&ID2D1StrokeStyle>);
            if value > 0.005 {
                dc.FillRoundedRectangle(&to_rounded(fill_rect, r), &b.track_fill);
            }
            let knob_e = D2D1_ELLIPSE {
                point: v2!(knob_cx, track.center_y()),
                radiusX: r - 1.5,
                radiusY: r - 1.5,
            };
            dc.FillEllipse(&knob_e, &b.knob);
            dc.DrawEllipse(&knob_e, &b.knob_border, 0.9, None::<&ID2D1StrokeStyle>);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_action_pill(
        dc: &ID2D1DeviceContext,
        rect: RectF,
        label: &str,
        hovered: bool,
        active: bool,
        fmt: &IDWriteTextFormat,
        b: &PopoverBrushes,
    ) {
        unsafe {
            let fill = if active {
                &b.accent
            } else if hovered {
                &b.tile_hover
            } else {
                &b.tile_fill
            };
            dc.FillRoundedRectangle(&to_rounded(rect, 11.0), fill);
            dc.DrawRoundedRectangle(&to_rounded(rect.inflate(-0.5, -0.5), 11.0), &b.tile_border, 1.0, None::<&ID2D1StrokeStyle>);
            let mut scratch = Vec::with_capacity(label.len());
            draw_text(
                dc,
                label,
                fmt,
                rect,
                if active { &b.white } else { &b.text_primary },
                &mut scratch,
            );
        }
    }

    unsafe fn draw_text(
        dc: &ID2D1DeviceContext,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: RectF,
        brush: &ID2D1SolidColorBrush,
        scratch: &mut Vec<u16>,
    ) {
        if text.is_empty() {
            return;
        }
        scratch.clear();
        scratch.extend(text.encode_utf16());
        let r = to_d2d_rect(rect);
        unsafe {
            dc.DrawText(
                scratch,
                fmt,
                &r,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    unsafe fn draw_wifi_glyph(
        gfx: &GraphicsContext,
        cx: f32,
        cy: f32,
        connected: bool,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let dc = &gfx.d2d_context;
        unsafe {
            dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(cx, cy), radiusX: 1.2, radiusY: 1.2 }, brush);
            let angle = 0.78f32;
            for r in [3.2f32, 5.8, 8.3] {
                if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                    if let Ok(sink) = geom.Open() {
                        sink.BeginFigure(v2!(cx - r * angle.sin(), cy - r * angle.cos()), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: v2!(cx + r * angle.sin(), cy - r * angle.cos()),
                            size: D2D_SIZE_F { width: r, height: r },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        dc.DrawGeometry(&geom, brush, 1.25, stroke);
                    }
                }
            }
            if !connected {
                dc.DrawLine(v2!(cx - 6.0, cy - 7.5), v2!(cx + 6.0, cy + 1.5), brush, 1.3, stroke);
            }
        }
    }

    unsafe fn draw_bt_glyph(
        dc: &ID2D1DeviceContext,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        unsafe {
            dc.DrawLine(v2!(cx, cy - 5.2), v2!(cx, cy + 5.2), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx, cy - 5.2), v2!(cx + 3.1, cy - 2.5), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx + 3.1, cy - 2.5), v2!(cx - 2.8, cy + 2.4), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx, cy + 5.2), v2!(cx + 3.1, cy + 2.5), brush, 1.25, stroke);
            dc.DrawLine(v2!(cx + 3.1, cy + 2.5), v2!(cx - 2.8, cy - 2.4), brush, 1.25, stroke);
        }
    }

    unsafe fn draw_moon_glyph(
        dc: &ID2D1DeviceContext,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
        cutout: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(cx, cy), radiusX: 5.5, radiusY: 5.5 }, brush);
            dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(cx + 2.6, cy - 2.0), radiusX: 4.5, radiusY: 4.5 }, cutout);
        }
    }

    unsafe fn draw_sun_glyph(
        dc: &ID2D1DeviceContext,
        cx: f32,
        cy: f32,
        r: f32,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        unsafe {
            dc.FillEllipse(&D2D1_ELLIPSE { point: v2!(cx, cy), radiusX: r * 0.65, radiusY: r * 0.65 }, brush);
            for k in 0..8 {
                let a = (k as f32) * core::f32::consts::FRAC_PI_4;
                dc.DrawLine(
                    v2!(cx + a.cos() * (r * 0.95), cy + a.sin() * (r * 0.95)),
                    v2!(cx + a.cos() * (r * 1.45), cy + a.sin() * (r * 1.45)),
                    brush,
                    1.15,
                    stroke,
                );
            }
        }
    }

    unsafe fn draw_battery_mini(
        dc: &ID2D1DeviceContext,
        cx: f32,
        cy: f32,
        power: PowerSnapshot,
        brush: &ID2D1SolidColorBrush,
    ) {
        let bw = 13.0;
        let bh = 7.5;
        let left = cx - bw * 0.5 - 0.6;
        let top = cy - bh * 0.5;
        unsafe {
            dc.DrawRoundedRectangle(&to_rounded(RectF::new(left, top, bw, bh), 1.8), brush, 1.1, None::<&ID2D1StrokeStyle>);
            dc.FillRectangle(&to_d2d_rect(RectF::new(left + bw + 0.8, cy - 1.5, 1.3, 3.0)), brush);
            let frac = power.battery_percent.unwrap_or(100).min(100) as f32 / 100.0;
            let fw = ((bw - 3.0) * frac).max(1.2);
            dc.FillRoundedRectangle(&to_rounded(RectF::new(left + 1.5, top + 1.5, fw, bh - 3.0), 0.9), brush);
        }
    }

    unsafe fn draw_speaker_glyph(
        gfx: &GraphicsContext,
        ix: f32,
        cy: f32,
        audio: AudioSnapshot,
        brush: &ID2D1SolidColorBrush,
        stroke: &ID2D1StrokeStyle,
    ) {
        let dc = &gfx.d2d_context;
        unsafe {
            if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(v2!(ix, cy - 2.3), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(v2!(ix + 2.6, cy - 2.3));
                    sink.AddLine(v2!(ix + 5.6, cy - 4.8));
                    sink.AddLine(v2!(ix + 5.6, cy + 4.8));
                    sink.AddLine(v2!(ix + 2.6, cy + 2.3));
                    sink.AddLine(v2!(ix, cy + 2.3));
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    dc.FillGeometry(&geom, brush, None::<&ID2D1Brush>);
                }
            }
            if !audio.available || audio.muted || audio.volume_scalar <= 0.005 {
                dc.DrawLine(v2!(ix + 7.8, cy - 2.6), v2!(ix + 12.2, cy + 2.0), brush, 1.3, stroke);
                dc.DrawLine(v2!(ix + 12.2, cy - 2.6), v2!(ix + 7.8, cy + 2.0), brush, 1.3, stroke);
            } else {
                let waves = if audio.volume_scalar > 0.66 {
                    3
                } else if audio.volume_scalar > 0.30 {
                    2
                } else {
                    1
                };
                for idx in 0..waves {
                    let r = 2.6 + idx as f32 * 2.1;
                    if let Ok(geom) = gfx.d2d_factory.CreatePathGeometry() {
                        if let Ok(sink) = geom.Open() {
                            sink.BeginFigure(v2!(ix + 6.8, cy - r * 0.78), D2D1_FIGURE_BEGIN_HOLLOW);
                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                point: v2!(ix + 6.8, cy + r * 0.78),
                                size: D2D_SIZE_F { width: r, height: r },
                                rotationAngle: 0.0,
                                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                arcSize: D2D1_ARC_SIZE_SMALL,
                            });
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            let _ = sink.Close();
                            dc.DrawGeometry(&geom, brush, 1.15, stroke);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::PopoverRenderer;
