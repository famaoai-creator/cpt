//! Persistence layer for `cpt-ops`: operator-scoped store and in-memory test store.

use crate::model::OpsState;
use cpt_client::{Cpt, OPERATOR};
use serde_json::json;
use std::cell::RefCell;

const STATE_KEY: &str = "ledger/state";
const LEASE_KEY: &str = "lease/tick";

/// Storage abstraction so reconciliation and self-healing can be tested deterministically.
pub trait StateStore {
    fn acquire_lease(&self, holder: &str, now: i64, ttl: i64) -> Result<bool, String>;
    fn release_lease(&self, holder: &str) -> Result<(), String>;
    fn load_state(&self) -> Result<OpsState, String>;
    fn save_state(&self, state: &OpsState) -> Result<(), String>;
}

/// Persists state in CPT's operator-scoped store, isolated per managed tree.
pub struct CptOperatorStore {
    store: cpt_client::Store,
}

impl CptOperatorStore {
    pub fn new(cpt: &Cpt) -> Self {
        Self { store: cpt.store("ops", OPERATOR).tree_local() }
    }
}

impl StateStore for CptOperatorStore {
    fn acquire_lease(&self, holder: &str, now: i64, ttl: i64) -> Result<bool, String> {
        let current = self.store.get(LEASE_KEY).map_err(|e| format!("ops store lease read: {e}"))?;
        let expires_at = now.saturating_add(ttl);
        let next = json!({ "holder": holder, "acquired_at": now, "expires_at": expires_at });
        let expected_version = match &current.value {
            None => 0,
            Some(v) => {
                let held_until = v["expires_at"].as_i64().unwrap_or(0);
                let current_holder = v["holder"].as_str().unwrap_or_default();
                if held_until > now && !current_holder.is_empty() {
                    return Ok(false);
                }
                current.version
            }
        };
        let cas = self.store.cas(LEASE_KEY, &next, expected_version).map_err(|e| format!("ops store lease cas: {e}"))?;
        Ok(cas.is_some())
    }

    fn release_lease(&self, holder: &str) -> Result<(), String> {
        let current = self.store.get(LEASE_KEY).map_err(|e| format!("ops store lease read: {e}"))?;
        let Some(v) = current.value else {
            return Ok(());
        };
        if v["holder"].as_str() != Some(holder) {
            return Ok(());
        }
        let empty = json!({ "holder": "", "acquired_at": 0, "expires_at": 0 });
        let _ = self.store.cas(LEASE_KEY, &empty, current.version);
        Ok(())
    }

    fn load_state(&self) -> Result<OpsState, String> {
        let kv = self.store.get(STATE_KEY).map_err(|e| format!("ops store load: {e}"))?;
        match kv.value {
            None => Ok(OpsState::default()),
            Some(v) => serde_json::from_value(v).map_err(|e| format!("ops store corrupt state: {e}")),
        }
    }

    fn save_state(&self, state: &OpsState) -> Result<(), String> {
        let v = serde_json::to_value(state).map_err(|e| format!("ops state serialize: {e}"))?;
        self.store.put(STATE_KEY, &v).map_err(|e| format!("ops store save: {e}"))
    }
}

/// Deterministic in-memory store for unit tests.
#[derive(Default)]
pub struct InMemoryStore {
    state: RefCell<OpsState>,
    lease_holder: RefCell<Option<(String, i64)>>,
}

impl InMemoryStore {
    pub fn new(initial: OpsState) -> Self {
        Self { state: RefCell::new(initial), lease_holder: RefCell::new(None) }
    }
}

impl StateStore for InMemoryStore {
    fn acquire_lease(&self, holder: &str, now: i64, ttl: i64) -> Result<bool, String> {
        let mut lease = self.lease_holder.borrow_mut();
        if let Some((current, expires_at)) = &*lease {
            if *expires_at > now && !current.is_empty() {
                return Ok(false);
            }
        }
        *lease = Some((holder.to_owned(), now.saturating_add(ttl)));
        Ok(true)
    }

    fn release_lease(&self, holder: &str) -> Result<(), String> {
        let mut lease = self.lease_holder.borrow_mut();
        if lease.as_ref().is_some_and(|(h, _)| h == holder) {
            *lease = None;
        }
        Ok(())
    }

    fn load_state(&self) -> Result<OpsState, String> {
        Ok(self.state.borrow().clone())
    }

    fn save_state(&self, state: &OpsState) -> Result<(), String> {
        *self.state.borrow_mut() = state.clone();
        Ok(())
    }
}
