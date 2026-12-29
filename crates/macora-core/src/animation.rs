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

    /// Snappy, near-critically damped default tuned for macOS-like Dock icon magnification
    /// (zero wobble on rapid icon scrubbing, identical feel across 30/60/120/144 Hz).
    pub fn dock_scale(initial: f32) -> Self {
        Self::new(initial, 440.0, 39.0)
    }

    /// Smooth, near-critically damped spring tuned for Dock auto-hide sliding.
    pub fn dock_hide(initial: f32) -> Self {
        Self::new(initial, 280.0, 31.0)
    }

    /// Advance spring by `dt_secs` (clamped to <= 0.05 s for stability after stalls)
    /// using the exact analytical solution of the damped harmonic oscillator.
    ///
    /// Unconditionally stable and framerate-independent at any refresh rate (30–240+ Hz).
    /// Returns `true` if the spring is still moving, `false` once settled at `target`.
    pub fn step(&mut self, dt_secs: f32, epsilon: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        if dt <= 0.0 {
            if self.is_settled(epsilon) {
                self.snap_to_target();
                return false;
            }
            return true;
        }

        let x0 = self.value - self.target;
        let v0 = self.velocity;
        let omega = self.stiffness.sqrt();
        let zeta = (self.damping / (2.0 * omega)).max(0.0);

        let (x_next, v_next) = if zeta < 1.0 - 1e-4 {
            // Underdamped: smooth exponential decay with natural oscillation.
            let omega_d = omega * (1.0 - zeta * zeta).sqrt();
            let decay = (-zeta * omega * dt).exp();
            let cos_t = (omega_d * dt).cos();
            let sin_t = (omega_d * dt).sin();
            let c2 = (v0 + zeta * omega * x0) / omega_d;
            let x = decay * (x0 * cos_t + c2 * sin_t);
            let v = decay
                * ((-zeta * omega * x0 + omega_d * c2) * cos_t
                    + (-zeta * omega * c2 - omega_d * x0) * sin_t);
            (x, v)
        } else if zeta <= 1.0 + 1e-4 {
            // Critically damped: fastest possible convergence without overshoot.
            let decay = (-omega * dt).exp();
            let c2 = v0 + omega * x0;
            let x = decay * (x0 + c2 * dt);
            let v = decay * (c2 - omega * (x0 + c2 * dt));
            (x, v)
        } else {
            // Overdamped: monotonic exponential settle.
            let root = (zeta * zeta - 1.0).sqrt();
            let r1 = -omega * (zeta - root);
            let r2 = -omega * (zeta + root);
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            let e1 = (r1 * dt).exp();
            let e2 = (r2 * dt).exp();
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        };

        self.value = self.target + x_next;
        self.velocity = v_next;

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

    /// High-resolution frame period in microseconds for `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`.
    pub fn frame_interval_us(&self) -> u64 {
        if self.max_fps == 0 {
            0
        } else {
            (1_000_000u64 / self.max_fps as u64).max(4_000)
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
    fn analytical_spring_matches_across_framerates() {
        let mut s60 = Spring1D::dock_scale(1.0);
        let mut s120 = Spring1D::dock_scale(1.0);
        let mut s30 = Spring1D::dock_scale(1.0);
        s60.target = 1.55;
        s120.target = 1.55;
        s30.target = 1.55;

        for _ in 0..10 {
            s30.step(1.0 / 30.0, 1e-6);
        }
        for _ in 0..20 {
            s60.step(1.0 / 60.0, 1e-6);
        }
        for _ in 0..40 {
            s120.step(1.0 / 120.0, 1e-6);
        }

        assert!(
            (s60.value - s120.value).abs() < 1e-4,
            "60 Hz ({}) and 120 Hz ({}) must match",
            s60.value,
            s120.value
        );
        assert!(
            (s30.value - s120.value).abs() < 1e-4,
            "30 Hz ({}) and 120 Hz ({}) must match",
            s30.value,
            s120.value
        );
    }

    #[test]
    fn critically_and_overdamped_springs_converge_without_overshoot() {
        let mut critical = Spring1D::new(0.0, 400.0, 40.0); // zeta = 1.0
        critical.target = 1.0;
        let mut over = Spring1D::new(0.0, 400.0, 56.0); // zeta = 1.4
        over.target = 1.0;

        for _ in 0..120 {
            critical.step(1.0 / 60.0, 0.001);
            over.step(1.0 / 60.0, 0.001);
            assert!(critical.value <= 1.0001);
            assert!(over.value <= 1.0001);
        }
        assert!((critical.value - 1.0).abs() < 1e-4);
        assert!((over.value - 1.0).abs() < 1e-4);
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
