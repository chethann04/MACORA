//! Module B — Floating Dock (Tier 1 Native Win32 + Direct2D + DirectComposition).
//!
//! Scaffold entry-point signatures for parallel implementation by `dock-builder`.

use macora_config::MacoraConfig;
use macora_core::{
    DisplayMetrics, EffectiveMotionPolicy, MacoraModule, ModuleId, ModuleState, ShellEvent,
    ThemeTokens, WindowEntry,
};

/// Floating Dock module controller and Win32/D2D/DComp overlay surface.
pub struct FloatingDock {
    state: ModuleState,
    theme: ThemeTokens,
    motion: EffectiveMotionPolicy,
    display: DisplayMetrics,
    windows: Vec<WindowEntry>,
}

impl FloatingDock {
    pub fn new(
        _config: &MacoraConfig,
        theme: ThemeTokens,
        motion: EffectiveMotionPolicy,
        display: DisplayMetrics,
    ) -> Self {
        Self {
            state: ModuleState::Stopped,
            theme,
            motion,
            display,
            windows: Vec::new(),
        }
    }

    pub fn update_theme(&mut self, theme: ThemeTokens) {
        self.theme = theme;
    }

    pub fn update_motion(&mut self, motion: EffectiveMotionPolicy) {
        self.motion = motion;
    }

    pub fn update_display(&mut self, display: DisplayMetrics) {
        self.display = display;
    }

    pub fn update_windows(&mut self, windows: Vec<WindowEntry>) {
        self.windows = windows;
    }

    pub fn theme(&self) -> &ThemeTokens {
        &self.theme
    }

    pub fn motion(&self) -> &EffectiveMotionPolicy {
        &self.motion
    }

    pub fn display(&self) -> &DisplayMetrics {
        &self.display
    }

    pub fn windows(&self) -> &[WindowEntry] {
        &self.windows
    }
}

impl MacoraModule for FloatingDock {
    fn id(&self) -> ModuleId {
        ModuleId::Dock
    }

    fn state(&self) -> ModuleState {
        self.state.clone()
    }

    fn start(&mut self, _config: &MacoraConfig) -> Result<(), String> {
        self.state = ModuleState::Running;
        Ok(())
    }

    fn stop(&mut self) {
        self.state = ModuleState::Stopped;
    }

    fn on_event(&mut self, event: &ShellEvent) {
        match event {
            ShellEvent::WindowsUpdated(list) => self.update_windows(list.clone()),
            ShellEvent::DisplayChanged(display) => self.update_display(*display),
            _ => {}
        }
    }
}
