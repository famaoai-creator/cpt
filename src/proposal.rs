//! Changes that are the person's to make, proposed by someone else: a label that widens what
//! a compartment allows, a rule of the person's policy. An agent or a program writes the change
//! as a proposal; it waits in the person's question queue (`cpt queue`) with what it changes;
//! the person answers one word, `apply` or `reject`, at the terminal, in the console or on a
//! channel. cpt then makes the change in the person's name, as if they had made it.
//!
//! * A proposal is checked when it is made (the label parses, the policy with the rule loads)
//!   and again when it is applied.
//! * It names the version it was written against: if the label or the policy changed since,
//!   it is not applied (written again from the new one).
//! * Only a person applies it: an answer by a rule (`policy:…`), an agent or a program is
//!   refused.
//!
//! Proposals live in `<state>/proposals.json`, outside the tree: sessions cannot read or write
//! them there.
//!
//! An **extension grant** (`<config>/ext/<name>.toml`, e.g. a capture-audio grant) may be
//! proposed too (`cpt ext propose`), for the proposer's own compartment only: the proposed
//! file's `[cpt] scopes` must be exactly that compartment (not `*`, not `operator`, not
//! another), it is no surface, and a file it replaces must be scoped the same way. It is
//! checked with the parser cpt reads registrations with, audited by its sha256 (never its
//! text), and applying it (the person's alone, at the terminal or the console, never a rule)
//! writes the file and accepts that one file as `cpt ext accept` does. Applying checks the
//! text against the sha256 audited when it was proposed: a proposal changed since is refused.
//!
//! A **definition** (`defs/<type>/<name>.toml` of a compartment, see [`crate::defs`]) may be
//! proposed too (`cpt def propose`, the session tool `propose_definition`), whole, for the
//! proposer's own compartment, from text that carries no other compartment's information. Its
//! base is the definition's sha256 when proposed (`--was`): applying writes it as `cpt def
//! change --was <base>` does (or `cpt def add` when there was none), through the filters, and
//! is refused when the definition changed since. Changing a definition is the decision
//! `define`, which a rule may take: so this proposal, unlike the others, is applied by the
//! person or by a live `define` rule for that compartment (`cpt def apply`; the host asks the
//! rule and passes its `policy:` name), never by a session.
use crate::label::{CompartmentId, Label, LABEL_FILE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// The whole new text of a compartment's label.
    Label,
    /// Rules (TOML) added at the end of the person's policy (`autonomy.toml`).
    Policy,
    /// The whole new text of an extension's registration (`<config>/ext/<name>.toml`).
    Ext,
    /// The whole new text of a compartment's definition (`defs/<type>/<name>.toml`).
    Def,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Proposed,
    Applied,
    Rejected,
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    #[serde(default)]
    pub tree: String,
    pub id: String,
    pub what: What,
    /// The compartment whose label it changes; for a policy, the compartment it is shown under.
    pub compartment: String,
    pub text: String,
    /// SHA-256 of the label or the policy it was written against ("" when there was none).
    pub base_sha256: String,
    pub why: String,
    pub by: String,
    pub created: i64,
    pub state: State,
    #[serde(default)]
    pub decided_by: Option<String>,
    /// For an extension grant: the extension's name (`<config>/ext/<name>.toml`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
}

impl Proposal {
    /// The decision it is, in the queue.
    pub fn what_word(&self) -> &'static str {
        match self.what {
            What::Label => "label",
            What::Policy => "policy",
            What::Ext => "ext",
            What::Def => "def",
        }
    }

    /// The decision it waits on in the queue (`define` for a definition: the decision a
    /// rule may take, as for `cpt def change`).
    pub fn decision(&self) -> &'static str {
        match self.what {
            What::Def => crate::defs::ACCESS,
            _ => self.what_word(),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    next: u64,
    #[serde(default)]
    items: Vec<Proposal>,
}

fn proposal_lock(state: &Path) -> Result<crate::platform::Locked, String> {
    crate::platform::create_private_dir(state).map_err(|e| format!("{}: {e}", state.display()))?;
    crate::platform::lock_file(&state.join(".proposals.lock"))
}

fn locked<T>(state: &Path, f: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    let _lock = proposal_lock(state)?;
    let p = state.join("proposals.json");
    let mut s: Store = match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let out = f(&mut s)?;
    crate::channel::write_json(&p, &serde_json::to_value(&s).map_err(|e| e.to_string())?)?;
    Ok(out)
}

fn sha(t: &str) -> String {
    crate::audit::sha256_hex(t.as_bytes())
}

fn label_dir(root: &Path, id: &str) -> Result<std::path::PathBuf, crate::CptError> {
    let (_, dir) = crate::run::compartments(root)?
        .into_iter()
        .find(|(c, _)| c.as_str() == id)
        .ok_or_else(|| crate::CptError::not_found(format!("no compartment {id}")))?;
    Ok(dir)
}

fn label_file(root: &Path, id: &str) -> Result<std::path::PathBuf, crate::CptError> {
    Ok(label_dir(root, id)?.join(LABEL_FILE))
}

use cpt_services::proposal::shown_in_full;
pub use cpt_services::proposal::{changes, MAX_SHOWN};

/// Add a proposal; reuse only a waiting proposal for the same audited version.
#[allow(clippy::too_many_arguments)]
fn add(
    root: &Path,
    state: &Path,
    what: What,
    compartment: &str,
    ext: Option<&str>,
    text: &str,
    base: String,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Proposal, String> {
    if why.trim().is_empty() {
        return Err("say why: the person reads it before deciding".into());
    }
    let tree = crate::store::tree_identity(root)?;
    locked(state, |s| {
        if let Some(p) = s.items.iter_mut().find(|p| {
            p.tree == tree && p.state == State::Proposed && p.what == what && p.compartment == compartment && p.ext.as_deref() == ext && p.text == text
        }) {
            if p.base_sha256 == base && audited(root, p)? {
                return Ok(p.clone());
            }
            // Never certify the old mutable record after the fact. The caller has
            // supplied and validated a fresh request, which needs its own decision.
            p.state = State::Superseded;
        }
        if what == What::Ext {
            let n = s.items.iter().filter(|p| p.tree == tree && p.state == State::Proposed && p.what == What::Ext && p.compartment == compartment).count();
            if n >= MAX_EXT_WAITING {
                return Err(format!("{compartment} has {n} extension grants waiting on the person already (at most {MAX_EXT_WAITING}): wait for their answer"));
            }
        }
        s.next = s.next.max(1);
        let p = Proposal {
            tree,
            id: format!("p{}", s.next),
            what,
            compartment: compartment.into(),
            text: text.into(),
            base_sha256: base,
            why: why.trim().into(),
            by: by.into(),
            created: now,
            state: State::Proposed,
            decided_by: None,
            ext: ext.map(str::to_owned),
        };
        if root.join(crate::ROOT_FILE).is_file() {
            crate::audit::append(root, &proposal_event(root, &p)?)?;
        }
        s.next += 1;
        s.items.push(p.clone());
        Ok(p)
    })
}

/// Propose `text` as compartment `id`'s whole new label.
pub fn propose_label(root: &Path, state: &Path, id: &str, text: &str, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    let before = crate::label::read_text(&label_dir(root, id)?).map_err(|e| e.to_string())?;
    let l = Label::parse(text).map_err(|e| format!("the proposed label: {e}"))?;
    if l.compartment.as_str() != id {
        return Err(format!("the proposed label says compartment {:?}, not {id:?}", l.compartment.as_str()));
    }
    if text == before {
        return Err("the proposed label is the label as it is: nothing to propose".into());
    }
    shown_in_full(changes(&before, text).len())?;
    let base = sha(&before);
    add(root, state, What::Label, id, None, text, base, why, by, now)
}

/// The policy with `rules` added at its end, checked as cpt loads it.
fn policy_with(config: &Path, rules: &str) -> Result<(String, String), String> {
    let before = policy_text(config)?;
    // The same rule twice decides nothing more, and hides that the first did nothing.
    let there: Vec<String> = rules_of(&before)?.iter().map(crate::autonomy::rule_id).collect();
    if let Some(id) = rules_of(rules)?.iter().map(crate::autonomy::rule_id).find(|id| there.contains(id)) {
        return Err(format!("the policy has this very rule already ({id}): cpt autonomy show says how it applies"));
    }
    let after = format!("{}\n{}\n", before.trim_end(), rules.trim());
    policy_loads(config, &after).map_err(|e| format!("the policy with these rules does not load: {e}"))?;
    Ok((before, after))
}

/// The rules `text` (a policy, or a proposal's part of one) writes.
fn rules_of(text: &str) -> Result<Vec<crate::autonomy::Rule>, String> {
    #[derive(serde::Deserialize)]
    struct Rules {
        #[serde(default)]
        rule: Vec<crate::autonomy::Rule>,
    }
    Ok(toml::from_str::<Rules>(text).map_err(|e| format!("the rules do not parse: {e}"))?.rule)
}

/// `autonomy.toml` as it is now (empty: there is none).
fn policy_text(config: &Path) -> Result<String, String> {
    let path = config.join(crate::autonomy::POLICY_FILE);
    match fs::read_to_string(&path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `text` as the policy, loaded from a private copy of the config folder's policy files
/// (its packs and Cedar files beside it): it must be one cpt takes.
fn policy_loads(config: &Path, text: &str) -> Result<crate::autonomy::Policy, String> {
    let tmp = crate::platform::fresh_private_dir("cpt-proposal").map_err(|e| e.to_string())?;
    for f in fs::read_dir(config).into_iter().flatten().flatten() {
        let n = f.file_name();
        let keep = n.to_str().is_some_and(|n| n.ends_with(".cedar") || n == "controls");
        if keep {
            let _ = if f.path().is_dir() { copy_dir(&f.path(), &tmp.join(&n)) } else { fs::copy(f.path(), tmp.join(&n)).map(|_| ()) };
        }
    }
    let file = tmp.join(crate::autonomy::POLICY_FILE);
    let loaded = fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display())).and_then(|()| crate::autonomy::load(&tmp));
    let _ = fs::remove_dir_all(&tmp);
    loaded
}

/// Set the mode of rule `id` of `autonomy.toml` (`cpt autonomy mode`, the person's): the one
/// key is written, the rest of the file and its comments stay. A rule's id is a hash of what
/// it says, so the rule it becomes has another id, and its record starts anew (also when the
/// id is one it had before: `restart_record`); a rule that is
/// held is not made live, since the new id would leave its hold behind (checked under the
/// lock holds are written with, docs/formal/autonomy/rule_mode.py).
pub fn set_rule_mode(root: &Path, config: &Path, state: &Path, id: &str, mode: crate::autonomy::Mode, by: &str) -> Result<Value, crate::CptError> {
    let word = if mode == crate::autonomy::Mode::Live { "live" } else { "shadow" };
    // The proposals' lock: applying a proposed rule writes the same file.
    let done: Value = locked(state, |_| {
        let _config = crate::ext::config_lock(state)?;
        crate::autonomy::unless_rule_held(state, id, mode == crate::autonomy::Mode::Live, || {
            let before = policy_text(config)?;
            let mut doc: toml_edit::DocumentMut = before.parse().map_err(|e: toml_edit::TomlError| format!("{}: {e}", crate::autonomy::POLICY_FILE))?;
            let rules = doc.get_mut("rule").and_then(|r| r.as_array_of_tables_mut());
            let mut found = None;
            for t in rules.into_iter().flat_map(|r| r.iter_mut()) {
                let mut rule: crate::autonomy::Rule = toml::from_str(&t.to_string()).map_err(|e| format!("{}: {e}", crate::autonomy::POLICY_FILE))?;
                if crate::autonomy::rule_id(&rule) != id {
                    continue;
                }
                if rule.mode == mode {
                    return Ok(json!({ "rule": id, "was": id, "mode": word, "changed": false }));
                }
                rule.mode = mode;
                match t.get_mut("mode").and_then(|m| m.as_value_mut()) {
                    // The comment beside it stays.
                    Some(v) => {
                        let decor = v.decor().clone();
                        *v = word.into();
                        *v.decor_mut() = decor;
                    }
                    None => t["mode"] = toml_edit::value(word),
                }
                found = Some(crate::autonomy::rule_id(&rule));
            }
            let Some(new) = found else {
                return Ok(Value::Null);
            };
            let mut after = doc.to_string();
            // toml_edit writes "\n"; a file of "\r\n" lines stays one.
            if before.contains("\r\n") && !after.contains("\r\n") {
                after = after.replace('\n', "\r\n");
            }
            let policy = policy_loads(config, &after).map_err(|e| format!("the policy with this change does not load: {e}"))?;
            // Before the policy is written: a crash between leaves a shorter record, never a
            // rule that goes on (or is recommended) by a record from before the change.
            crate::autonomy::restart_record(state, &new)?;
            let path = config.join(crate::autonomy::POLICY_FILE);
            cpt_client::files::replace(&path, after.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
            crate::audit::append(
                root,
                &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "policy-changed", "allowed": true, "before_sha256": sha(&before),
                         "sha256": sha(&after), "rule": new, "was": id, "mode": word, "by": by }),
            )?;
            // A pack may keep it in the shadow still: say so, not that it decides now.
            let kept = policy
                .rules
                .iter()
                .find(|r| r.id == new)
                .and_then(|r| r.shadowed_by.clone().or(r.shadow_agreed_min.map(|n| format!("{n} agreed shadow decisions in a row first"))));
            Ok(json!({ "rule": new, "was": id, "mode": word, "changed": true, "kept_in_shadow_by": kept.filter(|_| word == "live") }))
        })
    })?;
    if done.is_null() {
        return Err(crate::CptError::not_found(format!(
            "no rule {id} in {} (cpt autonomy show names them; one written as rule = [{{...}}], of autonomy.cedar or built in is not changed here)",
            crate::autonomy::POLICY_FILE
        )));
    }
    Ok(done)
}

/// One rule as the TOML that adds it to the policy: a `[[rule]]` table.
pub fn rule_text(rule: &crate::autonomy::Rule) -> Result<String, String> {
    #[derive(Serialize)]
    struct Rules<'a> {
        rule: Vec<&'a crate::autonomy::Rule>,
    }
    toml::to_string(&Rules { rule: vec![rule] }).map_err(|e| format!("the rule does not render as TOML: {e}"))
}

/// Whether `rules` (TOML) could be added to the policy as it is now: no rule of it is
/// there already, and the policy with them loads. The error says why not.
pub fn rules_fit(config: &Path, rules: &str) -> Result<(), String> {
    if policy_text(config)?.trim().is_empty() {
        return Err(format!("there is no policy yet: cpt autonomy init --owner <name> writes {} first", crate::autonomy::POLICY_FILE));
    }
    policy_with(config, rules).map(|_| ())
}

/// Write one rule into the person's policy (`autonomy.toml`), in their name: `cpt autonomy
/// allow` and the rule a remembered answer derives (`cpt queue answer --remember`). No
/// proposal is needed — the person acts here, as when they edit the file — but the same
/// checks apply as when a proposed rule is applied: the policy with the rule must load, and
/// the very rule is not written twice. Written under the proposals' lock and the config
/// lock, as applying a proposed rule is, and audited the same way.
pub fn write_rule(root: &Path, config: &Path, state: &Path, rule: &crate::autonomy::Rule, by: &str) -> Result<Value, crate::CptError> {
    // This path has no proposal to save. A failed rewrite of proposals.json
    // must never turn a committed rule into an apparent failure.
    let _lock = proposal_lock(state)?;
    let _config = crate::ext::config_lock(state)?;
    if policy_text(config)?.trim().is_empty() {
        return Err(crate::CptError::refused(format!(
            "there is no policy yet: cpt autonomy init --owner <name> writes {} first",
            crate::autonomy::POLICY_FILE
        )));
    }
    let text = rule_text(rule).map_err(crate::CptError::refused)?;
    let id = crate::autonomy::rule_id(rule);
    let (before, after) = policy_with(config, &text).map_err(crate::CptError::refused)?;
    let policy = policy_loads(config, &after).map_err(|e| crate::CptError::refused(format!("the policy with this rule does not load: {e}")))?;
    let path = config.join(crate::autonomy::POLICY_FILE);
    let record = json!({ "tool":"cpt autonomy", "access":"autonomy", "allowed":true,
            "before_sha256":sha(&before), "sha256":sha(&after), "rule":id,
            "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" }, "by":by });
    commit_rule(&path, &before, &after, record, |event| crate::audit::append(root, event).map(|_| ()))?;
    let kept = policy
        .rules
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.shadowed_by.clone().or(r.shadow_agreed_min.map(|n| format!("{n} agreed shadow decisions in a row first"))));
    Ok(json!({ "rule": id, "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" },
                   "kept_in_shadow_by": kept.filter(|_| rule.mode == crate::autonomy::Mode::Live) }))
}

// Never install a rule without a durable intent. Undo an unconfirmed write
// only if the file still contains our version. A failed sync may have left
// a visible audit line, so record the recovery as well when possible.
fn commit_rule(
    path: &Path,
    before: &str,
    after: &str,
    mut event: Value,
    mut log: impl FnMut(&Value) -> Result<(), crate::CptError>,
) -> Result<(), crate::CptError> {
    event["event"] = json!("policy-change-requested");
    log(&event)?;
    cpt_client::files::replace(path, after.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    event["event"] = json!("policy-changed");
    if let Err(error) = log(&event) {
        let current = cpt_client::files::read_file_at_most(path, after.len() as u64);
        if current.is_ok_and(|v| v == after.as_bytes()) && cpt_client::files::replace(path, before.as_bytes()).is_ok() {
            event["event"] = json!("policy-change-rolled-back");
            event["allowed"] = json!(false);
            let _ = log(&event);
            return Err(crate::CptError::audit_log(format!("policy restored after audit failure: {error}")));
        }
        return Err(crate::CptError::audit_log(format!(
            "rule {} may be active after audit failure: {error}; check cpt autonomy show before retrying",
            event["rule"]
        )));
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        if e.path().is_file() {
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Propose `rules` (TOML: `[[rule]]` tables) to be added to the person's policy.
#[allow(clippy::too_many_arguments)]
pub fn propose_policy(
    root: &Path,
    config: &Path,
    state: &Path,
    shown_under: &CompartmentId,
    rules: &str,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Proposal, String> {
    if rules.trim().is_empty() {
        return Err("no rules to propose".into());
    }
    shown_in_full(rules.trim().lines().count())?;
    let (before, _) = policy_with(config, rules)?;
    let base = sha(&before);
    add(root, state, What::Policy, shown_under.as_str(), None, rules, base, why, by, now)
}

/// The largest extension grant that may be proposed (bytes).
pub const MAX_EXT_BYTES: usize = 16 << 10;
/// At most this many extension grants of one compartment wait on the person at once.
pub const MAX_EXT_WAITING: usize = 3;

fn ext_relative(name: &str) -> String {
    format!("{}/{name}.toml", crate::store::EXT_DIR)
}

/// The registration `text` of extension `name`, checked as cpt reads it, and scoped to
/// compartment `c` alone: what a compartment's proposal may grant.
fn ext_for(config: &Path, name: &str, text: &str, c: &str) -> Result<crate::store::Registered, String> {
    if text.len() > MAX_EXT_BYTES {
        return Err(format!("the proposed grant is {} bytes, more than {MAX_EXT_BYTES}: propose a smaller one", text.len()));
    }
    let r = crate::store::parse_registration(name, text.as_bytes(), config.join(ext_relative(name))).map_err(|e| format!("the proposed grant: {e}"))?;
    scoped_to(&r, c).map_err(|e| format!("the proposed grant {e}"))?;
    Ok(r)
}

fn scoped_to(r: &crate::store::Registered, c: &str) -> Result<(), String> {
    if r.scopes.is_empty() || r.scopes.iter().any(|s| s != c) {
        return Err(format!(
            "has [cpt] scopes = {:?}: a proposal of {c} grants for {c} alone (scopes = [\"{c}\"]); a wider grant is the person's to write",
            r.scopes
        ));
    }
    if r.surface {
        return Err("is a surface (it would answer the person's questions): the person registers a surface themselves".into());
    }
    Ok(())
}

/// The extension's registration as it is now (`None`: there is none), checked to be scoped
/// to `c` alone: a proposal of `c` does not replace a grant of other scopes.
fn ext_now(config: &Path, name: &str, c: &str) -> Result<Option<String>, String> {
    let path = config.join(ext_relative(name));
    let before = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let r = crate::store::parse_registration(name, before.as_bytes(), path.clone())?;
    scoped_to(&r, c).map_err(|e| format!("{} {e}: it is not {c}'s to replace", path.display()))?;
    Ok(Some(before))
}

/// Propose `text` as the whole registration of extension `name` (`<config>/ext/<name>.toml`),
/// granting for compartment `c` alone. Nothing is active until the person applies it.
#[allow(clippy::too_many_arguments)]
pub fn propose_ext(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    name: &str,
    text: &str,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Proposal, crate::CptError> {
    if !root.join(crate::ROOT_FILE).is_file() {
        return Err(format!("{} is not a managed tree: a proposed grant is audited there", root.display()).into());
    }
    if !crate::run::compartments(root)?.iter().any(|(x, _)| x == c) {
        return Err(crate::CptError::not_found(format!("no compartment {c} in {}", root.display())));
    }
    if why.contains('\n') {
        return Err("give the reason in one line".into());
    }
    let r = ext_for(config, name, text, c.as_str())?;
    // A program a grant names (keep_awake, ffmpeg, ...) runs as the person, outside every
    // box: never one in the tree, cpt's configuration or its state, which sessions write or
    // which hold what they must not change.
    // A path is given whole: cpt checks where it leads only when it is absolute. `~/x`,
    // `./x`, `../x`, and a program setting that is not absolute, would lead wherever the
    // program that reads the grant happens to run, so they are refused. A program setting
    // given by bare name (`ffmpeg`) leads wherever PATH leads when the extension runs, which
    // a session can change (a folder it writes, earlier on PATH): refused, with the path the
    // host finds for it to write instead.
    let named = paths_in(&r.settings, host_program);
    if let Some(v) = named.unanchored.first() {
        return Err(format!(
            "the proposed grant names {v:?}, a path relative to a home or the current folder (or a program that is not absolute): give the absolute path (e.g. /usr/bin/caffeinate), so the person sees where it leads"
        ).into());
    }
    let inside = |path: &Path| {
        let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        [root, config, state].iter().any(|d| real.starts_with(fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf())) || path.starts_with(d))
    };
    let found = named.bare.iter().filter_map(|(_, p)| p.as_deref());
    for path in named.absolute.iter().map(|p| p.as_path()).chain(found) {
        if inside(path) {
            return Err(format!(
                "the proposed grant names {}, inside the managed tree or cpt's own folders: a program a grant runs lives outside them",
                path.display()
            )
            .into());
        }
    }
    if let Some((word, found)) = named.bare.first() {
        return Err(format!(
            "the proposed grant names the program {word:?} by name, which leads wherever PATH leads when it runs: {}",
            bare_why(word, found.as_deref())
        )
        .into());
    }
    let before = ext_now(config, name, c.as_str())?;
    if before.as_deref() == Some(text) {
        return Err("the proposed grant is the registration as it is: nothing to propose".into());
    }
    shown_in_full(changes(before.as_deref().unwrap_or_default(), text).len())?;
    let base = before.as_deref().map(sha).unwrap_or_default();
    add(root, state, What::Ext, c.as_str(), Some(name), text, base, why, by, now).map_err(Into::into)
}

/// Propose `text` as the whole of a definition of compartment `c` (its type and name are
/// the text's head). `was`: the definition's sha256 the proposer read, if it read one: a
/// definition changed since is not proposed over. Nothing changes until the person, or a live
/// `define` rule for `c`, applies it.
#[allow(clippy::too_many_arguments)]
pub fn propose_def(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    text: &str,
    was: Option<&str>,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Proposal, crate::CptError> {
    if !root.join(crate::ROOT_FILE).is_file() {
        return Err(format!("{} is not a managed tree: a proposed definition is audited there", root.display()).into());
    }
    if let Some(run) = by.strip_prefix("agent:") {
        if run.is_empty() {
            return Err("a session needs a cpt run launch to propose a definition".into());
        }
        // Every session of the compartment reads a definition: never from what this
        // session read of another compartment (that goes by share or release).
        if let Some(o) = crate::origin::of_session(root, run)?.into_iter().find(|o| &o.owner != c) {
            return Err(crate::CptError::refused(format!(
                        "this session read information of '{}' (agreement {}): a definition of {c} is not proposed from it; write what you found in your report instead",
                        o.owner, o.agreement
                    )));
        }
    }
    if why.chars().any(char::is_control) {
        return Err("give the reason in one line without control characters".into());
    }
    let h = crate::defs::check(text)?;
    let (_, before) = crate::defs::current(root, c, &h)?;
    let before =
        before.map(|b| String::from_utf8(b).map_err(|_| format!("{} '{}' of '{c}' is not UTF-8 text; a person fixes it", h.kind, h.name))).transpose()?;
    let base = before.as_deref().map(sha).unwrap_or_default();
    if let Some(w) = was.filter(|w| *w != base) {
        return Err(format!(
            "{} '{}' of '{c}' is {} now, not {w}: read it again (cpt def show) and propose from it",
            h.kind,
            h.name,
            if base.is_empty() { "gone" } else { &base[..12] }
        )
        .into());
    }
    if before.as_deref() == Some(text) {
        return Err("the proposed definition is the definition as it is: nothing to propose".into());
    }
    shown_in_full(cpt_services::proposal::definition_changes(before.as_deref().unwrap_or_default(), text).len())?;
    add(root, state, What::Def, c.as_str(), None, text, base, why, by, now).map_err(Into::into)
}

/// Where a proposed definition is kept, relative to the managed root.
fn def_relative(root: &Path, p: &Proposal) -> Result<(crate::defs::Head, String), String> {
    let h = crate::defs::check(&p.text)?;
    let c = CompartmentId::new(&p.compartment)?;
    let (path, _) = crate::defs::current(root, &c, &h).map_err(|e| e.to_string())?;
    Ok((h, path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/")))
}

fn proposal_event(root: &Path, p: &Proposal) -> Result<Value, String> {
    let mut event = json!({"proposal":p.id, "compartment":p.compartment, "allowed":true,
        "sha256":sha(&p.text), "before_sha256":p.base_sha256, "by":p.by});
    if p.what == What::Ext {
        let name = p.ext.as_deref().ok_or("missing extension name")?;
        event["tool"] = "cpt ext".into();
        event["access"] = "ext".into();
        event["event"] = "ext-proposed".into();
        event["extension"] = name.into();
        event["file"] = ext_relative(name).into();
    } else {
        event["tool"] = "cpt proposal".into();
        event["access"] = "proposal".into();
        event["event"] = "proposed".into();
        event["what"] = p.what_word().into();
        event["file"] = match p.what {
            What::Label => {
                let file = label_file(root, &p.compartment)?;
                file.strip_prefix(root).unwrap_or(&file).to_string_lossy().into_owned().into()
            }
            What::Def => {
                let (h, file) = def_relative(root, p)?;
                event["type"] = h.kind.into();
                event["name"] = h.name.into();
                file.into()
            }
            _ => crate::autonomy::POLICY_FILE.into(),
        };
    }
    Ok(event)
}

/// The caller selects the proposal by canonical tree identity. Only that tree's
/// audit may establish the target, version and content of the pending decision.
fn audited(root: &Path, p: &Proposal) -> Result<bool, String> {
    if (p.what == What::Ext) != p.ext.is_some() {
        return Ok(false);
    }
    let expected = proposal_event(root, p)?;
    let mut actual = None;
    crate::audit::each(root, &mut |e| {
        if (e["event"] == "proposed" || e["event"] == "ext-proposed") && e["proposal"] == p.id {
            actual = Some(e);
        }
        Ok(true)
    })?;
    Ok(actual.is_some_and(|e| expected.as_object().unwrap().iter().all(|(key, value)| e.get(key) == Some(value))))
}

/// The proposals that wait on the person.
pub fn waiting(state: &Path) -> Result<Vec<Proposal>, String> {
    if !state.join("proposals.json").is_file() {
        return Ok(Vec::new());
    }
    locked(state, |s| Ok(s.items.iter().filter(|p| p.state == State::Proposed).cloned().collect()))
}

/// What the person reads in the queue: what changes, who asks, why.
pub fn title(root: &Path, config: &Path, p: &Proposal) -> String {
    let name = p.ext.as_deref().unwrap_or_default();
    let before = match p.what {
        What::Label => label_dir(root, &p.compartment).ok().and_then(|d| crate::label::read_text(&d).ok()),
        What::Policy => None,
        What::Ext => Some(fs::read_to_string(config.join(ext_relative(name))).unwrap_or_default()),
        // None: the definition cannot be read now (a proposal that cannot be applied).
        What::Def => crate::defs::check(&p.text).ok().and_then(|h| {
            let c = CompartmentId::new(&p.compartment).ok()?;
            let (_, before) = crate::defs::current(root, &c, &h).ok()?;
            Some(before.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
        }),
    };
    let mut lines = match (p.what, &before) {
        (What::Def, Some(b)) => cpt_services::proposal::definition_changes(b, &p.text),
        (What::Label | What::Ext, Some(b)) => changes(b, &p.text),
        (What::Def, None) => vec!["(the definition cannot be read now: the proposal cannot be applied)".into()],
        (What::Label | What::Ext, None) => vec!["(the label cannot be read now: the proposal cannot be applied)".into()],
        (What::Policy, _) => p.text.trim().lines().map(|l| format!("+ {l}")).collect(),
    };
    if lines.len() > MAX_SHOWN {
        // Refused when proposed; a label changed since cannot be applied anyway.
        let more = lines.len() - MAX_SHOWN;
        lines.truncate(MAX_SHOWN);
        lines.push(format!("… and {more} more lines (the file changed since: reject it)"));
    }
    let head = match p.what {
        What::Label => match before.as_deref().and_then(|b| crate::label::widens(b, &p.text)) {
            Some(what) => format!("change {}'s label — it WIDENS {what}", p.compartment),
            None => format!("change {}'s label (narrows it)", p.compartment),
        },
        What::Policy => format!("add to your policy ({})", config.join(crate::autonomy::POLICY_FILE).display()),
        What::Ext => format!(
            "{} the extension grant {} for {} and accept it (sha256 {}): yours alone, at the terminal",
            if before.as_deref().is_some_and(|b| !b.is_empty()) { "replace" } else { "write" },
            config.join(ext_relative(name)).display(),
            p.compartment,
            &sha(&p.text)[..12]
        ),
        What::Def => {
            let (kind, name) = crate::defs::check(&p.text).map(|h| (h.kind, h.name)).unwrap_or_default();
            let verb = if p.base_sha256.is_empty() { "add" } else { "change" };
            format!("{verb} {}'s definition {kind} '{name}' (every session of {} reads it)", p.compartment, p.compartment)
        }
    };
    let named = if p.what == What::Ext { paths_in(&settings_of(&p.text), host_program) } else { Named::default() };
    let programs: Vec<String> = named.absolute.iter().map(|x| x.display().to_string()).collect();
    let head = if programs.is_empty() { head } else { format!("{head} — it NAMES PATHS cpt may run or read: {}", programs.join(", ")) };
    // Relative paths, and programs by bare name (a proposal of one is refused now; one
    // proposed before is still in the queue): where they lead is the extension's to decide,
    // so the person is told.
    let loose: Vec<String> = named
        .bare
        .iter()
        .map(|(w, p)| format!("{w} ({})", p.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "not found on PATH".into())))
        .chain(named.relative.iter().cloned())
        .collect();
    let head = if loose.is_empty() {
        head
    } else {
        format!("{head} — it NAMES PROGRAMS OR PATHS NOT ABSOLUTE (cpt does not check where they lead): {}", loose.join(", "))
    };
    format!("{head} — proposed by {}: {}\n{}", p.by, p.why, lines.join("\n"))
}

/// What an extension grant's settings name (any string value, at any depth).
#[derive(Default)]
struct Named {
    /// Absolute paths.
    absolute: Vec<std::path::PathBuf>,
    /// `~…`, `./…`, `../…`, and a program setting given as a relative path with a folder:
    /// refused when proposed.
    unanchored: Vec<String>,
    /// Other relative paths (with a `/`).
    relative: Vec<String>,
    /// Program settings that give a bare name (no folder), with the program the host finds
    /// for it on PATH: refused when proposed, warned of by `cpt ext check` once accepted.
    bare: Vec<(String, Option<std::path::PathBuf>)>,
}

/// The settings whose value names a program by their name alone: `command` (a string, or a
/// list's first word), `program`, `executable`, `keep_awake`, and a name ending in
/// `_command` or `_program`.
const PROGRAM_SETTINGS: &[&str] = &["command", "program", "executable", "keep_awake"];

/// Whether setting `key` with the string `value` names a program: one of
/// [`PROGRAM_SETTINGS`], a name ending in `_command` or `_program`, one of the tools the
/// media driver runs (`ffmpeg = …`), or a setting named as its value (`pnpm = "pnpm"`).
/// Other words (`stream_input = "ffmpeg"`, `tracks = "split"`, an app's id) are words, not
/// programs, even when a program of that name is on PATH.
fn names_program(key: &str, value: &str) -> bool {
    PROGRAM_SETTINGS.contains(&key)
        || key.ends_with("_command")
        || key.ends_with("_program")
        || key == value
        || crate::seam::media::program_settings().iter().any(|t| t == key)
}

/// What `settings` name, with `on_path` the lookup of a program setting's bare name on
/// PATH: the host's (`Facts::find`), the one its programs are started by, so what is shown
/// is what cpt would find. Only program settings are looked up.
fn paths_in(settings: &Value, on_path: impl Fn(&str) -> Option<std::path::PathBuf>) -> Named {
    fn one(key: &str, s: &str, first: bool, on_path: &dyn Fn(&str) -> Option<std::path::PathBuf>, out: &mut Named) {
        let program = first && names_program(key, s);
        if Path::new(s).is_absolute() {
            out.absolute.push(s.into());
        } else if s.starts_with('~') || s == "." || s == ".." || s.starts_with("./") || s.starts_with("../") {
            out.unanchored.push(s.into());
        } else if program && !s.is_empty() && !s.contains('/') && !s.contains('\\') {
            out.bare.push((s.into(), on_path(s)));
        } else if program {
            out.unanchored.push(s.into());
        } else if s.contains('/') && !s.contains("://") && !s.chars().any(char::is_whitespace) {
            out.relative.push(s.into());
        }
    }
    fn walk(key: &str, v: &Value, on_path: &dyn Fn(&str) -> Option<std::path::PathBuf>, out: &mut Named) {
        match v {
            Value::String(s) => one(key, s, true, on_path, out),
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    match x {
                        // A list's first word is its program (`command = ["/usr/bin/x", "-y"]`).
                        Value::String(s) => one(key, s, i == 0, on_path, out),
                        _ => walk("", x, on_path, out),
                    }
                }
            }
            Value::Object(t) => t.iter().for_each(|(k, x)| walk(k, x, on_path, out)),
            _ => {}
        }
    }
    let mut out = Named::default();
    walk("", settings, &on_path, &mut out);
    out
}

/// A grant's text as settings (`Null` when it does not parse).
fn settings_of(text: &str) -> Value {
    text.parse::<toml::Table>().ok().and_then(|t| serde_json::to_value(t).ok()).unwrap_or_default()
}

/// What to write instead of program setting `word`, a bare name the host finds at `found`.
fn bare_why(word: &str, found: Option<&Path>) -> String {
    match found {
        Some(p) => format!("{word} names {}: write that path instead", p.display()),
        None => format!("{word} is not found on PATH ({}): write the absolute path of the program", cpt_client::platform::SEARCHED),
    }
}

/// A single word as the host finds it on this process's PATH.
fn host_program(word: &str) -> Option<std::path::PathBuf> {
    crate::platform::Facts::host().find(word)
}

/// What `cpt ext check` warns of in the registrations already accepted: a program setting
/// that names a program by bare name, which leads wherever PATH leads when the extension
/// runs. A proposal of one is refused ([`propose_ext`]); one accepted before still runs.
pub fn bare_programs(config: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for r in crate::store::all_registered(config)? {
        for (word, found) in paths_in(&r.settings, host_program).bare {
            out.push(format!(
                "extension '{}' ({}) names the program {word:?} by name, which leads wherever PATH leads when it runs: {}, and propose or write it again",
                r.name,
                ext_relative(&r.name),
                bare_why(&word, found.as_deref())
            ));
        }
    }
    Ok(out)
}

/// The person's word on proposal `id`: `apply` makes the change in their name, `reject` drops it.
pub fn decide(root: &Path, state: &Path, config: &Path, id: &str, word: &str, by: &str, known: &dyn Fn(&str) -> bool) -> Result<Value, String> {
    // A rule's name (`policy:…`) comes only from the host, which asked the rule (`cpt def
    // apply`); it applies a definition and nothing else.
    let rule = by.starts_with("policy:");
    if !by.starts_with("person:") && !rule {
        return Err(format!("a proposal is the person's to apply or reject, not {by}'s"));
    }
    // One step under the proposals' lock: checked, applied and marked, so two answers at
    // once (the terminal and the console) apply neither one proposal twice nor two proposals
    // written against the same version over each other (docs/formal/autonomy A4).
    locked(state, |s| {
        let tree = crate::store::tree_identity(root)?;
        let p = s.items.iter().find(|p| p.tree == tree && p.id == id).cloned().ok_or(format!("no proposal {id}"))?;
        if p.state != State::Proposed {
            return Err(format!("{id} is already {:?}", p.state).to_lowercase());
        }
        if rule && (p.what != What::Def || word != "apply") {
            return Err(format!("{id} is the person's to {word}: a define rule applies only a proposed definition"));
        }
        if word == "apply" && !audited(root, &p)? {
            return Err(format!("{id} changed since it was proposed or has no matching audit record: not applied; submit a fresh proposal"));
        }
        // An answer on a channel is `person:<user>@<channel>`: whoever can write there. A rule of
        // the policy, or a label that widens, is applied only at the terminal or the console.
        if word == "apply" && by.contains('@') {
            let widens = match p.what {
                What::Policy => Some("a rule of the policy".to_owned()),
                What::Ext => Some("an extension grant".to_owned()),
                // Narrow: it gives no access; the filters look at it before it is written.
                What::Def => None,
                What::Label => {
                    let before = label_dir(root, &p.compartment).and_then(|d| Ok(crate::label::read_text(&d).map_err(|e| e.to_string())?))?;
                    crate::label::widens(&before, &p.text).map(|w| format!("a label that widens {w}"))
                }
            };
            if let Some(what) = widens {
                return Err(format!("{id} is {what}: applied at the terminal or the console (cpt queue answer), not on a channel"));
            }
        }
        let result = match word {
            "reject" if p.what == What::Ext => {
                crate::audit::append(
                    root,
                    &json!({ "tool": "cpt ext", "access": "ext", "allowed": false, "event": "ext-proposal-rejected", "proposal": id,
                    "compartment": p.compartment, "extension": p.ext, "sha256": sha(&p.text), "by": by }),
                )?;
                json!({ "proposal": id, "rejected": true })
            }
            "reject" => json!({ "proposal": id, "rejected": true }),
            "apply" => match p.what {
                What::Label => {
                    let v = crate::label::set(root, &p.compartment, &p.text, Some(&p.base_sha256), known, by, by.starts_with("person:"))?;
                    json!({ "proposal": id, "label": v })
                }
                What::Policy => {
                    let (before, after) = policy_with(config, &p.text)?;
                    if sha(&before) != p.base_sha256 {
                        return Err(format!("the policy changed since {id} was written: ask for it again"));
                    }
                    let path = config.join(crate::autonomy::POLICY_FILE);
                    cpt_client::files::replace(&path, after.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
                    if root.join(crate::ROOT_FILE).is_file() {
                        crate::audit::append(
                            root,
                            &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "policy-changed", "allowed": true,
                            "before_sha256": sha(&before), "sha256": sha(&after), "proposal": id, "proposed_by": p.by, "by": by }),
                        )?;
                    }
                    json!({ "proposal": id, "policy": path, "sha256": sha(&after) })
                }
                What::Ext => {
                    let name = p.ext.as_deref().ok_or_else(|| format!("{id} names no extension"))?;
                    // Check the current registration constraints again.
                    ext_for(config, name, &p.text, &p.compartment)?;
                    let before = ext_now(config, name, &p.compartment)?;
                    if before.as_deref().map(sha).unwrap_or_default() != p.base_sha256 {
                        return Err(format!("{} changed since {id} was written: ask for it again", ext_relative(name)));
                    }
                    // The other files keep their standing; this one is accepted as written.
                    crate::ext::standing(Some(root), config, state)?;
                    let dir = config.join(crate::store::EXT_DIR);
                    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                    let path = config.join(ext_relative(name));
                    cpt_client::files::replace(&path, p.text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
                    let h = crate::ext::accept_file(Some(root), config, state, &ext_relative(name), &sha(&p.text), by, id)?;
                    json!({ "proposal": id, "extension": name, "file": path, "sha256": h, "accepted": true })
                }
                What::Def => {
                    let c = CompartmentId::new(&p.compartment)?;
                    let (_, file) = def_relative(root, &p)?;
                    // What every session of the compartment will read: the filters look first.
                    crate::defs::filtered(root, config, state, &c, Path::new(&format!("{file} (proposal {id})")), &p.text).map_err(|e| e.to_string())?;
                    let how = if p.base_sha256.is_empty() { crate::defs::Put::Add } else { crate::defs::Put::Change { was: Some(&p.base_sha256) } };
                    let v = crate::defs::put(root, &c, &p.text, how, by).map_err(|e| format!("{id} is not applied: {e}"))?;
                    json!({ "proposal": id, "definition": v })
                }
            },
            _ => return Err("apply or reject".into()),
        };
        if let Some(x) = s.items.iter_mut().find(|x| x.id == id) {
            x.state = if word == "apply" { State::Applied } else { State::Rejected };
            x.decided_by = Some(by.into());
            // A rejected grant is discarded: only its sha256 stays, in the audit log.
            if x.what == What::Ext && word == "reject" {
                x.text.clear();
            }
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn rule_needs_both_audit_records_and_never_overwrites_a_later_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("policy");
        for (fail, concurrent, expected) in
            [("policy-change-requested", false, "old"), ("policy-changed", false, "old"), ("policy-changed", true, "newer"), ("", false, "new")]
        {
            std::fs::write(&path, "old").unwrap();
            let result = super::commit_rule(&path, "old", "new", serde_json::json!({"rule":"test"}), |e| {
                if e["event"] == fail {
                    if concurrent {
                        std::fs::write(&path, "newer").unwrap();
                    }
                    return Err(crate::CptError::audit_log("audit unavailable"));
                }
                Ok(())
            });
            assert_eq!(result.is_ok(), fail.is_empty());
            assert_eq!(cpt_client::files::read_text_at_most(&path, 64).unwrap(), expected);
            if concurrent {
                assert!(result.unwrap_err().message.contains("may be active"));
            }
        }
    }

    use super::*;

    #[test]
    fn a_grant_s_words_are_sorted_by_where_they_lead_and_only_program_settings_are_looked_up() {
        // An absolute path on this OS (`/usr/bin/ffmpeg` is not one on Windows), as a TOML literal string.
        let ffmpeg = std::env::temp_dir().join("ffmpeg");
        let text = format!(
            "keep_awake = \"awake\"\nffmpeg = '{}'\nout = \"work/x\"\nurl = \"https://a.example/b\"\nnote = \"keep awake\"\nhome = \"~/x\"\n\
             stream_input = \"ffmpeg\"\ntracks = \"split\"\n[screen]\napps = [\"firefox\"]\n\
             [worker]\ncommand = [\"python3\", \"x.py\"]\nhelper_program = \"absent\"\npnpm = \"pnpm\"\nexecutable = \"bin/run\"\n",
            ffmpeg.display()
        );
        let asked = std::cell::RefCell::new(Vec::new());
        let named = paths_in(&settings_of(&text), |w| {
            asked.borrow_mut().push(w.to_owned());
            (w != "absent").then(|| std::path::PathBuf::from(format!("/bin/{w}")))
        });
        assert_eq!(named.absolute, [ffmpeg]);
        assert_eq!(named.unanchored, ["~/x", "bin/run"]);
        assert_eq!(named.relative, ["work/x"]);
        let mut bare: Vec<String> =
            named.bare.iter().map(|(w, p)| format!("{w}={}", p.as_ref().map(|p| p.display().to_string()).unwrap_or_default())).collect();
        bare.sort();
        assert_eq!(bare, ["absent=", "awake=/bin/awake", "pnpm=/bin/pnpm", "python3=/bin/python3"]);
        // Ordinary words are not looked up, even when a program of that name is on PATH.
        let mut asked = asked.into_inner();
        asked.sort();
        assert_eq!(asked, ["absent", "awake", "pnpm", "python3"]);
        assert_eq!(bare_why("ffmpeg", Some(Path::new("/opt/homebrew/bin/ffmpeg"))), "ffmpeg names /opt/homebrew/bin/ffmpeg: write that path instead");
        assert!(bare_why("absent", None).contains("not found on PATH"));
    }

    #[test]
    fn a_change_shows_each_setting_taken_away_and_added_with_its_table() {
        let before = "# top\nname = \"b\"\n[role.writer]\nshell = false\nconnections = []\n\n[role.reader]\nshell = false\n";
        let after = "name = \"b\"\n# a comment\n[role.writer]\nshell = true\n[role.reader]\n  shell = false\nconnections = []\n";
        assert_eq!(
            changes(before, after),
            ["- [role.writer] shell = false", "- [role.writer] connections = []", "+ [role.writer] shell = true", "+ [role.reader] connections = []"]
        );
        assert!(changes(before, before).is_empty());
        assert_eq!(changes("", "[a]\n"), ["+ [a]"]);
        assert!(shown_in_full(MAX_SHOWN).is_ok());
        assert_eq!(shown_in_full(MAX_SHOWN + 1), Err("the change is 41 lines, more than the 40 the person is shown: propose it in smaller parts".into()));
    }
}
