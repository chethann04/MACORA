//! Module A — MACORA Desktop Core shared library.
//!
//! Provides design tokens (Liquid Glass light/dark palettes, typography, spacing),
//! spring/easing animation math with reduced-motion and battery-friendly policies,
//! typed shell events and event bus, module registry/lifecycle traits, and
//! crash-safe logging initialization.

pub mod animation;
pub mod events;
pub mod lifecycle;
pub mod logging;
pub mod theme;

pub use animation::{
    EffectiveMotionPolicy, Spring1D, SystemMotionState, dock_magnification_factor,
    ease_in_out_cubic, ease_out_cubic, ease_out_expo, lerp, smoothstep,
};
pub use events::{
    AudioSnapshot, BluetoothSnapshot, BrightnessSnapshot, DisplayMetrics, EventBus, EventSender,
    ModuleId, ModuleState, NetworkSnapshot, PowerSnapshot, ShellEvent, WindowEntry,
};
pub use lifecycle::{MacoraModule, ModuleRegistry, ModuleStatusRecord, run_contained};
pub use logging::{LogGuard, init_logging};
pub use theme::{
    GlassPalette, Rgba, SpacingTokens, ThemeTokens, TypographyTokens, parse_hex_color,
};
