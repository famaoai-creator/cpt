//! The seam between cpt and the agents it runs: the [`cpt_adapter`] crate (the trait, its
//! data, the built-in adapters), the adapters an operator adds as WebAssembly modules
//! (see [`wasm`]), and what cpt checks of every adapter before it trusts its answers.

pub use cpt_adapter::*;

use crate::connect::{Agent, Kind};
use std::path::{Component, Path};
use std::sync::Arc;

pub mod wasm;

/// An adapter, built in or loaded.
pub type Handle = Arc<dyn Adapter>;

/// The built-in adapters.
pub fn all() -> [&'static dyn Adapter; 7] {
    builtin::all()
}

/// The built-in adapter of an agent; `None` for an agent cpt loads (WebAssembly).
pub fn for_agent(agent: Agent) -> Option<&'static dyn Adapter> {
    let name = match agent {
        Agent::Claude => "claude",
        Agent::Codex => "codex",
        Agent::Devin => "devin",
        Agent::Grok => "grok",
        Agent::Cursor => "cursor",
        Agent::Agy => "agy",
        Agent::Api => "api",
        Agent::Wasm => return None,
    };
    by_name(name)
}

/// Where `a`'s program is: `PATH`, then where it installs itself ([`Adapter::install_paths`],
/// `~/` the person's home).
pub fn program_path(a: &dyn Adapter) -> Option<std::path::PathBuf> {
    program_path_on(a, std::env::var_os("PATH").as_deref(), std::env::var_os("HOME").map(std::path::PathBuf::from).as_deref())
}

/// [`program_path`] with a given `PATH` and home.
pub fn program_path_on(a: &dyn Adapter, path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Option<std::path::PathBuf> {
    crate::platform::Facts::host().find_on(&a.describe().program, path).or_else(|| install_paths(a, home).into_iter().find(|p| p.is_file()))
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
    let body = std::fs::read_to_string(&real).map_err(|e| format!("{}: {e}", real.display()))?;
    // The answer is the compartment's data: it does not stay behind in the agent's folder.
    let _ = std::fs::remove_file(&real);
    Ok(Some(body))
}

/// The built-in adapter named on a hook's command line (`cpt hook <name>`).
pub fn by_name(name: &str) -> Option<&'static dyn Adapter> {
    all().into_iter().find(|a| a.describe().name == name)
}

/// A built-in adapter by its name, as a handle.
pub fn handle_by_name(name: &str) -> Option<Handle> {
    [Agent::Claude, Agent::Codex, Agent::Devin, Agent::Grok, Agent::Cursor, Agent::Agy, Agent::Api]
        .into_iter()
        .filter_map(builtin_handle)
        .find(|h| h.describe().name == name)
}

fn builtin_handle(agent: Agent) -> Option<Handle> {
    Some(match agent {
        Agent::Claude => Arc::new(builtin::claude::Claude),
        Agent::Codex => Arc::new(builtin::codex::Codex),
        Agent::Devin => Arc::new(builtin::devin::Devin),
        Agent::Grok => Arc::new(builtin::grok::Grok),
        Agent::Cursor => Arc::new(builtin::cursor::Cursor),
        Agent::Agy => Arc::new(builtin::agy::Agy),
        Agent::Api => Arc::new(builtin::api::Api),
        Agent::Wasm => return None,
    })
}

/// The adapter of an LLM connection: built in, or the module its definition pins (a
/// path relative to cpt's config folder, and its sha256).
pub fn resolve(kind: &Kind, config_dir: &Path) -> Result<Handle, String> {
    let Kind::Llm { agent, wasm, .. } = kind else { return Err("not an LLM".into()) };
    if let Some(h) = builtin_handle(*agent) {
        return Ok(h);
    }
    let w = wasm.as_ref().ok_or("a WebAssembly agent needs its module")?;
    let a = wasm::WasmAdapter::load(&config_dir.join(&w.path), &w.sha256)?;
    check_describe(&a.describe(), false)?;
    Ok(Arc::new(a))
}

/// What cpt requires of an adapter's description. A loaded adapter may not reuse a
/// built-in name nor share the folders of the compartments or of another agent.
pub fn check_describe(d: &Describe, builtin: bool) -> Result<(), String> {
    let ok_name = !d.name.is_empty() && d.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !ok_name {
        return Err(format!("adapter name {:?}: use lower-case letters, digits and '-'", d.name));
    }
    if !builtin && (by_name(&d.name).is_some() || ["cpt", "llm", "web", "claude-ai"].contains(&d.name.as_str())) {
        return Err(format!("adapter name '{}' is taken", d.name));
    }
    let suffix_ok = d.home_suffix.strip_prefix('.').is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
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
    for f in &d.skills {
        let p = Path::new(f.trim_end_matches('/'));
        if f.is_empty() || p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_))) || f.contains('*') {
            return Err(format!("adapter '{}': skills folder {f:?} must be a folder inside the agent's folder", d.name));
        }
    }
    Ok(())
}

/// What cpt requires of a launch, whoever wrote it: files only in the agent's folder or
/// cpt's run folder, and none of cpt's own variables or the hook's set by the adapter.
pub fn check_launch(l: &Launch, rules: &Rules) -> Result<(), String> {
    for (path, _) in &l.files {
        let p = Path::new(path);
        let clean = p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir));
        let inside = [&rules.agent_home, &rules.run_dir].iter().any(|d| p.starts_with(d.as_str()));
        if !clean || !inside {
            return Err(format!("the adapter would write {path}, outside the agent's folder and cpt's run folder"));
        }
    }
    for (k, _) in &l.env {
        if k.starts_with("CPT_") || rules.hook_env.iter().any(|(h, _)| h == k) {
            return Err(format!("the adapter may not set {k}: cpt sets it"));
        }
    }
    Ok(())
}
