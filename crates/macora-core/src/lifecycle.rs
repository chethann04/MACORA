//! Module lifecycle trait, registry, and panic-containment helpers.

use crate::events::{ModuleId, ModuleState, ShellEvent};
use macora_config::MacoraConfig;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Uniform lifecycle contract implemented by every MACORA module hosted in `macora-shell`.
pub trait MacoraModule {
    fn id(&self) -> ModuleId;
    fn name(&self) -> &'static str {
        self.id().display_name()
    }
    fn state(&self) -> ModuleState;
    fn start(&mut self, config: &MacoraConfig) -> Result<(), String>;
    fn stop(&mut self);
    fn on_config_updated(&mut self, _config: &MacoraConfig) {}
    fn on_event(&mut self, _event: &ShellEvent) {}
    fn handle_device_lost(&mut self) {}
}

/// Snapshot record of a registered module's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleStatusRecord {
    pub id: ModuleId,
    pub state: ModuleState,
}

/// Tracks runtime status across Modules A–J inside `macora-shell`.
#[derive(Debug, Default)]
pub struct ModuleRegistry {
    states: BTreeMap<u8, (ModuleId, ModuleState)>,
}

impl ModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_state(&mut self, id: ModuleId, state: ModuleState) {
        self.states.insert(id.code() as u8, (id, state));
    }

    pub fn get_state(&self, id: ModuleId) -> Option<&ModuleState> {
        self.states.get(&(id.code() as u8)).map(|(_, s)| s)
    }

    pub fn snapshot(&self) -> Vec<ModuleStatusRecord> {
        self.states
            .values()
            .map(|(id, state)| ModuleStatusRecord {
                id: *id,
                state: state.clone(),
            })
            .collect()
    }
}

/// Run a module callback inside `catch_unwind` so a bug in one module cannot tear down the shell.
pub fn run_contained<F, R>(module: ModuleId, op: &str, f: F) -> Result<R, String>
where
    F: FnOnce() -> R,
{
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(val) => Ok(val),
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            tracing::error!(module = ?module, code = %module.code(), operation = op, panic = %msg, "contained module panic");
            Err(format!("panic in module {} ({op}): {msg}", module.code()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_tracks_and_sorts_modules() {
        let mut reg = ModuleRegistry::new();
        reg.set_state(ModuleId::MenuBar, ModuleState::Running);
        reg.set_state(ModuleId::Core, ModuleState::Running);
        reg.set_state(ModuleId::Dock, ModuleState::Degraded("no gpu".into()));
        let snap = reg.snapshot();
        assert_eq!(snap.len(), 3);
        assert_eq!(snap[0].id, ModuleId::Core);
        assert_eq!(snap[1].id, ModuleId::Dock);
        assert_eq!(snap[2].id, ModuleId::MenuBar);
    }

    #[test]
    fn run_contained_catches_panic() {
        let err = run_contained(ModuleId::Dock, "render", || -> i32 {
            panic!("boom");
        })
        .expect_err("panic must be caught");
        assert!(err.contains("boom"));
        assert!(err.contains('B'));
    }
}
