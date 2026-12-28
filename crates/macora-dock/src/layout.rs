//! Pure DIP geometry, magnification wave layout, hit-testing, click-through region,
//! and auto-hide offset calculations for the Floating Dock.

use crate::model::DockItem;
use macora_config::{DockConfig, DockPosition};
use macora_core::{DisplayMetrics, EffectiveMotionPolicy, dock_magnification_factor, ease_in_out_cubic};
use macora_windows::dpi::{dip_to_px, px_to_dip};

/// Axis-aligned rectangle in DIPs (`x`, `y`, `width`, `height`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub fn center_x(self) -> f32 {
        self.x + self.width * 0.5
    }

    #[inline]
    pub fn center_y(self) -> f32 {
        self.y + self.height * 0.5
    }

    #[inline]
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    #[inline]
    pub fn inflate(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x - dx,
            y: self.y - dy,
            width: self.width + dx * 2.0,
            height: self.height + dy * 2.0,
        }
    }

    #[inline]
    pub fn translate(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Self {
            x: x1,
            y: y1,
            width: (x2 - x1).max(0.0),
            height: (y2 - y1).max(0.0),
        }
    }
}

/// Physical pixel bounds for the Dock overlay HWND.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPlacement {
    pub x_px: i32,
    pub y_px: i32,
    pub width_px: i32,
    pub height_px: i32,
    pub width_dip: f32,
    pub height_dip: f32,
}

/// Per-item resolved layout in local overlay DIPs (after auto-hide translation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockItemLayout {
    pub index: usize,
    pub base_center_main: f32,
    pub scale: f32,
    pub icon_rect: RectF,
    pub hit_rect: RectF,
    pub indicator_center: Option<(f32, f32)>,
    pub divider_line: Option<((f32, f32), (f32, f32))>,
}

/// Complete resolved frame geometry in local overlay DIPs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DockLayout {
    pub position: DockPosition,
    pub window_width_dip: f32,
    pub window_height_dip: f32,
    /// Unshifted Liquid Glass pill rectangle.
    pub base_pill_rect: RectF,
    /// Liquid Glass pill rectangle shifted by auto-hide offset.
    pub pill_rect: RectF,
    pub slide_dx: f32,
    pub slide_dy: f32,
    pub items: Vec<DockItemLayout>,
    /// Union of visible pill + magnified icons for hit-testing.
    pub interactive_bounds: RectF,
    /// Thin screen-edge hover strip used when auto-hidden.
    pub edge_trigger_rect: RectF,
    /// Optional divider geometry width/gap constant used.
    pub corner_radius: f32,
}

/// Quantized physical pixel rounded rect for `SetWindowRgn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionRectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub radius_px: i32,
}

/// Complete region descriptor so we only invoke `SetWindowRgn` when bounds actually change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockRegionSpec {
    pub rects: Vec<RegionRectPx>,
}

pub const DIVIDER_GAP_DIP: f32 = 13.0;
pub const INDICATOR_ZONE_DIP: f32 = 8.0;
pub const SHADOW_PAD_DIP: f32 = 14.0;
pub const TOOLTIP_HEADROOM_DIP: f32 = 34.0;
pub const EDGE_TRIGGER_THICKNESS_DIP: f32 = 6.0;
pub const HORIZONTAL_WAVE_PAD_FACTOR: f32 = 1.65;

/// Compute a safe maximum number of unpinned running apps so the dock never overflows the monitor.
pub fn compute_max_unpinned(
    config: &DockConfig,
    display: &DisplayMetrics,
    pinned_count: usize,
) -> usize {
    let available_main_dip = match config.position {
        DockPosition::Bottom => px_to_dip(display.work_width_px, display.dpi),
        DockPosition::Left | DockPosition::Right => px_to_dip(display.work_height_px, display.dpi),
    };
    let slot_dip = config.icon_size + config.item_spacing;
    // Reserve margins, Trash slot, dividers, pill padding, and ~1.5 icons of wave expansion room.
    let fixed_overhead = 96.0 + config.padding * 2.0 + DIVIDER_GAP_DIP * 2.0 + slot_dip * 2.5;
    let remaining = (available_main_dip - fixed_overhead).max(0.0);
    let total_cap = (remaining / slot_dip.max(1.0)).floor() as usize;
    total_cap.saturating_sub(pinned_count).clamp(0, 12)
}

/// Compute total base (unmagnified) main-axis span of the dock pill contents.
pub fn base_pill_main_span(
    config: &DockConfig,
    item_count: usize,
    divider_count: usize,
) -> f32 {
    let icons = item_count as f32 * config.icon_size;
    let gaps = item_count.saturating_sub(1) as f32 * config.item_spacing;
    let dividers = divider_count as f32 * DIVIDER_GAP_DIP;
    config.padding * 2.0 + icons + gaps + dividers
}

/// Compute base (unmagnified) cross-axis thickness of the dock pill.
pub fn base_pill_cross_span(config: &DockConfig) -> f32 {
    config.padding * 2.0 + config.icon_size + INDICATOR_ZONE_DIP
}

/// Compute fixed physical-pixel overlay window bounds large enough for full magnification +
/// tooltips + soft drop shadows without resizing the HWND on every hover frame.
pub fn compute_window_placement(
    config: &DockConfig,
    display: &DisplayMetrics,
    motion: &EffectiveMotionPolicy,
    items: &[DockItem],
) -> WindowPlacement {
    let divider_count = items.iter().filter(|i| i.show_divider_before).count();
    let max_scale = motion.effective_max_magnification(config.max_magnification);
    let max_icon = config.icon_size * max_scale;
    let extra_growth = (max_icon - config.icon_size).max(0.0);

    let base_main = base_pill_main_span(config, items.len(), divider_count);
    let base_cross = base_pill_cross_span(config);

    // Extra main-axis room for magnified neighbors expanding outward.
    let wave_expansion = if config.magnification_enabled && max_scale > 1.0 {
        extra_growth * HORIZONTAL_WAVE_PAD_FACTOR * 2.0 + 48.0
    } else {
        48.0
    };

    let work_w_dip = px_to_dip(display.work_width_px, display.dpi).max(200.0);
    let work_h_dip = px_to_dip(display.work_height_px, display.dpi).max(200.0);

    let main_dip = (base_main + wave_expansion + SHADOW_PAD_DIP * 2.0)
        .min(match config.position {
            DockPosition::Bottom => work_w_dip,
            DockPosition::Left | DockPosition::Right => work_h_dip,
        });
    let cross_dip = (config.bottom_margin
        + base_cross
        + extra_growth
        + TOOLTIP_HEADROOM_DIP
        + SHADOW_PAD_DIP)
        .min(match config.position {
            DockPosition::Bottom => work_h_dip,
            DockPosition::Left | DockPosition::Right => work_w_dip,
        });

    let (width_dip, height_dip) = match config.position {
        DockPosition::Bottom => (main_dip, cross_dip),
        DockPosition::Left | DockPosition::Right => (cross_dip, main_dip),
    };

    let width_px = dip_to_px(width_dip, display.dpi).max(1);
    let height_px = dip_to_px(height_dip, display.dpi).max(1);

    // Position flush with the work-area edge (so Dock sits cleanly above the Windows taskbar).
    let (x_px, y_px) = match config.position {
        DockPosition::Bottom => (
            display.work_x + (display.work_width_px - width_px) / 2,
            display.work_y + display.work_height_px - height_px,
        ),
        DockPosition::Left => (
            display.work_x,
            display.work_y + (display.work_height_px - height_px) / 2,
        ),
        DockPosition::Right => (
            display.work_x + display.work_width_px - width_px,
            display.work_y + (display.work_height_px - height_px) / 2,
        ),
    };

    WindowPlacement {
        x_px,
        y_px,
        width_px,
        height_px,
        width_dip,
        height_dip,
    }
}

/// Compute unmagnified item center positions along the main axis of the centered overlay.
pub fn compute_base_centers(
    config: &DockConfig,
    items: &[DockItem],
    window_main_dip: f32,
) -> Vec<f32> {
    let divider_count = items.iter().filter(|i| i.show_divider_before).count();
    let total_span = base_pill_main_span(config, items.len(), divider_count);
    let mut cursor = (window_main_dip - total_span) * 0.5 + config.padding;
    let mut centers = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        if item.show_divider_before {
            cursor += DIVIDER_GAP_DIP;
        }
        centers.push(cursor + config.icon_size * 0.5);
        cursor += config.icon_size;
        if idx + 1 < items.len() {
            cursor += config.item_spacing;
        }
    }
    centers
}

/// Compute desired target magnification scales for every item given cursor position along main axis.
pub fn compute_target_scales(
    base_centers: &[f32],
    cursor_main_dip: Option<f32>,
    config: &DockConfig,
    motion: &EffectiveMotionPolicy,
) -> Vec<f32> {
    let max_scale = motion.effective_max_magnification(config.max_magnification);
    if !config.magnification_enabled || max_scale <= 1.0 {
        return vec![1.0; base_centers.len()];
    }
    let Some(cursor) = cursor_main_dip else {
        return vec![1.0; base_centers.len()];
    };
    base_centers
        .iter()
        .map(|&center| dock_magnification_factor(cursor - center, config.magnification_radius, max_scale))
        .collect()
}

/// Compute slide offset `(dx, dy)` for auto-hide / fullscreen tuck.
/// `hide_progress == 0.0` is fully shown; `1.0` is completely tucked away into the screen edge.
pub fn compute_slide_offset(
    position: DockPosition,
    base_pill_rect: RectF,
    config: &DockConfig,
    hide_progress: f32,
) -> (f32, f32) {
    let eased = ease_in_out_cubic(hide_progress);
    let travel = match position {
        DockPosition::Bottom => base_pill_rect.height + config.bottom_margin + SHADOW_PAD_DIP + 2.0,
        DockPosition::Left | DockPosition::Right => {
            base_pill_rect.width + config.bottom_margin + SHADOW_PAD_DIP + 2.0
        }
    };
    match position {
        DockPosition::Bottom => (0.0, travel * eased),
        DockPosition::Left => (-travel * eased, 0.0),
        DockPosition::Right => (travel * eased, 0.0),
    }
}

/// Resolve the full Dock layout for the current animation frame.
pub fn compute_layout(
    config: &DockConfig,
    items: &[DockItem],
    scales: &[f32],
    window_width_dip: f32,
    window_height_dip: f32,
    corner_radius: f32,
    hide_progress: f32,
) -> DockLayout {
    let pos = config.position;
    let window_main = match pos {
        DockPosition::Bottom => window_width_dip,
        DockPosition::Left | DockPosition::Right => window_height_dip,
    };
    let base_centers = compute_base_centers(config, items, window_main);
    let base_cross = base_pill_cross_span(config);

    // Compute scaled slot widths so neighboring icons smoothly part outward around the wave.
    let mut scaled_span = config.padding * 2.0;
    for (idx, item) in items.iter().enumerate() {
        let s = scales.get(idx).copied().unwrap_or(1.0).max(1.0);
        if item.show_divider_before {
            scaled_span += DIVIDER_GAP_DIP;
        }
        scaled_span += config.icon_size * s;
        if idx + 1 < items.len() {
            scaled_span += config.item_spacing * (1.0 + (s - 1.0) * 0.25);
        }
    }

    let max_main = (window_main - SHADOW_PAD_DIP * 2.0).max(base_cross);
    let pill_main = scaled_span.min(max_main);
    let pill_start_main = (window_main - pill_main) * 0.5;

    let base_pill_rect = match pos {
        DockPosition::Bottom => RectF::new(
            pill_start_main,
            window_height_dip - config.bottom_margin - base_cross,
            pill_main,
            base_cross,
        ),
        DockPosition::Left => RectF::new(
            config.bottom_margin,
            pill_start_main,
            base_cross,
            pill_main,
        ),
        DockPosition::Right => RectF::new(
            window_width_dip - config.bottom_margin - base_cross,
            pill_start_main,
            base_cross,
            pill_main,
        ),
    };

    let (slide_dx, slide_dy) = compute_slide_offset(pos, base_pill_rect, config, hide_progress);
    let pill_rect = base_pill_rect.translate(slide_dx, slide_dy);

    let edge_trigger_rect = match pos {
        DockPosition::Bottom => RectF::new(
            pill_rect.x,
            window_height_dip - EDGE_TRIGGER_THICKNESS_DIP,
            pill_rect.width,
            EDGE_TRIGGER_THICKNESS_DIP,
        ),
        DockPosition::Left => RectF::new(0.0, pill_rect.y, EDGE_TRIGGER_THICKNESS_DIP, pill_rect.height),
        DockPosition::Right => RectF::new(
            window_width_dip - EDGE_TRIGGER_THICKNESS_DIP,
            pill_rect.y,
            EDGE_TRIGGER_THICKNESS_DIP,
            pill_rect.height,
        ),
    };

    // Fit scale compression factor only if extreme item count + magnification exceeds window width.
    let inner_start = pill_start_main + config.padding;
    let fit_ratio = if scaled_span > max_main && scaled_span > config.padding * 2.0 {
        (max_main - config.padding * 2.0) / (scaled_span - config.padding * 2.0)
    } else {
        1.0
    };

    let mut cursor = inner_start;
    let mut item_layouts = Vec::with_capacity(items.len());
    let mut interactive_bounds = pill_rect;

    for (idx, item) in items.iter().enumerate() {
        let s = scales.get(idx).copied().unwrap_or(1.0).max(1.0);
        let divider_line = if item.show_divider_before {
            let div_offset = DIVIDER_GAP_DIP * fit_ratio;
            let div_main = cursor + div_offset * 0.5;
            cursor += div_offset;
            let line = match pos {
                DockPosition::Bottom => (
                    (div_main + slide_dx, pill_rect.y + config.padding + 4.0),
                    (div_main + slide_dx, pill_rect.bottom() - config.padding - INDICATOR_ZONE_DIP),
                ),
                DockPosition::Left => (
                    (pill_rect.x + config.padding + 4.0, div_main + slide_dy),
                    (pill_rect.right() - config.padding - INDICATOR_ZONE_DIP, div_main + slide_dy),
                ),
                DockPosition::Right => (
                    (pill_rect.x + config.padding + INDICATOR_ZONE_DIP, div_main + slide_dy),
                    (pill_rect.right() - config.padding - 4.0, div_main + slide_dy),
                ),
            };
            Some(line)
        } else {
            None
        };

        let size = config.icon_size * s * fit_ratio;
        let icon_rect = match pos {
            DockPosition::Bottom => {
                let x = cursor + slide_dx;
                let baseline = base_pill_rect.bottom() - config.padding - INDICATOR_ZONE_DIP;
                let y = baseline - size + slide_dy;
                RectF::new(x, y, size, size)
            }
            DockPosition::Left => {
                let baseline = base_pill_rect.x + config.padding + INDICATOR_ZONE_DIP;
                let x = baseline + slide_dx;
                let y = cursor + slide_dy;
                RectF::new(x, y, size, size)
            }
            DockPosition::Right => {
                let baseline = base_pill_rect.right() - config.padding - INDICATOR_ZONE_DIP;
                let x = baseline - size + slide_dx;
                let y = cursor + slide_dy;
                RectF::new(x, y, size, size)
            }
        };

        let gap_after = if idx + 1 < items.len() {
            config.item_spacing * (1.0 + (s - 1.0) * 0.25) * fit_ratio
        } else {
            0.0
        };

        let hit_rect = match pos {
            DockPosition::Bottom => RectF::new(
                icon_rect.x - config.item_spacing * 0.45,
                icon_rect.y.min(pill_rect.y),
                icon_rect.width + config.item_spacing * 0.9,
                pill_rect.bottom() - icon_rect.y.min(pill_rect.y),
            ),
            DockPosition::Left => RectF::new(
                pill_rect.x,
                icon_rect.y - config.item_spacing * 0.45,
                icon_rect.right().max(pill_rect.right()) - pill_rect.x,
                icon_rect.height + config.item_spacing * 0.9,
            ),
            DockPosition::Right => RectF::new(
                icon_rect.x.min(pill_rect.x),
                icon_rect.y - config.item_spacing * 0.45,
                pill_rect.right() - icon_rect.x.min(pill_rect.x),
                icon_rect.height + config.item_spacing * 0.9,
            ),
        };

        let indicator_center = if config.show_running_indicators && item.is_running {
            let pt = match pos {
                DockPosition::Bottom => (
                    icon_rect.center_x(),
                    pill_rect.bottom() - config.padding * 0.5 - 2.0,
                ),
                DockPosition::Left => (
                    pill_rect.x + config.padding * 0.5 + 2.0,
                    icon_rect.center_y(),
                ),
                DockPosition::Right => (
                    pill_rect.right() - config.padding * 0.5 - 2.0,
                    icon_rect.center_y(),
                ),
            };
            Some(pt)
        } else {
            None
        };

        interactive_bounds = interactive_bounds.union(icon_rect);

        item_layouts.push(DockItemLayout {
            index: idx,
            base_center_main: base_centers.get(idx).copied().unwrap_or(cursor + size * 0.5),
            scale: s,
            icon_rect,
            hit_rect,
            indicator_center,
            divider_line,
        });

        cursor += size + gap_after;
    }

    DockLayout {
        position: pos,
        window_width_dip,
        window_height_dip,
        base_pill_rect,
        pill_rect,
        slide_dx,
        slide_dy,
        items: item_layouts,
        interactive_bounds,
        edge_trigger_rect,
        corner_radius: corner_radius.min(base_cross * 0.48),
    }
}

/// Hit-test a local overlay DIP coordinate against the Dock item slots.
pub fn hit_test_item(layout: &DockLayout, local_x_dip: f32, local_y_dip: f32) -> Option<usize> {
    // Prefer the closest icon center when adjacent magnified hit boxes overlap slightly.
    let mut best: Option<(usize, f32)> = None;
    for item in &layout.items {
        if item.hit_rect.contains(local_x_dip, local_y_dip) {
            let dist = match layout.position {
                DockPosition::Bottom => (local_x_dip - item.icon_rect.center_x()).abs(),
                DockPosition::Left | DockPosition::Right => {
                    (local_y_dip - item.icon_rect.center_y()).abs()
                }
            };
            if best.map(|(_, d)| dist < d).unwrap_or(true) {
                best = Some((item.index, dist));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

/// Returns true when the cursor is inside the interactive dock area (or edge wake strip if auto-hidden).
pub fn is_cursor_in_dock(
    layout: &DockLayout,
    local_x_dip: f32,
    local_y_dip: f32,
    auto_hidden: bool,
) -> bool {
    if auto_hidden {
        layout.edge_trigger_rect.inflate(16.0, 2.0).contains(local_x_dip, local_y_dip)
    } else {
        layout.pill_rect.inflate(4.0, 4.0).contains(local_x_dip, local_y_dip)
            || layout
                .items
                .iter()
                .any(|it| it.icon_rect.inflate(4.0, 4.0).contains(local_x_dip, local_y_dip))
    }
}

/// Compute the floating tooltip rectangle anchored cleanly beside/above the hovered icon.
pub fn compute_tooltip_rect(
    layout: &DockLayout,
    item_idx: usize,
    text_width_dip: f32,
    text_height_dip: f32,
) -> Option<RectF> {
    let item = layout.items.get(item_idx)?;
    let pad_x = 10.0;
    let pad_y = 5.0;
    let w = (text_width_dip + pad_x * 2.0).max(40.0).min(layout.window_width_dip - 8.0);
    let h = (text_height_dip + pad_y * 2.0).max(22.0);
    let gap = 8.0;

    let (x, y) = match layout.position {
        DockPosition::Bottom => (
            (item.icon_rect.center_x() - w * 0.5).clamp(4.0, (layout.window_width_dip - w - 4.0).max(4.0)),
            (item.icon_rect.y - gap - h).max(2.0),
        ),
        DockPosition::Left => (
            (item.icon_rect.right() + gap).min((layout.window_width_dip - w - 2.0).max(2.0)),
            (item.icon_rect.center_y() - h * 0.5).clamp(4.0, (layout.window_height_dip - h - 4.0).max(4.0)),
        ),
        DockPosition::Right => (
            (item.icon_rect.x - gap - w).max(2.0),
            (item.icon_rect.center_y() - h * 0.5).clamp(4.0, (layout.window_height_dip - h - 4.0).max(4.0)),
        ),
    };
    Some(RectF::new(x, y, w, h))
}

/// Build the quantized physical-pixel region rectangles for `SetWindowRgn` so transparent
/// headroom outside the Dock pill, protruding magnified icons, and optional tooltip stays
/// 100% click-through to other-process windows behind the overlay.
pub fn compute_region_spec(
    layout: &DockLayout,
    tooltip_rect: Option<RectF>,
    dpi: u32,
    auto_hidden: bool,
) -> DockRegionSpec {
    let to_px_rect = |r: RectF, radius_dip: f32| -> RegionRectPx {
        let left = dip_to_px(r.x, dpi).max(0);
        let top = dip_to_px(r.y, dpi).max(0);
        let right = dip_to_px(r.right(), dpi).min(dip_to_px(layout.window_width_dip, dpi)).max(left + 1);
        let bottom = dip_to_px(r.bottom(), dpi).min(dip_to_px(layout.window_height_dip, dpi)).max(top + 1);
        let radius_px = dip_to_px(radius_dip, dpi).max(0);
        RegionRectPx {
            left,
            top,
            right,
            bottom,
            radius_px,
        }
    };

    if auto_hidden {
        return DockRegionSpec {
            rects: vec![to_px_rect(layout.edge_trigger_rect, 2.0)],
        };
    }

    let shadow_margin = 10.0;
    let mut rects = vec![to_px_rect(
        layout.pill_rect.inflate(shadow_margin, shadow_margin),
        layout.corner_radius + shadow_margin * 0.5,
    )];

    // Add rounded caps only for magnified icons protruding outside the pill's cross bounds.
    for item in &layout.items {
        let protrudes = match layout.position {
            DockPosition::Bottom => item.icon_rect.y < layout.pill_rect.y,
            DockPosition::Left => item.icon_rect.right() > layout.pill_rect.right(),
            DockPosition::Right => item.icon_rect.x < layout.pill_rect.x,
        };
        if protrudes {
            rects.push(to_px_rect(
                item.icon_rect.inflate(6.0, 6.0),
                (item.icon_rect.width * 0.28).max(8.0),
            ));
        }
    }

    if let Some(tip) = tooltip_rect {
        rects.push(to_px_rect(tip.inflate(5.0, 5.0), 10.0));
    }

    DockRegionSpec { rects }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::build_dock_items;
    use macora_core::SystemMotionState;

    fn dpi_125_display() -> DisplayMetrics {
        DisplayMetrics {
            origin_x: 0,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            work_x: 0,
            work_y: 0,
            work_width_px: 1920,
            work_height_px: 1020,
            dpi: 120,
            scale_factor: 1.25,
            refresh_hz: 60,
        }
    }

    fn standard_motion() -> EffectiveMotionPolicy {
        EffectiveMotionPolicy::resolve(
            &macora_config::PerformanceConfig::default(),
            SystemMotionState::default(),
            60,
        )
    }

    #[test]
    fn bottom_placement_respects_125_dpi_and_work_area() {
        let cfg = DockConfig::default();
        let display = dpi_125_display();
        let items = build_dock_items(&cfg, &[], 4);
        let placement = compute_window_placement(&cfg, &display, &standard_motion(), &items);

        // Centered horizontally inside 1920px work area.
        let center_x = placement.x_px + placement.width_px / 2;
        assert!((center_x - 960).abs() <= 1);
        // Bottom edge sits flush with work_area bottom (above 60px taskbar).
        assert_eq!(placement.y_px + placement.height_px, display.work_y + display.work_height_px);
        assert!(placement.width_px <= display.work_width_px);
        assert!(placement.height_px <= display.work_height_px);
    }

    #[test]
    fn magnification_and_hit_testing_select_hovered_icon() {
        let cfg = DockConfig::default();
        let items = build_dock_items(&cfg, &[], 4);
        let placement = compute_window_placement(&cfg, &dpi_125_display(), &standard_motion(), &items);
        let centers = compute_base_centers(&cfg, &items, placement.width_dip);
        let target_scales = compute_target_scales(&centers, Some(centers[2]), &cfg, &standard_motion());

        assert!((target_scales[2] - cfg.max_magnification).abs() < 1e-4);
        assert!(target_scales[2] > target_scales[1]);
        assert!(target_scales[1] > target_scales[0]);

        let layout = compute_layout(
            &cfg,
            &items,
            &target_scales,
            placement.width_dip,
            placement.height_dip,
            18.0,
            0.0,
        );
        let hit = hit_test_item(&layout, layout.items[2].icon_rect.center_x(), layout.items[2].icon_rect.center_y());
        assert_eq!(hit, Some(2));
        // Transparent headroom far above the dock misses all icons.
        assert_eq!(hit_test_item(&layout, 10.0, 2.0), None);
    }

    #[test]
    fn auto_hide_slides_pill_past_edge_and_collapses_region() {
        let mut cfg = DockConfig::default();
        cfg.auto_hide = true;
        let items = build_dock_items(&cfg, &[], 4);
        let placement = compute_window_placement(&cfg, &dpi_125_display(), &standard_motion(), &items);
        let scales = vec![1.0; items.len()];

        let shown = compute_layout(&cfg, &items, &scales, placement.width_dip, placement.height_dip, 18.0, 0.0);
        let hidden = compute_layout(&cfg, &items, &scales, placement.width_dip, placement.height_dip, 18.0, 1.0);

        assert!(hidden.pill_rect.y > shown.pill_rect.bottom());
        let region_hidden = compute_region_spec(&hidden, None, 120, true);
        assert_eq!(region_hidden.rects.len(), 1);
        let r = region_hidden.rects[0];
        assert!(r.bottom - r.top <= 12, "hidden wake strip must stay razor thin");
    }

    #[test]
    fn reduced_motion_disables_magnification() {
        let cfg = DockConfig::default();
        let reduced = EffectiveMotionPolicy::resolve(
            &macora_config::PerformanceConfig::default(),
            SystemMotionState {
                prefers_reduced_motion: true,
                ..Default::default()
            },
            60,
        );
        let centers = vec![100.0, 160.0, 220.0];
        let scales = compute_target_scales(&centers, Some(160.0), &cfg, &reduced);
        assert_eq!(scales, vec![1.0, 1.0, 1.0]);
    }

    #[test]
    fn max_unpinned_stays_sane_on_125_dpi_laptop() {
        let cfg = DockConfig::default();
        let cap = compute_max_unpinned(&cfg, &dpi_125_display(), cfg.pinned_apps.len());
        assert!(cap >= 4 && cap <= 12, "unexpected cap: {cap}");
    }
}
