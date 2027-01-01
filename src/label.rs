//! The label a compartment folder carries in `.label.toml`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// File that marks a folder (and everything below it) as one compartment.
pub const LABEL_FILE: &str = ".label.toml";
/// File that marks a managed tree: below it, every path must be labeled.
pub const ROOT_FILE: &str = ".cpt-root.toml";
/// Whether a file name is one of cpt's markers, in any letter case (a disk that ignores
/// case reads `.LABEL.toml` as `.label.toml`).
pub fn is_marker(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == LABEL_FILE || n == ROOT_FILE || n == crate::agreement::AGREEMENTS_FILE
}

/// The largest label file cpt reads, as for the operator's other files
/// ([`crate::ext::MAX_CONFIG_TEXT`]). A longer one is an error wherever it is read, never
/// passed over as if the compartment had none.
pub const MAX_LABEL_BYTES: usize = crate::ext::MAX_CONFIG_TEXT;

/// The text of the label file in compartment folder `dir`, when it is at most
/// [`MAX_LABEL_BYTES`]. Every error names the file; a longer file is an error of kind
/// [`std::io::ErrorKind::FileTooLarge`] (see [`too_large`]).
pub fn read_text(dir: &std::path::Path) -> std::io::Result<String> {
    let file = dir.join(LABEL_FILE);
    cpt_client::files::read_text_at_most(&file, MAX_LABEL_BYTES as u64).map_err(|e| match cpt_client::files::too_large(&e) {
        Some(_) => std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            format!("{}: larger than {} MiB, the most a label may be: shorten it", file.display(), MAX_LABEL_BYTES >> 20),
        ),
        None => e,
    })
}

/// Why the label in compartment folder `dir` was not read, as a sentence that names the
/// file: `read_text(dir).map_err(unread(dir))`.
pub fn unread(dir: &std::path::Path) -> impl FnOnce(std::io::Error) -> String {
    cpt_client::files::failed("read", dir.join(LABEL_FILE))
}

/// Whether `e`, from [`read_text`], is a label longer than [`MAX_LABEL_BYTES`].
pub fn too_large(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::FileTooLarge
}

/// The label in compartment folder `dir`: one that cannot be read or parsed is an error.
pub fn read(dir: &std::path::Path) -> Result<Label, String> {
    Label::parse(&read_text(dir).map_err(unread(dir))?)
}

/// The one compartment every session may read but none may write into from outside.
pub const COMMON: &str = "common";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adoption {
    #[default]
    Manual,
    AllEligible,
    LocalOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    #[default]
    First,
    Auto,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Discovery {
    #[default]
    Auto,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LlmPolicy {
    pub discovery: Discovery,
    pub adoption: Adoption,
    pub selection: Selection,
    /// Optional ceiling for new grants. An empty list grants nothing.
    pub names: Option<Vec<String>>,
}

/// Contents of `.label.toml`.
///
/// ```toml
/// compartment = "company-a"
/// allow = ["a-bedrock", "gmail", "web", "github.com"]
///
/// [talk]                     # optional: sessions may talk with each other
/// messages = 20
/// ```
///
/// `status` is set by `cpt new` and `cpt close` (see [`crate::life`]); `active` by default.
///
/// `allow` is every place this compartment's data may go outside its folder: the LLM
/// contract, connectors, perception engines that are not built in, the web, and hosts
/// for shell commands (names with a dot). Each name is defined in the operator's
/// `connections.toml` (see [`crate::connect`]). Nothing is allowed by default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub compartment: CompartmentId,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub llms: LlmPolicy,
    /// The person's own compartment (`self`): the devices (screen, microphone, camera)
    /// are the person's, so what they capture is collected here and routed on to the
    /// compartments. One per tree.
    #[serde(default)]
    pub personal: bool,
    /// The person's devices this compartment's sessions may use (`["speaker"]`), when the
    /// personal compartment lends them.
    #[serde(default)]
    pub devices: Vec<String>,
    /// In the personal compartment: who may borrow each device (`speaker = ["company-b"]`).
    #[serde(default)]
    pub lend: std::collections::BTreeMap<String, Vec<CompartmentId>>,
    #[serde(default)]
    pub status: Status,
    /// Whether its sessions may talk with each other on their own (see [`crate::mail`]),
    /// and how much. Absent: they may not.
    #[serde(default)]
    pub talk: Option<TalkRules>,
    /// Roles a session may be started as (`cpt run --role <name>`): each narrows what the
    /// label allows, never widens it.
    #[serde(default)]
    pub role: std::collections::BTreeMap<String, Role>,
    /// Folders inside this one that are other compartments, placed there by a person
    /// (`inner = ["shared-with-b"]`, relative to this folder). A label below this folder
    /// that is not named here is not a compartment: what it covers is refused to everyone,
    /// so a session cannot hand part of its folder to another compartment by writing a label.
    #[serde(default)]
    pub inner: Vec<String>,
    /// What comes into the compartment from outside (see [`crate::intake`]).
    #[serde(default)]
    pub intake: std::collections::BTreeMap<String, crate::intake::Source>,
    /// The work each new or changed item of an intake source opens.
    #[serde(default)]
    pub recipe: std::collections::BTreeMap<String, crate::intake::Recipe>,
    /// A read-only role that proposes the next work from the compartment's own records (see
    /// [`crate::scout`]). Absent: none.
    #[serde(default)]
    pub scout: Option<crate::scout::Scout>,
    /// How this compartment's words reach people and theirs come back (see [`crate::channel`]).
    #[serde(default)]
    pub channel: std::collections::BTreeMap<String, crate::channel::Channel>,
    /// How long its things are kept (see [`crate::keep`]).
    #[serde(default)]
    pub keep: Option<crate::keep::Keep>,
    /// The process declarations its matters follow (see [`crate::matter`]): each names a
    /// file of the operator's `processes/` folder, pinned by its sha256.
    #[serde(default)]
    pub process: std::collections::BTreeMap<String, crate::process::Use>,
    /// Its last day (`YYYY-MM-DD`, UTC, included; see [`crate::expiry`]). Absent: it does not end.
    #[serde(default)]
    pub until: Option<String>,
    /// How many days before `until` the person and its sessions are told (`"14d"` by default).
    #[serde(default)]
    pub warn: Option<String>,
    /// Read-only days after `until` (`"3d"`); absent: none.
    #[serde(default)]
    pub grace: Option<String>,
    /// What follows the end of its grace.
    #[serde(default)]
    pub end: crate::expiry::End,
    /// Places outside the tree its things may be handed to (see [`crate::handover`]).
    #[serde(default)]
    pub handover: std::collections::BTreeMap<String, crate::handover::Dest>,
    /// Places outside the tree its generations go to (see [`crate::backup`]).
    #[serde(default)]
    pub backup: std::collections::BTreeMap<String, crate::backup::Place>,
}

/// The variable that names the role a session was started as.
pub const ROLE_ENV: &str = "CPT_ROLE";

/// `[role.<name>]` in a label: what a session started as that role may do, within what
/// the label allows. Absent keys narrow nothing.
///
/// ```toml
/// [role.reviewer]
/// llms = ["claude"]            # the LLMs of allow it may use
/// connections = []             # the other names of allow it may use (connectors, web, hosts)
/// write = ["work/review"]      # the only folders of the compartment it writes; [] reads only
/// shell = false                # no shell (a role that limits writing has none: see below)
/// instructions = "roles/reviewer.md"   # given to the session at its start
/// ```
///
/// A role with `write` has no shell: the sandboxes cpt drives hold the shell to the
/// compartment's folder, not to some folders of it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    /// Launch defaults, subject to the selected connection's model list and adapter.
    pub model: Option<String>,
    /// An exact tier requirement, resolved for the selected connection.
    pub model_tier: Option<String>,
    /// Preferred effort where the agent accepts hints. An explicit effort is strict.
    pub reasoning: Option<String>,
    /// Minimum known input window, in tokens.
    pub min_context: Option<u64>,
    pub effort: Option<String>,
    /// Ask adapters with native delegation controls to omit subagents.
    pub subagents: Option<bool>,
    #[serde(default)]
    pub llms: Option<Vec<String>>,
    #[serde(default)]
    pub connections: Option<Vec<String>>,
    #[serde(default)]
    pub write: Option<Vec<String>>,
    #[serde(default)]
    pub shell: Option<bool>,
    #[serde(default)]
    pub instructions: Option<String>,
    /// The label's devices it may use; absent: all of them.
    #[serde(default)]
    pub devices: Option<Vec<String>>,
    /// The skills (by name, see [`crate::skills`]) its sessions get; absent: all of them.
    #[serde(default)]
    pub skills: Option<Vec<String>>,
}

impl Role {
    /// Whether its sessions get the skill `name`.
    pub fn gets_skill(&self, name: &str) -> bool {
        self.skills.as_ref().is_none_or(|v| v.iter().any(|x| x == name))
    }

    pub fn uses_device(&self, d: &str) -> bool {
        self.devices.as_ref().is_none_or(|v| v.iter().any(|x| x == d))
    }

    pub fn shell(&self) -> bool {
        self.shell.unwrap_or(true)
    }

    /// Whether the role may use `name` of the label's allow list.
    pub fn allows(&self, name: &str, is_llm: bool) -> bool {
        let list = if is_llm { &self.llms } else { &self.connections };
        list.as_ref().is_none_or(|l| l.iter().any(|n| narrows_to(n, name)))
    }

    /// Whether the role writes `path`, a path in the compartment's folder `dir`.
    pub fn writes(&self, dir: &std::path::Path, path: &std::path::Path) -> bool {
        self.write.as_ref().is_none_or(|w| w.iter().any(|f| path.starts_with(dir.join(f))))
    }
}

/// Whether the allow entry `entry` covers the connection `name`: the same name, or a
/// sign-in's whole kind for one of its connectors (`claude-ai` for `claude-ai:<connector>`,
/// `chatgpt` for `chatgpt:<app>`: the kinds are the adapters', see [`crate::hosted`]). One connector is
/// matched exactly, comparing only its letters and digits, without case
/// (`claude-ai:google-drive` covers `claude-ai:Google_Drive`, `claude-ai:Monday.com`
/// covers `claude-ai:Monday_com`); `chatgpt:google` does not cover `chatgpt:google_drive`.
pub fn covers(entry: &str, name: &str) -> bool {
    if entry == name {
        return true;
    }
    for whole in crate::hosted::kinds() {
        let prefix = format!("{whole}:");
        if let Some(n) = name.strip_prefix(&prefix) {
            return entry == whole || entry.strip_prefix(&prefix).is_some_and(|e| !connector_key(e).is_empty() && connector_key(e) == connector_key(n));
        }
    }
    false
}

/// A connector's name as compared, the same for a label's grant and for the connector that
/// answers: its letters and digits, in lower case.
pub use cpt_adapter::hosted::key as connector_key;

/// For a role: whether `role_entry` narrows the label's `label_entry` (a role that uses
/// `claude-ai:Gmail` keeps the label's `claude-ai` for the launch; the hook narrows each call).
pub fn narrows_to(role_entry: &str, label_entry: &str) -> bool {
    covers(role_entry, label_entry) || crate::hosted::kinds().iter().any(|w| label_entry == w && role_entry.starts_with(&format!("{w}:")))
}

fn clean_relative(p: &str) -> bool {
    let path = std::path::Path::new(p);
    !p.is_empty() && !path.is_absolute() && path.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// `[talk]` in a label: sessions of the compartment may message each other, and start
/// sessions to talk with.
///
/// ```toml
/// [talk]
/// messages = 20   # messages one session may send (default 20)
/// peers = 1       # sessions one session may start to talk with (default 0)
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TalkRules {
    #[serde(default = "twenty")]
    pub messages: u32,
    #[serde(default)]
    pub peers: u32,
}

fn twenty() -> u32 {
    20
}

/// Where a compartment is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Sessions run; agreements apply.
    #[default]
    Active,
    /// `cpt close` started and did not finish; running it again resumes. Nothing runs.
    Closing,
    /// Memory and credentials are gone; the label stays as a record. Nothing runs.
    Closed,
    /// `cpt restore --replace` is putting a generation back; running it again resumes.
    /// Nothing runs.
    Restoring,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Active => "active",
            Status::Closing => "closing",
            Status::Closed => "closed",
            Status::Restoring => "restoring",
        })
    }
}

impl Label {
    /// Admission of a new label checks both policy and optional service settings.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_with(text, crate::scout::check)
    }

    /// An invalid service cadence must not hide a compartment. Keep every
    /// authority, role, source and record-path check on this path.
    pub(crate) fn for_location(text: &str) -> Result<Self, String> {
        Self::parse_with(text, crate::scout::check_access)
    }

    fn parse_with(text: &str, check_scout: fn(&Self) -> Result<(), String>) -> Result<Self, String> {
        let mut l: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if l.llms.names.iter().flatten().any(|n| !crate::name::ok(n)) {
            return Err("llms.names must contain connection names".into());
        }
        if let Some(bad) = l.allow.iter().find(|n| !crate::name::word_ok(n, 253)) {
            return Err(format!("allow has an invalid name {bad:?}"));
        }
        if let Some(bad) = l.inner.iter().find(|f| !clean_relative(f)) {
            return Err(format!("inner {bad:?}: a folder inside the compartment's folder, without '..'"));
        }
        for (name, r) in &l.role {
            let bad = |why: String| Err(format!("role '{name}': {why}"));
            if !crate::name::ok(name) {
                return bad("its name: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63".into());
            }
            if let Some(tier) = &r.model_tier {
                if r.model.is_some() || !cpt_adapter::TIERS.contains(&tier.as_str()) {
                    return bad(format!("choose model or model_tier (one of {})", cpt_adapter::TIERS.join(", ")));
                }
            }
            if let Some(hint) = &r.reasoning {
                if r.effort.is_some() || !matches!(hint.as_str(), "low" | "medium" | "high") {
                    return bad("choose effort or reasoning (low, medium or high)".into());
                }
            }
            if r.min_context == Some(0) {
                return bad("min_context must be positive".into());
            }
            for n in r.llms.iter().chain(&r.connections).flatten() {
                if !l.allow.iter().any(|a| covers(a, n)) {
                    return bad(format!("'{n}' is not in allow; a role narrows the label, never widens it"));
                }
            }
            if let Some(f) = r.write.iter().flatten().chain(&r.instructions).find(|f| !clean_relative(f)) {
                return bad(format!("{f:?}: a path inside the compartment's folder, without '..'"));
            }
            if r.write.is_some() && r.shell != Some(false) {
                return bad("a role that limits writing has no shell; say shell = false".into());
            }
        }
        crate::intake::check(&l)?;
        check_scout(&l)?;
        crate::channel::check(&l)?;
        crate::keep::check(&l)?;
        crate::expiry::check(&l)?;
        crate::handover::check(&l)?;
        crate::backup::check(&l)?;
        for (name, u) in &mut l.process {
            u.check(name)?;
        }
        Ok(l)
    }

    /// Where the compartment is on `today` (see [`crate::expiry`]).
    pub fn phase(&self, today: &str) -> crate::expiry::Phase {
        crate::expiry::phase(self, today)
    }

    /// A qualified request must still match the label when the launch is planned.
    /// Older hosts reject the selector as an unknown role (':' is not a name character).
    pub(crate) fn launch_role_name<'a>(&self, selector: &'a str) -> Result<&'a str, String> {
        let Some(pair) = selector.strip_prefix("read-only:") else { return Ok(selector) };
        let (company, name) = pair.split_once(':').ok_or("expected read-only:<compartment>:<role>")?;
        if company != self.compartment.as_str() || !crate::name::ok(name) {
            return Err("read-only role does not match this compartment or has an invalid name".into());
        }
        let r = self.role(name)?;
        if !crate::intake::reads_only(r) || r.devices.as_deref() != Some(&[]) || r.subagents != Some(false) {
            return Err(format!("read-only role '{name}' requires write = [], shell = false, connections = [], devices = [] and subagents = false"));
        }
        Ok(name)
    }

    /// The role `name` of this label.
    pub fn role(&self, name: &str) -> Result<&Role, String> {
        self.role.get(name).ok_or_else(|| {
            let known: Vec<&str> = self.role.keys().map(String::as_str).collect();
            format!("compartment '{}' has no role '{name}' (roles: {})", self.compartment, if known.is_empty() { "none".into() } else { known.join(", ") })
        })
    }
}

/// A compartment name, as [`crate::name::ok`] takes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CompartmentId(String);

impl CompartmentId {
    pub fn new(s: &str) -> Result<Self, String> {
        let ok = crate::name::ok(s);
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(format!("invalid compartment id {s:?}: use lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_common(&self) -> bool {
        self.0 == COMMON
    }
}

impl TryFrom<String> for CompartmentId {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Self::new(&s)
    }
}
impl From<CompartmentId> for String {
    fn from(c: CompartmentId) -> String {
        c.0
    }
}
impl fmt::Display for CompartmentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// ---- the person's changes to a label (`cpt label show | set`) ----

/// The labels of tree `root`: each compartment's folder, its file's text and what it says.
pub fn show(root: &std::path::Path, blocked: &dyn Fn(&Label) -> Option<String>) -> Result<Vec<serde_json::Value>, String> {
    let mut out = Vec::new();
    for (id, dir) in crate::run::compartments(root)? {
        let file = dir.join(LABEL_FILE);
        let text = read_text(&dir).map_err(unread(&dir))?;
        let l = Label::parse(&text);
        let summary = match &l {
            Ok(l) => serde_json::json!({
                "allow": l.allow, "llms": l.llms, "personal": l.personal, "devices": l.devices, "status": l.status, "inner": l.inner,
                "roles": l.role.iter().map(|(n, r)| serde_json::json!({ "name": n, "llms": r.llms, "connections": r.connections, "write": r.write,
                    "model":r.model, "model_tier":r.model_tier, "min_context":r.min_context, "reasoning":r.reasoning,
                    "effort":r.effort, "subagents":r.subagents, "shell": r.shell, "instructions": r.instructions, "devices": r.devices, "skills": r.skills })).collect::<Vec<_>>(),
                "talk": l.talk.is_some(), "intake": l.intake.keys().collect::<Vec<_>>(), "recipe": l.recipe.keys().collect::<Vec<_>>(),
                "channel": l.channel.keys().collect::<Vec<_>>(), "keep": l.keep.is_some(),
                "until": l.until, "grace": l.grace, "warn": l.warn, "end": l.end,
            }),
            Err(_) => serde_json::Value::Null,
        };
        out.push(serde_json::json!({ "compartment": id, "folder": dir, "file": file, "text": text,
            "sha256": crate::audit::sha256_hex(text.as_bytes()), "label": summary, "blocked": l.as_ref().ok().and_then(blocked), "error": l.err() }));
    }
    Ok(out)
}

/// Whether `text` gives compartment `id` no more than its label gives now: what a rule may
/// change (`decision = "label"`). `None`: it only narrows (or changes nothing); `Some(what)`:
/// the first thing it widens, which is the person's alone. A label that does not parse now
/// gives nothing to compare with: repairing it is the person's.
pub fn narrows(root: &std::path::Path, id: &str, text: &str) -> Result<Option<String>, crate::CptError> {
    let (_, dir) = crate::run::compartments(root)?
        .into_iter()
        .find(|(c, _)| c.as_str() == id)
        .ok_or_else(|| crate::CptError::not_found(format!("no compartment {id}")))?;
    let before = read_text(&dir).map_err(unread(&dir))?;
    let new = Label::parse(text).map_err(|e| format!("the new label: {e}"))?;
    Ok(match Label::parse(&before) {
        Ok(old) => wider(&old, &new),
        Err(_) => Some("a label that does not parse now (its repair)".into()),
    })
}

/// Whether `text` may replace the label `before` of `cid` (as `set` checks it): it parses,
/// keeps the compartment and whether it is personal, and allows only defined names.
fn holds(cid: &CompartmentId, before: &str, text: &str, known: &dyn Fn(&str) -> bool) -> Result<Label, String> {
    // A label cpt would not read back is not written.
    if text.len() > MAX_LABEL_BYTES {
        return Err(format!("a label is at most {} MiB: shorten it", MAX_LABEL_BYTES >> 20));
    }
    let l = Label::parse(text)?;
    if &l.compartment != cid {
        return Err(format!("the label says compartment {:?}: a label's compartment is not changed here", l.compartment.as_str()));
    }
    if l.personal != Label::for_location(before).map(|b| b.personal).unwrap_or(l.personal) {
        return Err("whether a compartment is the person's own (personal) is not changed here".into());
    }
    if let Some(n) = l.allow.iter().find(|n| !known(n)) {
        return Err(format!("allow {n:?}: not defined in connections.toml (nor built in)"));
    }
    Ok(l)
}

/// Compartment `id`'s label as it is now.
pub fn text_of(root: &std::path::Path, id: &str) -> Result<String, crate::CptError> {
    let (_, dir) = compartment(root, id)?;
    Ok(read_text(&dir).map_err(unread(&dir))?)
}

/// Read only (`cpt label check`): would `text` hold as `id`'s label, and what would it
/// widen (`None`: it widens nothing)? `set` decides the same way.
pub fn check(root: &std::path::Path, id: &str, text: &str, known: &dyn Fn(&str) -> bool) -> Result<Option<String>, crate::CptError> {
    let (cid, dir) = crate::run::compartments(root)?
        .into_iter()
        .find(|(c, _)| c.as_str() == id)
        .ok_or_else(|| crate::CptError::not_found(format!("no compartment {id}")))?;
    let before = read_text(&dir).map_err(unread(&dir))?;
    holds(&cid, &before, text, known)?;
    Ok(widens(&before, text))
}

/// What `new` gives that `old` does not, as `narrows` says it (for a proposal's reader too).
pub fn widens(old: &str, new: &str) -> Option<String> {
    match (Label::parse(old), Label::parse(new)) {
        (Ok(o), Ok(n)) => wider(&o, &n),
        (Err(_), _) => Some("a label that does not parse now (its repair)".into()),
        (_, Err(e)) => Some(format!("a label that does not parse: {e}")),
    }
}

fn subset(new: &[String], old: &[String]) -> bool {
    new.iter().all(|n| old.contains(n))
}

/// A limit that is absent allows everything: inside when the new one is set and a subset.
fn within(new: &Option<Vec<String>>, old: &Option<Vec<String>>) -> bool {
    match (new, old) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(n), Some(o)) => subset(n, o),
    }
}

/// Entries may go; each one kept stays as it was.
fn kept<K: Ord, V: PartialEq>(new: &std::collections::BTreeMap<K, V>, old: &std::collections::BTreeMap<K, V>) -> bool {
    new.iter().all(|(k, v)| old.get(k) == Some(v))
}

/// The first thing `new` gives that `old` does not.
fn wider(old: &Label, new: &Label) -> Option<String> {
    gives(old, new).into_iter().next().map(|g| g.item)
}

/// A thing one label gives and another does not: an item of the label, and of a list that is
/// read by its entries (`allow`, `devices`), the entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Given {
    pub item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

impl fmt::Display for Given {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.entry {
            Some(e) => write!(f, "{} {e:?}", self.item),
            None => f.write_str(&self.item),
        }
    }
}

/// Everything `new` gives that `old` does not, in the order a reader is told of it. The one
/// comparison of two labels: narrowing, the frame and what was taken away are all read off it.
pub(crate) fn gives(old: &Label, new: &Label) -> Vec<Given> {
    let mut out: Vec<Given> = Vec::new();
    for (item, new, old) in [("allow", &new.allow, &old.allow), ("devices", &new.devices, &old.devices)] {
        out.extend(new.iter().filter(|n| !old.contains(n)).map(|n| Given { item: item.into(), entry: Some(n.clone()) }));
    }
    let mut say = |item: String| out.push(Given { item, entry: None });
    if (new.llms.adoption != Adoption::Manual
        && (old.llms.adoption == Adoption::Manual
            || (old.llms.adoption == Adoption::LocalOnly && new.llms.adoption == Adoption::AllEligible)
            || !within(&new.llms.names, &old.llms.names)))
        || new.llms.selection != old.llms.selection
    {
        say("llms".into());
    }
    if new.personal != old.personal || new.inner != old.inner || new.status != old.status {
        say("personal, inner or status".into());
    }
    for (d, to) in &new.lend {
        if old.lend.get(d).is_none_or(|o| !to.iter().all(|c| o.contains(c))) {
            say(format!("lend.{d}"));
        }
    }
    match (&new.talk, &old.talk) {
        (None, _) => {}
        (Some(_), None) => say("talk".into()),
        (Some(n), Some(o)) if n.messages > o.messages || n.peers > o.peers => say("talk".into()),
        _ => {}
    }
    for (name, r) in &new.role {
        let ok = match old.role.get(name) {
            Some(o) => {
                within(&r.llms, &o.llms)
                    && within(&r.connections, &o.connections)
                    && within(&r.write, &o.write)
                    && within(&r.devices, &o.devices)
                    && within(&r.skills, &o.skills)
                    && (!r.shell() || o.shell())
                    && r.model_tier == o.model_tier
                    && r.reasoning == o.reasoning
                    && r.min_context == o.min_context
                    && r.model == o.model
                    && r.effort == o.effort
                    && (o.subagents != Some(false) || r.subagents == Some(false))
                    && r.instructions == o.instructions
            }
            // A new role only reads, with the label's LLMs: no more than any session of it.
            None => {
                r.connections.as_ref().is_some_and(|c| c.is_empty())
                    && r.write.as_ref().is_some_and(|w| w.is_empty())
                    && r.shell == Some(false)
                    && r.devices.as_ref().is_some_and(|d| d.is_empty())
                    && r.model_tier.is_none()
                    && r.reasoning.is_none()
                    && r.min_context.is_none()
                    && r.model.is_none()
                    && r.effort.is_none()
                    && r.instructions.is_none()
            }
        };
        if !ok {
            say(format!("role.{name}"));
        }
    }
    if !kept(&new.intake, &old.intake) {
        say("intake".into());
    }
    if let Some(s) = &new.scout {
        if !old.scout.as_ref().is_some_and(|prior| s.narrows(prior)) {
            say("scout".into());
        }
    }
    if !kept(&new.recipe, &old.recipe) {
        say("recipe".into());
    }
    if !kept(&new.channel, &old.channel) {
        say("channel".into());
    }
    if new.keep != old.keep {
        say("keep".into());
    }
    if !kept(&new.process, &old.process) {
        say("process".into());
    }
    if !kept(&new.handover, &old.handover) {
        say("handover".into());
    }
    // A place, the agents' memory, a worker or a claim added or changed takes more out of the
    // tree: the person's. Fewer generations kept, a longer every, the memory, a worker, a
    // place or a claim removed narrow it.
    for (name, p) in &new.backup {
        let ok = old.backup.get(name).is_some_and(|o| {
            o.path == p.path
                && p.include.iter().all(|a| o.include.contains(a))
                && (o.memory || !p.memory)
                && (p.put.is_none() || p.put == o.put)
                && p.claims.iter().all(|(k, v)| o.claims.get(k) == Some(v))
        });
        if !ok {
            say(format!("backup.{name}"));
        }
    }
    crate::expiry::wider(old, new).for_each(|what| say(what.into()));
    out
}

/// The lock every write of compartment `id`'s label through cpt takes (`set`, and a rule
/// closing it at its end: see [`crate::expiry`]); held until the file is dropped.
pub fn lock(root: &std::path::Path, id: &str) -> Result<crate::platform::Locked, String> {
    let locks = root.join(crate::audit::AUDIT_DIR).join("label");
    crate::platform::create_private_dir(&locks).map_err(|e| format!("{}: {e}", locks.display()))?;
    crate::platform::lock_file(&locks.join(format!("{id}.lock")))
}

/// The person writes compartment `id`'s label as `text`, if it holds: it parses, it is still
/// that compartment, and every name it allows is defined (`known`). `was`: the sha256 the
/// person changed (a label changed meanwhile is not overwritten). Recorded in the audit log.
///
/// Unless `may_widen` (the person, or a label rule that names `widen`, decided a widening),
/// it only narrows: checked here against the label as it is read for the write, under a
/// lock that cpt's other writes of the label wait for, so a change made since the caller's
/// own check is not widened back.
pub fn set(
    root: &std::path::Path,
    id: &str,
    text: &str,
    was: Option<&str>,
    known: &dyn Fn(&str) -> bool,
    by: &str,
    may_widen: bool,
) -> Result<serde_json::Value, crate::CptError> {
    let (cid, dir) = compartment(root, id)?;
    let _lock = lock(root, id)?;
    let file = dir.join(LABEL_FILE);
    let before = read_text(&dir).map_err(unread(&dir))?;
    let before_sha = crate::audit::sha256_hex(before.as_bytes());
    if was.is_some_and(|w| w != before_sha) {
        return Err(format!("{} changed since it was read: read it again", file.display()).into());
    }
    let (changed, after_sha) = commit(root, id, &cid, &file, &before, text, known, by, may_widen)?;
    Ok(match changed {
        true => serde_json::json!({ "compartment": id, "changed": true, "sha256": after_sha, "before_sha256": before_sha }),
        false => serde_json::json!({ "compartment": id, "changed": false, "sha256": after_sha }),
    })
}

/// The compartment `id`'s id and directory, or there is none.
fn compartment(root: &std::path::Path, id: &str) -> Result<(CompartmentId, std::path::PathBuf), crate::CptError> {
    crate::run::compartments(root)?.into_iter().find(|(c, _)| c.as_str() == id).ok_or_else(|| crate::CptError::not_found(format!("no compartment {id}")))
}

/// The write every change of a label through cpt shares: the widening decided outside the
/// lock is decided again against `before` as read under it, the text must hold, and the
/// change is recorded in the audit log. `(changed, sha256 of the text)`.
#[allow(clippy::too_many_arguments)]
fn commit(
    root: &std::path::Path,
    id: &str,
    cid: &CompartmentId,
    file: &std::path::Path,
    before: &str,
    text: &str,
    known: &dyn Fn(&str) -> bool,
    by: &str,
    may_widen: bool,
) -> Result<(bool, String), crate::CptError> {
    if !may_widen {
        if let Some(w) = widens(before, text) {
            return Err(format!(
                "{} changed since it was read, and this would now widen it ({w}): what was decided only narrows it; read it again",
                file.display()
            )
            .into());
        }
    }
    let l = holds(cid, before, text, known).map_err(|e| format!("{}: {e}", file.display()))?;
    let before_sha = crate::audit::sha256_hex(before.as_bytes());
    let after_sha = crate::audit::sha256_hex(text.as_bytes());
    if after_sha == before_sha {
        return Ok((false, after_sha));
    }
    cpt_client::files::replace(file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))?;
    crate::audit::append(
        root,
        &serde_json::json!({ "tool": "cpt label", "access": "label", "event": "label-changed", "compartment": id, "allowed": true,
        "before_sha256": before_sha, "sha256": after_sha, "allow": l.allow, "by": by }),
    )?;
    crate::frame::taken::wrote(root, id, before, text)?;
    crate::frame::lent::wrote(root, id, before, text, by)?;
    Ok((true, after_sha))
}

/// What merging `fragment` into compartment `id`'s label and taking `removals` from it
/// would make of it as it reads now, and what of it the label would still not say: for the
/// narrow/widen decision before [`edit`] (which merges and decides again under the lock),
/// and for `cpt label check` given the edit form. With the sha256 of the label it was
/// computed against, which [`edit`] takes as `was` to write just this. Read only.
pub fn edit_preview(
    root: &std::path::Path,
    id: &str,
    fragment: Option<&str>,
    removals: &[crate::merge::Removal],
) -> Result<(crate::merge::Outcome, String), crate::CptError> {
    let (_, dir) = compartment(root, id)?;
    let before = read_text(&dir).map_err(unread(&dir))?;
    Ok((crate::merge::edit(&before, fragment, removals)?, crate::audit::sha256_hex(before.as_bytes())))
}

/// Merge `fragment` into compartment `id`'s label and take `removals` from it: the edit
/// `cpt label edit` writes. Same lock, sha256, widening and audit as [`set`], but the merge
/// is computed here, under the lock, against the label as it is read for the write — so a
/// change made since the caller read it is merged with, never overwritten. What of the
/// fragment the label already says differently is not overwritten either: it comes back in
/// `conflicts` (the write still stands for the rest; the person resolves those).
#[allow(clippy::too_many_arguments)] // as `set`, whose write path it is
pub fn edit(
    root: &std::path::Path,
    id: &str,
    fragment: Option<&str>,
    removals: &[crate::merge::Removal],
    was: Option<&str>,
    known: &dyn Fn(&str) -> bool,
    by: &str,
    may_widen: bool,
) -> Result<serde_json::Value, crate::CptError> {
    let (cid, dir) = compartment(root, id)?;
    let _lock = lock(root, id)?;
    let file = dir.join(LABEL_FILE);
    let before = read_text(&dir).map_err(unread(&dir))?;
    let before_sha = crate::audit::sha256_hex(before.as_bytes());
    if was.is_some_and(|w| w != before_sha) {
        return Err(format!("{} changed since it was read: read it again", file.display()).into());
    }
    let outcome = crate::merge::edit(&before, fragment, removals)?;
    let (changed, after_sha) = commit(root, id, &cid, &file, &before, &outcome.text, known, by, may_widen)?;
    Ok(serde_json::json!({
        "compartment": id,
        "changed": changed,
        "sha256": after_sha,
        "before_sha256": before_sha,
        "added": outcome.added,
        "removed": outcome.removed,
        "conflicts": outcome.conflicts,
    }))
}

/// Write compartment `id`'s label as `text` in the name of the rule that gives what it adds for a
/// time. What it gives and until when is written first, under the same lock: nothing a rule
/// gives is ever without its last moment.
pub(crate) fn lend(
    root: &std::path::Path,
    id: &str,
    text: &str,
    was: &str,
    known: &dyn Fn(&str) -> bool,
    lent: crate::frame::lent::Lent,
) -> Result<serde_json::Value, crate::CptError> {
    let (cid, dir) = compartment(root, id)?;
    let _lock = lock(root, id)?;
    let file = dir.join(LABEL_FILE);
    let before = read_text(&dir).map_err(unread(&dir))?;
    if crate::audit::sha256_hex(before.as_bytes()) != was || crate::frame::lent::entries(&before, text).as_ref() != Some(&lent.given) {
        return Err(format!("{} changed since it was read: read it again", file.display()).into());
    }
    holds(&cid, &before, text, known).map_err(|e| format!("{}: {e}", file.display()))?;
    let by = lent.by.clone();
    crate::frame::lent::add(root, id, lent)?;
    let (changed, after_sha) = commit(root, id, &cid, &file, &before, text, known, &by, true)?;
    Ok(serde_json::json!({ "compartment": id, "changed": changed, "sha256": after_sha }))
}

/// Take `removals` out of compartment `id`'s label as it is: what a rule gave for a time
/// ([`crate::frame::lent`]). The caller holds the label's lock. What is not there is no error;
/// a label that would still have it is.
pub(crate) fn take_back(root: &std::path::Path, id: &str, removals: &[crate::merge::Removal], by: &str) -> Result<(), crate::CptError> {
    let (cid, dir) = compartment(root, id)?;
    let before = read_text(&dir).map_err(unread(&dir))?;
    let after = crate::merge::edit(&before, None, removals)?.text;
    // The names it keeps were allowed before; whether each is still defined is not asked here.
    commit(root, id, &cid, &dir.join(LABEL_FILE), &before, &after, &|_| true, by, false)?;
    Ok(())
}

#[cfg(test)]
mod narrowing {
    use super::*;

    #[test]
    fn a_rule_may_narrow_a_label_but_never_widen_it() {
        let old = Label::parse(
            "compartment = \"b\"\nallow = [\"claude\", \"web\"]\n[role.writer]\nllms = [\"claude\"]\nconnections = []\nwrite = [\"work\"]\nshell = false\n",
        )
        .unwrap();
        let p = |t: &str| Label::parse(&format!("compartment = \"b\"\n{t}")).unwrap();
        assert_eq!(wider(&old, &p("allow = [\"claude\"]\n")), None);
        assert_eq!(wider(&old, &p("allow = [\"claude\", \"web\", \"codex\"]\n")).as_deref(), Some("allow"));
        // A read-only role may be added; one that writes may not.
        assert_eq!(
            wider(&old, &p("allow = [\"claude\"]\n[role.answerer]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n")),
            None
        );
        assert_eq!(
            wider(&old, &p("allow = [\"claude\"]\n[role.answerer]\nconnections = []\nwrite = [\"out\"]\nshell = false\ndevices = []\n")).as_deref(),
            Some("role.answerer")
        );
        // A role's limit dropped is wider; tightened is not.
        assert_eq!(
            wider(&old, &p("allow = [\"claude\"]\n[role.writer]\nllms = [\"claude\"]\nconnections = []\nshell = false\n")).as_deref(),
            Some("role.writer")
        );
        assert_eq!(wider(&old, &p("allow = [\"claude\"]\n[role.writer]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n")), None);
        assert_eq!(wider(&old, &p("allow = [\"claude\"]\n[talk]\nmessages = 5\n")).as_deref(), Some("talk"));
        // The agents' memory added to a backup takes more out; removed, less.
        let place = std::env::temp_dir().join("nas");
        let nas = |memory: &str| p(&format!("allow = [\"claude\"]\n[backup.nas]\npath = '{}'\n{memory}", place.display()));
        assert_eq!(wider(&nas(""), &nas("memory = true\n")).as_deref(), Some("backup.nas"));
        assert_eq!(wider(&nas("memory = true\n"), &nas("")), None);
        // A worker that carries the generations on, added or changed: wider; removed: not.
        assert_eq!(wider(&nas(""), &nas("put = \"vault\"\n")).as_deref(), Some("backup.nas"));
        assert_eq!(wider(&nas("put = \"vault\"\n"), &nas("put = \"other\"\n")).as_deref(), Some("backup.nas"));
        assert_eq!(wider(&nas("put = \"vault\"\n"), &nas("")), None);
    }

    #[test]
    fn a_rule_does_not_widen_a_label_the_person_narrowed_since_its_check() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::write(root.join(ROOT_FILE), "").unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        let file = root.join("b").join(LABEL_FILE);
        let text = |allow: &str| format!("compartment = \"company-b\"\nallow = [{allow}]\n");
        // The rule checked against ["claude", "web"]; the person has narrowed it to ["claude"] since.
        std::fs::write(&file, text("\"claude\"")).unwrap();
        let rule = "policy:narrow (owner person:me)";
        let e = set(&root, "company-b", &text("\"web\""), None, &|_| true, rule, false).unwrap_err();
        assert!(e.message.contains("only narrows it"), "{e}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text("\"claude\""));
        // What still narrows the label as it is now, the rule writes; the person widens.
        set(&root, "company-b", &text(""), None, &|_| true, rule, false).unwrap();
        set(&root, "company-b", &text("\"web\""), None, &|_| true, "person:me", true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text("\"web\""));
    }

    #[test]
    fn a_narrowing_is_checked_against_the_label_it_replaces_not_the_one_it_was_decided_on() {
        let d = std::env::temp_dir().join(format!("cpt-label-narrow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("tree");
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        let file = root.join("b").join(LABEL_FILE);
        std::fs::write(&file, "compartment = \"b\"\nallow = [\"claude\", \"web\"]\n").unwrap();
        let known = |_: &str| true;
        // A rule decided to drop claude while web was allowed; the person dropped web since.
        let rule_text = "compartment = \"b\"\nallow = [\"web\"]\n";
        assert_eq!(narrows(&root, "b", rule_text).unwrap(), None, "a narrowing when it was decided");
        set(&root, "b", "compartment = \"b\"\nallow = [\"claude\"]\n", None, &known, "person:p", true).unwrap();
        let e = set(&root, "b", rule_text, None, &known, "policy:r-1", false).unwrap_err();
        assert!(e.message.contains("widen"), "{e}");
        assert!(std::fs::read_to_string(&file).unwrap().contains("[\"claude\"]"), "the person's narrowing stands");
        // A narrowing of the label as it is now is written.
        set(&root, "b", "compartment = \"b\"\nallow = []\n", None, &known, "policy:r-1", false).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rule_does_not_add_a_process_or_repair_a_broken_label() {
        let old = Label::parse("compartment = \"b\"\nallow = [\"claude\"]\n").unwrap();
        let with_process =
            Label::parse(&format!("compartment = \"b\"\nallow = [\"claude\"]\n[process.p]\nfile = \"p.toml\"\nsha256 = \"{}\"\n", "a".repeat(64))).unwrap();
        assert_eq!(wider(&old, &with_process).as_deref(), Some("process"));
        assert_eq!(wider(&with_process, &old), None, "a process taken away only narrows");
        assert!(widens("compartment = [", "compartment = \"b\"\nallow = []\n").is_some(), "repairing a broken label is the person's");
    }
}
