//! Liquid Glass light/dark design tokens, typography metrics, and spacing scales.

use macora_config::{AppearanceConfig, ThemeMode};

/// Linear-range RGBA color (`0.0..=1.0`) suitable for Direct2D `D2D1_COLOR_F`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha, ..self }
    }
}

/// Resolved Liquid Glass surface and foreground palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPalette {
    pub is_dark: bool,
    pub dock_surface: Rgba,
    pub dock_border: Rgba,
    pub dock_highlight: Rgba,
    pub dock_shadow: Rgba,
    pub menubar_surface: Rgba,
    pub menubar_border: Rgba,
    pub popover_surface: Rgba,
    pub popover_border: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub icon_tint: Rgba,
    pub active_indicator: Rgba,
    pub hover_fill: Rgba,
    pub accent: Rgba,
    pub danger: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
}

/// Typography metrics in DIPs (device-independent pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypographyTokens {
    pub font_family: &'static str,
    pub menubar_size: f32,
    pub menubar_weight: u16,
    pub tooltip_size: f32,
    pub label_size: f32,
    pub caption_size: f32,
    pub heading_size: f32,
}

impl Default for TypographyTokens {
    fn default() -> Self {
        Self {
            font_family: "Segoe UI Variable Text",
            menubar_size: 12.5,
            menubar_weight: 500,
            tooltip_size: 12.0,
            label_size: 13.0,
            caption_size: 11.0,
            heading_size: 15.0,
        }
    }
}

/// Spacing and corner radius metrics in DIPs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpacingTokens {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub dock_corner_radius: f32,
    pub popover_corner_radius: f32,
    pub tooltip_corner_radius: f32,
    pub border_hairline: f32,
}

impl Default for SpacingTokens {
    fn default() -> Self {
        Self {
            xs: 4.0,
            sm: 8.0,
            md: 12.0,
            lg: 16.0,
            xl: 24.0,
            dock_corner_radius: 18.0,
            popover_corner_radius: 14.0,
            tooltip_corner_radius: 8.0,
            border_hairline: 1.0,
        }
    }
}

/// Complete resolved theme tokens for rendering Tier 1 shell chrome.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub palette: GlassPalette,
    pub typography: TypographyTokens,
    pub spacing: SpacingTokens,
    pub transparency_enabled: bool,
}

impl ThemeTokens {
    /// Resolve `ThemeTokens` from user appearance config and current Windows dark-mode flag.
    pub fn resolve(config: &AppearanceConfig, system_prefers_dark: bool, system_transparency: bool) -> Self {
        let is_dark = match config.theme {
            ThemeMode::Auto => system_prefers_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };
        let transparency_enabled = config.transparency_effects && system_transparency;
        let accent = parse_hex_color(&config.accent_color).unwrap_or(Rgba::from_u8(10, 132, 255, 255));
        let surface_alpha = if transparency_enabled {
            config.glass_tint_opacity.clamp(0.30, 0.98)
        } else {
            0.98
        };

        let mut palette = if is_dark {
            GlassPalette::dark(accent, surface_alpha)
        } else {
            GlassPalette::light(accent, surface_alpha)
        };
        if !config.glass_specular_rim {
            palette.dock_highlight = Rgba::new(0.0, 0.0, 0.0, 0.0);
        }
        let bmul = config.glass_border_strength.clamp(0.0, 2.0);
        palette.dock_border = palette.dock_border.with_alpha((palette.dock_border.a * bmul).clamp(0.0, 1.0));
        palette.popover_border = palette.popover_border.with_alpha((palette.popover_border.a * bmul).clamp(0.0, 1.0));
        palette.menubar_border = palette.menubar_border.with_alpha((palette.menubar_border.a * bmul).clamp(0.0, 1.0));

        let mut spacing = SpacingTokens::default();
        spacing.dock_corner_radius = config.corner_radius;

        Self {
            palette,
            typography: TypographyTokens::default(),
            spacing,
            transparency_enabled,
        }
    }
}

impl GlassPalette {
    pub fn dark(accent: Rgba, surface_alpha: f32) -> Self {
        Self {
            is_dark: true,
            dock_surface: Rgba::from_u8(28, 28, 34, 255).with_alpha(surface_alpha),
            dock_border: Rgba::from_u8(255, 255, 255, 46),
            dock_highlight: Rgba::from_u8(255, 255, 255, 28),
            dock_shadow: Rgba::from_u8(0, 0, 0, 110),
            menubar_surface: Rgba::from_u8(24, 24, 30, 255).with_alpha((surface_alpha + 0.08).min(0.98)),
            menubar_border: Rgba::from_u8(255, 255, 255, 26),
            popover_surface: Rgba::from_u8(32, 32, 38, 255).with_alpha((surface_alpha + 0.14).min(0.98)),
            popover_border: Rgba::from_u8(255, 255, 255, 42),
            text_primary: Rgba::from_u8(245, 245, 248, 255),
            text_secondary: Rgba::from_u8(186, 186, 196, 255),
            icon_tint: Rgba::from_u8(240, 240, 245, 255),
            active_indicator: Rgba::from_u8(245, 245, 248, 230),
            hover_fill: Rgba::from_u8(255, 255, 255, 30),
            accent,
            danger: Rgba::from_u8(255, 69, 58, 255),
            warning: Rgba::from_u8(255, 214, 10, 255),
            success: Rgba::from_u8(48, 209, 88, 255),
        }
    }

    pub fn light(accent: Rgba, surface_alpha: f32) -> Self {
        Self {
            is_dark: false,
            dock_surface: Rgba::from_u8(242, 244, 248, 255).with_alpha(surface_alpha),
            dock_border: Rgba::from_u8(255, 255, 255, 190),
            dock_highlight: Rgba::from_u8(255, 255, 255, 120),
            dock_shadow: Rgba::from_u8(0, 0, 0, 52),
            menubar_surface: Rgba::from_u8(246, 247, 250, 255).with_alpha((surface_alpha + 0.1).min(0.98)),
            menubar_border: Rgba::from_u8(0, 0, 0, 24),
            popover_surface: Rgba::from_u8(248, 249, 252, 255).with_alpha((surface_alpha + 0.16).min(0.98)),
            popover_border: Rgba::from_u8(0, 0, 0, 32),
            text_primary: Rgba::from_u8(22, 24, 28, 255),
            text_secondary: Rgba::from_u8(94, 98, 108, 255),
            icon_tint: Rgba::from_u8(28, 30, 34, 255),
            active_indicator: Rgba::from_u8(30, 32, 36, 220),
            hover_fill: Rgba::from_u8(0, 0, 0, 18),
            accent,
            danger: Rgba::from_u8(255, 59, 48, 255),
            warning: Rgba::from_u8(255, 149, 0, 255),
            success: Rgba::from_u8(52, 199, 89, 255),
        }
    }
}

/// Parse `#RRGGBB` or `#RRGGBBAA` hex color strings.
pub fn parse_hex_color(input: &str) -> Option<Rgba> {
    let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Rgba::from_u8(r, g, b, 255))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Rgba::from_u8(r, g, b, a))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        let rgb = parse_hex_color("#0A84FF").expect("valid 6-digit hex");
        assert!((rgb.r - 10.0 / 255.0).abs() < 1e-4);
        assert!((rgb.g - 132.0 / 255.0).abs() < 1e-4);
        assert!((rgb.b - 1.0).abs() < 1e-4);
        assert!((rgb.a - 1.0).abs() < 1e-4);

        let rgba = parse_hex_color("FF000080").expect("valid 8-digit hex");
        assert!((rgba.a - 128.0 / 255.0).abs() < 1e-4);

        assert!(parse_hex_color("#1234").is_none());
        assert!(parse_hex_color("#ZZZZZZ").is_none());
    }

    #[test]
    fn resolves_auto_and_transparency_modes() {
        let cfg = AppearanceConfig::default();
        let dark = ThemeTokens::resolve(&cfg, true, true);
        assert!(dark.palette.is_dark);
        assert!(dark.transparency_enabled);

        let opaque_light = ThemeTokens::resolve(&cfg, false, false);
        assert!(!opaque_light.palette.is_dark);
        assert!(!opaque_light.transparency_enabled);
        assert!(opaque_light.palette.dock_surface.a > 0.95);
    }
}
