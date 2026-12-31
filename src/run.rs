//! `cpt run`: start an agent (Claude Code, or Codex) as one compartment, with the hook and
//! an OS sandbox.
//!
//! Codex gets the same rules in its own terms (see [`codex_config`]): its own `CODEX_HOME`,
//! hooks in that home's `config.toml`, a permission profile for the sandbox of its
//! commands, the MCP servers the label allows, web search only with `web`. Codex has no
//! file-reading tool of its own: its reads are shell commands, which its sandbox confines.
//!
//! The hook covers Claude Code's file tools. Claude Code's own sandbox (Seatbelt on
//! macOS, bubblewrap on Linux) covers `Bash` and every process it starts, so
//! `cat ../company-b/x` or `python -c "open(...)"` fail at the OS level. This module
//! turns the labels and agreements into that sandbox's settings and attaches the cpt MCP
//! server (perception and work tools) for the same compartment.
//!
//! The label's `allow` list decides every connection (see [`crate::connect`]): the LLM
//! contract (the first `llm` name), the connectors started, the hosts shell commands may
//! reach, whether WebFetch and WebSearch work (`web`) and whether claude.ai connectors stay
//! (`claude-ai`). A name nobody defines stops the launch. The hook sees every tool call
//! and refuses tools whose reach cpt does not know.
//!
//! Claude Code's own memory is split too: each compartment gets its own config folder
//! (`CLAUDE_CONFIG_DIR` = `<state>/agents/<compartment>`), so memory, history, sign-in,
//! plugins and user-level CLAUDE.md never cross compartments. The session reads and writes
//! its own folder (auto memory works); `~/.claude`, the other compartments' folders and
//! cpt's config (connections and their credentials) are closed to it.

use crate::agreement::{self, Agreement};
use crate::connect::{self, Agent, Connections, Kind};
use crate::label::{CompartmentId, Label, LABEL_FILE};
use crate::locate::{locate, Location};
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// What `cpt run` will start.
#[derive(Debug, Clone)]
pub struct Plan {
    pub compartment: CompartmentId,
    /// The compartment's folder.
    pub dir: PathBuf,
    pub root: PathBuf,
    /// Passed to `claude --settings`.
    pub settings: Value,
    /// Passed to `claude --mcp-config`.
    pub mcp: Value,
    /// Per connector of the session, what its bridge is told to run
    /// ([`connect::bridged_sha256`]): recorded with the launch.
    pub bridged: serde_json::Map<String, Value>,
    /// Environment for `claude`: the contract's, plus `CPT_SESSION` and `CPT_RUN`.
    pub env: Vec<(String, String)>,
    /// The LLM this session uses.
    pub llm: String,
    /// The program that runs it.
    pub agent: Agent,
    /// Its adapter (see [`crate::adapter`]), and the agent as the person knows it.
    pub adapter: crate::adapter::Handle,
    pub agent_display: String,
    /// The model and effort chosen (`None`: the agent's default).
    pub model: Option<String>,
    pub effort: Option<String>,
    /// What the service does with what it is sent (the contract's `retention`/`routing`).
    pub contract: connect::Contract,
    /// The role of the label it runs as (`cpt run --role`).
    pub role: Option<String>,
    /// Keep the launch read-only even if the label changes later.
    pub scoped_read_only: bool,
    /// Settings in the agent's folder sessions may not write (see
    /// [`crate::adapter::Describe::protected`]), with the files cpt writes there.
    pub protected: Vec<PathBuf>,
    /// The agent's own folder (memory, sign-in): `CLAUDE_CONFIG_DIR` or `CODEX_HOME`.
    pub agent_home: PathBuf,
    /// Files to write before starting the agent.
    pub files: Vec<(PathBuf, String)>,
    /// The skills the session gets (common's and its compartment's), copied into the agent
    /// folder before the start (see [`crate::skills`]).
    pub skills: Vec<crate::skills::Skill>,
    /// Where the agent reads them, in its folder (the adapter's `Describe::skills`).
    pub skill_dirs: Vec<String>,
    /// Arguments for the agent, before the ones the person adds after `--`.
    pub args: Vec<String>,
    /// Human-readable summary of what is open and closed.
    pub notes: Vec<String>,
}

/// A launch that loads MCP servers besides cpt's (see [`crate::adapter::McpLoading`]: one
/// not made strict, as Claude Code's that keeps the claude.ai connectors, since its strict
/// argument drops them too) refuses while other MCP servers are defined where the agent
/// would load them: the adapter's project files from the working directory up to `/` (a
/// session can write one) and what its folder holds (the adapter's hosted guard). An
/// adapter that does not say where its agent loads servers from is refused.
pub fn other_mcp_servers(cwd: &Path, root: &Path, adapter: &dyn crate::adapter::Adapter, agent_home: &Path) -> Result<(), String> {
    let _ = root;
    let d = adapter.describe();
    let Some(mcp) = &d.mcp else {
        return Err(format!(
            "the adapter '{}' does not say where {} loads MCP servers from (an adapter built before cpt asked); rebuild it to launch",
            d.name, d.display
        ));
    };
    let display = &d.display;
    let why = format!("the launch keeps {display}'s own connectors, and {display} then loads MCP servers besides cpt's");
    for dir in cwd.ancestors() {
        for name in &mcp.project_files {
            let f = dir.join(name);
            if f.exists() {
                return Err(format!(
                    "cannot start {display} here: {} defines MCP servers that {display} would load, because {why}. Move the file \
                     out of the way, turn its servers into cpt connectors (cpt connectors prints entries), or drop the connectors from the label",
                    f.display()
                ));
            }
        }
    }
    own_mcp_servers(adapter, agent_home).map_err(|e| format!("{e} ({why})"))
}

/// Refuse while the agent's folder holds what `adapter`'s hosted connectors' guard refuses
/// (Claude Code's own MCP servers or plugins: unless strict it would start them, outside
/// every sandbox). The adapter is the one the launch runs, built-in or WebAssembly; one
/// that declares no guard is refused, since nothing says its folder is safe.
pub fn own_mcp_servers(adapter: &dyn crate::adapter::Adapter, agent_home: &Path) -> Result<(), String> {
    // What the folder may not hold is the adapter's to say (its hosted connectors' guard).
    match adapter.hosted() {
        Some(h) => crate::hosted::guard(adapter, &h, agent_home),
        None => {
            Err(format!("the adapter '{}' launches its agent loading MCP servers besides cpt's but declares no guard for its own", adapter.describe().name))
        }
    }
}

/// The role `name` of compartment `session`'s label, with the compartment's folder.
pub fn role_in(root: &Path, session: &CompartmentId, name: &str) -> Result<(PathBuf, crate::label::Role), String> {
    let (_, dir) = compartments(root)?
        .into_iter()
        .find(|(id, _)| id == session)
        .ok_or_else(|| format!("compartment '{session}' has no folder under {}", root.display()))?;
    let role = crate::label::read(&dir)?.role(name)?.clone();
    Ok((dir, role))
}

/// The instructions file of a role, if it has one: its path and text (at most 64 KiB).
pub fn role_instructions(root: &Path, session: &CompartmentId, name: &str) -> Result<Option<(PathBuf, String)>, String> {
    let (dir, role) = role_in(root, session, name)?;
    let Some(f) = role.instructions else { return Ok(None) };
    let path = dir.join(f);
    let meta = fs::symlink_metadata(&path).map_err(|e| format!("role '{name}': cannot read {}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return Err(format!("role '{name}': {} is not a plain file of at most 64 KiB", path.display()));
    }
    let text = fs::read_to_string(&path).map_err(|e| format!("role '{name}': cannot read {}: {e}", path.display()))?;
    Ok(Some((path, text)))
}

/// The content hashes of the files at `paths` (folders: the files in them, to a depth of
/// 4), by path. Missing files are left out.
pub fn fingerprint(paths: &[PathBuf]) -> std::collections::BTreeMap<String, String> {
    fn add(p: &Path, depth: usize, out: &mut std::collections::BTreeMap<String, String>) {
        let Ok(m) = fs::symlink_metadata(p) else { return };
        if m.is_file() {
            if let Ok(b) = fs::read(p) {
                out.insert(s(p), crate::audit::sha256_hex(&b));
            }
        } else if m.is_dir() && depth < 4 {
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                add(&e.path(), depth + 1, out);
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    for p in paths {
        add(p, 0, &mut out);
    }
    out
}

/// Every compartment under `root` (symlinks are not followed): its labeled folders, but
/// those inside another compartment that its label does not name (see `inner`). An id
/// found in two folders is an error.
pub fn compartments(root: &Path) -> Result<Vec<(CompartmentId, PathBuf)>, String> {
    Ok(discover_compartments(root, |_| ())?.into_iter().map(|(id, (dir, ()))| (id, dir)).collect())
}

/// What one walk of the tree found: every valid compartment, and the labels a caller
/// reports as broken. The labels are the walk's evidence, not authority for later use:
/// a caller that acts on one reads it again at the compartment's folder.
type CompartmentLabels = std::collections::BTreeMap<CompartmentId, (PathBuf, Label)>;
type BrokenLabels = Vec<(String, String)>;

#[derive(Debug, Clone)]
pub struct CompartmentScan {
    root: PathBuf,
    compartments: std::collections::BTreeMap<CompartmentId, PathBuf>,
    broken_labels: BrokenLabels,
}

impl CompartmentScan {
    /// List the tree once.
    pub fn scan(root: &Path) -> Result<Self, String> {
        let (labels, broken) = scan_tree(root)?;
        let compartments = labels.into_iter().map(|(id, (dir, _))| (id, dir)).collect();
        Ok(Self { root: root.to_path_buf(), compartments, broken_labels: broken })
    }

    /// The compartment's folder as the walk found it, while it is still reached there
    /// without a symlink (the walk itself never follows one).
    pub fn dir(&self, id: &CompartmentId) -> Option<&Path> {
        self.compartments.get(id).filter(|dir| self.reachable_without_symlink(dir)).map(PathBuf::as_path)
    }

    /// Every compartment's id and folder, sorted by id. A folder replaced by a symlink, or
    /// one whose parent was, is absent just as it would be in a fresh walk.
    pub fn dirs(&self) -> impl Iterator<Item = (&CompartmentId, &PathBuf)> {
        self.compartments.iter().filter(|(_, dir)| self.reachable_without_symlink(dir))
    }

    fn reachable_without_symlink(&self, dir: &Path) -> bool {
        let Ok(rel) = dir.strip_prefix(&self.root) else { return false };
        let mut at = self.root.clone();
        for component in rel.components() {
            at.push(component.as_os_str());
            let Ok(meta) = fs::symlink_metadata(&at) else { return false };
            if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
                return false;
            }
        }
        true
    }

    /// Folders whose own label does not parse, as `intake::broken_labels` reports them.
    pub fn broken_labels(&self) -> &[(String, String)] {
        &self.broken_labels
    }

    /// The broken labels of the walk that still do not parse. Reporting one is not a reason
    /// to keep saying a label is broken after a person has fixed it during a long tick.
    pub fn broken_labels_now(&self, root: &Path) -> Vec<(String, String)> {
        self.broken_labels
            .iter()
            .filter_map(|(folder, _)| match crate::label::read(&root.join(folder)) {
                Ok(_) => None,
                Err(e) => Some((folder.clone(), e)),
            })
            .collect()
    }

    /// How many valid compartments the walk found.
    pub fn len(&self) -> usize {
        self.compartments.len()
    }

    /// Whether the walk found no valid compartment.
    pub fn is_empty(&self) -> bool {
        self.compartments.is_empty()
    }
}

/// One tree walk, with the labels kept for the caller that is building the authoritative
/// compartment list now. [`CompartmentScan`] drops the labels: later users only get folders.
fn scan_tree(root: &Path) -> Result<(CompartmentLabels, BrokenLabels), String> {
    let mut out = CompartmentLabels::new();
    let mut broken = Vec::new();
    // `depth` and `broken_visible` reproduce intake::broken_labels' narrower view in the
    // same walk: it looks six folders down and does not enter dot folders. Discovery
    // itself keeps going: a label deeper than that still makes a compartment.
    let mut stack = vec![(root.to_path_buf(), 0usize, true)];
    while let Some((dir, depth, broken_visible)) = stack.pop() {
        if dir.join(LABEL_FILE).is_file() {
            let mut valid = false;
            if let Ok(crate::locate::Resolved { path, location: Location::Compartment { label, label_dir, .. } }) = locate(&dir, &dir) {
                if path == label_dir {
                    valid = true;
                    if let Some((other, _)) = out.get(&label.compartment) {
                        return Err(format!(
                            "compartment '{}' is labeled in two folders, {} and {}; a person removes one",
                            label.compartment,
                            other.display(),
                            dir.display()
                        ));
                    }
                    out.insert(label.compartment.clone(), (dir.clone(), label));
                }
            }
            // A label invalid in itself is reported; one invalid only because of where it
            // sits (not named in `inner`, say) is not, as intake::broken_labels has it.
            if !valid && broken_visible && depth <= 6 {
                if let Err(e) = crate::label::read(&dir) {
                    let rel = dir.strip_prefix(root).unwrap_or(&dir).to_string_lossy().replace('\\', "/");
                    broken.push((rel, e));
                }
            }
        }
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            // Gone since its parent was listed (a build's temporary folder): no compartment
            // is in it. Any other error may hide one, so it stops here.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && dir != root => continue,
            Err(e) => return Err(format!("cannot list {}: {e}", dir.display())),
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() && entry.file_name() != crate::audit::AUDIT_DIR {
                let name = entry.file_name();
                let child_broken_visible = broken_visible && depth < 6 && !name.to_string_lossy().starts_with('.');
                stack.push((entry.path(), depth + 1, child_broken_visible));
            }
        }
    }
    broken.sort();
    Ok((out, broken))
}

/// Keep the verified label data each caller needs while indexing duplicate IDs.
pub(crate) fn discover_compartments<T>(root: &Path, project: impl Fn(Label) -> T) -> Result<std::collections::BTreeMap<CompartmentId, (PathBuf, T)>, String> {
    Ok(scan_tree(root)?.0.into_iter().map(|(id, (dir, label))| (id, (dir, project(label)))).collect())
}

/// The folder an agreement opens, if it exists and is reached without symlinks.
fn granted_dir(a: &Agreement, owner_dir: &Path) -> Option<PathBuf> {
    let mut p = owner_dir.to_path_buf();
    for c in a.path.components() {
        if let Component::Normal(n) = c {
            p.push(n);
        }
    }
    (p.canonicalize().ok()? == p).then_some(p)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// What [`plan`] needs.
pub struct Input<'a> {
    pub cwd: &'a Path,
    pub cpt_exe: &'a Path,
    pub home: &'a Path,
    pub today: &'a str,
    /// Names this launch; see `CPT_RUN`.
    pub run_id: &'a str,
    pub connections: &'a Connections,
    /// The LLM to use, one the label allows; `None` for the first it allows.
    pub llm: Option<&'a str>,
    /// The model and effort the person asks for (`cpt run --model / --effort`); `None`:
    /// the LLM contract's default, if it has one.
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// The role of the label to run as (see [`crate::label::Role`]); `None`: none.
    pub role: Option<&'a str>,
    /// cpt's own settings (`CPT_STATE_DIR`, `CPT_CONFIG_DIR`, what built-in drivers read) to pass on
    /// to the MCP server, which Claude Code starts with a bare environment.
    pub pass_env: &'a [(String, String)],
    /// Where the compartments' agent config folders live (`<state>/agents`).
    pub agents: &'a Path,
    /// cpt's config folder: connections and their credentials, closed to sessions.
    pub config_dir: &'a Path,
}

/// Places a session must not read: other sessions' memory, cpt's config. Passed to the
/// hook as `CPT_PRIVATE` (separated by newlines), with the session's own folder as
/// `CPT_AGENT_HOME`.
pub const PRIVATE_ENV: &str = "CPT_PRIVATE";

/// Prefixes of the variables of the starting shell an agent does not inherit: cpt's own
/// (`CPT_`), agent sessions' own, as each built-in adapter names them
/// ([`crate::adapter::Describe::own_env`]), and the LLM credentials and settings each names
/// ([`crate::adapter::Describe::credentials`]). An LLM contract sets what its sessions need
/// in `env`.
///
/// With `config`, the adapters the LLM connections add as WebAssembly name theirs too: a
/// session of any agent then inherits none of them, as with the built-in ones.
pub fn inherited_prefixes(config: Option<&Path>) -> Vec<String> {
    let mut out: Vec<String> = vec!["CPT_".to_owned()];
    for d in crate::adapter::every(config).iter().map(|a| a.describe()) {
        for p in d.own_env.into_iter().chain(d.credentials) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}
pub const AGENT_HOME_ENV: &str = "CPT_AGENT_HOME";

pub(crate) struct Criteria<'a> {
    pub compartment: &'a crate::label::CompartmentId,
    pub config_dir: &'a Path,
    pub exe: Option<&'a Path>,
    pub role_name: Option<&'a str>,
    pub role: Option<&'a crate::label::Role>,
    pub llm: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub auto: bool,
    pub ask: bool,
}

pub(crate) struct Selected {
    pub name: String,
    kind: Kind,
    pub adapter: crate::adapter::Handle,
    described: crate::adapter::Describe,
    model: Option<String>,
    effort: Option<String>,
    skipped: Vec<String>,
}

pub(crate) fn select(allowed: &[(String, Kind)], i: Criteria<'_>) -> Result<Selected, crate::CptError> {
    let me = i.compartment;
    let llms: Vec<&(String, Kind)> = allowed.iter().filter(|(n, k)| matches!(k, Kind::Llm { .. }) && i.role.is_none_or(|r| r.allows(n, true))).collect();
    let first = match i.llm {
        Some(want) => llms.iter().find(|(n, _)| n == want).ok_or_else(|| {
            let names: Vec<&str> = llms.iter().map(|(n, _)| n.as_str()).collect();
            let as_role = i.role_name.map(|r| format!(" as the role '{r}'")).unwrap_or_default();
            crate::CptError::refused(format!("compartment '{me}' does not allow the LLM '{want}'{as_role} (it allows: {})", names.join(", ")))
        })?,
        None => llms.first().ok_or_else(|| {
            crate::CptError::refused(format!(
                "compartment '{me}' allows no LLM: add '{}' (this compartment's own sign-in) or an llm connection to allow",
                cpt_adapter::builtin::DEFAULT
            ))
        })?,
    };
    let defaults = i.role;
    let tier = defaults.and_then(|r| r.model_tier.as_deref()).filter(|_| i.model.is_none());
    let minimum = defaults.and_then(|r| r.min_context);
    let limits = if tier.is_some() || minimum.is_some() { crate::context::Limits::load(Some(i.config_dir))? } else { Default::default() };
    let auto = i.llm.is_none() && i.auto;
    let compatible = |(llm_name, kind): &(String, Kind)| -> Result<_, crate::CptError> {
        let Kind::Llm { choice, .. } = kind else { unreachable!("filtered") };
        let adapter = crate::adapter::resolve(kind, i.config_dir)?;
        if i.ask && adapter.ask(None).is_none() {
            return Err(format!("cpt ask does not drive {} yet; use cpt run --llm {} -- <its own arguments>", adapter.describe().display, llm_name).into());
        }
        if auto {
            crate::adapter::program_to_run(&*adapter, i.exe)?;
        }
        let described = adapter.describe();
        let resolved = tier.map(|t| limits.for_tier(&described, choice, t, minimum)).transpose().map_err(|e| format!("the LLM '{llm_name}': {e}"))?;
        let (model, mut effort) = choice
            .pick(i.model.or_else(|| defaults?.model.as_deref()).or(resolved.as_deref()), i.effort.or_else(|| defaults?.effort.as_deref()))
            .map_err(|e| format!("the LLM '{llm_name}': {e}"))?;
        if let Some(min) = minimum {
            if model.as_deref().and_then(|m| limits.window_for(&described, m)).is_none_or(|n| n < min) {
                return Err(format!("the LLM '{llm_name}' needs a known context window of at least {min} tokens for this role").into());
            }
        }
        if defaults.is_some_and(|r| r.subagents == Some(false)) && !described.can_disable_subagents {
            return Err(format!("{} cannot guarantee subagents = false", described.display).into());
        }
        if effort.is_none() && !described.explicit_effort_only {
            effort = defaults.and_then(|r| r.reasoning.clone()).filter(|hint| described.efforts.contains(hint));
        }
        if let Some(e) = &effort {
            if described.efforts.is_empty() {
                return Err(format!("{} takes no effort", described.display).into());
            }
            if !described.efforts.contains(e) {
                return Err(format!("{} takes the efforts {}, not '{e}'", described.display, described.efforts.join(", ")).into());
            }
        }
        if let Some(m) = &model {
            let ok = !m.is_empty() && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/@[]".contains(c));
            if !ok {
                return Err(format!("'{m}' is no model name").into());
            }
        }
        Ok((adapter, described, model, effort))
    };
    // Try only static capability checks, before any launch or disclosure.
    let mut chosen = *first;
    let mut result = compatible(chosen);
    let mut skipped = Vec::new();
    if auto {
        for candidate in llms.iter().skip(1) {
            let Err(error) = &result else { break };
            skipped.push(format!("{}: {error}", chosen.0));
            chosen = candidate;
            result = compatible(chosen);
        }
    }
    let (adapter, described, model, effort) = result.map_err(|error| {
        if skipped.is_empty() {
            error
        } else {
            crate::CptError::refused(format!("no compatible LLM ({}; {}: {error})", skipped.join("; "), chosen.0))
        }
    })?;
    let (llm_name, kind) = chosen.clone();
    Ok(Selected { name: llm_name, kind, adapter, described, model, effort, skipped })
}

/// Plan a session for the compartment that contains `cwd`.
pub fn plan(i: &Input) -> Result<Plan, crate::CptError> {
    let (cwd, cpt_exe, home, today) = (i.cwd, i.cpt_exe, i.home, i.today);
    let here = locate(cwd, cwd)?;
    let Location::Compartment { label, label_dir, root } = here.location else {
        return Err(format!("{} is not inside a compartment; cd into one first", cwd.display()).into());
    };
    let me = label.compartment.clone();
    if label.status != crate::label::Status::Active {
        return Err(format!("compartment '{me}' is {}; sessions run only in active compartments", label.status).into());
    }
    // Past its until (see crate::expiry): within its grace, a session that only reads.
    let phase = label.phase(today);
    crate::expiry::allows(&label, phase, crate::expiry::Use::Session).map_err(crate::CptError::refused)?;
    let grace = phase == crate::expiry::Phase::Grace;
    let mut allowed = i.connections.resolve(&label)?;
    // A role uses part of what the label allows.
    let role_name = i.role.map(|r| label.launch_role_name(r)).transpose()?;
    let scoped_read_only = role_name != i.role;
    let i = &Input { role: role_name, ..*i };
    let role = match i.role {
        Some(r) => Some(label.role(r)?.clone()),
        None => None,
    };
    let role = if grace { Some(crate::hook::grace_role(role.map(|r| (String::new(), r))).1) } else { role };
    if let Some(r) = &role {
        allowed.retain(|(n, k)| r.allows(n, matches!(k, Kind::Llm { .. })));
    }
    let tier = role.as_ref().and_then(|r| r.model_tier.as_deref()).filter(|_| i.model.is_none());
    let Selected { name: llm_name, kind, adapter, described, model, effort, skipped } = select(
        &allowed,
        Criteria {
            compartment: &me,
            config_dir: i.config_dir,
            exe: Some(cpt_exe),
            role_name: i.role,
            role: role.as_ref(),
            llm: i.llm,
            model: i.model,
            effort: i.effort,
            auto: label.llms.selection == crate::label::Selection::Auto,
            ask: false,
        },
    )?;
    let Kind::Llm { agent, env: llm_env, settings: llm_settings, contract, .. } = kind else { unreachable!("filtered") };
    // The compartment's key, when the contract names one: stored before anything starts.
    if let Some(name) = llm_settings.get("key_secret").and_then(serde_json::Value::as_str) {
        crate::secrets::valid_name(name).map_err(|e| format!("{llm_name}: key_secret: {e}"))?;
        let stored = crate::secrets::Store::new(i.config_dir, crate::secrets::Backend::File).list(&me)?;
        if !stored.iter().any(|s| s.name == name) {
            return Err(format!(
                "{llm_name} takes its key from the secret '{name}' of '{me}', which is not stored: a person stores it with: cpt secret set {me} {name}"
            )
            .into());
        }
    }
    if let Some(r) = llm_settings.keys().find(|k| described.reserved_settings.contains(k)) {
        return Err(crate::CptError::refused(format!("the LLM '{llm_name}' may not set '{r}'; cpt run owns it")));
    }
    let display = described.display.clone();
    let has = |k: &Kind| allowed.iter().any(|(_, x)| x == k);
    let hosts: Vec<String> = allowed.iter().filter(|(_, k)| *k == Kind::Host).map(|(n, _)| n.clone()).collect();
    let all = compartments(&root)?;
    let agreements = agreement::load(&root)?;

    // Reads: close the whole managed tree, then reopen our own folder and common. Folders
    // that agreements grant stay closed to the shell: they are read with the Read tool
    // only, so every disclosure passes the hook, lands in the ledger, and tags what the
    // session writes next. A shell `cp` of shared data would do neither.
    // Writes are already limited to the working directory.
    let mut deny_read = vec![s(&root)];
    let mut allow_read = vec![s(&label_dir)];
    let mut deny_write = vec![s(&label_dir.join(LABEL_FILE))];
    // Originals, accepted results, what is shown to others and the definitions: people move data there.
    deny_write.extend(crate::life::FIXED.iter().map(|a| s(&label_dir.join(a))));
    let mut notes = vec![match (&role, i.role) {
        (Some(r), Some(name)) => match r.write.as_deref() {
            None => format!("read+write: {} (role {name})", label_dir.display()),
            Some([]) => format!("read only:  {} (role {name}: reads only)", label_dir.display()),
            Some(w) => format!("read+write: {} (role {name}: writes only in {})", label_dir.display(), w.join(", ")),
        },
        _ => format!("read+write: {}", label_dir.display()),
    }];
    if grace {
        notes[0] = format!(
            "read only:  {} (past its until {}: its grace, to {})",
            label_dir.display(),
            label.until.as_deref().unwrap_or("?"),
            crate::expiry::grace_end(&label).unwrap_or_default()
        );
        notes.push("shell:      none (grace)".into());
    }
    if let (Some(r), Some(name)) = (&role, i.role) {
        if let (Some(t), Some(id)) = (tier, &model) {
            notes.push(format!("model:      {t} -> {id}"));
        }
        if r.reasoning.is_some() && effort.is_none() {
            notes.push(format!("reasoning:  {} uses its default (no automatic effort hint)", described.display));
        }
        if r.subagents == Some(false) {
            notes.push("subagents:  off".into());
        }
        if !r.shell() {
            notes.push(format!("shell:      none (role {name})"));
        }
        if let Some(f) = &r.instructions {
            notes.push(format!("role:       {name}; instructions {} (given through cpt's MCP server)", label_dir.join(f).display()));
        }
    }

    for (id, dir) in &all {
        if id.is_common() {
            allow_read.push(s(dir));
            notes.push(format!("read only:  {} (common)", dir.display()));
        } else if id != &me && dir.starts_with(&label_dir) {
            // Another compartment nested inside ours stays closed.
            deny_read.push(s(dir));
            deny_write.push(s(dir));
            notes.push(format!("closed:     {} ({id}, nested)", dir.display()));
        }
    }
    let mut granted = Vec::new();
    for a in agreements.iter().filter(|a| !grace && a.reader == me && a.in_force(today)) {
        for (_, owner_dir) in all.iter().filter(|(id, _)| id == &a.owner) {
            match granted_dir(a, owner_dir) {
                Some(g) => {
                    notes.push(format!("read only:  {} (agreement {}; Read tool only, not the shell)", g.display(), a.id));
                    granted.push(g);
                }
                None => notes.push(format!("skipped:    agreement {} (folder missing or a symlink)", a.id)),
            }
        }
    }

    // The agent's memory: this compartment's own folder, and nobody else's.
    let agent_home = i.agents.join(format!("{me}{}", described.home_suffix));
    // The agents' own sign-ins and settings in the home, every built-in and registered
    // WebAssembly adapter's (`Describe::home_private`), whichever agent runs: a trailing `/` names a folder.
    let agents_private: Vec<String> = crate::adapter::every(Some(i.config_dir)).into_iter().flat_map(|a| a.describe().home_private).collect();
    let (private_dirs, private_files): (Vec<&String>, Vec<&String>) = agents_private.iter().partition(|p| p.ends_with('/'));
    let in_home = |p: &String| home.join(p.trim_end_matches('/'));
    let private: Vec<PathBuf> = agents_private
        .iter()
        .map(in_home)
        .chain([
            // cpt's state: the agents' folders (each session's own is reopened), the settings
            // of each launch, the snapshots and pins of other sessions.
            i.agents.parent().unwrap_or(i.agents).to_path_buf(),
            i.config_dir.to_path_buf(),
        ])
        .collect();
    // Each place as written and, when a symlink leads elsewhere (`~/.claude` often does),
    // as resolved: the sandbox and the permission rules match the path they are given.
    let both = |p: &Path| -> Vec<PathBuf> {
        let mut v = vec![p.to_path_buf()];
        if let Ok(c) = p.canonicalize() {
            if c != p {
                v.push(c);
            }
        }
        v
    };
    let private: Vec<PathBuf> = private.into_iter().chain(crate::platform::credential_stores(crate::platform::Os::host(), home)).collect();
    deny_read.extend(private.iter().flat_map(|p| both(p)).map(|p| s(&p)));
    allow_read.extend(both(&agent_home).iter().map(|p| s(p)));
    // The agent's settings in its folder: readable, never written by the session. (A
    // pattern is for the hook only: the shell does not write the agent folder at all.)
    let protected: Vec<PathBuf> = described.protected.iter().map(|p| agent_home.join(p.trim_end_matches('/'))).collect();
    deny_write.extend(protected.iter().filter(|p| !p.to_string_lossy().contains('*')).map(|p| s(p)));
    notes.push(format!("memory:     {} (this compartment's {display} config)", agent_home.display()));
    let agents_closed: Vec<String> = agents_private.iter().map(|p| format!("~/{}", p.trim_end_matches('/'))).collect();
    notes.push(format!("closed:     {}, other compartments' memory, {} (cpt config)", agents_closed.join(", "), i.config_dir.display()));
    // The file tools: the hook closes `private` except `agent_home`; these rules repeat it
    // for every place that has no exception.
    let mut tool_closed_dirs: Vec<String> =
        private_dirs.into_iter().map(in_home).chain([i.config_dir.to_path_buf()]).flat_map(|p| both(&p)).map(|p| s(&p)).collect();
    let tool_closed_files: Vec<String> = private_files.into_iter().map(in_home).flat_map(|p| both(&p)).map(|p| s(&p)).collect();
    let mut others: Vec<String> = all.iter().map(|(id, _)| id.to_string()).collect();
    if let Ok(entries) = fs::read_dir(i.agents) {
        others.extend(entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_owned)));
    }
    others.sort();
    others.dedup();
    for o in others.iter().filter(|o| o.as_str() != me.as_str()) {
        tool_closed_dirs.extend(both(&i.agents.join(o)).iter().map(|p| s(p)));
    }
    // The rest of cpt's state folder, beside the agents' folders.
    let state = i.agents.parent().unwrap_or(i.agents);
    let mut state_parts: Vec<String> = ["run", "snapshots", "sessions", "broken"].iter().map(|n| (*n).to_owned()).collect();
    if let Ok(entries) = fs::read_dir(state) {
        state_parts.extend(entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_owned)));
    }
    state_parts.sort();
    state_parts.dedup();
    for n in state_parts.iter().filter(|n| Some(n.as_str()) != i.agents.file_name().and_then(|f| f.to_str())) {
        tool_closed_dirs.extend(both(&state.join(n)).iter().map(|p| s(p)));
    }
    // For sandboxes that only hide: everything under the root but the session's own
    // folder and common, item by item, the nested compartments and the private places.
    let open: Vec<PathBuf> = std::iter::once(label_dir.clone()).chain(all.iter().filter(|(id, _)| id.is_common()).map(|(_, d)| d.clone())).collect();
    let mut hidden = closed_except(&root, &open);
    hidden.extend(all.iter().filter(|(id, d)| id != &me && d.starts_with(&label_dir)).map(|(_, d)| d.clone()));
    hidden.extend(private.iter().flat_map(|p| both(p)));
    hidden.sort();
    hidden.dedup();

    // Connectors: the ones this compartment allows, started with its own credentials.
    let secrets = connect::secrets_dir(i.config_dir, &me);
    let mut servers = serde_json::Map::new();
    let mut bridged = serde_json::Map::new();
    for (name, k) in &allowed {
        if let Kind::Connector(def) = k {
            let spec = connect::for_session(name, def, &secrets, &me, cpt_exe, i.pass_env, i.run_id, &root)?;
            // Kept in the launch's record: its bridge runs this connector and no other.
            bridged.insert(name.clone(), json!(connect::bridged_sha256(&|k| spec["env"][k].as_str().map(str::to_owned))));
            servers.insert(name.clone(), spec);
            // Which secrets it starts with, and whether a person has stored them.
            let names = connect::secret_names(def);
            if !names.is_empty() {
                let stored: Vec<String> =
                    crate::secrets::Store::new(i.config_dir, crate::secrets::Backend::File).list(&me)?.into_iter().map(|i| i.name).collect();
                let state: Vec<String> =
                    names.iter().map(|n| if stored.contains(n) { n.clone() } else { format!("{n} (missing: cpt secret set {me} {n})") }).collect();
                notes.push(format!("connector:  {name} starts with the secrets {}", state.join(", ")));
            }
        }
    }
    notes.extend(skipped.into_iter().map(|why| format!("skipped:    {why}")));
    notes.push(format!("llm:        {llm_name} ({display})"));
    if let Some(r) = contract.retention {
        notes.push(format!("retention:  {r} (what is sent to {llm_name})"));
    }
    if contract.routing {
        notes.push("routing:    the service chooses the model inside the family (smart routing)".to_owned());
    }
    // Another sign-in's connectors: in the LLM's own session (claude.ai in Claude Code,
    // ChatGPT apps in Codex), else through cpt's tools (read-only, through the sign-in).
    let named = |n: &str| allowed.iter().any(|(a, _)| a == n);
    for (adapter, h) in crate::hosted::all() {
        let (whole, llm) = (h.kind.as_str(), adapter.describe().name);
        let (llm, own, tool) = (llm.as_str(), format!("{:<11}", format!("{whole}:")), format!("{}_call", whole.replace('-', "_")));
        let prefix = format!("{whole}:");
        let some: Vec<&str> = allowed.iter().filter_map(|(n, _)| n.strip_prefix(prefix.as_str())).collect();
        if some.is_empty() && !named(whole) {
            continue;
        }
        let which = if named(whole) { "every connector".to_owned() } else { format!("only {}", some.join(", ")) };
        if llm_name == llm {
            notes.push(format!("{own} {which} (each call checked by the hook)"));
        } else if named(llm) {
            notes.push(format!("{own} {which}, through cpt's {tool} (tools that only read; data passes through the {llm} sign-in)"));
        } else {
            notes.push(format!("{own} not usable: the label allows {whole} connectors but not '{llm}', the sign-in they run through"));
        }
    }
    let list = |v: Vec<&str>| if v.is_empty() { "none".to_owned() } else { v.join(", ") };
    notes.push(format!(
        "connectors: {}{}",
        list(servers.keys().map(String::as_str).collect()),
        if servers.is_empty() { String::new() } else { format!(" (credentials in {})", secrets.display()) }
    ));
    notes.push(format!("hosts:      {} (shell commands)", list(hosts.iter().map(String::as_str).collect())));

    let exe = s(cpt_exe);
    if exe.contains('\'') {
        return Err("the cpt binary path contains a single quote".into());
    }
    let mut mcp_env = json!({ "CPT_SESSION": me.as_str(), "CPT_RUN": i.run_id });
    if let Some(r) = i.role {
        mcp_env[crate::label::ROLE_ENV] = json!(r);
    }
    for (k, v) in i.pass_env {
        mcp_env[k] = json!(v);
    }
    if !scoped_read_only {
        servers.insert("cpt".into(), json!({ "command": &exe, "args": ["mcp"], "env": mcp_env }));
    } else {
        // A read-only selector must not offer stateful MCP actions such as opening Work.
        servers.clear();
        notes.push("read-only request: no MCP servers".into());
    }
    let private_text = private.iter().map(|p| s(p)).collect::<Vec<_>>().join("\n");
    let mut hook_env = vec![
        ("CPT_SESSION".to_owned(), me.to_string()),
        ("CPT_RUN".to_owned(), i.run_id.to_owned()),
        (AGENT_HOME_ENV.to_owned(), s(&agent_home)),
        (PRIVATE_ENV.to_owned(), private_text),
        (crate::hook::ROOT_ENV.to_owned(), s(&root)),
    ];
    if let Some(r) = i.role {
        hook_env.push((crate::label::ROLE_ENV.to_owned(), r.to_owned()));
    }
    // cpt's own settings, for the hook (the shell's are not inherited; see inherited_prefixes).
    hook_env.extend(i.pass_env.iter().cloned());
    let mut env: Vec<(String, String)> = llm_env.into_iter().collect();
    env.extend(hook_env.iter().cloned());

    // Settings the agent reads from the working directory up that would sit above cpt's.
    let found =
        described.refusals.project_files.iter().find_map(|f| cwd.ancestors().take_while(|d| d.starts_with(&root)).map(|d| d.join(f)).find(|p| p.exists()));
    if let Some(f) = found {
        return Err(format!(
            "{} is {display} project settings, which could widen the compartment's rules; move it out of the tree to run {display} here",
            f.display()
        )
        .into());
    }

    let mut rules = crate::adapter::Rules {
        compartment: me.to_string(),
        run: i.run_id.to_owned(),
        root: s(&root),
        dir: s(&label_dir),
        agent_home: s(&agent_home),
        agent_home_forms: both(&agent_home).iter().map(|p| s(p)).collect(),
        // A built-in adapter's hook is named on the command line; a loaded one's is found
        // through its connection (names are as crate::name::ok takes them).
        hook_command: match agent {
            Agent::Wasm => format!("'{exe}' hook llm {llm_name}"),
            _ => format!("'{exe}' hook {}", described.name),
        },
        closed: deny_read,
        reopened: allow_read,
        hidden: hidden.iter().map(|p| s(p)).collect(),
        read_only: deny_write,
        granted: granted.iter().map(|p| s(p)).collect(),
        tool_closed_dirs,
        tool_closed_files,
        hosts,
        no_shell: role.as_ref().is_some_and(|r| !r.shell()),
        no_subagents: role.as_ref().is_some_and(|r| r.subagents == Some(false)),
        web: has(&Kind::Web),
        servers,
        hook_env,
        llm_settings,
        run_dir: s(&i.agents.parent().unwrap_or(i.agents).join("run")),
        model: model.clone(),
        effort: effort.clone(),
        // Only the sign-ins, set just below; tests/adapter.rs fails when Rules gains a field.
        ..Default::default()
    };
    // The sign-ins whose connectors the label allows, in the agent's own session.
    rules.allow_sign_ins(&crate::hosted::kinds().into_iter().filter(|k| has(&Kind::Hosted(k.clone()))).collect::<Vec<_>>());
    let launch = adapter.launch(&rules)?;
    crate::adapter::check_launch(&launch, &rules)?;
    // MCP servers the agent would load besides cpt's: the adapter says where from; one that
    // does not say is refused (other_mcp_servers).
    if described.mcp.as_ref().is_none_or(|m| m.loads_others(&launch.args)) {
        other_mcp_servers(cwd, &root, &*adapter, &agent_home)?;
    }
    // The adapter's own lines on connectors of other sign-ins are said above, once.
    notes.extend(launch.notes.into_iter().filter(|n| !crate::adapter::sign_in_note(n)));
    env.extend(launch.env);
    let files: Vec<(PathBuf, String)> = launch.files.into_iter().map(|(p, t)| (PathBuf::from(p), t)).collect();
    let mut protected = protected;
    protected.extend(files.iter().filter(|(p, _)| p.starts_with(&agent_home)).map(|(p, _)| p.clone()));
    let (mut skills, replaced) = crate::skills::for_session(&root, &me, &label_dir, &described.name)?;
    if let (Some(r), Some(name)) = (&role, i.role) {
        if let Some(only) = &r.skills {
            if let Some(missing) = only.iter().find(|n| !skills.iter().any(|s| &s.name == *n)) {
                notes.push(format!("skills:     role {name} names '{missing}', which no skills folder holds for {display}"));
            }
            skills.retain(|s| r.gets_skill(&s.name));
        }
    }
    let skill_dirs = described.skills.clone();
    protected.extend(crate::skills::protected(&agent_home, &skill_dirs));
    if !skills.is_empty() {
        let names: Vec<String> = skills.iter().map(|s| format!("{}/{}", s.from, s.name)).collect();
        if skill_dirs.is_empty() {
            notes.push(format!("skills:     {display} loads no skills cpt can give; {} not given", names.join(", ")));
        } else {
            notes.push(format!("skills:     {} (improve them in knowledge/skills; the copies are read only)", names.join(", ")));
            notes.extend(replaced.into_iter().map(|r| format!("skills:     {r}")));
        }
    }
    let skills = if skill_dirs.is_empty() { Vec::new() } else { skills };
    protected.sort();
    protected.dedup();
    Ok(Plan {
        compartment: me,
        dir: label_dir,
        root,
        settings: launch.settings,
        mcp: launch.mcp,
        bridged,
        env,
        llm: llm_name,
        agent,
        adapter,
        agent_display: display,
        model,
        effort,
        contract,
        role: i.role.map(str::to_owned),
        scoped_read_only,
        protected,
        agent_home,
        files,
        skills,
        skill_dirs,
        args: launch.args,
        notes,
    })
}

/// Everything under `dir` but the folders in `open` (and the folders on the way to them).
fn closed_except(dir: &Path, open: &[PathBuf]) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![dir.to_path_buf()] };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if open.iter().any(|o| o == &p) {
            continue;
        }
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && open.iter().any(|o| o.starts_with(&p)) {
            out.extend(closed_except(&p, open));
        } else {
            out.push(p);
        }
    }
    out
}
