//! Safe, agent-neutral onboarding for external MCP clients.
//!
//! All client-specific paths, config keys, entry shapes, environment variable names, and the
//! bundled skill body live in `cpt_adapter::external_clients` (an operator's own in
//! `<config>/mcp-clients.toml`, [`crate::mcp_clients`]). This module performs only the
//! bounded, atomic host file operations:
//! * detecting installed clients,
//! * validating target configs before a grant is issued,
//! * writing/removing MCP server entries with private (`0600`) permissions, under one lock and
//!   only over the text that was read ([`edit_config`]),
//! * installing/removing the bundled skill with shared-directory deduplication, telling what cpt
//!   wrote (its SHA-256 is recorded) from what a person edited.
//!
//! No text of a client's config goes into an error: it may hold other servers' secrets.

use crate::label::CompartmentId;
use cpt_adapter::external_clients::{self, Clients, ConfigFormat, ExternalClientSpec, HostPaths, McpTarget, OwnerCli};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const MAX_CLIENT_CONFIG_BYTES: u64 = 4 << 20;
const MAX_SKILL_BYTES: u64 = 1 << 20;
const MAX_SKILL_RECORD_BYTES: u64 = 256 << 10;
/// How often an edit starts over because the client's own program wrote its config meanwhile.
const MAX_EDIT_TRIES: usize = 5;
/// An entry's keys that hold its environment.
const ENV_KEYS: [&str; 2] = ["env", "environment"];
/// An entry's keys that are always cpt's; any other one the person set is kept.
const OWN_KEYS: [&str; 3] = ["type", "command", "args"];

/// Status of one supported external client on this host.
#[derive(Debug, Clone, Serialize)]
pub struct ClientStatus {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// Whether the operator declared it (`<config>/mcp-clients.toml`).
    pub declared: bool,
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_config_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_format: Option<&'static str>,
    pub mcp_configured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_auth_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_dir: Option<PathBuf>,
    pub skill_status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_covered_by: Option<PathBuf>,
}

/// Outcome of installing or removing the bundled skill for one client.
#[derive(Debug, Clone, Serialize)]
pub struct SkillInstallResult {
    pub client: String,
    pub skill: String,
    pub path: PathBuf,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered_by: Option<PathBuf>,
    /// Other installed clients that read the same copy (why it was not removed).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub sha256: String,
}

/// One named MCP server entry of one client on this host.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub spec: &'a ExternalClientSpec,
    pub host: &'a HostPaths,
    pub state: &'a Path,
    pub server_name: &'a str,
    /// Where the client's own program is looked up, to have it edit its config itself.
    pub path_env: Option<&'a OsStr>,
}

/// Where an entry goes, and the grant of the cpt entry that is there now.
#[derive(Debug, Clone)]
pub struct Planned {
    pub path: PathBuf,
    pub replaces: Option<String>,
    /// SHA-256 of the exact config text read during validation (`None`: no file).
    pub sha256: Option<String>,
}

impl Planned {
    // Repeat under the writer lock, including every retry after an external edit.
    fn check(&self, file: &Path, text: Option<&str>) -> Result<(), String> {
        if file != self.path || text.map(|s| crate::audit::sha256_hex(s.as_bytes())) != self.sha256 {
            return Err("client config changed before installation; review a fresh MCP setup".into());
        }
        Ok(())
    }
}

/// A written entry, with what [`undo_mcp`] needs to take it back.
#[derive(Debug, Clone)]
pub struct Installed {
    pub path: PathBuf,
    /// The grant of the entry that was there, now without a client.
    pub replaces: Option<String>,
    /// `"owner_cli"` when the client's own program wrote it, or `"direct_file"`.
    pub method: &'static str,
    before: Option<String>,
    written: String,
}

#[derive(Debug, Clone)]
pub struct Uninstalled {
    pub path: PathBuf,
    pub removed: bool,
    /// The grant the removed entry used.
    pub grant: Option<String>,
    /// As [`Installed::method`].
    pub method: &'static str,
}

/// Gather host paths and client override variables from the current process environment.
pub fn host_paths(clients: &Clients) -> Result<HostPaths, String> {
    let home = cpt_client::env::home().ok_or_else(|| "HOME is not set".to_owned())?;
    let xdg_config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let app_data = crate::platform::app_data(|name| std::env::var_os(name));
    let mut vars = BTreeMap::new();
    for name in clients.env_var_names() {
        if let Some(val) = std::env::var(name).ok().filter(|v| !v.is_empty()) {
            vars.insert(name.to_owned(), val);
        }
    }
    Ok(HostPaths { os: crate::platform::client_os(), home, xdg_config, app_data, vars })
}

/// Build `HostPaths` for an explicit `home` directory and variable map (used in tests).
pub fn host_paths_for(home: PathBuf, vars: BTreeMap<String, String>) -> HostPaths {
    let xdg_config = vars.get("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let app_data = crate::platform::app_data(|name| vars.get(name).map(std::ffi::OsString::from));
    HostPaths { os: crate::platform::client_os(), home, xdg_config, app_data, vars }
}

fn app_bundle_exists(host: &HostPaths, app: &str) -> bool {
    external_clients::app_dirs(host).iter().any(|dir| dir.join(app).exists())
}

fn is_installed(spec: &ExternalClientSpec, host: &HostPaths, path_env: Option<&OsStr>) -> bool {
    path_env.is_some_and(|path| spec.bins.iter().any(|bin| cpt_client::platform::find_on(bin, path).is_some()))
        || spec.markers.iter().any(|loc| loc.resolve(host).exists())
        || spec.apps.iter().any(|app| app_bundle_exists(host, app))
}

fn format_name(fmt: ConfigFormat) -> &'static str {
    match fmt {
        ConfigFormat::Json => "json",
        ConfigFormat::Toml => "toml",
    }
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    if is_symlink(path) {
        return Err(format!("{}: refusing symlink", path.display()));
    }
    Ok(())
}

/// The file to edit for `path`: a link (a config kept in another folder) is followed, so that
/// the edit reaches its target and the link stays.
fn real_file(path: &Path) -> Result<PathBuf, String> {
    if is_symlink(path) {
        return path.canonicalize().map_err(|e| format!("{}: the link leads nowhere: {e}", path.display()));
    }
    Ok(path.to_path_buf())
}

/// The line and column (from 1) of byte `at` of `text`.
fn position(text: &str, at: usize) -> (usize, usize) {
    let before = text.get(..at).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[line_start..].chars().count() + 1)
}

/// A client's config, parsed. Errors name the place, never the text.
enum Config {
    Json(Value),
    Toml(Box<toml_edit::DocumentMut>),
}

impl Config {
    fn parse(format: ConfigFormat, path: &Path, text: &str) -> Result<Self, String> {
        match format {
            ConfigFormat::Json if text.trim().is_empty() => Ok(Config::Json(Value::Object(Map::new()))),
            ConfigFormat::Json => match serde_json::from_str::<Value>(text) {
                Ok(v) if v.is_object() => Ok(Config::Json(v)),
                Ok(_) => Err(format!("{}: top-level JSON value must be an object", path.display())),
                Err(e) => Err(format!(
                    "{}: not plain JSON (line {}, column {}). cpt does not edit a config with comments or trailing commas, so as not to lose them: add the entry by hand (cpt mcp grant without --client prints it)",
                    path.display(),
                    e.line(),
                    e.column()
                )),
            },
            ConfigFormat::Toml => text.parse().map(|d| Config::Toml(Box::new(d))).map_err(|e: toml_edit::TomlError| {
                let (line, column) = position(text, e.span().map_or(0, |s| s.start));
                format!("{}: invalid TOML (line {line}, column {column})", path.display())
            }),
        }
    }

    /// The entry `name` under `key_path`, as JSON.
    fn entry(&self, key_path: &[String], name: &str, path: &Path) -> Result<Option<Value>, String> {
        match self {
            Config::Json(root) => {
                let mut cur = root;
                for key in key_path {
                    match cur.get(key.as_str()) {
                        Some(next) if next.is_object() => cur = next,
                        Some(_) => return Err(format!("{}: '{key}' must be a JSON object", path.display())),
                        None => return Ok(None),
                    }
                }
                Ok(cur.get(name).cloned())
            }
            Config::Toml(doc) => {
                let mut cur = doc.as_table();
                for key in key_path {
                    match cur.get(key) {
                        Some(toml_edit::Item::Table(next)) => cur = next,
                        Some(_) => return Err(format!("{}: '{key}' must be a TOML table", path.display())),
                        None => return Ok(None),
                    }
                }
                Ok(cur.get(name).map(toml_as_json))
            }
        }
    }

    /// Put `new` at `name`: cpt's own keys and variables replace what is there, and every
    /// other setting of an entry that exists is kept.
    fn set(&mut self, key_path: &[String], name: &str, new: &Map<String, Value>, path: &Path) -> Result<(), String> {
        let not_entry = || format!("{}: '{name}' is not a server entry", path.display());
        match self {
            Config::Json(root) => {
                let entry = json_servers_mut(root, key_path, path)?.entry(name.to_owned()).or_insert_with(|| Value::Object(Map::new()));
                let entry = entry.as_object_mut().ok_or_else(not_entry)?;
                for (k, v) in new {
                    if let (true, Some(vars)) = (ENV_KEYS.contains(&k.as_str()), v.as_object()) {
                        let env = entry.entry(k.clone()).or_insert_with(|| Value::Object(Map::new())).as_object_mut().ok_or_else(not_entry)?;
                        env.retain(|k, _| !crate::external::CLIENT_ENV.contains(&k.as_str()));
                        env.extend(vars.clone());
                    } else if OWN_KEYS.contains(&k.as_str()) || !entry.contains_key(k) {
                        entry.insert(k.clone(), v.clone());
                    }
                }
            }
            Config::Toml(doc) => {
                let entry = toml_servers_mut(doc, key_path, path)?.entry(name).or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
                let entry = entry.as_table_like_mut().ok_or_else(not_entry)?;
                for (k, v) in new {
                    if let (true, Some(vars)) = (ENV_KEYS.contains(&k.as_str()), v.as_object()) {
                        if !entry.contains_key(k) {
                            entry.insert(k, toml_edit::Item::Table(toml_edit::Table::new()));
                        }
                        let env = entry.get_mut(k).and_then(toml_edit::Item::as_table_like_mut).ok_or_else(not_entry)?;
                        for own in crate::external::CLIENT_ENV {
                            env.remove(own);
                        }
                        for (k, v) in vars {
                            env.insert(k, json_as_toml(v));
                        }
                    } else if OWN_KEYS.contains(&k.as_str()) || !entry.contains_key(k) {
                        entry.insert(k, json_as_toml(v));
                    }
                }
            }
        }
        Ok(())
    }

    fn remove(&mut self, key_path: &[String], name: &str, path: &Path) -> Result<(), String> {
        match self {
            Config::Json(root) => drop(json_servers_mut(root, key_path, path)?.remove(name)),
            Config::Toml(doc) => drop(toml_servers_mut(doc, key_path, path)?.remove(name)),
        }
        Ok(())
    }

    fn render(&self, path: &Path) -> Result<String, String> {
        let mut out = match self {
            Config::Json(root) => serde_json::to_string_pretty(root).map_err(|e| format!("{}: {e}", path.display()))?,
            Config::Toml(doc) => doc.to_string(),
        };
        if !out.ends_with('\n') {
            out.push('\n');
        }
        Ok(out)
    }
}

/// The parts of a TOML entry cpt looks at: tables, arrays and strings.
fn toml_as_json(item: &toml_edit::Item) -> Value {
    if let Some(t) = item.as_table_like() {
        return Value::Object(t.iter().map(|(k, v)| (k.to_owned(), toml_as_json(v))).collect());
    }
    if let Some(a) = item.as_array() {
        return Value::Array(a.iter().map(|v| v.as_str().map_or(Value::Null, Value::from)).collect());
    }
    item.as_str().map_or(Value::Null, Value::from)
}

/// A string, a flag or a list of strings, as the entry shapes have.
fn json_as_toml(v: &Value) -> toml_edit::Item {
    match v {
        Value::Bool(b) => toml_edit::value(*b),
        Value::Array(items) => toml_edit::value(items.iter().filter_map(Value::as_str).collect::<toml_edit::Array>()),
        other => toml_edit::value(other.as_str().unwrap_or_default()),
    }
}

/// Hold the one lock under which cpt edits clients' configs and its record of skills.
fn locked(state: &Path) -> Result<crate::platform::Locked, String> {
    crate::platform::create_private_dir(state).map_err(|e| format!("{}: {e}", state.display()))?;
    crate::platform::lock_file(&state.join("external-clients.lock"))
}

fn read_config(path: &Path) -> Result<Option<String>, String> {
    match cpt_client::files::read_text_at_most(path, MAX_CLIENT_CONFIG_BYTES) {
        Ok(t) => Ok(Some(t)),
        Err(_) if !path.exists() => Ok(None),
        Err(e) => Err(format!("cannot read client config {e}")),
    }
}

/// The only writer of a client's config. `edit` gets the file's text (`None`: no file) and
/// gives the new one (`None`: leave it). It is written only if the file still has the text
/// `edit` saw; the client's own program does not take cpt's lock, so else it starts over.
fn edit_config<T>(state: &Path, path: &Path, edit: impl Fn(Option<&str>) -> Result<(Option<String>, T), String>) -> Result<T, String> {
    let _lock = locked(state)?;
    for _ in 0..MAX_EDIT_TRIES {
        let before = read_config(path)?;
        let (after, done) = edit(before.as_deref())?;
        let Some(after) = after else { return Ok(done) };
        ensure_parent(path)?;
        if read_config(path)? != before {
            continue;
        }
        cpt_client::files::replace_private(path, after.as_bytes()).map_err(|e| format!("cannot write client config {}: {e}", path.display()))?;
        return Ok(done);
    }
    Err(format!("{}: another program keeps changing it; close that client and try again", path.display()))
}

fn auth_mode_from_keys<'a>(keys: impl Iterator<Item = &'a str>) -> &'static str {
    let keys: BTreeSet<&str> = keys.collect();
    [(crate::external::KEYRING_ENV, "keychain"), (crate::external::FILE_ENV, "grant_file"), (crate::external::ENV, "inline_token")]
        .iter()
        .find(|(k, _)| keys.contains(k))
        .map_or("other", |(_, mode)| mode)
}

fn entry_env(entry: &Value) -> Option<&Map<String, Value>> {
    ENV_KEYS.iter().find_map(|k| entry.get(*k)).and_then(Value::as_object)
}

fn auth_mode(entry: &Value) -> &'static str {
    entry_env(entry).map_or("other", |env| auth_mode_from_keys(env.keys().map(String::as_str)))
}

/// Whether cpt wrote `entry`: it has a grant, or runs `cpt mcp --external` (with optional flags like `--profile`).
fn is_cpts(entry: &Value) -> bool {
    let has_ext = |key: &str| entry[key].as_array().is_some_and(|a| a.windows(2).any(|w| w[0] == "mcp" && w[1] == "--external"));
    auth_mode(entry) != "other" || has_ext("args") || has_ext("command")
}

/// The grant `entry` uses.
fn entry_grant(state: &Path, entry: &Value) -> Option<String> {
    entry_env(entry).and_then(|env| crate::external::grant_of_client(state, |k| env.get(k).and_then(Value::as_str)))
}

fn check_mcp_configured(target: &McpTarget, path: &Path, server_name: &str) -> Result<Option<&'static str>, String> {
    let Some(text) = read_config(path)? else { return Ok(None) };
    let entry = Config::parse(target.format, path, &text)?.entry(&target.key_path, server_name, path)?;
    Ok(entry.as_ref().map(auth_mode))
}

fn bundled_skill_hash() -> (external_clients::BundledSkill, String) {
    let skill = external_clients::bundled_skill();
    let hash = crate::audit::sha256_hex(skill.content.as_bytes());
    (skill, hash)
}

/// What cpt last wrote as the skill at each path: SHA-256 by path. One that cannot be read is
/// as if empty: a copy then counts as the person's, and is left alone.
fn skill_record(state: &Path) -> BTreeMap<String, String> {
    cpt_client::files::read_text_at_most(&state.join("external-skills.json"), MAX_SKILL_RECORD_BYTES)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn record_skill(state: &Path, dest: &Path, sha256: Option<&str>) -> Result<(), String> {
    let _lock = locked(state)?;
    let mut record = skill_record(state);
    let key = dest.to_string_lossy().into_owned();
    let was = match sha256 {
        Some(h) => record.insert(key, h.to_owned()),
        None => record.remove(&key),
    };
    if was.as_deref() == sha256 {
        return Ok(());
    }
    let p = state.join("external-skills.json");
    let body = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?;
    cpt_client::files::replace_private(&p, body.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))
}

/// How the copy at `dest` stands: `up_to_date`, `outdated` (an earlier cpt's, untouched) or
/// `modified_by_user`.
fn skill_copy(state: &Path, dest: &Path, expected: &str) -> Result<&'static str, String> {
    let text = cpt_client::files::read_text_at_most(dest, MAX_SKILL_BYTES).map_err(|e| format!("cannot read skill {e}"))?;
    let now = crate::audit::sha256_hex(text.as_bytes());
    Ok(if now == expected {
        "up_to_date"
    } else if skill_record(state).get(dest.to_string_lossy().as_ref()) == Some(&now) {
        "outdated"
    } else {
        "modified_by_user"
    })
}

fn inspect_skill(spec: &ExternalClientSpec, host: &HostPaths, state: &Path) -> (Option<PathBuf>, &'static str, Option<PathBuf>) {
    let Some(loc) = &spec.skills else {
        return (None, "unsupported", None);
    };
    let (skill, expected) = bundled_skill_hash();
    let skill_dir = loc.resolve(host).join(&skill.name);
    let skill_file = skill_dir.join("SKILL.md");
    if is_symlink(&skill_dir) || is_symlink(&skill_file) {
        return (Some(skill_dir), "symlink_refused", None);
    }
    if skill_file.is_file() {
        let status = skill_copy(state, &skill_file, &expected).unwrap_or("modified_by_user");
        return (Some(skill_dir), status, None);
    }
    match shared_copy(spec, host, &skill.name, &expected, &BTreeSet::new()) {
        Some(shared) => (Some(skill_dir), "covered_by_shared", Some(shared)),
        None => (Some(skill_dir), "missing", None),
    }
}

/// A current copy (or one `planned`) in another folder `spec`'s client also reads.
fn shared_copy(spec: &ExternalClientSpec, host: &HostPaths, name: &str, expected: &str, planned: &BTreeSet<PathBuf>) -> Option<PathBuf> {
    spec.also_reads.iter().map(|l| l.resolve(host).join(name).join("SKILL.md")).find(|f| {
        planned.contains(f)
            || (!is_symlink(f)
                && f.is_file()
                && cpt_client::files::read_text_at_most(f, MAX_SKILL_BYTES).is_ok_and(|t| crate::audit::sha256_hex(t.as_bytes()) == expected))
    })
}

/// Inspect every supported external client on this host without printing any secret values.
pub fn inspect_clients(clients: &Clients, host: &HostPaths, state: &Path, path_env: Option<&OsStr>, server_name: &str) -> Vec<ClientStatus> {
    clients
        .iter()
        .map(|spec| {
            let installed = is_installed(spec, host, path_env);
            let (mcp_config_path, mcp_format, mcp_configured, mcp_auth_mode, mcp_error) = match &spec.mcp {
                Some(target) => {
                    let path = target.resolve_file(host, Path::exists);
                    let (auth_mode, err) = match check_mcp_configured(target, &path, server_name) {
                        Ok(mode) => (mode, None),
                        Err(e) => (None, Some(e)),
                    };
                    (Some(path), Some(format_name(target.format)), auth_mode.is_some(), auth_mode, err)
                }
                None => (None, None, false, None, None),
            };
            let (skill_dir, skill_status, skill_covered_by) = inspect_skill(spec, host, state);
            ClientStatus {
                id: spec.id.clone(),
                name: spec.name.clone(),
                aliases: spec.aliases.clone(),
                declared: spec.declared,
                installed,
                mcp_config_path,
                mcp_format,
                mcp_configured,
                mcp_auth_mode,
                mcp_error,
                skill_dir,
                skill_status,
                skill_covered_by,
            }
        })
        .collect()
}

fn validate_server_name(server_name: &str) -> Result<(), String> {
    crate::name::check("server name", server_name)
}

impl<'a> Place<'a> {
    fn target(&self) -> Result<(&'a McpTarget, PathBuf), String> {
        validate_server_name(self.server_name)?;
        let target = self.spec.mcp.as_ref().ok_or_else(|| format!("client '{}' has no supported MCP config target", self.spec.id))?;
        Ok((target, target.resolve_file(self.host, |p| p.exists() || is_symlink(p))))
    }

    /// The client's own program, if it has one that edits its config and it is installed.
    fn owner(&self, target: &McpTarget) -> Option<(OwnerCli, PathBuf)> {
        let cli = target.owner_cli?;
        Some((cli, cpt_client::platform::find_on(cli.bin(), self.path_env?)?))
    }

    /// The grant of the entry that a new one for `compartment` would replace. Refuses an entry
    /// cpt did not write, and one whose grant still serves another compartment.
    fn replaces(&self, config: &Config, target: &McpTarget, path: &Path, compartment: &CompartmentId) -> Result<Option<String>, String> {
        let name = self.server_name;
        let Some(entry) = config.entry(&target.key_path, name, path)? else { return Ok(None) };
        if !is_cpts(&entry) {
            return Err(format!("{}: '{name}' is a server cpt did not write; choose another name with --server-name", path.display()));
        }
        let grant = entry_grant(self.state, &entry);
        if let Some(live) = grant.as_deref().and_then(|id| crate::external::stored(self.state, id)).filter(|g| g.expires > crate::external::now()) {
            if &live.compartment != compartment {
                return Err(format!(
                    "{}: '{name}' connects compartment '{}' (grant {}); choose another name with --server-name, or remove it first: cpt mcp uninstall {}",
                    path.display(),
                    live.compartment,
                    live.id,
                    self.spec.id
                ));
            }
        }
        Ok(grant)
    }
}

/// Check everything about the client's config that can be known before a grant is issued.
pub fn validate_mcp_target(at: &Place, compartment: &CompartmentId) -> Result<Planned, String> {
    let (target, path) = at.target()?;
    let file = real_file(&path)?;
    let text = read_config(&file)?;
    let sha256 = text.as_deref().map(|t| crate::audit::sha256_hex(t.as_bytes()));
    let text = text.unwrap_or_default();
    let config = Config::parse(target.format, &file, &text)?;
    let replaces = at.replaces(&config, target, &file, compartment)?;
    Ok(Planned { path: file, replaces, sha256 })
}

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    Ok(())
}

fn json_servers_mut<'a>(root: &'a mut Value, key_path: &[String], path: &Path) -> Result<&'a mut Map<String, Value>, String> {
    let mut cur = root.as_object_mut().ok_or_else(|| format!("{}: top-level JSON value must be an object", path.display()))?;
    for key in key_path {
        let entry = cur.entry(key.clone()).or_insert_with(|| Value::Object(Map::new()));
        cur = entry.as_object_mut().ok_or_else(|| format!("{}: '{key}' must be a JSON object", path.display()))?;
    }
    Ok(cur)
}

fn toml_servers_mut<'a>(doc: &'a mut toml_edit::DocumentMut, key_path: &[String], path: &Path) -> Result<&'a mut toml_edit::Table, String> {
    let mut cur = doc.as_table_mut();
    for key in key_path {
        let entry = cur.entry(key).or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
        cur = entry.as_table_mut().ok_or_else(|| format!("{}: '{key}' must be a TOML table", path.display()))?;
    }
    Ok(cur)
}

fn run_owner_cli(owner_bin: &Path, args: &[String], what: &str) -> Result<(), String> {
    let mut cmd = std::process::Command::new(owner_bin);
    cmd.args(args);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("CPT_") {
            cmd.env_remove(k);
        }
    }
    let bounds = crate::runtime::Bounds::new(Some(std::time::Duration::from_secs(30)), 64 * 1024);
    let ran = crate::runtime::run_bounded(cmd, bounds)?;
    if ran.timed_out {
        return Err(format!("{what} timed out after 30s"));
    }
    if !ran.output.status.success() {
        let stderr = String::from_utf8_lossy(&ran.output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&ran.output.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("{what} failed (exit {:?}): {detail}", ran.output.status.code()));
    }
    Ok(())
}

/// Have the client's own program add the entry `new`. `None`: there is no such program, or an
/// entry is there already, which those programs refuse to change (and which has settings to keep).
fn install_by_owner(at: &Place, target: &McpTarget, file: &Path, new: &Value, planned: Option<&Planned>) -> Result<Option<Installed>, String> {
    let Some((cli, bin)) = at.owner(target) else { return Ok(None) };
    let entry = || Config::parse(target.format, file, &read_config(file)?.unwrap_or_default())?.entry(&target.key_path, at.server_name, file);
    let lock = locked(at.state)?;
    let before = read_config(file)?;
    if let Some(plan) = planned {
        plan.check(file, before.as_deref())?;
    }
    if Config::parse(target.format, file, before.as_deref().unwrap_or_default())?.entry(&target.key_path, at.server_name, file)?.is_some() {
        return Ok(None);
    }
    // `written` is unknown: undoing takes the entry out.
    let done = Installed { path: file.to_path_buf(), replaces: None, method: "owner_cli", before: None, written: String::new() };
    let what = format!("{} mcp add", cli.bin());
    let added = run_owner_cli(&bin, &cli.add_args(at.server_name, &new.to_string()), &what)
        .and_then(|()| entry()?.map(drop).ok_or_else(|| format!("{what} reported success, but {} has no '{}'", file.display(), at.server_name)));
    drop(lock);
    match added {
        Ok(()) => Ok(Some(done)),
        Err(e) => {
            // It may have written the entry before it failed.
            let _ = undo_mcp(at, &done);
            Err(e)
        }
    }
}

/// Write or update the server entry, keeping everything else in the config, the settings a
/// person added to the entry included. A new entry is left to the client's own program where it
/// has one, but never with a token, which others could read among its arguments.
pub fn install_mcp(
    at: &Place,
    compartment: &CompartmentId,
    planned: Option<&Planned>,
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> Result<Installed, String> {
    let (target, path) = at.target()?;
    let file = real_file(&path)?;
    if file != path && env.contains_key(crate::external::ENV) {
        return Err(format!(
            "{}: the config is a link to {}; cpt does not write a token through it (leave out --inline-token)",
            path.display(),
            file.display()
        ));
    }
    let new = target.entry.format_json(command, args, env);
    if !env.contains_key(crate::external::ENV) {
        if let Some(done) = install_by_owner(at, target, &file, &new, planned)? {
            return Ok(done);
        }
    }
    let new = new.as_object().ok_or("the entry is not an object")?;
    edit_config(at.state, &file, |before| {
        if let Some(plan) = planned {
            plan.check(&file, before)?;
        }
        let mut config = Config::parse(target.format, &file, before.unwrap_or_default())?;
        let replaces = at.replaces(&config, target, &file, compartment)?;
        config.set(&target.key_path, at.server_name, new, &file)?;
        let written = config.render(&file)?;
        Ok((Some(written.clone()), Installed { path: file.clone(), replaces, method: "direct_file", before: before.map(str::to_owned), written }))
    })
}

/// Put the config back as [`install_mcp`] found it. If it has changed since, only the entry
/// is taken out.
pub fn undo_mcp(at: &Place, done: &Installed) -> Result<(), String> {
    let (target, _) = at.target()?;
    let emptied = edit_config(at.state, &done.path, |now| {
        let Some(now) = now else { return Ok((None, false)) };
        if now != done.written {
            let mut config = Config::parse(target.format, &done.path, now)?;
            config.remove(&target.key_path, at.server_name, &done.path)?;
            return Ok((Some(config.render(&done.path)?), false));
        }
        Ok((done.before.clone(), done.before.is_none()))
    })?;
    if emptied {
        std::fs::remove_file(&done.path).map_err(|e| format!("{}: {e}", done.path.display()))?;
    }
    Ok(())
}

/// The grant cpt's entry uses now (`None`: there is no entry, or none that names a grant).
pub fn installed_grant(at: &Place) -> Result<Option<String>, String> {
    let (target, path) = at.target()?;
    let file = real_file(&path)?;
    let Some(text) = read_config(&file)? else { return Ok(None) };
    let entry = Config::parse(target.format, &file, &text)?.entry(&target.key_path, at.server_name, &file)?;
    Ok(entry.filter(is_cpts).and_then(|e| entry_grant(at.state, &e)))
}

/// Remove cpt's entry, keeping everything else in the config. The caller revokes its grant.
/// `decided_on`: the grant a rule decided on; an entry that has another by now stays.
pub fn uninstall_mcp(at: &Place, decided_on: Option<&Option<String>>) -> Result<Uninstalled, String> {
    let (target, path) = at.target()?;
    let file = real_file(&path)?;
    let owner = at.owner(target);
    let method = if owner.is_some() { "owner_cli" } else { "direct_file" };
    edit_config(at.state, &file, |before| {
        let nothing = || Uninstalled { path: file.clone(), removed: false, grant: None, method };
        let Some(text) = before else { return Ok((None, nothing())) };
        let mut config = Config::parse(target.format, &file, text)?;
        let Some(entry) = config.entry(&target.key_path, at.server_name, &file)? else { return Ok((None, nothing())) };
        if !is_cpts(&entry) {
            return Err(format!("{}: '{}' is a server cpt did not write; it is left as it is", file.display(), at.server_name));
        }
        let gone = Uninstalled { path: file.clone(), removed: true, grant: entry_grant(at.state, &entry), method };
        if decided_on.is_some_and(|g| *g != gone.grant) {
            return Err(format!("{}: '{}' uses another grant than when it was decided; run it again", file.display(), at.server_name));
        }
        if let Some((cli, bin)) = &owner {
            let what = format!("{} mcp remove", cli.bin());
            run_owner_cli(bin, &cli.remove_args(at.server_name), &what)?;
            let now = Config::parse(target.format, &file, &read_config(&file)?.unwrap_or_default())?;
            if now.entry(&target.key_path, at.server_name, &file)?.is_some() {
                return Err(format!("{what} reported success, but {} still has '{}'", file.display(), at.server_name));
            }
            return Ok((None, gone));
        }
        config.remove(&target.key_path, at.server_name, &file)?;
        Ok((Some(config.render(&file)?), gone))
    })
}

/// The bundled skill at one client's place.
struct SkillCopy {
    skill: external_clients::BundledSkill,
    expected: String,
    client: String,
    dir: PathBuf,
    dest: PathBuf,
}

impl SkillCopy {
    /// Refuses a client without skills, and a place that is a link.
    fn at(spec: &ExternalClientSpec, host: &HostPaths) -> Result<Self, String> {
        let loc = spec.skills.as_ref().ok_or_else(|| format!("client '{}' does not have a configured skills directory", spec.id))?;
        let (skill, expected) = bundled_skill_hash();
        let dir = loc.resolve(host).join(&skill.name);
        let dest = dir.join("SKILL.md");
        reject_symlink(&dir)?;
        reject_symlink(&dest)?;
        Ok(Self { skill, expected, client: spec.id.clone(), dir, dest })
    }

    fn result(&self, status: &'static str) -> SkillInstallResult {
        SkillInstallResult {
            client: self.client.clone(),
            skill: self.skill.name.clone(),
            path: self.dest.clone(),
            status,
            covered_by: None,
            used_by: Vec::new(),
            error: None,
            sha256: format!("sha256:{}", self.expected),
        }
    }
}

/// Check that the skill of `spec` can be removed, before anything else is changed.
pub fn check_skill_target(spec: &ExternalClientSpec, host: &HostPaths) -> Result<(), String> {
    SkillCopy::at(spec, host).map(drop)
}

/// Install the bundled `cpt` skill into `spec`'s skills directory, skipping duplicates already
/// served from `also_reads` and refusing to overwrite user-edited copies unless `force` is set.
pub fn install_skill(spec: &ExternalClientSpec, host: &HostPaths, state: &Path, force: bool, dry_run: bool) -> Result<SkillInstallResult, String> {
    install_skill_with_planned(spec, host, state, force, dry_run, &mut BTreeSet::new())
}

/// [`install_skill`] for several clients in order. Paths planned or written are remembered, so
/// `--dry-run` sees shared folders as a real run does. One that fails has the status `failed`
/// and its error, and the others go on.
pub fn install_skills_batch(specs: &[&ExternalClientSpec], host: &HostPaths, state: &Path, force: bool, dry_run: bool) -> Vec<SkillInstallResult> {
    let mut planned = BTreeSet::new();
    let failed = |spec: &ExternalClientSpec, e: String| {
        let (skill, expected) = bundled_skill_hash();
        let path = spec.skills.as_ref().map(|l| l.resolve(host).join(&skill.name).join("SKILL.md")).unwrap_or_default();
        SkillInstallResult {
            client: spec.id.clone(),
            skill: skill.name,
            path,
            status: "failed",
            covered_by: None,
            used_by: Vec::new(),
            error: Some(e),
            sha256: format!("sha256:{expected}"),
        }
    };
    specs.iter().map(|spec| install_skill_with_planned(spec, host, state, force, dry_run, &mut planned).unwrap_or_else(|e| failed(spec, e))).collect()
}

fn install_skill_with_planned(
    spec: &ExternalClientSpec,
    host: &HostPaths,
    state: &Path,
    force: bool,
    dry_run: bool,
    planned: &mut BTreeSet<PathBuf>,
) -> Result<SkillInstallResult, String> {
    let copy = SkillCopy::at(spec, host)?;
    let (would, done) = if copy.dest.is_file() {
        match skill_copy(state, &copy.dest, &copy.expected)? {
            "up_to_date" => {
                if !dry_run {
                    record_skill(state, &copy.dest, Some(&copy.expected))?;
                }
                planned.insert(copy.dest.clone());
                return Ok(copy.result("up_to_date"));
            }
            "modified_by_user" if !force => return Ok(copy.result("modified_by_user")),
            _ => ("would_update", "updated"),
        }
    } else if planned.contains(&copy.dest) {
        return Ok(copy.result("up_to_date"));
    } else if let Some(shared) = shared_copy(spec, host, &copy.skill.name, &copy.expected, planned) {
        return Ok(SkillInstallResult { covered_by: Some(shared), ..copy.result("covered_by_shared") });
    } else {
        ("would_install", "installed")
    };
    if !dry_run {
        ensure_parent(&copy.dest)?;
        cpt_client::files::replace(&copy.dest, copy.skill.content.as_bytes()).map_err(|e| format!("cannot write skill {}: {e}", copy.dest.display()))?;
        record_skill(state, &copy.dest, Some(&copy.expected))?;
    }
    planned.insert(copy.dest.clone());
    Ok(copy.result(if dry_run { would } else { done }))
}

/// Remove the bundled `cpt` skill from `spec`'s skills directory. Without `force`, a copy the
/// person edited stays, and so does one that another installed client reads.
pub fn remove_skill(
    clients: &Clients,
    spec: &ExternalClientSpec,
    host: &HostPaths,
    state: &Path,
    path_env: Option<&OsStr>,
    force: bool,
) -> Result<SkillInstallResult, String> {
    let copy = SkillCopy::at(spec, host)?;
    if !copy.dest.is_file() {
        return Ok(copy.result("not_installed"));
    }
    if !force {
        if skill_copy(state, &copy.dest, &copy.expected)? == "modified_by_user" {
            return Ok(copy.result("modified_by_user"));
        }
        let file = |l: &external_clients::Loc| l.resolve(host).join(&copy.skill.name).join("SKILL.md");
        let reads = |c: &ExternalClientSpec| match c.skills.as_ref().map(file) {
            Some(own) if own == copy.dest => true,
            Some(own) => !own.is_file() && c.also_reads.iter().any(|l| file(l) == copy.dest),
            None => false,
        };
        let used_by: Vec<String> = clients.iter().filter(|c| c.id != spec.id && reads(c) && is_installed(c, host, path_env)).map(|c| c.id.clone()).collect();
        if !used_by.is_empty() {
            return Ok(SkillInstallResult { used_by, ..copy.result("shared") });
        }
    }
    std::fs::remove_file(&copy.dest).map_err(|e| format!("cannot remove skill {}: {e}", copy.dest.display()))?;
    let _ = std::fs::remove_dir(&copy.dir);
    record_skill(state, &copy.dest, None)?;
    Ok(copy.result("removed"))
}
