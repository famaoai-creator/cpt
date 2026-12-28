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
/// Private (`0600`) file holding an external client grant token, keeping client configs secret-free.
pub const FILE_ENV: &str = "CPT_EXTERNAL_GRANT_FILE";
/// Grant ID whose secret token is kept in the OS credential store (service `cpt:external-grants...`).
pub const KEYRING_ENV: &str = "CPT_EXTERNAL_GRANT_KEYRING";
/// The variables cpt writes into a client's server entry, replaced as one when it is renewed.
pub const CLIENT_ENV: [&str; 7] = [ENV, FILE_ENV, KEYRING_ENV, "CPT_CONFIG_DIR", "CPT_STATE_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS"];
const DIR: &str = "external-grants";
const KEYRING_FILE: &str = ".keyring.json";
/// Longest an external client grant may last (hours).
pub const MAX_HOURS: u64 = 168;
/// Default lifetime when `--hours` is omitted.
pub const DEFAULT_HOURS: u64 = 12;
const MAX_GRANT_BYTES: u64 = 64 << 10;
const MAX_TOKEN_FILE_BYTES: u64 = 4096;
const MAX_KEYRING_FILE_BYTES: u64 = 1 << 20;

/// How an external client receives its grant token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenStorage {
    GrantFile,
    Keychain,
    Inline,
}

impl TokenStorage {
    pub fn as_str(self) -> &'static str {
        match self {
            TokenStorage::GrantFile => "grant_file",
            TokenStorage::Keychain => "keychain",
            TokenStorage::Inline => "inline",
        }
    }
}

impl FromStr for TokenStorage {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "grant-file" | "grant_file" => Ok(TokenStorage::GrantFile),
            "keychain" | "keyring" => Ok(TokenStorage::Keychain),
            "inline" => Ok(TokenStorage::Inline),
            other => Err(format!("invalid token storage {other:?}: expected grant-file, keychain, or inline")),
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl Grant {
    /// Only a preview. Client, storage and installation choices are not grant fields.
    pub fn renewal(&self, now: u64) -> Option<serde_json::Value> {
        let lifetime = self.expires.saturating_sub(self.created);
        if self.expires.saturating_sub(now) > (lifetime / 5).min(3600) {
            return None;
        }
        let mut args = vec![
            "mcp".to_owned(),
            "grant".into(),
            self.compartment.to_string(),
            "--destination".into(),
            self.destination.clone(),
            "--mode".into(),
            self.mode.as_str().to_owned(),
            "--hours".into(),
            (lifetime / 3600).to_string(),
        ];
        if let Some(role) = &self.role {
            args.extend(["--role".to_owned(), role.clone()]);
        }
        args.push("--dry-run".into());
        Some(json!({"people_only":true,"preview_args":args,"confirm_client_and_storage":true}))
    }
}

pub(crate) fn now() -> u64 {
    u64::try_from(crate::clock::now_unix()).unwrap_or(0)
}

fn path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

fn token_path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.token"))
}

/// Whether any external-grant environment variable is set on this process.
pub fn has_env() -> bool {
    std::env::var_os(ENV).is_some() || std::env::var_os(FILE_ENV).is_some() || std::env::var_os(KEYRING_ENV).is_some()
}

/// Where a keychain token goes on this machine, by the one rule for secrets
/// ([`crate::secrets::Backend::host`]). Refused where there is no store: call it before a
/// grant is issued.
pub fn keyring_backend() -> Result<crate::secrets::Backend, String> {
    crate::secrets::Backend::host().map_err(|_| {
        "cpt uses no credential store on this system: use --token-storage grant-file (a file only you can read), or set CPT_FILE_SECRETS=1 to keep it in cpt's own file".to_owned()
    })
}

fn use_file_keyring() -> Result<bool, String> {
    Ok(keyring_backend()? == crate::secrets::Backend::File)
}

fn keyring_file_path(state: &Path) -> PathBuf {
    state.join(DIR).join(KEYRING_FILE)
}

fn keyring_lock_path(state: &Path) -> PathBuf {
    state.join(DIR).join(".keyring.lock")
}

fn read_file_keyring(state: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let p = keyring_file_path(state);
    if !p.exists() {
        return Ok(std::collections::BTreeMap::new());
    }
    let text = cpt_client::files::read_text_at_most(&p, MAX_KEYRING_FILE_BYTES).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

fn write_file_keyring(state: &Path, map: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    let p = keyring_file_path(state);
    let body = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    cpt_client::files::replace_private(&p, body.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))
}

/// Service namespace for external-grant tokens in the OS credential store, hashed per `state`
/// when `state` is not the default state folder so isolated trees never collide.
pub fn keychain_service(state: &Path) -> String {
    let usual = cpt_client::env::home().map(|h| h.join(".local/state/cpt"));
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x, y)| x == y);
    match usual {
        Some(u) if same(state, &u) => "cpt:external-grants".to_owned(),
        _ => format!("cpt:external-grants:{}", &crate::audit::sha256_hex(state.to_string_lossy().as_bytes())[..12]),
    }
}

/// Store the grant token in the OS credential store (or private file when
/// `CPT_SECRET_BACKEND=file`). Returns the grant ID used as `CPT_EXTERNAL_GRANT_KEYRING`.
pub fn write_token_keyring(state: &Path, id: &str, token: &str) -> Result<String, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} is not an external grant"));
    }
    let dir = state.join(DIR);
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if use_file_keyring()? {
        let _lock = crate::platform::lock_file(&keyring_lock_path(state))?;
        let mut map = read_file_keyring(state)?;
        map.insert(id.to_owned(), token.trim().to_owned());
        write_file_keyring(state, &map)?;
        return Ok(id.to_owned());
    }
    let service = keychain_service(state);
    let entry = keyring::Entry::new(&service, id).map_err(|_| "cannot open OS credential store for external grant".to_owned())?;
    entry.set_password(token.trim()).map_err(|_| "cannot store external grant in OS credential store".to_owned())?;
    Ok(id.to_owned())
}

/// Read the grant token for `id` from the OS credential store (or private file when
/// `CPT_SECRET_BACKEND=file`).
pub fn read_token_keyring(state: &Path, id: &str) -> Result<Option<String>, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} is not an external grant"));
    }
    if use_file_keyring()? {
        let map = read_file_keyring(state)?;
        return Ok(map.get(id).cloned().filter(|s| !s.is_empty()));
    }
    let service = keychain_service(state);
    let entry = keyring::Entry::new(&service, id).map_err(|_| "cannot open OS credential store for external grant".to_owned())?;
    match entry.get_password() {
        Ok(v) => Ok(Some(v.trim().to_owned()).filter(|s| !s.is_empty())),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err("cannot read external grant from OS credential store".to_owned()),
    }
}

/// Best-effort removal of `id` from cpt's file, and from the OS credential store where that is
/// used: the grant may have been issued with the other one.
pub fn remove_token_keyring(state: &Path, id: &str) {
    if !valid_id(id) {
        return;
    }
    if keyring_file_path(state).exists() {
        if let Ok(_lock) = crate::platform::lock_file(&keyring_lock_path(state)) {
            if let Ok(mut map) = read_file_keyring(state) {
                if map.remove(id).is_some() {
                    let _ = write_file_keyring(state, &map);
                }
            }
        }
    }
    if use_file_keyring() != Ok(false) {
        return;
    }
    if let Ok(entry) = keyring::Entry::new(&keychain_service(state), id) {
        let _ = entry.delete_credential();
    }
}

/// Write the external grant token atomically to a private (`0600`) file under `state`.
pub fn write_token_file(state: &Path, id: &str, token: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} is not an external grant"));
    }
    let dir = state.join(DIR);
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = token_path(state, id);
    let body = format!("{}\n", token.trim());
    cpt_client::files::replace_private(&p, body.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

/// Environment variable selecting an external MCP tool profile (`full`, `read`, `work`, `minimal`).
pub const PROFILE_ENV: &str = "CPT_EXTERNAL_PROFILE";

/// Tool exposure profile for `cpt mcp --external`. A profile only narrows what the grant's
/// mode already permits; it never grants additional authority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Full,
    Read,
    Work,
    Minimal,
}

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Full => "full",
            Profile::Read => "read",
            Profile::Work => "work",
            Profile::Minimal => "minimal",
        }
    }

    pub fn allows(self, tool: &str) -> bool {
        if tool == "scope_status" {
            return true;
        }
        match self {
            Profile::Full => true,
            Profile::Read => matches!(
                tool,
                "do_plan"
                    | "briefing"
                    | "resume"
                    | "read"
                    | "listen"
                    | "list"
                    | "search"
                    | "inspect"
                    | "definitions"
                    | "knowledge_health"
                    | "kit_overview"
                    | "decisions"
                    | "agenda"
                    | "waiting"
                    | "work_list"
                    | "work_show"
                    | "work_handoff_preview"
            ),
            Profile::Work => matches!(
                tool,
                "do_plan"
                    | "kit_overview"
                    | "briefing"
                    | "resume"
                    | "read"
                    | "list"
                    | "search"
                    | "work_list"
                    | "work_show"
                    | "work_open"
                    | "work_checkpoint"
                    | "work_write"
                    | "work_evidence"
                    | "work_deliver"
                    | "work_handoff_preview"
                    | "decisions"
                    | "waiting"
                    | "raise_issue"
                    | "propose_decision"
                    | "flag_knowledge"
                    | "propose_knowledge"
                    | "propose_autonomy"
                    | "propose_mcp_setup"
                    | "propose_label_change"
                    | "propose_extension_grant"
                    | "delegate"
            ),
            Profile::Minimal => matches!(tool, "briefing" | "resume" | "read" | "search" | "list" | "delegate"),
        }
    }
}

impl FromStr for Profile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "full" => Ok(Profile::Full),
            "read" => Ok(Profile::Read),
            "work" => Ok(Profile::Work),
            "minimal" => Ok(Profile::Minimal),
            other => Err(format!("invalid profile {other:?}: expected full, read, work, or minimal")),
        }
    }
}

/// Source from which an external grant token is read on each call, enabling seamless
/// hot-reload when a token file or keyring entry is rotated for the same scope.
#[derive(Debug, Clone)]
pub enum TokenSource {
    Inline(String),
    File(PathBuf),
    Keyring(String),
}

impl TokenSource {
    /// Read the current token value using the same symlink and size checks as startup.
    pub fn read(&self, state: &Path) -> Result<String, String> {
        match self {
            TokenSource::Inline(tok) => Ok(tok.clone()),
            TokenSource::File(p) => read_token_file(p),
            TokenSource::Keyring(id) => read_token_keyring(state, id)?.ok_or_else(|| "external grant is invalid, expired, or revoked".to_owned()),
        }
    }
}

fn read_token_file(p: &Path) -> Result<String, String> {
    let file = crate::platform::open_in_place(p).map_err(|e| format!("cannot read {FILE_ENV} {}: {e}", p.display()))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("{FILE_ENV} {}: must be a regular file, not a symlink or directory", p.display()));
    }
    let bytes = cpt_client::files::read_at_most(file, MAX_TOKEN_FILE_BYTES).map_err(|e| format!("cannot read {FILE_ENV} {}: {e}", p.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{FILE_ENV} {}: token file must be valid UTF-8", p.display()))?;
    let tok = text.trim().to_owned();
    if tok.is_empty() {
        return Err(format!("{FILE_ENV} {}: token file is empty", p.display()));
    }
    Ok(tok)
}

/// Resolve the external grant token source from `CPT_EXTERNAL_GRANT`, `CPT_EXTERNAL_GRANT_FILE`,
/// and/or `CPT_EXTERNAL_GRANT_KEYRING`. Fails closed if multiple sources disagree at startup.
pub fn token_source_from_env(state: &Path) -> Result<Option<TokenSource>, String> {
    let inline = std::env::var(ENV).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let file_path = std::env::var_os(FILE_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
    let keyring_id = std::env::var(KEYRING_ENV).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());

    let file_token = file_path.as_deref().map(read_token_file).transpose()?;
    let keyring_token = match &keyring_id {
        None => None,
        Some(id) => Some(read_token_keyring(state, id)?.ok_or_else(|| "external grant is invalid, expired, or revoked".to_owned())?),
    };

    let mut resolved: Option<String> = None;
    for candidate in [inline.as_deref(), file_token.as_deref(), keyring_token.as_deref()].into_iter().flatten() {
        match &resolved {
            None => resolved = Some(candidate.to_owned()),
            Some(prev) if prev != candidate => {
                return Err(format!("multiple external grant variables ({ENV}, {FILE_ENV}, {KEYRING_ENV}) are set with different tokens"));
            }
            Some(_) => {}
        }
    }
    if resolved.is_none() {
        return Ok(None);
    }
    if let Some(p) = file_path {
        Ok(Some(TokenSource::File(p)))
    } else if let Some(id) = keyring_id {
        Ok(Some(TokenSource::Keyring(id)))
    } else {
        Ok(inline.map(TokenSource::Inline))
    }
}

/// Resolve the external grant token from `CPT_EXTERNAL_GRANT`, `CPT_EXTERNAL_GRANT_FILE`,
/// and/or `CPT_EXTERNAL_GRANT_KEYRING`. Refuses symlinked token files and fails closed if
/// multiple sources disagree.
pub fn read_token_from_env(state: &Path) -> Result<Option<String>, String> {
    token_source_from_env(state)?.map(|src| src.read(state)).transpose()
}

/// The id of the grant that a client's server entry uses, from its variables. A token file
/// counts only where this `state` keeps them.
pub fn grant_of_client<'a>(state: &Path, var: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let from_file = var(FILE_ENV).map(Path::new).and_then(|p| {
        let id = p.file_name()?.to_str()?.strip_suffix(".token")?;
        (p == token_path(state, id)).then(|| id.to_owned())
    });
    from_file.or_else(|| var(KEYRING_ENV).map(str::to_owned)).or_else(|| var(ENV)?.split_once('.').map(|(id, _)| id.to_owned())).filter(|id| valid_id(id))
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

/// Validate grant parameters without writing state or audit entries. Shared by `--dry-run`
/// and live `grant()` so dry-run checks match execution identically.
pub fn validate_grant(root: &Path, compartment: &CompartmentId, destination: &str, role: Option<&str>, hours: u64) -> Result<(PathBuf, Label), String> {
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
    Ok((root, label))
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
    let (root, _label) = validate_grant(root, compartment, destination, role, hours)?;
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
        return Err(e.into());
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
    if !cpt_client::same_bytes(&given, &g.sha256) {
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

/// The grant stored for `id`, whether active or expired. A malformed or unreadable file is
/// `None` here; revoking it is still the cleanup it was before.
pub fn stored(state: &Path, id: &str) -> Option<Grant> {
    if !valid_id(id) {
        return None;
    }
    let p = path(state, id);
    if !p.is_file() {
        return None;
    }
    cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).ok().and_then(|s| serde_json::from_str(&s).ok()).filter(|g: &Grant| g.id == id)
}

/// Revoke grant `id`. Returns `true` if a grant file was removed.
pub fn revoke(root: Option<&Path>, state: &Path, id: &str, by: &str) -> Result<bool, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} is not an external grant"));
    }
    let p = path(state, id);
    let tp = token_path(state, id);
    if !p.is_file() {
        let _ = std::fs::remove_file(&tp);
        remove_token_keyring(state, id);
        return Ok(false);
    }
    let stored: Option<Grant> = cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).ok().and_then(|s| serde_json::from_str(&s).ok());
    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let _ = std::fs::remove_file(&tp);
    remove_token_keyring(state, id);
    audit_revoke(root, stored.as_ref(), id, by)?;
    Ok(true)
}

/// Revoke every active external grant matching `compartment` (or all grants when `None`).
/// Returns the revoked grant IDs, sorted.
pub fn revoke_matching(root: Option<&Path>, state: &Path, compartment: Option<&CompartmentId>, by: &str) -> Result<Vec<String>, String> {
    revoke_selected(root, state, compartment, by, None)
}

/// A delegated compartment decision is local to its audit tree, even with shared state.
pub fn revoke_compartment_in_tree(root: &Path, state: &Path, compartment: &CompartmentId, by: &str) -> Result<Vec<String>, String> {
    let tree = root.canonicalize().map_err(|_| "cannot resolve the managed tree")?;
    revoke_selected(Some(&tree), state, Some(compartment), by, Some(&tree))
}

fn revoke_selected(root: Option<&Path>, state: &Path, compartment: Option<&CompartmentId>, by: &str, tree: Option<&Path>) -> Result<Vec<String>, String> {
    let Ok(rd) = std::fs::read_dir(state.join(DIR)) else { return Ok(Vec::new()) };
    let mut revoked = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() || p.extension().and_then(|x| x.to_str()) != Some("json") || p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        let Ok(g) = cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).map_err(|_| ()).and_then(|s| serde_json::from_str::<Grant>(&s).map_err(|_| ()))
        else {
            continue;
        };
        if compartment.is_some_and(|c| &g.compartment != c) || tree.is_some_and(|t| g.root != t) || !valid_id(&g.id) || path(state, &g.id) != p {
            continue;
        }
        std::fs::remove_file(&p).map_err(|err| format!("{}: {err}", p.display()))?;
        let _ = std::fs::remove_file(token_path(state, &g.id));
        remove_token_keyring(state, &g.id);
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
        let p = e.path();
        if !p.is_file() || p.extension().and_then(|x| x.to_str()) != Some("json") || p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        let Ok(g) = cpt_client::files::read_text_at_most(&p, MAX_GRANT_BYTES).map_err(|_| ()).and_then(|s| serde_json::from_str::<Grant>(&s).map_err(|_| ()))
        else {
            continue;
        };
        if g.expires <= t {
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(token_path(state, &g.id));
            remove_token_keyring(state, &g.id);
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

    #[test]
    fn token_file_is_private_and_cleaned_on_revoke_and_expiry() {
        let (_d, root, state) = setup();
        let alpha = CompartmentId::new("alpha").unwrap();
        let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
        let tp = write_token_file(&state, &g.id, &token).unwrap();
        assert!(tp.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&tp).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(revoke(Some(&root), &state, &g.id, "person:t").unwrap());
        assert!(!tp.exists());

        // Expired grant cleanup also removes matching token file.
        let (g2, token2) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
        let tp2 = write_token_file(&state, &g2.id, &token2).unwrap();
        let p2 = path(&state, &g2.id);
        let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p2).unwrap()).unwrap();
        expired.expires = now().saturating_sub(1);
        std::fs::write(&p2, serde_json::to_string(&expired).unwrap()).unwrap();
        assert!(list(&state).is_empty());
        assert!(!tp2.exists());
    }

    #[test]
    fn validate_grant_checks_without_creating_state() {
        let (_d, root, state) = setup();
        let alpha = CompartmentId::new("alpha").unwrap();
        let missing = CompartmentId::new("missing").unwrap();
        assert!(validate_grant(&root, &alpha, "agy", Some("reader"), 2).is_ok());
        assert!(validate_grant(&root, &missing, "agy", None, 2).is_err());
        assert!(validate_grant(&root, &alpha, "agy", Some("nope"), 2).is_err());
        assert!(validate_grant(&root, &alpha, "agy", None, 0).is_err());
        assert!(list(&state).is_empty());
    }

    #[test]
    fn keyring_file_backend_round_trips_and_cleans_on_revoke_and_expiry() {
        let (_d, root, state) = setup();
        let prev = std::env::var_os("CPT_SECRET_BACKEND");
        std::env::set_var("CPT_SECRET_BACKEND", "file");
        let alpha = CompartmentId::new("alpha").unwrap();
        let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
        assert_eq!(write_token_keyring(&state, &g.id, &token).unwrap(), g.id);
        assert_eq!(read_token_keyring(&state, &g.id).unwrap().as_deref(), Some(token.as_str()));
        assert!(revoke(Some(&root), &state, &g.id, "person:t").unwrap());
        assert!(read_token_keyring(&state, &g.id).unwrap().is_none());

        let (g2, token2) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
        write_token_keyring(&state, &g2.id, &token2).unwrap();
        let p2 = path(&state, &g2.id);
        let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p2).unwrap()).unwrap();
        expired.expires = now().saturating_sub(1);
        std::fs::write(&p2, serde_json::to_string(&expired).unwrap()).unwrap();
        assert!(list(&state).is_empty());
        assert!(read_token_keyring(&state, &g2.id).unwrap().is_none());
        match prev {
            Some(v) => std::env::set_var("CPT_SECRET_BACKEND", v),
            None => std::env::remove_var("CPT_SECRET_BACKEND"),
        }
    }
}
