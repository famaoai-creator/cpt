//! Safe, agent-neutral onboarding for external MCP clients.
//!
//! All client-specific paths, config keys, entry shapes, environment variable names, and the
//! bundled skill body live in `cpt_adapter::external_clients`. This module performs only the
//! bounded, atomic host file operations:
//! * detecting installed clients,
//! * validating target configs before a grant is issued,
//! * writing/removing MCP server entries atomically with private (`0600`) permissions,
//! * installing/removing the bundled skill with shared-directory deduplication and SHA-256
//!   user-edit protection.

use cpt_adapter::external_clients::{self, ConfigFormat, ExternalClientSpec, HostOs, HostPaths, McpTarget};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const MAX_CLIENT_CONFIG_BYTES: u64 = 4 << 20;
const MAX_SKILL_BYTES: u64 = 1 << 20;

/// Status of one supported external client on this host.
#[derive(Debug, Clone, Serialize)]
pub struct ClientStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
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
    pub sha256: String,
}

fn current_os() -> HostOs {
    if cfg!(target_os = "macos") {
        HostOs::MacOs
    } else if cfg!(windows) {
        HostOs::Windows
    } else {
        HostOs::Linux
    }
}

/// Gather host paths and client override variables from the current process environment.
pub fn host_paths() -> Result<HostPaths, String> {
    let home = cpt_client::env::home().ok_or_else(|| "HOME is not set".to_owned())?;
    let xdg_config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let app_data = if cfg!(windows) { std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) } else { None };
    let mut vars = BTreeMap::new();
    for name in external_clients::env_var_names() {
        if let Some(val) = std::env::var(name).ok().filter(|v| !v.is_empty()) {
            vars.insert(name.to_owned(), val);
        }
    }
    Ok(HostPaths { os: current_os(), home, xdg_config, app_data, vars })
}

/// Build `HostPaths` for an explicit `home` directory and variable map (used in tests).
pub fn host_paths_for(home: PathBuf, vars: BTreeMap<String, String>) -> HostPaths {
    let xdg_config = vars.get("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let app_data = if cfg!(windows) { vars.get("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) } else { None };
    HostPaths { os: current_os(), home, xdg_config, app_data, vars }
}

fn app_bundle_exists(host: &HostPaths, app: &str) -> bool {
    if host.os != HostOs::MacOs {
        return false;
    }
    Path::new("/Applications").join(app).exists() || host.home.join("Applications").join(app).exists()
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

fn parse_json_config(path: &Path, text: &str) -> Result<Value, String> {
    serde_json::from_str(text.trim()).map_err(|e| {
        if path.extension().and_then(OsStr::to_str) == Some("jsonc") {
            format!(
                "{}: invalid JSON: {e} (JSONC comments are not edited automatically to avoid losing comments; use the .json config or edit manually)",
                path.display()
            )
        } else {
            format!("{}: invalid JSON: {e}", path.display())
        }
    })
}

/// Outcome of installing an MCP server entry for one external client.
#[derive(Debug, Clone, Serialize)]
pub struct InstallMcpResult {
    pub path: PathBuf,
    /// `"owner_cli"` when delegated to the client's own CLI, or `"direct_file"`.
    pub method: &'static str,
}

/// Outcome of removing an MCP server entry for one external client.
#[derive(Debug, Clone, Serialize)]
pub struct UninstallMcpResult {
    pub path: PathBuf,
    pub removed: bool,
    /// `"owner_cli"` when delegated to the client's own CLI, or `"direct_file"`.
    pub method: &'static str,
}

fn auth_mode_from_keys<'a>(mut keys: impl Iterator<Item = &'a str>) -> &'static str {
    let mut has_file = false;
    let mut has_inline = false;
    for k in keys.by_ref() {
        if k == crate::external::KEYRING_ENV {
            return "keychain";
        }
        if k == crate::external::FILE_ENV {
            has_file = true;
        }
        if k == crate::external::ENV {
            has_inline = true;
        }
    }
    if has_file {
        "grant_file"
    } else if has_inline {
        "inline_token"
    } else {
        "other"
    }
}

fn json_auth_mode(entry: &Value) -> &'static str {
    let env_obj = entry.get("env").or_else(|| entry.get("environment")).and_then(Value::as_object);
    match env_obj {
        Some(map) => auth_mode_from_keys(map.keys().map(String::as_str)),
        None => "other",
    }
}

fn toml_auth_mode(entry: &toml_edit::Item) -> &'static str {
    match entry.as_table_like().and_then(|t| t.get("env")).and_then(toml_edit::Item::as_table_like) {
        Some(env_table) => auth_mode_from_keys(env_table.iter().map(|(k, _)| k)),
        None => "other",
    }
}

fn check_mcp_configured(target: &McpTarget, path: &Path, server_name: &str) -> (bool, Option<&'static str>, Option<String>) {
    if !path.exists() {
        return (false, None, None);
    }
    let text = match cpt_client::files::read_text_at_most(path, MAX_CLIENT_CONFIG_BYTES) {
        Ok(s) => s,
        Err(e) => return (false, None, Some(e.to_string())),
    };
    match target.format {
        ConfigFormat::Json => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return (false, None, None);
            }
            let root = match parse_json_config(path, trimmed) {
                Ok(v) => v,
                Err(e) => return (false, None, Some(e)),
            };
            let Some(mut cur) = root.as_object() else {
                return (false, None, Some(format!("{}: top-level JSON value must be an object", path.display())));
            };
            for key in target.key_path {
                match cur.get(*key) {
                    Some(Value::Object(next)) => cur = next,
                    Some(_) => return (false, None, Some(format!("{}: '{key}' is not a JSON object", path.display()))),
                    None => return (false, None, None),
                }
            }
            match cur.get(server_name) {
                Some(entry) => (true, Some(json_auth_mode(entry)), None),
                None => (false, None, None),
            }
        }
        ConfigFormat::Toml => {
            let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
                return (false, None, Some(format!("{}: invalid TOML", path.display())));
            };
            let mut cur = doc.as_table();
            for key in target.key_path {
                match cur.get(key) {
                    Some(toml_edit::Item::Table(next)) => cur = next,
                    Some(_) => return (false, None, Some(format!("{}: '{key}' is not a TOML table", path.display()))),
                    None => return (false, None, None),
                }
            }
            match cur.get(server_name) {
                Some(entry) => (true, Some(toml_auth_mode(entry)), None),
                None => (false, None, None),
            }
        }
    }
}

fn bundled_skill_hash() -> (external_clients::BundledSkill, String) {
    let skill = external_clients::bundled_skill();
    let hash = crate::audit::sha256_hex(skill.content.as_bytes());
    (skill, hash)
}

fn inspect_skill(spec: &ExternalClientSpec, host: &HostPaths) -> (Option<PathBuf>, &'static str, Option<PathBuf>) {
    let Some(loc) = spec.skills else {
        return (None, "unsupported", None);
    };
    let (skill, expected) = bundled_skill_hash();
    let skill_dir = loc.resolve(host).join(&skill.name);
    let skill_file = skill_dir.join("SKILL.md");
    if is_symlink(&skill_dir) || is_symlink(&skill_file) {
        return (Some(skill_dir), "symlink_refused", None);
    }
    if skill_file.is_file() {
        let matched =
            cpt_client::files::read_text_at_most(&skill_file, MAX_SKILL_BYTES).ok().is_some_and(|text| crate::audit::sha256_hex(text.as_bytes()) == expected);
        return (Some(skill_dir), if matched { "up_to_date" } else { "modified_by_user" }, None);
    }
    for shared in spec.also_reads {
        let shared_file = shared.resolve(host).join(&skill.name).join("SKILL.md");
        if shared_file.is_file()
            && cpt_client::files::read_text_at_most(&shared_file, MAX_SKILL_BYTES)
                .ok()
                .is_some_and(|text| crate::audit::sha256_hex(text.as_bytes()) == expected)
        {
            return (Some(skill_dir), "covered_by_shared", Some(shared_file));
        }
    }
    (Some(skill_dir), "missing", None)
}

/// Inspect every supported external client on this host without printing any secret values.
pub fn inspect_clients(host: &HostPaths, path_env: Option<&OsStr>, server_name: &str) -> Vec<ClientStatus> {
    external_clients::clients()
        .iter()
        .map(|spec| {
            let installed = is_installed(spec, host, path_env);
            let (mcp_config_path, mcp_format, mcp_configured, mcp_auth_mode, mcp_error) = match spec.mcp {
                Some(target) => {
                    let path = target.resolve_file(host, Path::exists);
                    let (configured, auth_mode, err) = check_mcp_configured(&target, &path, server_name);
                    (Some(path), Some(format_name(target.format)), configured, auth_mode, err)
                }
                None => (None, None, false, None, None),
            };
            let (skill_dir, skill_status, skill_covered_by) = inspect_skill(spec, host);
            ClientStatus {
                id: spec.id,
                name: spec.name,
                aliases: spec.aliases,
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

/// Validate `server_name` and verify that an existing client config can be parsed and edited
/// without colliding with non-object/non-table nodes. Call before issuing a grant so a broken
/// config never leaves an orphaned grant behind.
pub fn validate_mcp_target(spec: &ExternalClientSpec, host: &HostPaths, server_name: &str) -> Result<PathBuf, String> {
    validate_server_name(server_name)?;
    let target = spec.mcp.ok_or_else(|| format!("client '{}' has no supported MCP config target", spec.id))?;
    let path = target.resolve_file(host, Path::exists);
    if !path.exists() {
        return Ok(path);
    }
    let text = cpt_client::files::read_text_at_most(&path, MAX_CLIENT_CONFIG_BYTES).map_err(|e| format!("cannot read client config {e}"))?;
    match target.format {
        ConfigFormat::Json => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(path);
            }
            let root = parse_json_config(&path, trimmed)?;
            let mut cur = root.as_object().ok_or_else(|| format!("{}: top-level JSON value must be an object", path.display()))?;
            for key in target.key_path {
                match cur.get(*key) {
                    Some(Value::Object(next)) => cur = next,
                    Some(_) => return Err(format!("{}: '{key}' must be a JSON object", path.display())),
                    None => break,
                }
            }
        }
        ConfigFormat::Toml => {
            let doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{}: invalid TOML: {e}", path.display()))?;
            let mut cur = doc.as_table();
            for key in target.key_path {
                match cur.get(key) {
                    Some(toml_edit::Item::Table(next)) => cur = next,
                    Some(_) => return Err(format!("{}: '{key}' must be a TOML table", path.display())),
                    None => break,
                }
            }
        }
    }
    Ok(path)
}

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    Ok(())
}

fn json_servers_mut<'a>(root: &'a mut Value, key_path: &[&str], path: &Path) -> Result<&'a mut Map<String, Value>, String> {
    let mut cur = root.as_object_mut().ok_or_else(|| format!("{}: top-level JSON value must be an object", path.display()))?;
    for key in key_path {
        let entry = cur.entry((*key).to_owned()).or_insert_with(|| Value::Object(Map::new()));
        cur = entry.as_object_mut().ok_or_else(|| format!("{}: '{key}' must be a JSON object", path.display()))?;
    }
    Ok(cur)
}

fn toml_servers_mut<'a>(doc: &'a mut toml_edit::DocumentMut, key_path: &[&str], path: &Path) -> Result<&'a mut toml_edit::Table, String> {
    let mut cur = doc.as_table_mut();
    for key in key_path {
        let entry = cur.entry(key).or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
        cur = entry.as_table_mut().ok_or_else(|| format!("{}: '{key}' must be a TOML table", path.display()))?;
    }
    Ok(cur)
}

fn build_toml_entry(command: &str, args: &[String], env: &BTreeMap<String, String>) -> toml_edit::Table {
    let mut entry = toml_edit::Table::new();
    entry.insert("command", toml_edit::value(command));
    let mut arr = toml_edit::Array::new();
    for arg in args {
        arr.push(arg.as_str());
    }
    entry.insert("args", toml_edit::value(arr));
    if !env.is_empty() {
        let mut env_table = toml_edit::Table::new();
        for (k, v) in env {
            env_table.insert(k, toml_edit::value(v.as_str()));
        }
        entry.insert("env", toml_edit::Item::Table(env_table));
    }
    entry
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

/// Write or update the MCP server entry for `spec`. Delegates to the client's `OwnerCli` when
/// `allow_owner_cli` is true (never passing inline secrets on argv) and the binary is found on
/// `PATH`; otherwise writes the config file atomically with private (`0600`) mode.
#[allow(clippy::too_many_arguments)]
pub fn install_mcp(
    spec: &ExternalClientSpec,
    host: &HostPaths,
    server_name: &str,
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    path_env: Option<&OsStr>,
    allow_owner_cli: bool,
) -> Result<InstallMcpResult, String> {
    let path = validate_mcp_target(spec, host, server_name)?;
    let target = spec.mcp.ok_or_else(|| format!("client '{}' has no supported MCP config target", spec.id))?;
    if allow_owner_cli {
        if let (Some(cli), Some(p)) = (target.owner_cli, path_env) {
            if let Some(owner_bin) = cpt_client::platform::find_on(cli.bin(), p) {
                let entry_json = serde_json::to_string(&target.shape.format_json(command, args, env)).map_err(|e| e.to_string())?;
                run_owner_cli(&owner_bin, &cli.add_args(server_name, &entry_json), &format!("{} mcp add-json", cli.bin()))?;
                return Ok(InstallMcpResult { path, method: "owner_cli" });
            }
        }
    }
    let existing = if path.exists() {
        cpt_client::files::read_text_at_most(&path, MAX_CLIENT_CONFIG_BYTES).map_err(|e| format!("cannot read client config {e}"))?
    } else {
        String::new()
    };
    let rendered = match target.format {
        ConfigFormat::Json => {
            let mut root: Value = if existing.trim().is_empty() { Value::Object(Map::new()) } else { parse_json_config(&path, &existing)? };
            let servers = json_servers_mut(&mut root, target.key_path, &path)?;
            servers.insert(server_name.to_owned(), target.shape.format_json(command, args, env));
            let mut out = serde_json::to_string_pretty(&root).map_err(|e| format!("{}: {e}", path.display()))?;
            out.push('\n');
            out
        }
        ConfigFormat::Toml => {
            let mut doc: toml_edit::DocumentMut = existing.parse().map_err(|e| format!("{}: invalid TOML: {e}", path.display()))?;
            let servers = toml_servers_mut(&mut doc, target.key_path, &path)?;
            servers.insert(server_name, toml_edit::Item::Table(build_toml_entry(command, args, env)));
            let mut out = doc.to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out
        }
    };
    ensure_parent(&path)?;
    cpt_client::files::replace_private(&path, rendered.as_bytes()).map_err(|e| format!("cannot write client config {}: {e}", path.display()))?;
    Ok(InstallMcpResult { path, method: "direct_file" })
}

/// Remove `server_name` from `spec`'s MCP configuration if present. Delegates to the client's
/// `OwnerCli` when available on `PATH` and the entry is currently configured.
pub fn uninstall_mcp(spec: &ExternalClientSpec, host: &HostPaths, server_name: &str, path_env: Option<&OsStr>) -> Result<UninstallMcpResult, String> {
    validate_server_name(server_name)?;
    let target = spec.mcp.ok_or_else(|| format!("client '{}' has no supported MCP config target", spec.id))?;
    let path = target.resolve_file(host, Path::exists);
    if !path.exists() {
        return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" });
    }
    if let (Some(cli), Some(p)) = (target.owner_cli, path_env) {
        if let Some(owner_bin) = cpt_client::platform::find_on(cli.bin(), p) {
            let (configured, _, _) = check_mcp_configured(&target, &path, server_name);
            if !configured {
                return Ok(UninstallMcpResult { path, removed: false, method: "owner_cli" });
            }
            run_owner_cli(&owner_bin, &cli.remove_args(server_name), &format!("{} mcp remove", cli.bin()))?;
            return Ok(UninstallMcpResult { path, removed: true, method: "owner_cli" });
        }
    }
    let existing = cpt_client::files::read_text_at_most(&path, MAX_CLIENT_CONFIG_BYTES).map_err(|e| format!("cannot read client config {e}"))?;
    let (rendered, removed) = match target.format {
        ConfigFormat::Json => {
            if existing.trim().is_empty() {
                return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" });
            }
            let mut root = parse_json_config(&path, &existing)?;
            let mut cur = root.as_object_mut().ok_or_else(|| format!("{}: top-level JSON value must be an object", path.display()))?;
            for key in target.key_path {
                match cur.get_mut(*key) {
                    Some(Value::Object(next)) => cur = next,
                    Some(_) => return Err(format!("{}: '{key}' must be a JSON object", path.display())),
                    None => return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" }),
                }
            }
            let removed = cur.remove(server_name).is_some();
            if !removed {
                return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" });
            }
            let mut out = serde_json::to_string_pretty(&root).map_err(|e| format!("{}: {e}", path.display()))?;
            out.push('\n');
            (out, true)
        }
        ConfigFormat::Toml => {
            let mut doc: toml_edit::DocumentMut = existing.parse().map_err(|e| format!("{}: invalid TOML: {e}", path.display()))?;
            let mut cur = doc.as_table_mut();
            for key in target.key_path {
                match cur.get_mut(key) {
                    Some(toml_edit::Item::Table(next)) => cur = next,
                    Some(_) => return Err(format!("{}: '{key}' must be a TOML table", path.display())),
                    None => return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" }),
                }
            }
            let removed = cur.remove(server_name).is_some();
            if !removed {
                return Ok(UninstallMcpResult { path, removed: false, method: "direct_file" });
            }
            let mut out = doc.to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            (out, true)
        }
    };
    cpt_client::files::replace_private(&path, rendered.as_bytes()).map_err(|e| format!("cannot write client config {}: {e}", path.display()))?;
    Ok(UninstallMcpResult { path, removed, method: "direct_file" })
}

/// Install the bundled `cpt` skill into `spec`'s skills directory, skipping duplicates already
/// served from `also_reads` and refusing to overwrite user-edited copies unless `force` is set.
pub fn install_skill(spec: &ExternalClientSpec, host: &HostPaths, force: bool, dry_run: bool) -> Result<SkillInstallResult, String> {
    let mut planned = BTreeSet::new();
    install_skill_with_planned(spec, host, force, dry_run, &mut planned)
}

/// Install the bundled `cpt` skill across multiple clients in order, tracking planned/installed
/// paths in memory so `--dry-run` accurately simulates shared-directory and `also_reads`
/// deduplication.
pub fn install_skills_batch(specs: &[&ExternalClientSpec], host: &HostPaths, force: bool, dry_run: bool) -> Result<Vec<SkillInstallResult>, String> {
    let mut planned = BTreeSet::new();
    let mut results = Vec::with_capacity(specs.len());
    for spec in specs {
        results.push(install_skill_with_planned(spec, host, force, dry_run, &mut planned)?);
    }
    Ok(results)
}

fn install_skill_with_planned(
    spec: &ExternalClientSpec,
    host: &HostPaths,
    force: bool,
    dry_run: bool,
    planned: &mut BTreeSet<PathBuf>,
) -> Result<SkillInstallResult, String> {
    let Some(loc) = spec.skills else {
        return Err(format!("client '{}' does not have a configured skills directory", spec.id));
    };
    let (skill, expected) = bundled_skill_hash();
    let skill_dir = loc.resolve(host).join(&skill.name);
    let dest = skill_dir.join("SKILL.md");
    reject_symlink(&skill_dir)?;
    reject_symlink(&dest)?;
    let sha256 = format!("sha256:{expected}");

    if dest.is_file() {
        let current = cpt_client::files::read_text_at_most(&dest, MAX_SKILL_BYTES).map_err(|e| format!("cannot read skill {e}"))?;
        if crate::audit::sha256_hex(current.as_bytes()) == expected {
            planned.insert(dest.clone());
            return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "up_to_date", covered_by: None, sha256 });
        }
        if !force {
            return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "modified_by_user", covered_by: None, sha256 });
        }
        if dry_run {
            planned.insert(dest.clone());
            return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "would_update", covered_by: None, sha256 });
        }
        ensure_parent(&dest)?;
        cpt_client::files::replace(&dest, skill.content.as_bytes()).map_err(|e| format!("cannot write skill {}: {e}", dest.display()))?;
        planned.insert(dest.clone());
        return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "updated", covered_by: None, sha256 });
    }

    if planned.contains(&dest) {
        return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "up_to_date", covered_by: None, sha256 });
    }

    for shared in spec.also_reads {
        let shared_file = shared.resolve(host).join(&skill.name).join("SKILL.md");
        if planned.contains(&shared_file)
            || (!is_symlink(&shared_file)
                && shared_file.is_file()
                && cpt_client::files::read_text_at_most(&shared_file, MAX_SKILL_BYTES)
                    .ok()
                    .is_some_and(|text| crate::audit::sha256_hex(text.as_bytes()) == expected))
        {
            return Ok(SkillInstallResult {
                client: spec.id.into(),
                skill: skill.name,
                path: dest,
                status: "covered_by_shared",
                covered_by: Some(shared_file),
                sha256,
            });
        }
    }

    if dry_run {
        planned.insert(dest.clone());
        return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "would_install", covered_by: None, sha256 });
    }
    ensure_parent(&dest)?;
    cpt_client::files::replace(&dest, skill.content.as_bytes()).map_err(|e| format!("cannot write skill {}: {e}", dest.display()))?;
    planned.insert(dest.clone());
    Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "installed", covered_by: None, sha256 })
}

/// Remove the bundled `cpt` skill from `spec`'s skills directory unless it was edited by the
/// user and `force` is false.
pub fn remove_skill(spec: &ExternalClientSpec, host: &HostPaths, force: bool) -> Result<SkillInstallResult, String> {
    let Some(loc) = spec.skills else {
        return Err(format!("client '{}' does not have a configured skills directory", spec.id));
    };
    let (skill, expected) = bundled_skill_hash();
    let dir = loc.resolve(host).join(&skill.name);
    let dest = dir.join("SKILL.md");
    reject_symlink(&dir)?;
    reject_symlink(&dest)?;
    let sha256 = format!("sha256:{expected}");
    if !dest.is_file() {
        return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "not_installed", covered_by: None, sha256 });
    }
    let current = cpt_client::files::read_text_at_most(&dest, MAX_SKILL_BYTES).map_err(|e| format!("cannot read skill {e}"))?;
    if crate::audit::sha256_hex(current.as_bytes()) != expected && !force {
        return Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "modified_by_user", covered_by: None, sha256 });
    }
    std::fs::remove_file(&dest).map_err(|e| format!("cannot remove skill {}: {e}", dest.display()))?;
    let _ = std::fs::remove_dir(&dir);
    Ok(SkillInstallResult { client: spec.id.into(), skill: skill.name, path: dest, status: "removed", covered_by: None, sha256 })
}
