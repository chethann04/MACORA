//! Pure-Rust layout geometry, slider math, and hit-testing for Control Center & Volume Popover.

/// Axis-aligned rectangle in DIPs.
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
}

/// Interactive targets inside the floating Control Center card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCenterHit {
    WifiRow,
    BluetoothRow,
    ThemeTile,
    BatteryTile,
    BrightnessSlider,
    BrightnessSettingsBtn,
    VolumeMuteBtn,
    VolumeSlider,
    MotionBtn,
    LockBtn,
    SettingsBtn,
}

/// Interactive targets inside the compact Volume popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumePopoverHit {
    MuteBtn,
    Slider,
    SettingsLink,
}

/// Actions emitted by Control Center & Volume Popover for `macora-shell`.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlCenterAction {
    ToggleTheme,
    ToggleReducedMotion,
    SetVolume(f32),
    ToggleMute,
    SetBrightness(u8),
    OpenUrlOrShell(String),
    LockScreen,
    Dismiss,
}

pub const CC_SHADOW_PAD_DIP: f32 = 12.0;
pub const CC_CARD_WIDTH_DIP: f32 = 316.0;
pub const CC_CARD_HEIGHT_DIP: f32 = 336.0;
pub const CC_WIN_WIDTH_DIP: f32 = CC_CARD_WIDTH_DIP + CC_SHADOW_PAD_DIP * 2.0;
pub const CC_WIN_HEIGHT_DIP: f32 = CC_CARD_HEIGHT_DIP + CC_SHADOW_PAD_DIP * 2.0;

pub const VP_SHADOW_PAD_DIP: f32 = 10.0;
pub const VP_CARD_WIDTH_DIP: f32 = 276.0;
pub const VP_CARD_HEIGHT_DIP: f32 = 106.0;
pub const VP_WIN_WIDTH_DIP: f32 = VP_CARD_WIDTH_DIP + VP_SHADOW_PAD_DIP * 2.0;
pub const VP_WIN_HEIGHT_DIP: f32 = VP_CARD_HEIGHT_DIP + VP_SHADOW_PAD_DIP * 2.0;

/// Precomputed layout rectangles for the Control Center card.
#[derive(Debug, Clone, Copy)]
pub struct ControlCenterLayout {
    pub card: RectF,
    pub connectivity_tile: RectF,
    pub wifi_row: RectF,
    pub bluetooth_row: RectF,
    pub theme_tile: RectF,
    pub battery_tile: RectF,
    pub brightness_card: RectF,
    pub brightness_track: RectF,
    pub volume_card: RectF,
    pub volume_mute_btn: RectF,
    pub volume_track: RectF,
    pub motion_btn: RectF,
    pub lock_btn: RectF,
    pub settings_btn: RectF,
}

impl Default for ControlCenterLayout {
    fn default() -> Self {
        compute_control_center_layout()
    }
}

pub fn compute_control_center_layout() -> ControlCenterLayout {
    let card = RectF::new(
        CC_SHADOW_PAD_DIP,
        CC_SHADOW_PAD_DIP,
        CC_CARD_WIDTH_DIP,
        CC_CARD_HEIGHT_DIP,
    );
    let pad = 12.0;
    let gap = 10.0;
    let inner_w = card.width - pad * 2.0;
    let half_w = (inner_w - gap) * 0.5;
    let x0 = card.x + pad;
    let x1 = x0 + half_w + gap;
    let y0 = card.y + pad;

    // Top row: left tall connectivity tile (126 DIP), right 2 stacked tiles (58 + 10 + 58 = 126).
    let top_h = 126.0;
    let connectivity_tile = RectF::new(x0, y0, half_w, top_h);
    let wifi_row = RectF::new(x0 + 6.0, y0 + 6.0, half_w - 12.0, (top_h - 14.0) * 0.5);
    let bluetooth_row = RectF::new(
        x0 + 6.0,
        wifi_row.bottom() + 2.0,
        half_w - 12.0,
        (top_h - 14.0) * 0.5,
    );

    let right_tile_h = (top_h - gap) * 0.5;
    let theme_tile = RectF::new(x1, y0, half_w, right_tile_h);
    let battery_tile = RectF::new(x1, theme_tile.bottom() + gap, half_w, right_tile_h);

    // Brightness slider card.
    let slider_card_h = 62.0;
    let brightness_card = RectF::new(x0, connectivity_tile.bottom() + gap, inner_w, slider_card_h);
    let brightness_track = RectF::new(
        brightness_card.x + 12.0,
        brightness_card.y + 30.0,
        brightness_card.width - 24.0,
        22.0,
    );

    // Volume slider card.
    let volume_card = RectF::new(x0, brightness_card.bottom() + gap, inner_w, slider_card_h);
    let volume_mute_btn = RectF::new(volume_card.x + 10.0, volume_card.y + 28.0, 26.0, 26.0);
    let volume_track = RectF::new(
        volume_mute_btn.right() + 6.0,
        volume_card.y + 30.0,
        volume_card.right() - 12.0 - (volume_mute_btn.right() + 6.0),
        22.0,
    );

    // Bottom quick actions row (3 equal pills).
    let btn_y = volume_card.bottom() + gap;
    let btn_h = card.bottom() - pad - btn_y;
    let btn_w = (inner_w - gap * 2.0) / 3.0;
    let motion_btn = RectF::new(x0, btn_y, btn_w, btn_h);
    let lock_btn = RectF::new(motion_btn.right() + gap, btn_y, btn_w, btn_h);
    let settings_btn = RectF::new(lock_btn.right() + gap, btn_y, btn_w, btn_h);

    ControlCenterLayout {
        card,
        connectivity_tile,
        wifi_row,
        bluetooth_row,
        theme_tile,
        battery_tile,
        brightness_card,
        brightness_track,
        volume_card,
        volume_mute_btn,
        volume_track,
        motion_btn,
        lock_btn,
        settings_btn,
    }
}

pub fn hit_test_control_center(
    layout: &ControlCenterLayout,
    x_dip: f32,
    y_dip: f32,
    brightness_available: bool,
) -> Option<ControlCenterHit> {
    if layout.wifi_row.contains(x_dip, y_dip) {
        Some(ControlCenterHit::WifiRow)
    } else if layout.bluetooth_row.contains(x_dip, y_dip) {
        Some(ControlCenterHit::BluetoothRow)
    } else if layout.theme_tile.contains(x_dip, y_dip) {
        Some(ControlCenterHit::ThemeTile)
    } else if layout.battery_tile.contains(x_dip, y_dip) {
        Some(ControlCenterHit::BatteryTile)
    } else if brightness_available && layout.brightness_track.inflate(2.0, 4.0).contains(x_dip, y_dip) {
        Some(ControlCenterHit::BrightnessSlider)
    } else if !brightness_available && layout.brightness_card.contains(x_dip, y_dip) {
        Some(ControlCenterHit::BrightnessSettingsBtn)
    } else if layout.volume_mute_btn.contains(x_dip, y_dip) {
        Some(ControlCenterHit::VolumeMuteBtn)
    } else if layout.volume_track.inflate(2.0, 4.0).contains(x_dip, y_dip) {
        Some(ControlCenterHit::VolumeSlider)
    } else if layout.motion_btn.contains(x_dip, y_dip) {
        Some(ControlCenterHit::MotionBtn)
    } else if layout.lock_btn.contains(x_dip, y_dip) {
        Some(ControlCenterHit::LockBtn)
    } else if layout.settings_btn.contains(x_dip, y_dip) {
        Some(ControlCenterHit::SettingsBtn)
    } else {
        None
    }
}

/// Precomputed layout rectangles for the compact Volume popover.
#[derive(Debug, Clone, Copy)]
pub struct VolumePopoverLayout {
    pub card: RectF,
    pub mute_btn: RectF,
    pub slider_track: RectF,
    pub settings_link: RectF,
}

impl Default for VolumePopoverLayout {
    fn default() -> Self {
        compute_volume_popover_layout()
    }
}

pub fn compute_volume_popover_layout() -> VolumePopoverLayout {
    let card = RectF::new(
        VP_SHADOW_PAD_DIP,
        VP_SHADOW_PAD_DIP,
        VP_CARD_WIDTH_DIP,
        VP_CARD_HEIGHT_DIP,
    );
    let mute_btn = RectF::new(card.x + 12.0, card.y + 36.0, 26.0, 26.0);
    let slider_track = RectF::new(
        mute_btn.right() + 6.0,
        card.y + 38.0,
        card.right() - 14.0 - (mute_btn.right() + 6.0),
        22.0,
    );
    let settings_link = RectF::new(card.x + 12.0, card.bottom() - 29.0, card.width - 24.0, 22.0);
    VolumePopoverLayout {
        card,
        mute_btn,
        slider_track,
        settings_link,
    }
}

pub fn hit_test_volume_popover(
    layout: &VolumePopoverLayout,
    x_dip: f32,
    y_dip: f32,
) -> Option<VolumePopoverHit> {
    if layout.mute_btn.contains(x_dip, y_dip) {
        Some(VolumePopoverHit::MuteBtn)
    } else if layout.slider_track.inflate(2.0, 5.0).contains(x_dip, y_dip) {
        Some(VolumePopoverHit::Slider)
    } else if layout.settings_link.contains(x_dip, y_dip) {
        Some(VolumePopoverHit::SettingsLink)
    } else {
        None
    }
}

/// Convert pointer X coordinate inside a pill slider track to a clamped `[0.0, 1.0]` fraction.
pub fn slider_value_from_x(track: RectF, x_dip: f32) -> f32 {
    let knob_r = track.height * 0.5;
    let usable = (track.width - knob_r * 2.0).max(1.0);
    ((x_dip - (track.x + knob_r)) / usable).clamp(0.0, 1.0)
}

/// Compute center X coordinate of the slider knob for a value in `[0.0, 1.0]`.
pub fn slider_knob_center_x(track: RectF, value: f32) -> f32 {
    let v = value.clamp(0.0, 1.0);
    let knob_r = track.height * 0.5;
    let usable = (track.width - knob_r * 2.0).max(0.0);
    track.x + knob_r + usable * v
}

/// Clamp popover physical window position inside the display bounds so it never clips off-screen.
pub fn clamp_popover_origin(
    anchor_right_px: i32,
    anchor_bottom_px: i32,
    win_w_px: i32,
    win_h_px: i32,
    screen_left: i32,
    screen_top: i32,
    screen_right: i32,
    screen_bottom: i32,
    shadow_pad_px: i32,
) -> (i32, i32) {
    let desired_x = anchor_right_px - win_w_px + shadow_pad_px;
    let desired_y = anchor_bottom_px - shadow_pad_px + 6;
    let x = desired_x.clamp(screen_left, (screen_right - win_w_px).max(screen_left));
    let y = desired_y.clamp(screen_top, (screen_bottom - win_h_px).max(screen_top));
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_math_roundtrips_and_clamps() {
        let track = RectF::new(20.0, 10.0, 220.0, 22.0);
        assert_eq!(slider_value_from_x(track, -50.0), 0.0);
        assert_eq!(slider_value_from_x(track, 500.0), 1.0);
        let mid_x = slider_knob_center_x(track, 0.5);
        assert!((slider_value_from_x(track, mid_x) - 0.5).abs() < 1e-4);
        assert!((slider_knob_center_x(track, 0.0) - 31.0).abs() < 1e-4);
        assert!((slider_knob_center_x(track, 1.0) - 229.0).abs() < 1e-4);
    }

    #[test]
    fn control_center_tiles_fit_without_overlap() {
        let l = compute_control_center_layout();
        assert!(l.connectivity_tile.right() < l.theme_tile.x);
        assert!(l.theme_tile.bottom() < l.battery_tile.y);
        assert!(l.connectivity_tile.bottom() < l.brightness_card.y);
        assert!(l.brightness_card.bottom() < l.volume_card.y);
        assert!(l.volume_card.bottom() < l.motion_btn.y);
        assert!(l.settings_btn.right() <= l.card.right());
        assert!(l.settings_btn.bottom() <= l.card.bottom());

        assert_eq!(
            hit_test_control_center(&l, l.wifi_row.center_x(), l.wifi_row.center_y(), true),
            Some(ControlCenterHit::WifiRow)
        );
        assert_eq!(
            hit_test_control_center(&l, l.volume_track.center_x(), l.volume_track.center_y(), true),
            Some(ControlCenterHit::VolumeSlider)
        );
        assert_eq!(
            hit_test_control_center(&l, l.brightness_card.center_x(), l.brightness_card.center_y(), false),
            Some(ControlCenterHit::BrightnessSettingsBtn)
        );
    }

    #[test]
    fn volume_popover_hits_and_clamps_to_screen() {
        let vp = compute_volume_popover_layout();
        assert_eq!(
            hit_test_volume_popover(&vp, vp.mute_btn.center_x(), vp.mute_btn.center_y()),
            Some(VolumePopoverHit::MuteBtn)
        );
        assert_eq!(
            hit_test_volume_popover(&vp, vp.slider_track.center_x(), vp.slider_track.center_y()),
            Some(VolumePopoverHit::Slider)
        );
        let (x, y) = clamp_popover_origin(1910, 35, 360, 420, 0, 0, 1920, 1080, 14);
        assert!(x + 360 <= 1920);
        assert!(y >= 0 && y + 420 <= 1080);
    }
}
