//! Spring physics, easing curves, dock magnification wave math, and motion/battery policies.

use macora_config::{BatteryPolicy, PerformanceConfig, ReducedMotionPolicy};
use std::f32::consts::PI;

/// Linear interpolation between `a` and `b`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Hermite smoothstep clamped to `[0.0, 1.0]`.
#[inline]
pub fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Cubic ease-out curve.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x
}

/// Exponential ease-out curve.
#[inline]
pub fn ease_out_expo(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * x)
    }
}

/// Cubic ease-in-out curve.
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        let p = -2.0 * x + 2.0;
        1.0 - (p * p * p) / 2.0
    }
}

/// Smooth cosine bell curve for macOS-style Dock icon magnification.
///
/// Returns `max_scale` at distance `0.0` and smoothly falls off to `1.0` at `>= radius_px`.
pub fn dock_magnification_factor(distance_px: f32, radius_px: f32, max_scale: f32) -> f32 {
    if radius_px <= 0.0 || max_scale <= 1.0 {
        return 1.0;
    }
    let d = distance_px.abs();
    if d >= radius_px {
        return 1.0;
    }
    let normalized = d / radius_px;
    let weight = 0.5 * (1.0 + (normalized * PI).cos());
    1.0 + (max_scale - 1.0) * weight
}

/// Lightweight 1D damped spring for smooth UI transitions that converge to 0% idle CPU.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring1D {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring1D {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: stiffness.max(1.0),
            damping: damping.max(0.1),
        }
    }

    /// Snappy default tuned for Dock icon magnification (~180 ms settle).
    pub fn dock_scale(initial: f32) -> Self {
        Self::new(initial, 320.0, 28.0)
    }

    /// Advance spring by `dt_secs` (clamped to <= 0.05 s for stability after stalls).
    ///
    /// Returns `true` if the spring is still moving, `false` once settled at `target`.
    pub fn step(&mut self, dt_secs: f32, epsilon: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        let displacement = self.value - self.target;
        let force = -self.stiffness * displacement - self.damping * self.velocity;
        self.velocity += force * dt;
        self.value += self.velocity * dt;

        if self.is_settled(epsilon) {
            self.snap_to_target();
            false
        } else {
            true
        }
    }

    pub fn is_settled(&self, epsilon: f32) -> bool {
        (self.value - self.target).abs() <= epsilon && self.velocity.abs() <= epsilon * 4.0
    }

    pub fn snap_to_target(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }
}

/// Live OS signals governing animation and power policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemMotionState {
    pub prefers_reduced_motion: bool,
    pub on_battery: bool,
    pub battery_saver: bool,
}

/// Effective runtime motion policy resolved from user config + live OS state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveMotionPolicy {
    pub reduced_motion: bool,
    pub battery_friendly: bool,
    pub max_fps: u32,
    pub battery_max_magnification: f32,
}

impl EffectiveMotionPolicy {
    pub fn resolve(config: &PerformanceConfig, system: SystemMotionState, display_refresh_hz: u32) -> Self {
        let reduced_motion = match config.reduced_motion {
            ReducedMotionPolicy::Auto => system.prefers_reduced_motion,
            ReducedMotionPolicy::On => true,
            ReducedMotionPolicy::Off => false,
        };
        let battery_friendly = match config.battery_friendly {
            BatteryPolicy::Auto => system.on_battery || system.battery_saver,
            BatteryPolicy::On => true,
            BatteryPolicy::Off => false,
        };
        let base_cap = config.target_fps_cap.min(display_refresh_hz.max(30));
        let max_fps = if reduced_motion {
            0
        } else if battery_friendly {
            base_cap.min(30)
        } else {
            base_cap
        };

        Self {
            reduced_motion,
            battery_friendly,
            max_fps,
            battery_max_magnification: config.battery_max_magnification,
        }
    }

    pub fn allows_continuous_animation(&self) -> bool {
        !self.reduced_motion
    }

    pub fn allows_bounce(&self) -> bool {
        !self.reduced_motion && !self.battery_friendly
    }

    pub fn effective_max_magnification(&self, configured_max: f32) -> f32 {
        if self.reduced_motion {
            1.0
        } else if self.battery_friendly {
            configured_max.min(self.battery_max_magnification)
        } else {
            configured_max
        }
    }

    pub fn transition_duration_ms(&self, standard_ms: u32) -> u32 {
        if self.reduced_motion {
            0
        } else if self.battery_friendly {
            (standard_ms / 2).max(60)
        } else {
            standard_ms
        }
    }

    pub fn frame_interval_ms(&self) -> u32 {
        if self.max_fps == 0 {
            0
        } else {
            (1000 / self.max_fps).max(4)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_match() {
        assert!((smoothstep(0.0) - 0.0).abs() < 1e-5);
        assert!((smoothstep(1.0) - 1.0).abs() < 1e-5);
        assert!((ease_out_cubic(0.0) - 0.0).abs() < 1e-5);
        assert!((ease_out_cubic(1.0) - 1.0).abs() < 1e-5);
        assert!((ease_out_expo(1.0) - 1.0).abs() < 1e-5);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn magnification_wave_is_symmetric_and_bounded() {
        let peak = dock_magnification_factor(0.0, 120.0, 1.6);
        let left = dock_magnification_factor(-60.0, 120.0, 1.6);
        let right = dock_magnification_factor(60.0, 120.0, 1.6);
        let edge = dock_magnification_factor(120.0, 120.0, 1.6);
        let outside = dock_magnification_factor(240.0, 120.0, 1.6);

        assert!((peak - 1.6).abs() < 1e-5);
        assert!((left - right).abs() < 1e-5);
        assert!((left - 1.3).abs() < 1e-4);
        assert!((edge - 1.0).abs() < 1e-5);
        assert!((outside - 1.0).abs() < 1e-5);
    }

    #[test]
    fn spring_converges_and_stops() {
        let mut spring = Spring1D::dock_scale(1.0);
        spring.target = 1.6;
        let mut still_moving = true;
        for _ in 0..120 {
            still_moving = spring.step(1.0 / 60.0, 0.005);
            if !still_moving {
                break;
            }
        }
        assert!(!still_moving, "spring should settle within 2 seconds");
        assert!((spring.value - 1.6).abs() < 1e-5);
        assert_eq!(spring.velocity, 0.0);
    }

    #[test]
    fn motion_policy_respects_reduced_motion_and_battery() {
        let cfg = PerformanceConfig::default();

        let ac = EffectiveMotionPolicy::resolve(
            &cfg,
            SystemMotionState {
                prefers_reduced_motion: false,
                on_battery: false,
                battery_saver: false,
            },
            60,
        );
        assert!(ac.allows_continuous_animation());
        assert!(ac.allows_bounce());
        assert_eq!(ac.effective_max_magnification(1.6), 1.6);
        assert_eq!(ac.max_fps, 60);

        let battery = EffectiveMotionPolicy::resolve(
            &cfg,
            SystemMotionState {
                prefers_reduced_motion: false,
                on_battery: true,
                battery_saver: false,
            },
            60,
        );
        assert!(battery.battery_friendly);
        assert!(!battery.allows_bounce());
        assert_eq!(battery.effective_max_magnification(1.6), 1.25);
        assert_eq!(battery.max_fps, 30);

        let reduced = EffectiveMotionPolicy::resolve(
            &cfg,
            SystemMotionState {
                prefers_reduced_motion: true,
                on_battery: false,
                battery_saver: false,
            },
            60,
        );
        assert!(!reduced.allows_continuous_animation());
        assert_eq!(reduced.effective_max_magnification(1.6), 1.0);
        assert_eq!(reduced.transition_duration_ms(200), 0);
    }
}
