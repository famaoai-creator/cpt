//! The seam between cpt and the agents it runs: the [`cpt_adapter`] crate (the trait, its
//! data, the built-in adapters), the adapters an operator adds as WebAssembly modules
//! (see [`wasm`]), and what cpt checks of every adapter before it trusts its answers.

pub use cpt_adapter::*;

use crate::connect::{Agent, Connections, Kind, WasmRef};
use std::path::{Component, Path};
use std::sync::Arc;

pub mod wasm;

/// An adapter, built in or loaded.
pub type Handle = Arc<dyn Adapter>;

/// The built-in adapters.
pub fn all() -> &'static [&'static dyn Adapter] {
    builtin::all()
}

/// Every adapter: the built-in ones, and those the LLM connections of `config` load
/// (WebAssembly); one that cannot be loaded now is left out.
pub fn every(config: Option<&Path>) -> Vec<Handle> {
    inventory(config).adapters
}
pub struct Inventory {
    pub adapters: Vec<Handle>,
    /// The WebAssembly reference each adapter was loaded from (`None` for a built-in), and
    /// the LLM connection names that use it. Detection needs both: a label allows the
    /// connection's name, and a suggested connection pins the same module.
    pub wasm: Vec<Option<WasmRef>>,
    pub connection_names: Vec<Vec<String>>,
    pub errors: Vec<String>,
}
/// Report unavailable connections alongside the usable ones.
pub fn inventory(config: Option<&Path>) -> Inventory {
    let adapters: Vec<Handle> = builtin_names().iter().filter_map(|n| handle_by_name(n)).collect();
    let mut out = Inventory { wasm: vec![None; adapters.len()], connection_names: vec![Vec::new(); adapters.len()], adapters, errors: vec![] };
    let Some(config) = config else { return out };
    let c = match crate::connect::Connections::load(config) {
        Ok(c) => c,
        Err(e) => {
            out.errors.push(e.to_string());
            return out;
        }
    };
    let mut positions: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (name, w, result) in checked_modules(config, &c, None) {
        match result {
            Ok(a) => {
                if let Some(pos) = positions.get(&w.sha256).copied() {
                    out.connection_names[pos].push(name);
                } else {
                    positions.insert(w.sha256.clone(), out.adapters.len());
                    out.adapters.push(a);
                    out.wasm.push(Some(w));
                    out.connection_names.push(vec![name]);
                }
            }
            Err(e) => out.errors.push(format!("{name}: {e}")),
        }
    }
    out
}

/// Use the same configuration snapshot as the other ext checks.
pub(crate) fn module_errors(config: &Path, c: &Connections) -> impl Iterator<Item = String> {
    checked_modules(config, c, None).into_iter().filter_map(|(name, _, result)| result.err().map(|e| format!("{name}: {e}")))
}

/// What `cpt ext check` says of each module that loads, beyond that it loads: the optional
/// requests it has that fail (wrong), and what it publishes that cpt asks of built-in
/// adapters only (worth knowing). One entry per module, under its first connection's name.
pub(crate) fn module_notes(config: &Path, c: &Connections) -> (Vec<String>, Vec<String>) {
    let (mut wrong, mut notes) = (Vec::new(), Vec::new());
    let mut seen = std::collections::BTreeSet::new();
    for (name, w, result) in checked_modules(config, c, None) {
        if result.is_err() || !seen.insert(w.sha256.clone()) {
            continue;
        }
        // The module as itself (not as `dyn Adapter`), loaded again from its pinned bytes.
        let Ok(module) = wasm::WasmAdapter::load(&config.join(&w.path), &w.sha256) else { continue };
        wrong.extend(module.failing_optional_requests().into_iter().map(|e| format!("{name}: its request {e}")));
        notes.extend(only_of_builtins(&module).into_iter().map(|n| format!("adapter '{name}': {n}")));
    }
    (wrong, notes)
}

/// What a loaded adapter publishes that cpt reads from built-in adapters only, each with
/// what to do instead (the table in docs/extending.md).
pub fn only_of_builtins(a: &dyn Adapter) -> Vec<String> {
    let d = a.describe();
    let mut out = Vec::new();
    if d.model_limits.iter().any(|m| m.price.is_some()) {
        out.push("its list prices are not used as defaults (a budget is counted with built-in adapters' prices and prices.json): write its models' rates in prices.json".to_owned());
    }
    if let Some(h) = a.hosted() {
        out.push(format!("its sign-in connectors ({}) are not offered: only a built-in adapter's sign-in reaches hosted connectors; declare them as connectors in connections.toml", h.kind));
    }
    out
}

// A full audit verifies every path, including aliases. For one launch, aliases
// with the same pin cannot conflict: verify only the chosen path for that pin.
// Never reuse compiled code across checks or before verifying the current bytes.
fn checked_modules(config: &Path, c: &Connections, requested: Option<&WasmRef>) -> Vec<(String, WasmRef, Result<Handle, String>)> {
    use std::collections::BTreeMap;
    let mut entries = Vec::new();
    let mut paths = BTreeMap::<_, Result<Handle, String>>::new();
    let mut modules = BTreeMap::<String, Handle>::new();
    let mut owners = BTreeMap::<String, BTreeMap<String, String>>::new();
    let configured = c.defs.iter().filter_map(|(name, kind)| match kind {
        Kind::Llm { agent: Agent::Wasm, wasm: Some(w), .. } if requested.is_none_or(|r| r.sha256 != w.sha256) => Some((name.as_str(), w)),
        _ => None,
    });
    for (name, w) in requested.into_iter().map(|w| (w.path.as_str(), w)).chain(configured) {
        let result = paths.entry((&w.path, &w.sha256)).or_insert_with(|| {
            let path = config.join(&w.path);
            if let Some(handle) = modules.get(&w.sha256) {
                wasm::WasmModule::verified_bytes(&path, &w.sha256, "adapter")?;
                return Ok(handle.clone());
            }
            let a = wasm::WasmAdapter::load(&path, &w.sha256)?;
            let d = a.describe();
            check_describe(&d, false)?;
            for key in [d.name, d.home_suffix] {
                owners.entry(key).or_default().insert(w.sha256.clone(), name.to_owned());
            }
            let handle = Arc::new(a) as Handle;
            modules.insert(w.sha256.clone(), handle.clone());
            Ok(handle)
        });
        entries.push((name.to_owned(), w.clone(), result.clone()));
    }
    for (_, w, result) in &mut entries {
        if let Ok(a) = result {
            let d = a.describe();
            for (field, key) in [("name", d.name), ("home_suffix", d.home_suffix)] {
                if let Some((_, peer)) = owners[&key].iter().find(|(pin, _)| **pin != w.sha256) {
                    *result = Err(format!(
                        "adapter {field} '{key}' is shared by different modules (also '{peer}'); \
                         align adapter_sha256 in connections.toml or rebuild with a unique name and home suffix"
                    ));
                    break;
                }
            }
        }
    }
    entries
}

/// The built-in adapter of an agent; `None` for an agent cpt loads (WebAssembly).
pub fn for_agent(agent: Agent) -> Option<&'static dyn Adapter> {
    match agent {
        Agent::Builtin(name) => by_name(name),
        Agent::Wasm => None,
    }
}

/// The names of the built-in adapters, in their order.
pub fn builtin_names() -> &'static [&'static str] {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| all().iter().map(|a| &*Box::leak(a.describe().name.into_boxed_str())).collect())
}

/// Where `a`'s program is ([`program_to_run`]), when it is installed.
pub fn program_path(a: &dyn Adapter) -> Option<std::path::PathBuf> {
    program_to_run(a, None).ok()
}

/// The program cpt starts for `a`, as an absolute path: the one its variable names
/// (`program_var`, a bare name on PATH or an absolute path), else cpt itself (`cpt_exe`) for
/// an adapter whose program is cpt, else [`program_path_on`] with this process's PATH and the
/// person's home. Every launch, probe and sign-in use of an agent's program goes through here.
pub fn program_to_run(a: &dyn Adapter, cpt_exe: Option<&Path>) -> Result<std::path::PathBuf, String> {
    program_to_run_on(a, cpt_exe, std::env::var_os("PATH").as_deref())
}

pub(crate) fn program_to_run_on(a: &dyn Adapter, cpt_exe: Option<&Path>, path: Option<&std::ffi::OsStr>) -> Result<std::path::PathBuf, String> {
    let d = a.describe();
    if let Some(named) = std::env::var_os(&d.program_var) {
        let named = named.to_str().ok_or_else(|| format!("{} is not text", d.program_var))?;
        return cpt_client::platform::program(named, path).map_err(|e| format!("{}: {e}", d.program_var));
    }
    if let Some(exe) = cpt_exe.filter(|_| d.program == "cpt") {
        return Ok(exe.to_path_buf());
    }
    program_path_on(a, path, cpt_client::env::home().as_deref()).ok_or_else(|| {
        format!("{} ({}) is not installed on this machine ({}); or name its program in {}", d.display, d.program, cpt_client::platform::SEARCHED, d.program_var)
    })
}

/// `a`'s program on a given `PATH`, then where it installs itself ([`Adapter::install_paths`],
/// `~/` read as `home`): each resolved by `cpt_client::platform::program`.
pub fn program_path_on(a: &dyn Adapter, path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Option<std::path::PathBuf> {
    crate::platform::Facts::host().find_on(&a.describe().program, path).or_else(|| installed_at(a, home).next())
}

/// The places of [`install_paths`] that hold a program cpt may run, in their order.
pub fn installed_at(a: &dyn Adapter, home: Option<&Path>) -> impl Iterator<Item = std::path::PathBuf> {
    install_paths(a, home).into_iter().filter_map(|p| cpt_client::platform::program(p.to_str()?, None).ok())
}

/// [`Adapter::install_paths`] with `~/` read as `home` (left out without one). An entry
/// that is not absolute then (or climbs with `..`) is left out: it would be found from
/// whatever folder cpt runs in.
pub fn install_paths(a: &dyn Adapter, home: Option<&Path>) -> Vec<std::path::PathBuf> {
    a.install_paths()
        .iter()
        .filter_map(|p| match p.strip_prefix("~/") {
            Some(rest) => home.map(|h| h.join(rest)),
            None => Some(std::path::PathBuf::from(p)),
        })
        .filter(|p| p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir)))
        .collect()
}

/// The most of a spilled answer cpt reads back.
pub const SPILL_LIMIT: u64 = 16 << 20;

/// A tool's answer that `adapter`'s agent saved to a file instead of passing it on (`text`
/// is the agent's note): the file's text, read once and removed. Only a plain file inside
/// `within` (the agent's own folder that cpt made) is read; `None` when the note names no
/// such file, or the adapter says nothing was spilled.
pub fn read_spilled(adapter: &dyn Adapter, text: &str, within: &Path) -> Result<Option<String>, String> {
    let Some(named) = adapter.spilled_result(text) else { return Ok(None) };
    let path = Path::new(&named);
    let Ok(meta) = std::fs::symlink_metadata(path) else { return Ok(None) };
    let (Ok(real), Ok(base)) = (path.canonicalize(), within.canonicalize()) else { return Ok(None) };
    if !meta.is_file() || !real.starts_with(&base) {
        return Err(format!("the agent says its answer is in {}, outside its own folder: not read", path.display()));
    }
    if meta.len() > SPILL_LIMIT {
        return Err(format!("the spilled answer is {} bytes, over {SPILL_LIMIT}: ask for less", meta.len()));
    }
    let body = cpt_client::files::read_text_at_most(&real, SPILL_LIMIT).map_err(|e| format!("{e}"))?;
    // The answer is the compartment's data: it does not stay behind in the agent's folder.
    let _ = std::fs::remove_file(&real);
    Ok(Some(body))
}

/// The built-in adapter named on a hook's command line (`cpt hook <name>`).
pub fn by_name(name: &str) -> Option<&'static dyn Adapter> {
    all().iter().copied().find(|a| a.describe().name == name)
}

/// A built-in adapter by its name, as a handle.
pub fn handle_by_name(name: &str) -> Option<Handle> {
    builtin::new(name)
}

/// The adapter of an LLM connection: built in, or the module its definition pins (a
/// path relative to cpt's config folder, and its sha256).
pub fn resolve(kind: &Kind, config_dir: &Path) -> Result<Handle, String> {
    let Kind::Llm { agent, wasm, .. } = kind else { return Err("not an LLM".into()) };
    if let Agent::Builtin(name) = agent {
        return handle_by_name(name).ok_or_else(|| format!("no built-in adapter '{name}'"));
    }
    let w = wasm.as_ref().ok_or("a WebAssembly agent needs its module")?;
    resolve_module(config_dir, &Connections::load(config_dir)?, w)
}

fn resolve_module(config: &Path, c: &Connections, w: &WasmRef) -> Result<Handle, String> {
    checked_modules(config, c, Some(w)).into_iter().next().ok_or("missing requested module")?.2
}

/// The adapter that runs the LLM `name` (a built-in name, or an LLM connection of
/// `config_dir`'s `connections.toml`).
pub fn of_llm(config_dir: &Path, name: &str) -> Result<Handle, String> {
    let c = crate::connect::Connections::load(config_dir)?;
    match c.kind(name) {
        Some(Kind::Llm { agent: Agent::Wasm, wasm: Some(w), .. }) => resolve_module(config_dir, &c, &w),
        Some(k @ Kind::Llm { .. }) => resolve(&k, config_dir),
        Some(_) => Err(format!("'{name}' is not an LLM")),
        None => Err(format!("no LLM '{name}': not a built-in name, and {} defines none", config_dir.join(crate::connect::CONNECTIONS_FILE).display())),
    }
}

/// What cpt requires of an adapter's description. A loaded adapter may not reuse a
/// built-in name nor share the folders of the compartments or of another agent.
pub fn check_describe(d: &Describe, builtin: bool) -> Result<(), String> {
    let ok_name = crate::name::ok(&d.name);
    if !ok_name {
        return Err(format!("adapter name {:?}: use lowercase letters, digits, '-' and '_', a letter or digit first, at most 63", d.name));
    }
    // `llm` is a connection's kind (`kind = "llm"`), not a name, but reads as one.
    if !builtin && (by_name(&d.name).is_some() || crate::connect::reserved(&d.name) || d.name == "llm") {
        return Err(format!(
            "adapter name '{}' is taken: cpt gives it a meaning of its own (a built-in adapter or LLM, 'web', 'cpt', 'llm', or a sign-in's connectors); give the adapter another name in its Describe and rebuild the module",
            d.name
        ));
    }
    let suffix_ok =
        d.home_suffix.strip_prefix('.').is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
    if !(suffix_ok || builtin && d.home_suffix.is_empty()) {
        return Err(format!("adapter '{}': its folder suffix must be '.' and a name, not {:?}", d.name, d.home_suffix));
    }
    if !builtin && all().iter().any(|a| a.describe().home_suffix == d.home_suffix) {
        return Err(format!("adapter '{}': the folder suffix {} is another agent's", d.name, d.home_suffix));
    }
    let var_ok = d.program_var.starts_with("CPT_") && d.program_var.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !var_ok || d.program.is_empty() {
        return Err(format!("adapter '{}': needs a program and a CPT_ variable to override it", d.name));
    }
    if !d.reserved_settings.iter().any(|s| s == "hooks") {
        return Err(format!("adapter '{}': hooks must be among the settings cpt owns", d.name));
    }
    // An option or a prompt here would record a session that died as one that ended.
    if let Some(c) = d.account_commands.iter().find(|c| !crate::name::ok(c)) {
        return Err(format!("adapter '{}': account command {c:?} must be a subcommand's name (lowercase letters, digits, '-', '_')", d.name));
    }
    for f in &d.memory {
        if !inside_folder(f) {
            return Err(format!("adapter '{}': memory {f:?} must be a file or folder inside the agent's folder", d.name));
        }
    }
    for f in &d.home_private {
        if !inside_folder(f) {
            return Err(format!(
                "adapter '{}': home place {f:?} must be a file or folder inside the person's home: write it relative to the home (`.my-agent/`), without a leading `/`, `..` or `*`",
                d.name
            ));
        }
    }
    for f in &d.skills {
        if !inside_folder(f) {
            return Err(format!("adapter '{}': skills folder {f:?} must be a folder inside the agent's folder", d.name));
        }
    }
    Ok(())
}

/// Whether `f` (a trailing `/` names a folder) is a plain path inside the agent's folder.
fn inside_folder(f: &str) -> bool {
    let p = Path::new(f.trim_end_matches('/'));
    // `/` alone names no place inside the folder but the folder itself.
    !p.as_os_str().is_empty() && !f.contains('*') && !p.is_absolute() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// What cpt requires of a launch, whoever wrote it: files only in the agent's folder or
/// cpt's run folder, and none of cpt's own variables or the hook's set by the adapter.
pub fn check_launch(l: &Launch, rules: &Rules) -> Result<(), crate::CptError> {
    for (path, _) in &l.files {
        let p = Path::new(path);
        let clean = p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir));
        let inside = [&rules.agent_home, &rules.run_dir].iter().any(|d| p.starts_with(d.as_str()));
        if !clean || !inside {
            return Err(format!("the adapter would write {path}, outside the agent's folder and cpt's run folder").into());
        }
    }
    for (k, _) in &l.env {
        if k.starts_with("CPT_") || rules.hook_env.iter().any(|(h, _)| h == k) {
            return Err(crate::CptError::refused(format!("the adapter may not set {k}: cpt sets it")));
        }
    }
    Ok(())
}
