//! External-client grants: a person at a terminal gives a program outside `cpt run`
//! (such as an IDE agent speaking MCP) a scoped token bound to one compartment, one
//! destination (the external LLM or environment that receives returned data), an optional
//! role, a mode (`tools`, `delegate` or `both`) and an expiry.
//!
//! Because data returned to an external client leaves cpt's provenance tracking, every
//! direct tool response is judged as egress to `destination` under the compartment's
//! label, optional role, and every origin owner the response carries. Confined delegation
//! (`delegate`) runs inside `cpt run` and gates the returned answer with both origin
//! checks and cpt's `send` filter before anything crosses back out.
//!
//! Like `cpt::console`, only the secret's SHA-256 is stored on disk. Unlike `cpt::console`,
//! an external grant never grants person authority.

use crate::label::{CompartmentId, Label};
use crate::origin::Origin;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub const ENV: &str = "CPT_EXTERNAL_GRANT";
const DIR: &str = "external-grants";
/// Longest an external client grant may last (hours).
pub const MAX_HOURS: u64 = 168;
/// Default lifetime when `--hours` is omitted.
pub const DEFAULT_HOURS: u64 = 12;
const MAX_GRANT_BYTES: u64 = 64 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Tools,
    Delegate,
    Both,
}

impl Mode {
    pub fn allows_tools(self) -> bool {
        matches!(self, Mode::Tools | Mode::Both)
    }

    pub fn allows_delegate(self) -> bool {
        matches!(self, Mode::Delegate | Mode::Both)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Tools => "tools",
            Mode::Delegate => "delegate",
            Mode::Both => "both",
        }
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "tools" => Ok(Mode::Tools),
            "delegate" => Ok(Mode::Delegate),
            "both" => Ok(Mode::Both),
            other => Err(format!("invalid mode {other:?}: expected tools, delegate, or both")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub sha256: String,
    /// The managed tree this grant belongs to (canonical).
    pub root: PathBuf,
    pub compartment: CompartmentId,
    /// The external LLM/environment that receives returned data (checked as egress).
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub mode: Mode,
    pub by: String,
    pub created: u64,
    pub expires: u64,
}

fn now() -> u64 {
    u64::try_from(crate::clock::now_unix()).unwrap_or(0)
}

fn path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

fn valid_id(id: &str) -> bool {
    id.starts_with("e-") && id.len() > 2 && id[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `s` is a valid destination name for an external client grant.
pub fn valid_destination(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with(':')
        && !s.ends_with(':')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

/// Issue a scoped grant for an external MCP client (the caller verified a person is at the
/// terminal). Returns the stored grant record and the one-time token (`<id>.<secret>`).
#[allow(clippy::too_many_arguments)]
pub fn grant(
    root: &Path,
    state: &Path,
    compartment: &CompartmentId,
    destination: &str,
    role: Option<&str>,
    mode: Mode,
    hours: u64,
    by: &str,
) -> Result<(Grant, String), String> {
    if !(1..=MAX_HOURS).contains(&hours) {
        return Err(format!("a grant lasts 1 to {MAX_HOURS} hours"));
    }
    if !valid_destination(destination) {
        return Err(format!("invalid destination {destination:?}: use 1..=128 ASCII letters, digits, -, _, ., or : (not starting/ending with :)"));
    }
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let dir = crate::run::compartments(&root)?
        .into_iter()
        .find(|(id, _)| id == compartment)
        .map(|(_, d)| d)
        .ok_or_else(|| format!("compartment '{compartment}' is not in {}", root.display()))?;
    let label = crate::label::read(&dir)?;
    if !crate::expiry::open_now(&root, &label)? {
        return Err(format!("compartment '{compartment}' is not open"));
    }
    if let Some(r) = role {
        if r.is_empty() || r.contains(':') {
            return Err(format!("invalid role {r:?}: use a role name defined in compartment '{compartment}'"));
        }
        label.role(r)?;
    }
    let id = format!("e-{}", cpt_client::random_hex(6)?);
    let secret = cpt_client::random_hex(32)?;
    let t = now();
    let g = Grant {
        id: id.clone(),
        sha256: crate::audit::sha256_hex(secret.as_bytes()),
        root: root.clone(),
        compartment: compartment.clone(),
        destination: destination.to_owned(),
        role: role.map(str::to_owned),
        mode,
        by: by.to_owned(),
        created: t,
        expires: t + hours * 3600,
    };
    let dir = state.join(DIR);
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = path(state, &id);
    let body = serde_json::to_string_pretty(&g).map_err(|e| e.to_string())?;
    cpt_client::files::create_new_private(&p, body.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
    if let Err(e) = crate::audit::append(
        &root,
        &json!({
            "tool": "cpt mcp",
            "access": "person",
            "event": "external-grant",
            "grant": id,
            "compartment": compartment,
            "destination": destination,
            "role": role,
            "mode": mode.as_str(),
            "by": by,
            "hours": hours,
            "allowed": true,
        }),
    ) {
        let _ = std::fs::remove_file(&p);
        return Err(e);
    }
    Ok((g, format!("{id}.{secret}")))
}

/// Verify an external client token (`<id>.<secret>`) against live state. Fails closed with
/// a generic error so callers cannot probe grant IDs or expiry reasons.
pub fn verify(state: &Path, token: &str) -> Result<Grant, String> {
    const BAD: &str = "external grant is invalid, expired, or revoked";
    let (id, secret) = token.split_once('.').ok_or(BAD)?;
    if !valid_id(id) || secret.is_empty() {
        return Err(BAD.into());
    }
    let text = cpt_client::files::read_text_at_most(&path(state, id), MAX_GRANT_BYTES).map_err(|_| BAD)?;
    let g: Grant = serde_json::from_str(&text).map_err(|_| BAD)?;
    if g.id != id {
        return Err(BAD.into());
    }
    let given = crate::audit::sha256_hex(secret.as_bytes());
    let diff = given.bytes().zip(g.sha256.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y));
    if given.len() != g.sha256.len() || diff != 0 {
        return Err(BAD.into());
    }
    if g.expires <= now() {
        return Err(BAD.into());
    }
    if !g.root.join(crate::ROOT_FILE).is_file() {
        return Err(BAD.into());
    }
    Ok(g)
}

fn audit_revoke(root: Option<&Path>, stored: Option<&Grant>, id: &str, by: &str) -> Result<(), String> {
    let event = json!({
        "tool": "cpt mcp",
        "access": "person",
        "event": "external-revoke",
        "grant": id,
        "compartment": stored.map(|g| &g.compartment),
        "destination": stored.map(|g| g.destination.as_str()),
        "by": by,
        "allowed": true,
    });
    if let Some(r) = root {
        crate::audit::append(r, &event)?;
    } else if let Some(r) = stored.map(|g| g.root.as_path()).filter(|r| r.join(crate::ROOT_FILE).is_file()) {
        crate::audit::append(r, &event)?;
    }
    Ok(())
}

/// Revoke grant `id`. Returns `true` if a grant file was removed.
pub fn revoke(root: Option<&Path>, state: &Path, id: &str, by: &str) -> Result<bool, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} is not an external grant"));
    }
    let p = path(state, id);
    if !p.is_file() {
        return Ok(false);
    }
    let stored: Option<Grant> = cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).ok().and_then(|s| serde_json::from_str(&s).ok());
    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    audit_revoke(root, stored.as_ref(), id, by)?;
    Ok(true)
}

/// Revoke every active external grant matching `compartment` (or all grants when `None`).
/// Returns the revoked grant IDs, sorted.
pub fn revoke_matching(root: Option<&Path>, state: &Path, compartment: Option<&CompartmentId>, by: &str) -> Result<Vec<String>, String> {
    let Ok(rd) = std::fs::read_dir(state.join(DIR)) else { return Ok(Vec::new()) };
    let mut revoked = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let Ok(g) = cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).map_err(|_| ()).and_then(|s| serde_json::from_str::<Grant>(&s).map_err(|_| ()))
        else {
            continue;
        };
        if compartment.is_some_and(|c| &g.compartment != c) {
            continue;
        }
        std::fs::remove_file(&p).map_err(|err| format!("{}: {err}", p.display()))?;
        audit_revoke(root, Some(&g), &g.id, by)?;
        revoked.push(g.id);
    }
    revoked.sort();
    Ok(revoked)
}

/// Active external grants (expired ones are removed on read).
pub fn list(state: &Path) -> Vec<Grant> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(state.join(DIR)) else { return out };
    let t = now();
    for e in rd.flatten() {
        let Ok(g) =
            cpt_client::files::read_text_at_most(&e.path(), MAX_GRANT_BYTES).map_err(|_| ()).and_then(|s| serde_json::from_str::<Grant>(&s).map_err(|_| ()))
        else {
            continue;
        };
        if g.expires <= t {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        out.push(g);
    }
    out.sort_by_key(|g| g.created);
    out
}

/// Distinct origin owner compartments (other than `own`) whose current label does NOT allow
/// egress to `destination`. Fails closed if an owner's folder or label cannot be read.
pub fn check_origins_for_destination(root: &Path, own: &CompartmentId, destination: &str, origins: &Origin) -> Result<Vec<String>, String> {
    let owners: BTreeSet<&CompartmentId> = origins.iter().map(|s| &s.owner).filter(|o| *o != own).collect();
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    let mut all = crate::run::discover_compartments(root, std::convert::identity)?;
    let mut blocked = Vec::new();
    for owner in owners {
        let (_, label) = all.remove(owner).ok_or_else(|| format!("data came from '{owner}', whose folder is gone"))?;
        if !label.allow.iter().any(|entry| crate::label::covers(entry, destination)) {
            blocked.push(owner.to_string());
        }
    }
    Ok(blocked)
}

/// Verify whether data from `label` (with optional `role` and carried `origins`) may leave
/// cpt to `destination`.
pub fn check_destination(root: &Path, label: &Label, role: Option<&str>, destination: &str, origins: &Origin) -> Result<(), String> {
    if !label.allow.iter().any(|a| crate::label::covers(a, destination)) {
        return Err(format!("compartment '{}' does not allow egress to '{destination}'", label.compartment));
    }
    if let Some(r) = role {
        let role = label.role(r)?;
        let role_ok = match (&role.llms, &role.connections) {
            (None, None) => true,
            (Some(l), None) => l.iter().any(|n| crate::label::narrows_to(n, destination)),
            (None, Some(c)) => c.iter().any(|n| crate::label::narrows_to(n, destination)),
            (Some(l), Some(c)) => l.iter().chain(c.iter()).any(|n| crate::label::narrows_to(n, destination)),
        };
        if !role_ok {
            return Err(format!("role '{r}' of compartment '{}' does not allow egress to '{destination}'", label.compartment));
        }
    }
    let blocked = check_origins_for_destination(root, &label.compartment, destination, origins)?;
    if !blocked.is_empty() {
        return Err(format!("data carries content from {} which does not allow egress to '{destination}'", blocked.join(", ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::origin::Source;

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let root = base.join("tree");
        let state = base.join("state");
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::create_dir_all(root.join("beta")).unwrap();
        std::fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        std::fs::write(
            root.join("alpha/.label.toml"),
            "compartment = \"alpha\"\nallow = [\"agy\", \"local-llm\"]\n\n[role.reader]\nllms = [\"agy\"]\nwrite = []\nshell = false\n\n[role.local]\nllms = [\"local-llm\"]\n",
        )
        .unwrap();
        std::fs::write(root.join("beta/.label.toml"), "compartment = \"beta\"\nallow = [\"local-llm\"]\n").unwrap();
        (d, root, state)
    }

    #[test]
    fn grant_verify_list_and_revoke_round_trip() {
        let (_d, root, state) = setup();
        let alpha = CompartmentId::new("alpha").unwrap();
        let (g, token) = grant(&root, &state, &alpha, "agy", Some("reader"), Mode::Both, 2, "person:test").unwrap();
        assert!(g.id.starts_with("e-"));
        assert_eq!(g.compartment, alpha);
        assert_eq!(g.destination, "agy");
        assert_eq!(g.role.as_deref(), Some("reader"));
        assert_eq!(g.mode, Mode::Both);

        // Plaintext secret is never written to disk.
        let secret = token.split_once('.').unwrap().1;
        let stored = std::fs::read_to_string(path(&state, &g.id)).unwrap();
        assert!(!stored.contains(secret));

        let verified = verify(&state, &token).unwrap();
        assert_eq!(verified.id, g.id);
        assert!(verify(&state, &format!("{}.deadbeef", g.id)).is_err());
        assert!(verify(&state, "bad-token").is_err());
        assert_eq!(list(&state).len(), 1);

        assert!(revoke(Some(&root), &state, &g.id, "person:test").unwrap());
        assert!(verify(&state, &token).is_err());
        assert!(list(&state).is_empty());
        assert!(!revoke(Some(&root), &state, &g.id, "person:test").unwrap());
    }

    #[test]
    fn grant_validates_inputs_and_expiry() {
        let (_d, root, state) = setup();
        let alpha = CompartmentId::new("alpha").unwrap();
        assert!(grant(&root, &state, &alpha, "agy", None, Mode::Both, 0, "person:t").is_err());
        assert!(grant(&root, &state, &alpha, "agy", None, Mode::Both, MAX_HOURS + 1, "person:t").is_err());
        assert!(grant(&root, &state, &alpha, "bad dest", None, Mode::Both, 1, "person:t").is_err());
        assert!(grant(&root, &state, &alpha, ":agy", None, Mode::Both, 1, "person:t").is_err());
        assert!(grant(&root, &state, &alpha, "agy", Some("read-only:alpha:reader"), Mode::Both, 1, "person:t").is_err());
        assert!(grant(&root, &state, &alpha, "agy", Some("missing"), Mode::Both, 1, "person:t").is_err());

        // Expired grant is rejected and cleaned up by list.
        let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
        let p = path(&state, &g.id);
        let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        expired.expires = now().saturating_sub(1);
        std::fs::write(&p, serde_json::to_string(&expired).unwrap()).unwrap();
        assert!(verify(&state, &token).is_err());
        assert!(list(&state).is_empty());
    }

    #[test]
    fn destination_role_and_origin_checks() {
        let (_d, root, _state) = setup();
        let alpha = crate::label::read(&root.join("alpha")).unwrap();
        let beta = crate::label::read(&root.join("beta")).unwrap();
        let empty = Origin::new();

        assert!(check_destination(&root, &alpha, None, "agy", &empty).is_ok());
        assert!(check_destination(&root, &alpha, Some("reader"), "agy", &empty).is_ok());
        assert!(check_destination(&root, &alpha, Some("local"), "agy", &empty).is_err());
        assert!(check_destination(&root, &beta, None, "agy", &empty).is_err());

        let mut from_beta = Origin::new();
        from_beta.insert(Source { owner: CompartmentId::new("beta").unwrap(), agreement: "nda".into() });
        let err = check_destination(&root, &alpha, None, "agy", &from_beta).unwrap_err();
        assert!(err.contains("beta"), "{err}");
        assert!(check_destination(&root, &alpha, None, "local-llm", &from_beta).is_ok());
    }

    #[test]
    fn revoke_matching_filters_by_compartment_and_all() {
        let (_d, root, state) = setup();
        let alpha = CompartmentId::new("alpha").unwrap();
        let beta = CompartmentId::new("beta").unwrap();
        let (ga1, _) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
        let (ga2, _) = grant(&root, &state, &alpha, "local-llm", None, Mode::Tools, 1, "person:t").unwrap();
        let (gb, _) = grant(&root, &state, &beta, "local-llm", None, Mode::Delegate, 1, "person:t").unwrap();

        let mut removed_alpha = revoke_matching(Some(&root), &state, Some(&alpha), "person:t").unwrap();
        removed_alpha.sort();
        let mut expected_alpha = vec![ga1.id, ga2.id];
        expected_alpha.sort();
        assert_eq!(removed_alpha, expected_alpha);

        let left = list(&state);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, gb.id);

        let removed_all = revoke_matching(Some(&root), &state, None, "person:t").unwrap();
        assert_eq!(removed_all, vec![gb.id]);
        assert!(list(&state).is_empty());
    }

    #[test]
    fn valid_destination_accepts_names_and_rejects_bad_chars() {
        assert!(valid_destination("agy"));
        assert!(valid_destination("claude-ai:google-drive"));
        assert!(valid_destination("llm_v2.example"));
        assert!(!valid_destination(""));
        assert!(!valid_destination(":agy"));
        assert!(!valid_destination("agy:"));
        assert!(!valid_destination("a b"));
        assert!(!valid_destination("a/b"));
        assert!(!valid_destination(&"a".repeat(129)));
    }
}
