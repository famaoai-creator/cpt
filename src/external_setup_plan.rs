//! The high-level setup of one external MCP client grant.
//!
//! This is the one implementation behind `cpt mcp grant`, its dry run, and a queued setup
//! proposal. A proposal carries the choices and the validation snapshot the person saw; applying
//! it validates everything again and refuses to proceed when any of that snapshot changed.

use crate::external_setup::{Installed, Place, Planned, SkillInstallResult};
use crate::label::CompartmentId;
use cpt_adapter::external_clients::HostPaths;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Shown in place of a grant's token once it is stored for the client.
pub const STORED_TOKEN: &str = "<stored-for-the-client>";
/// Payload of a queued MCP setup proposal (never a command output of its own).
pub const SETUP_SCHEMA: &str = "cpt.mcp-setup/1";
/// The payload is kept small enough to read and diff as one queue entry.
pub const MAX_SETUP_PROPOSAL_BYTES: usize = 16 * 1024;

/// Every choice of `cpt mcp grant`, already normalized (`token_storage` included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantSetupRequest {
    pub compartment: String,
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub mode: crate::external::Mode,
    pub profile: crate::external::Profile,
    pub hours: u64,
    /// Lifetime in minutes when `--minutes` was given instead of `--hours`
    /// (under an hour is allowed); `hours` then only carries the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u64>,
    /// A file the person named for the token (`--token-file`, no client config is
    /// written). Never part of a proposal: proposals require a client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    pub server_name: String,
    pub token_storage: crate::external::TokenStorage,
    #[serde(default)]
    pub install_skill: bool,
    #[serde(default)]
    pub force: bool,
}

impl GrantSetupRequest {
    /// The grant lifetime in seconds, from `--minutes` when given, else `--hours`.
    pub fn lifetime_seconds(&self) -> u64 {
        match self.minutes {
            Some(m) => m.saturating_mul(60),
            None => self.hours.saturating_mul(3600),
        }
    }
}

/// What applying a proposal must find exactly as it was when proposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupExpectation {
    pub root: PathBuf,
    pub state_dir: PathBuf,
    pub label_sha256: String,
    pub direct_egress_allowed: bool,
    pub note: Option<String>,
    pub exe: PathBuf,
    pub env: BTreeMap<String, String>,
    pub mcp_args: Vec<String>,
    pub config_path: Option<PathBuf>,
    pub config_sha256: Option<String>,
    pub replaces: Option<String>,
    pub skill: Option<Value>,
    pub spec_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupPayload {
    schema: String,
    request: GrantSetupRequest,
    expect: SetupExpectation,
}

/// A validated setup, ready to preview or execute.
pub struct Prepared {
    pub request: GrantSetupRequest,
    compartment: CompartmentId,
    client: Option<&'static cpt_adapter::external_clients::ExternalClientSpec>,
    host: Option<HostPaths>,
    planned: Option<Planned>,
    skill_preview: Option<SkillInstallResult>,
    root: PathBuf,
    state_dir: PathBuf,
    label_sha256: String,
    direct_egress_allowed: bool,
    note: Option<String>,
    exe: PathBuf,
    env: BTreeMap<String, String>,
    mcp_args: Vec<String>,
}

impl Prepared {
    /// The canonical managed root this setup was validated against.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The validated compartment.
    pub fn compartment(&self) -> &CompartmentId {
        &self.compartment
    }

    fn place<'a>(&'a self, state: &'a Path, path_env: Option<&'a std::ffi::OsStr>) -> Option<Place<'a>> {
        match (&self.client, &self.host) {
            (Some(spec), Some(host)) => Some(Place { spec, host, state, server_name: &self.request.server_name, path_env }),
            _ => None,
        }
    }

    /// The snapshot a queued proposal pins.
    pub fn expectation(&self) -> SetupExpectation {
        SetupExpectation {
            root: self.root.clone(),
            state_dir: self.state_dir.clone(),
            label_sha256: self.label_sha256.clone(),
            direct_egress_allowed: self.direct_egress_allowed,
            note: self.note.clone(),
            exe: self.exe.clone(),
            env: self.env.clone(),
            mcp_args: self.mcp_args.clone(),
            config_path: self.planned.as_ref().map(|p| p.path.clone()),
            config_sha256: self.planned.as_ref().and_then(|p| p.sha256.clone()),
            replaces: self.planned.as_ref().and_then(|p| p.replaces.clone()),
            skill: self.skill_preview.as_ref().map(|s| json!(s)),
            spec_sha256: self.client.map(|spec| crate::audit::sha256_hex(format!("{spec:?}").as_bytes())),
        }
    }

    /// The payload stored in a queued proposal.
    pub fn proposal_payload(&self) -> Result<String, String> {
        if self.request.client.is_none() {
            return Err("an MCP setup proposal needs --client <id>: without one the new token would have to be shown in the queue answer".to_owned());
        }
        let payload = SetupPayload { schema: SETUP_SCHEMA.to_owned(), request: self.request.clone(), expect: self.expectation() };
        let text = serde_json::to_string(&payload).map_err(|e| format!("the MCP setup proposal cannot be written as JSON: {e}"))?;
        if text.len() > MAX_SETUP_PROPOSAL_BYTES {
            return Err(format!("the MCP setup proposal is over {} bytes", MAX_SETUP_PROPOSAL_BYTES));
        }
        Ok(text)
    }

    /// The dry-run result of `cpt mcp grant` (`cpt.mcp-grant/1`).
    pub fn dry_run_json(&self) -> Value {
        let mut env_preview = self.env.clone();
        match self.request.token_storage {
            crate::external::TokenStorage::GrantFile => {
                let shown = match &self.request.token_file {
                    Some(p) => p.display().to_string(),
                    None => self.state_token_placeholder(),
                };
                env_preview.insert(crate::external::FILE_ENV.to_owned(), shown);
            }
            crate::external::TokenStorage::Keychain => {
                env_preview.insert(crate::external::KEYRING_ENV.to_owned(), "<grant>".to_owned());
            }
            crate::external::TokenStorage::Inline => {
                env_preview.insert(crate::external::ENV.to_owned(), "<redacted-dry-run>".to_owned());
            }
        };
        let now = u64::try_from(crate::clock::now_unix()).unwrap_or(0);
        self.output_json(
            json!("dry-run"),
            json!("<redacted-dry-run>"),
            true,
            self.request.lifetime_seconds() + now,
            None,
            None,
            self.skill_preview.as_ref(),
            env_preview,
        )
    }

    fn state_token_placeholder(&self) -> String {
        // Only a shape for the person to read; no grant id exists in a dry run.
        self.state_dir.join("external-grants/<grant>.token").display().to_string()
    }

    #[allow(clippy::too_many_arguments)]
    fn output_json(
        &self,
        grant: Value,
        token: Value,
        dry_run: bool,
        expires: u64,
        grant_file: Option<&Path>,
        installed: Option<&Installed>,
        installed_skill: Option<&SkillInstallResult>,
        env: BTreeMap<String, String>,
    ) -> Value {
        json!({
            "grant": grant,
            "token": token,
            "dry_run": dry_run,
            "token_storage": self.request.token_storage.as_str(),
            "grant_file": grant_file,
            "install_method": installed.map(|d| d.method),
            "compartment": self.compartment,
            "destination": self.request.destination,
            "role": self.request.role,
            "mode": self.request.mode.as_str(),
            "profile": self.request.profile.as_str(),
            "root": self.root,
            "expires": expires,
            "direct_egress_allowed": self.direct_egress_allowed,
            "note": self.note,
            "client": self.client.map(|c| c.id),
            "server_name": self.client.map(|_| &self.request.server_name),
            "installed_config": installed.map(|d| &d.path).or_else(|| self.planned.as_ref().map(|p| &p.path).filter(|_| dry_run)),
            "replaced_grant": installed.and_then(|d| d.replaces.as_ref()).or_else(|| self.planned.as_ref().and_then(|p| p.replaces.as_ref()).filter(|_| dry_run)),
            "installed_skill": installed_skill,
            "mcp_config": {
                "command": self.exe,
                "args": self.mcp_args,
                "env": env,
            },
        })
    }
}

/// Validate a setup exactly as execution does, without writing state or client files.
pub fn prepare(mut request: GrantSetupRequest, root: &Path, state: &Path, config: Option<&Path>) -> Result<Prepared, String> {
    let id = CompartmentId::new(&request.compartment)?;
    let client = match &request.client {
        Some(id) => Some(cpt_adapter::external_clients::find_client(id).ok_or_else(|| {
            let ids: Vec<&str> = cpt_adapter::external_clients::clients().iter().map(|c| c.id).collect();
            format!("unknown client {id:?}; expected one of: {}", ids.join(", "))
        })?),
        None => None,
    };
    if request.install_skill && client.is_none() {
        return Err("--install-skill requires --client <id>".to_owned());
    }
    if request.force && !request.install_skill {
        return Err("--force requires --install-skill".to_owned());
    }
    if request.token_file.is_some() && client.is_some() {
        return Err("--token-file is for issuing without a client; with --client the token storage is chosen by --token-storage".to_owned());
    }
    if request.token_file.is_some() && request.token_storage != crate::external::TokenStorage::GrantFile {
        return Err("--token-file stores the token in that file; do not combine it with another --token-storage".to_owned());
    }
    let host = if client.is_some() { Some(crate::external_setup::host_paths()?) } else { None };
    let path_env = std::env::var_os("PATH");
    let place = match (client, host.as_ref()) {
        (Some(spec), Some(host)) => Some(Place { spec, host, state, server_name: &request.server_name, path_env: path_env.as_deref() }),
        _ => None,
    };
    let planned = place.as_ref().map(|at| crate::external_setup::validate_mcp_target(at, &id)).transpose()?;
    let skill_preview = match place.as_ref().filter(|_| request.install_skill) {
        Some(at) => Some(crate::external_setup::install_skill(at.spec, at.host, state, request.force, true)?),
        None => None,
    };
    let (canon_root, label) = crate::external::validate_grant_lifetime(root, &id, &request.destination, request.role.as_deref(), request.lifetime_seconds())?;
    if let Some(token_file) = &request.token_file {
        // The token must not land inside the managed tree, where compartment files
        // are read and shared, nor replace anything that is already there.
        let parent = token_file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent = parent.canonicalize().map_err(|e| format!("--token-file {}: {e}", token_file.display()))?;
        if parent.starts_with(&canon_root) {
            return Err("--token-file must be outside the managed tree: a token inside it could be read as compartment data".to_owned());
        }
        if token_file.symlink_metadata().is_ok() {
            return Err(format!("--token-file {} already exists; it is never replaced", token_file.display()));
        }
        // The agent reads the file from a folder of its own, so name it absolutely.
        let name = token_file.file_name().ok_or_else(|| format!("--token-file {}: no file name", token_file.display()))?;
        request.token_file = Some(parent.join(name));
    }
    let dir = crate::run::compartments(&canon_root)?
        .into_iter()
        .find(|(c, _)| c == &id)
        .map(|(_, d)| d)
        .ok_or_else(|| format!("compartment '{id}' is not in {}", canon_root.display()))?;
    let label_text = crate::label::read_text(&dir).map_err(crate::label::unread(&dir))?;
    let label_sha256 = crate::audit::sha256_hex(label_text.as_bytes());
    let direct_egress_allowed =
        crate::external::check_destination(&canon_root, &label, request.role.as_deref(), &request.destination, &crate::Origin::new()).is_ok();
    let blocked = config.and_then(|config| match crate::connect::Connections::load(config) {
        Ok(connections) => connections.blocked(&label),
        Err(_) => Some(
            "connections.toml cannot be loaded: delegate and cpt guide will fail until it is fixed (cpt connections list shows the error locally)".to_owned(),
        ),
    });
    let note = match (direct_egress_allowed, request.mode) {
        (false, crate::external::Mode::Tools) => Some(format!(
            "compartment '{id}' does not allow direct egress to '{}', and --mode tools omits delegate; add '{}' to allow or reissue with --mode both/delegate",
            request.destination, request.destination
        )),
        (false, _) if blocked.is_some() => Some(format!("direct tool egress to '{}' is currently refused by compartment '{id}'", request.destination)),
        (false, _) => Some(format!(
            "direct tool egress to '{}' is currently refused by compartment '{id}'; Bridge 1 (delegate) can still run tasks inside cpt",
            request.destination
        )),
        _ => None,
    };
    let note = match (note, blocked) {
        (Some(n), Some(b)) => Some(format!("{n}; {b}")),
        (n, b) => n.or(b),
    };
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the cpt binary: {e}"))?;
    if request.token_storage == crate::external::TokenStorage::Keychain {
        crate::external::keyring_backend()?;
    }
    // The client starts cpt from a folder of its own, so these are absolute.
    let mut env = BTreeMap::new();
    for (key, dir) in [("CPT_CONFIG_DIR", config.map(Path::to_path_buf)), ("CPT_STATE_DIR", Some(state.to_path_buf()))] {
        if let (true, Some(dir)) = (std::env::var_os(key).is_some_and(|v| !v.is_empty()), dir) {
            env.insert(key.to_owned(), dir.display().to_string());
        }
    }
    for key in ["CPT_SECRET_BACKEND", "CPT_FILE_SECRETS"] {
        if let Some(val) = std::env::var(key).ok().filter(|v| !v.is_empty()) {
            env.insert(key.to_owned(), val);
        }
    }
    let mut mcp_args = vec!["mcp".to_owned(), "--external".to_owned()];
    if request.profile != crate::external::Profile::Full {
        mcp_args.push("--profile".to_owned());
        mcp_args.push(request.profile.as_str().to_owned());
    }
    Ok(Prepared {
        request,
        compartment: id,
        client,
        host,
        planned,
        skill_preview,
        root: canon_root,
        state_dir: state.to_path_buf(),
        label_sha256,
        direct_egress_allowed,
        note,
        exe,
        env,
        mcp_args,
    })
}

/// Issue the grant and install the client entry and optional skill. On a failure after the
/// grant exists, both are rolled back as `cpt mcp grant` has always done.
pub fn execute(prepared: &Prepared, by: &str, proposal: Option<&str>) -> Result<Value, String> {
    let state = prepared.state_dir.as_path();
    let path_env = std::env::var_os("PATH");
    let place = prepared.place(state, path_env.as_deref());
    let req = &prepared.request;
    let (g, token) = crate::external::grant_lifetime(
        &prepared.root,
        state,
        &prepared.compartment,
        &req.destination,
        req.role.as_deref(),
        req.mode,
        req.lifetime_seconds(),
        by,
    )?;
    let mut env = prepared.env.clone();
    let mut installed: Option<Installed> = None;
    let set_up = (|| -> Result<(Option<PathBuf>, Option<SkillInstallResult>), String> {
        let grant_file = match req.token_storage {
            crate::external::TokenStorage::GrantFile => {
                let p = match &req.token_file {
                    Some(named) => {
                        crate::external::write_token_to(named, &token)?;
                        named.clone()
                    }
                    None => crate::external::write_token_file(state, &g.id, &token)?,
                };
                env.insert(crate::external::FILE_ENV.to_owned(), p.display().to_string());
                Some(p)
            }
            crate::external::TokenStorage::Keychain => {
                env.insert(crate::external::KEYRING_ENV.to_owned(), crate::external::write_token_keyring(state, &g.id, &token)?);
                None
            }
            crate::external::TokenStorage::Inline => {
                env.insert(crate::external::ENV.to_owned(), token.clone());
                None
            }
        };
        let Some(at) = &place else { return Ok((grant_file, None)) };
        // Only a reviewed proposal pins the entire config. Independent direct
        // installs merge their entries under the existing edit lock.
        let planned = proposal.map(|_| prepared.planned.as_ref().ok_or("missing client configuration snapshot")).transpose()?;
        let done = installed.insert(crate::external_setup::install_mcp(
            at,
            &prepared.compartment,
            planned,
            &prepared.exe.to_string_lossy(),
            &prepared.mcp_args,
            &env,
        )?);
        let skill = if req.install_skill { Some(crate::external_setup::install_skill(at.spec, at.host, state, req.force, false)?) } else { None };
        let mut event = json!({
            "tool": "cpt mcp",
            "access": "person",
            "event": "external-client-install",
            "grant": g.id,
            "replaces": done.replaces,
            "client": at.spec.id,
            "server_name": req.server_name,
            "token_storage": req.token_storage.as_str(),
            "install_method": done.method,
            "config_path": done.path,
            "skill_status": skill.as_ref().map(|r| r.status),
            "by": by,
            "allowed": true,
        });
        if let Some(p) = proposal {
            event["proposal"] = json!(p);
        }
        crate::audit::append(&prepared.root, &event)?;
        if let Some(old) = &done.replaces {
            crate::external::revoke(None, state, old, by)?;
        }
        Ok((grant_file, skill))
    })();
    let (grant_file, installed_skill) = match set_up {
        Ok(x) => x,
        Err(e) => {
            if let Some(named) = &req.token_file {
                // The grant is being rolled back; do not leave its token behind.
                let _ = std::fs::remove_file(named);
            }
            let mut left: Vec<String> = Vec::new();
            if let Err(x) = crate::external::revoke(Some(&prepared.root), state, &g.id, by) {
                left.push(format!("grant {} may still be live (cpt mcp revoke {}): {x}", g.id, g.id));
            }
            if let (Some(at), Some(done)) = (&place, &installed) {
                if let Err(x) = crate::external_setup::undo_mcp(at, done) {
                    left.push(format!("the client's config still has the entry: {x}"));
                }
            }
            return Err(if left.is_empty() { e } else { format!("{e}; {}", left.join("; ")) });
        }
    };
    // A token that is already where the client reads it is not shown; neither is
    // one stored for a client-less agent (grant file, named file, or keychain).
    let shown_token = if place.is_some() || req.token_storage != crate::external::TokenStorage::Inline {
        env.entry(crate::external::ENV.to_owned()).and_modify(|v| *v = STORED_TOKEN.to_owned());
        STORED_TOKEN
    } else {
        token.as_str()
    };
    Ok(prepared.output_json(json!(g.id), json!(shown_token), false, g.expires, grant_file.as_deref(), installed.as_ref(), installed_skill.as_ref(), env))
}

fn parse_payload(text: &str) -> Result<SetupPayload, String> {
    if text.len() > MAX_SETUP_PROPOSAL_BYTES {
        return Err(format!("the MCP setup proposal is over {} bytes", MAX_SETUP_PROPOSAL_BYTES));
    }
    let payload: SetupPayload = serde_json::from_str(text).map_err(|e| format!("the MCP setup proposal does not parse: {e}"))?;
    if payload.schema != SETUP_SCHEMA {
        return Err("the MCP setup proposal is not cpt.mcp-setup/1".to_owned());
    }
    Ok(payload)
}

/// The compartment a setup payload is for.
pub fn payload_compartment(text: &str) -> Result<String, String> {
    Ok(parse_payload(text)?.request.compartment)
}

/// The hash of the validation snapshot, stored as the proposal's base fingerprint.
pub fn payload_base_sha256(text: &str) -> Result<String, String> {
    let payload = parse_payload(text)?;
    let canonical = serde_json::to_string(&payload.expect).map_err(|e| format!("the MCP setup snapshot cannot be written as JSON: {e}"))?;
    Ok(crate::audit::sha256_hex(canonical.as_bytes()))
}

/// Validate a stored proposal against the world as it is now. Any change in the label,
/// client config, skill state, paths, or embedded environment refuses application.
pub fn prepare_proposed(text: &str, root: &Path, state: &Path, config: Option<&Path>) -> Result<Prepared, String> {
    let payload = parse_payload(text)?;
    if payload.request.client.is_none() {
        return Err("an MCP setup proposal without a client is not applied: its token would have to be shown".to_owned());
    }
    let prepared = prepare(payload.request, root, state, config)?;
    if prepared.expectation() != payload.expect {
        return Err("the MCP client setup changed since it was proposed; make a fresh dry-run or proposal and review it".to_owned());
    }
    Ok(prepared)
}

/// Apply a queued MCP setup proposal, after the caller established person authority.
pub fn apply_proposed(text: &str, root: &Path, state: &Path, config: Option<&Path>, by: &str, proposal: &str) -> Result<Value, String> {
    let prepared = prepare_proposed(text, root, state, config)?;
    execute(&prepared, by, Some(proposal))
}

/// Human-readable lines for the person's queue (no secrets; the payload never holds one).
pub fn summary_lines(text: &str) -> Result<Vec<String>, String> {
    let payload = parse_payload(text)?;
    let r = &payload.request;
    let mut lines = vec![
        format!("MCP client setup for compartment '{}'", r.compartment),
        format!("client: {} (server entry '{}')", r.client.as_deref().unwrap_or("none"), r.server_name),
        match r.minutes {
            Some(m) => format!("lifetime: {m} minutes"),
            None => format!("lifetime: {} hours", r.hours),
        },
        format!("destination: {}; mode: {}; profile: {}; hours: {}", r.destination, r.mode.as_str(), r.profile.as_str(), r.hours),
        match r.token_storage {
            crate::external::TokenStorage::GrantFile => "token storage: grant_file (the token stays in a private grant file)".to_owned(),
            crate::external::TokenStorage::Keychain => "token storage: keychain (the token stays in the OS store)".to_owned(),
            crate::external::TokenStorage::Inline => "token storage: inline (the token is written into the client config)".to_owned(),
        },
    ];
    match &r.role {
        Some(role) => lines.push(format!("role: {role}")),
        None => lines.push("role: none (the whole compartment)".to_owned()),
    }
    if let Some(path) = &payload.expect.config_path {
        lines.push(format!("client config: {}", path.display()));
    }
    if let Some(old) = &payload.expect.replaces {
        lines.push(format!("replaces grant: {old} (revoked when applied)"));
    }
    if r.install_skill {
        let status = payload.expect.skill.as_ref().and_then(|s| s["status"].as_str()).unwrap_or("planned");
        let path = payload.expect.skill.as_ref().and_then(|s| s["path"].as_str()).unwrap_or("");
        lines.push(format!("skill: {status} {path}"));
        if r.force {
            lines.push("skill force: true (a copy the person edited may be overwritten)".to_owned());
        }
    } else {
        lines.push("skill: not installed".to_owned());
    }
    lines.push(format!("cpt binary: {}", payload.expect.exe.display()));
    lines.push(format!("server arguments: {}", payload.expect.mcp_args.join(" ")));
    if payload.expect.env.is_empty() {
        lines.push("client environment: none".to_owned());
    } else {
        let env = payload.expect.env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
        lines.push(format!("client environment: {env}"));
    }
    lines.push(format!("direct egress allowed now: {}", payload.expect.direct_egress_allowed));
    if let Some(note) = &payload.expect.note {
        lines.push(format!("note: {note}"));
    }
    Ok(lines)
}
