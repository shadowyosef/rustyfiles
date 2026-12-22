//! The module-state ring: the last state of each module, newest first, in
//! memory only. A restart forgets them and nothing is ever written to disk.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::proto::ModuleState;

/// How many modules one server remembers.
pub const CAPACITY: usize = 20;

/// Shared with the connection threads; cheap to clone.
pub type SharedModules = Arc<Mutex<Modules>>;

#[derive(Debug, Default)]
pub struct Modules {
    states: VecDeque<ModuleState>,
}

impl Modules {
    /// Adds one state, replacing the older one of the same module.
    pub fn push(&mut self, state: ModuleState) {
        self.states.retain(|old| old.module != state.module);
        while self.states.len() >= CAPACITY {
            self.states.pop_back();
        }
        self.states.push_front(state);
    }

    /// A copy of the ring, newest first.
    pub fn items(&self) -> Vec<ModuleState> {
        self.states.iter().cloned().collect()
    }

    /// The last state of one module.
    pub fn get(&self, module: &str) -> Option<ModuleState> {
        self.states
            .iter()
            .find(|state| state.module == module)
            .cloned()
    }
}

pub fn shared() -> SharedModules {
    Arc::new(Mutex::new(Modules::default()))
}

pub fn push(modules: &SharedModules, state: ModuleState) {
    modules
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(state);
}

pub fn items(modules: &SharedModules) -> Vec<ModuleState> {
    modules
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .items()
}

pub fn get(modules: &SharedModules, module: &str) -> Option<ModuleState> {
    modules
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(module)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(module: &str, balance: i64) -> ModuleState {
        ModuleState::new(module, "snapshot", serde_json::json!({ "balance": balance }))
    }

    #[test]
    fn keeps_only_the_latest_state_per_module() {
        let modules = shared();
        push(&modules, state("monefy", 1));
        push(&modules, state("notes", 2));
        push(&modules, state("monefy", 3));
        let items = items(&modules);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].module, "monefy");
        assert_eq!(items[0].payload, serde_json::json!({ "balance": 3 }));
        assert_eq!(get(&modules, "monefy").unwrap().payload["balance"], 3);
        assert!(get(&modules, "missing").is_none());
    }

    #[test]
    fn forgets_the_oldest_beyond_capacity() {
        let modules = shared();
        for n in 0..CAPACITY + 5 {
            push(&modules, state(&format!("module {n}"), n as i64));
        }
        let items = items(&modules);
        assert_eq!(items.len(), CAPACITY);
        assert_eq!(items[0].module, format!("module {}", CAPACITY + 4));
        assert_eq!(items[CAPACITY - 1].module, "module 5");
        assert!(get(&modules, "module 0").is_none());
    }
}
