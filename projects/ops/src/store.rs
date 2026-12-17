//! Persistence layer for `cpt-ops`: operator-scoped CAS store and in-memory test store.

use crate::model::OpsState;
use cpt_client::{Cpt, OPERATOR};
use serde_json::json;
use std::cell::RefCell;

const STATE_KEY: &str = "ledger/state";
const LEASE_KEY: &str = "lease/tick";
const MAX_CAS_RETRIES: usize = 8;

/// Storage abstraction so reconciliation and self-healing can be tested deterministically.
pub trait StateStore {
    fn acquire_lease(&self, holder: &str, now: i64, ttl: i64) -> Result<bool, String>;
    fn release_lease(&self, holder: &str) -> Result<(), String>;
    fn load_versioned(&self) -> Result<(OpsState, i64), String>;
    fn cas_state(&self, state: &OpsState, expected_version: i64) -> Result<Option<i64>, String>;

    fn load_state(&self) -> Result<OpsState, String> {
        Ok(self.load_versioned()?.0)
    }
}

/// Atomically read-modify-write [`OpsState`] using compare-and-swap retries to prevent lost updates.
pub fn update_state(store: &dyn StateStore, mut f: impl FnMut(&mut OpsState) -> Result<(), String>) -> Result<OpsState, String> {
    for _ in 0..MAX_CAS_RETRIES {
        let (mut state, version) = store.load_versioned()?;
        f(&mut state)?;
        if store.cas_state(&state, version)?.is_some() {
            return Ok(state);
        }
    }
    Err("ops store state CAS conflict after retries".into())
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

    fn load_versioned(&self) -> Result<(OpsState, i64), String> {
        let kv = self.store.get(STATE_KEY).map_err(|e| format!("ops store load: {e}"))?;
        match kv.value {
            None => Ok((OpsState::default(), 0)),
            Some(v) => {
                let state: OpsState = serde_json::from_value(v).map_err(|e| format!("ops store corrupt state: {e}"))?;
                Ok((state, kv.version))
            }
        }
    }

    fn cas_state(&self, state: &OpsState, expected_version: i64) -> Result<Option<i64>, String> {
        let v = serde_json::to_value(state).map_err(|e| format!("ops state serialize: {e}"))?;
        self.store.cas(STATE_KEY, &v, expected_version).map_err(|e| format!("ops store save: {e}"))
    }
}

/// Deterministic in-memory store for unit tests with CAS version tracking.
#[derive(Default)]
pub struct InMemoryStore {
    state: RefCell<OpsState>,
    version: RefCell<i64>,
    lease_holder: RefCell<Option<(String, i64)>>,
}

impl InMemoryStore {
    pub fn new(initial: OpsState) -> Self {
        Self { state: RefCell::new(initial), version: RefCell::new(0), lease_holder: RefCell::new(None) }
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

    fn load_versioned(&self) -> Result<(OpsState, i64), String> {
        Ok((self.state.borrow().clone(), *self.version.borrow()))
    }

    fn cas_state(&self, state: &OpsState, expected_version: i64) -> Result<Option<i64>, String> {
        let mut ver = self.version.borrow_mut();
        if *ver != expected_version {
            return Ok(None);
        }
        *self.state.borrow_mut() = state.clone();
        *ver += 1;
        Ok(Some(*ver))
    }
}
