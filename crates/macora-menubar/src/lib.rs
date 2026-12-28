//! Module C — Top Menu Bar (Tier 1 Native Win32 + Direct2D + DirectComposition).
//!
//! Scaffold entry-point signatures for parallel implementation by `menubar-builder`.

use macora_config::MacoraConfig;
use macora_core::{
    AudioSnapshot, DisplayMetrics, MacoraModule, ModuleId, ModuleState, PowerSnapshot, ShellEvent,
    ThemeTokens, WindowEntry,
};

/// Top Menu Bar module controller and Win32/D2D/DComp bar surface.
pub struct TopMenuBar {
    state: ModuleState,
    theme: ThemeTokens,
    display: DisplayMetrics,
    foreground: Option<WindowEntry>,
    power: PowerSnapshot,
    audio: AudioSnapshot,
}

impl TopMenuBar {
    pub fn new(_config: &MacoraConfig, theme: ThemeTokens, display: DisplayMetrics) -> Self {
        Self {
            state: ModuleState::Stopped,
            theme,
            display,
            foreground: None,
            power: PowerSnapshot::default(),
            audio: AudioSnapshot::default(),
        }
    }

    pub fn update_theme(&mut self, theme: ThemeTokens) {
        self.theme = theme;
    }

    pub fn update_display(&mut self, display: DisplayMetrics) {
        self.display = display;
    }

    pub fn update_foreground(&mut self, window: Option<WindowEntry>) {
        self.foreground = window;
    }

    pub fn update_power(&mut self, power: PowerSnapshot) {
        self.power = power;
    }

    pub fn update_audio(&mut self, audio: AudioSnapshot) {
        self.audio = audio;
    }

    pub fn theme(&self) -> &ThemeTokens {
        &self.theme
    }

    pub fn display(&self) -> &DisplayMetrics {
        &self.display
    }

    pub fn foreground(&self) -> Option<&WindowEntry> {
        self.foreground.as_ref()
    }

    pub fn power(&self) -> PowerSnapshot {
        self.power
    }

    pub fn audio(&self) -> AudioSnapshot {
        self.audio
    }
}

impl MacoraModule for TopMenuBar {
    fn id(&self) -> ModuleId {
        ModuleId::MenuBar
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
            ShellEvent::ForegroundChanged(win) => self.update_foreground(win.clone()),
            ShellEvent::PowerChanged(power) => self.update_power(*power),
            ShellEvent::AudioChanged(audio) => self.update_audio(*audio),
            ShellEvent::DisplayChanged(display) => self.update_display(*display),
            _ => {}
        }
    }
}
