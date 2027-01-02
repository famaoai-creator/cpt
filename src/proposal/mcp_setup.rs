//! The proposal kind for one external MCP client setup.

use super::{add, Proposal, What};
use crate::label::CompartmentId;
use cpt_core::actor::Actor;
use serde_json::Value;
use std::path::Path;

/// Propose an external MCP client setup for `compartment`. The payload is produced by
/// `external_setup_plan::Prepared::proposal_payload` and pins the validation snapshot the
/// person saw; application validates it again before issuing anything.
pub fn propose_mcp(root: &Path, state: &Path, compartment: &CompartmentId, payload: &str, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    super::check_why(why)?;
    if crate::external_setup_plan::payload_compartment(payload)? != compartment.as_str() {
        return Err(format!("the MCP setup payload is not for compartment {compartment}"));
    }
    let base = crate::external_setup_plan::payload_base_sha256(payload)?;
    add(root, state, What::Mcp, compartment.as_str(), None, payload, base, why, by, now)
}

/// Apply a reviewed setup proposal. The caller already established the answer word; the
/// actor check is repeated here because this proposal creates external access.
pub(super) fn apply_mcp(p: &Proposal, root: &Path, state: &Path, config: &Path, by: &str, id: &str) -> Result<Value, crate::CptError> {
    if !matches!(Actor::parse(by), Actor::Operator(_)) {
        return Err("an MCP setup proposal is applied by the person at a terminal or console".into());
    }
    crate::external_setup_plan::apply_proposed(&p.text, root, state, Some(config), by, id).map_err(Into::into)
}
