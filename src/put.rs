//! Putting a backup generation somewhere else than a plain folder (`cpt.bundle-put/1`):
//! encrypted storage, a cloud bucket, a backup tool. cpt writes only plain folders; the
//! operator declares a program (a worker) that carries a generation from there, and removes
//! it, or one agreement's part of it, when a disposal says so.
//!
//! **The worker** is declared in the operator's `backup.toml` (`[put.<name>]`: `command`, its
//! `sha256`, required, settings in `env`, `timeout_secs`); a label's place names it
//! (`[backup.<name>] put = "<worker>"`: a person's change, as any place is). It is run with a
//! cleared environment, its settings and nothing else of the person's, and the request file
//! as its last argument; it answers one JSON object on stdout. The declaration and the run
//! are the shared worker machinery ([`crate::worker`]); a worker's own settings start with
//! `CPT_PUT_` (as cpt-bundle-put-folder reads `CPT_PUT_DIR`).
//!
//! **The contract** has two operations:
//! - `put`: the generation's folder (with its `manifest.json`), to be carried as it is.
//! - `remove`: one part of a generation (`agreements/<id>`), or the whole generation when no
//!   part is named. Removing what is not there is no error: a worker answers `ok`.
//!
//! The worker carries only what cpt hands it: it decides nothing. What may go in a generation
//! is decided before it exists (see [`crate::backup`]).

use serde::Serialize;
use serde_json::json;
use std::path::Path;

pub use crate::worker::Worker;

pub const SCHEMA: &str = "cpt.bundle-put/1";

/// A worker's own settings start with this (as cpt-bundle-put-folder reads `CPT_PUT_DIR`).
pub const OWN_SETTINGS: &str = "CPT_PUT_";

/// A part of a generation handed to a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartRef {
    pub dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
}

/// `put` generation `generation` of compartment `compartment`, written at `folder`: the
/// reference the worker gives it, if any.
#[allow(clippy::too_many_arguments)]
pub fn put(
    name: &str,
    w: &Worker,
    compartment: &str,
    generation: &str,
    folder: &Path,
    manifest_sha256: &str,
    parts: &[PartRef],
    accepted: &crate::ext::Accepted,
) -> Result<Option<String>, String> {
    let a = crate::worker::call(
        "put",
        name,
        w,
        SCHEMA,
        &json!({ "schema": SCHEMA, "op": "put", "place": name, "compartment": compartment, "generation": generation,
                 "folder": folder, "manifest_sha256": manifest_sha256, "parts": parts }),
        accepted,
    )?;
    match a["ref"].as_str() {
        None => Ok(None),
        Some(r) if crate::name::reference_ok(r) => Ok(Some(r.to_owned())),
        Some(_) => Err(format!("put worker '{name}': its ref is letters, digits and ._:/- (at most {})", crate::name::ID_MAX)),
    }
}

/// `remove` part `part` of generation `generation` there (the whole generation for `None`).
pub fn remove(name: &str, w: &Worker, compartment: &str, generation: &str, part: Option<&PartRef>, accepted: &crate::ext::Accepted) -> Result<(), String> {
    crate::worker::call(
        "put",
        name,
        w,
        SCHEMA,
        &json!({ "schema": SCHEMA, "op": "remove", "place": name, "compartment": compartment, "generation": generation,
                 "part": part.map(|p| &p.dir), "agreement": part.and_then(|p| p.agreement.as_ref()) }),
        accepted,
    )
    .map(|_| ())
}
