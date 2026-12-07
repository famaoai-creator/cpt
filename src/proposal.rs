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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Proposed,
    Applied,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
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
}

impl Proposal {
    /// The decision it is, in the queue.
    pub fn what_word(&self) -> &'static str {
        match self.what {
            What::Label => "label",
            What::Policy => "policy",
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

fn locked<T>(state: &Path, f: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    crate::platform::create_private_dir(state).map_err(|e| format!("{}: {e}", state.display()))?;
    let l = fs::OpenOptions::new().create(true).truncate(false).write(true).open(state.join(".proposals.lock")).map_err(|e| e.to_string())?;
    l.lock().map_err(|e| format!("cannot lock the proposals: {e}"))?;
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

fn label_file(root: &Path, id: &str) -> Result<std::path::PathBuf, String> {
    let (_, dir) = crate::run::compartments(root)?.into_iter().find(|(c, _)| c.as_str() == id).ok_or(format!("no compartment {id}"))?;
    Ok(dir.join(LABEL_FILE))
}

/// The most lines a proposal may show the person: a larger change is split into proposals,
/// so that nothing is applied that the person did not see.
pub const MAX_SHOWN: usize = 40;

/// Each setting of a TOML text with the table it is in (`[role.writer] shell = false`), so
/// that a line moved or taken from one table is seen even when another table has the same.
fn settings(text: &str) -> Vec<String> {
    let mut table = String::new();
    let mut out = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if l.starts_with('[') {
            table = l.to_owned();
            out.push(l.to_owned());
        } else if table.is_empty() {
            out.push(l.to_owned());
        } else {
            out.push(format!("{table} {l}"));
        }
    }
    out
}

/// The settings a change takes away (`-`) and adds (`+`), each with its table: what the
/// person reads. Comments are not shown.
pub fn changes(before: &str, after: &str) -> Vec<String> {
    let old = settings(before);
    let new = settings(after);
    let mut out: Vec<String> = old.iter().filter(|l| !new.contains(l)).map(|l| format!("- {l}")).collect();
    out.extend(new.iter().filter(|l| !old.contains(l)).map(|l| format!("+ {l}")));
    out
}

fn shown_in_full(lines: usize) -> Result<(), String> {
    if lines > MAX_SHOWN {
        return Err(format!("the change is {lines} lines, more than the {MAX_SHOWN} the person is shown: propose it in smaller parts"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add(state: &Path, what: What, compartment: &str, text: &str, base: String, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    if why.trim().is_empty() {
        return Err("say why: the person reads it before deciding".into());
    }
    locked(state, |s| {
        if let Some(p) = s.items.iter().find(|p| p.state == State::Proposed && p.what == what && p.compartment == compartment && p.text == text) {
            return Ok(p.clone());
        }
        s.next = s.next.max(1);
        let p = Proposal { id: format!("p{}", s.next), what, compartment: compartment.into(), text: text.into(), base_sha256: base, why: why.trim().into(), by: by.into(), created: now, state: State::Proposed, decided_by: None };
        s.next += 1;
        s.items.push(p.clone());
        Ok(p)
    })
}

/// Propose `text` as compartment `id`'s whole new label.
pub fn propose_label(root: &Path, state: &Path, id: &str, text: &str, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    let file = label_file(root, id)?;
    let before = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let l = Label::parse(text).map_err(|e| format!("the proposed label: {e}"))?;
    if l.compartment.as_str() != id {
        return Err(format!("the proposed label says compartment {:?}, not {id:?}", l.compartment.as_str()));
    }
    if text == before {
        return Err("the proposed label is the label as it is: nothing to propose".into());
    }
    shown_in_full(changes(&before, text).len())?;
    add(state, What::Label, id, text, sha(&before), why, by, now)
}

/// The policy with `rules` added at its end, checked as cpt loads it.
fn policy_with(config: &Path, rules: &str) -> Result<(String, String), String> {
    let path = config.join(crate::autonomy::POLICY_FILE);
    let before = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let after = format!("{}\n{}\n", before.trim_end(), rules.trim());
    // Loaded from a private copy of the config folder's policy files: the rule must be one cpt takes.
    let tmp = crate::platform::fresh_private_dir("cpt-proposal").map_err(|e| e.to_string())?;
    for f in fs::read_dir(config).into_iter().flatten().flatten() {
        let n = f.file_name();
        let keep = n.to_str().is_some_and(|n| n.ends_with(".cedar") || n == "controls");
        if keep {
            let _ = if f.path().is_dir() { copy_dir(&f.path(), &tmp.join(&n)) } else { fs::copy(f.path(), tmp.join(&n)).map(|_| ()) };
        }
    }
    fs::write(tmp.join(crate::autonomy::POLICY_FILE), &after).map_err(|e| e.to_string())?;
    let loaded = crate::autonomy::load(&tmp);
    let _ = fs::remove_dir_all(&tmp);
    loaded.map_err(|e| format!("the policy with these rules does not load: {e}"))?;
    Ok((before, after))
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
pub fn propose_policy(config: &Path, state: &Path, shown_under: &CompartmentId, rules: &str, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    if rules.trim().is_empty() {
        return Err("no rules to propose".into());
    }
    shown_in_full(rules.trim().lines().count())?;
    let (before, _) = policy_with(config, rules)?;
    add(state, What::Policy, shown_under.as_str(), rules, sha(&before), why, by, now)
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
    let before = match p.what {
        What::Label => label_file(root, &p.compartment).ok().and_then(|f| fs::read_to_string(f).ok()),
        What::Policy => None,
    };
    let mut lines = match (p.what, &before) {
        (What::Label, Some(b)) => changes(b, &p.text),
        (What::Label, None) => vec!["(the label cannot be read now: the proposal cannot be applied)".into()],
        (What::Policy, _) => p.text.trim().lines().map(|l| format!("+ {l}")).collect(),
    };
    if lines.len() > MAX_SHOWN {
        // Refused when proposed; a label changed since cannot be applied anyway.
        let more = lines.len() - MAX_SHOWN;
        lines.truncate(MAX_SHOWN);
        lines.push(format!("… and {more} more lines (the label changed since: reject it)"));
    }
    let head = match p.what {
        What::Label => match before.as_deref().and_then(|b| crate::label::widens(b, &p.text)) {
            Some(what) => format!("change {}'s label — it WIDENS {what}", p.compartment),
            None => format!("change {}'s label (narrows it)", p.compartment),
        },
        What::Policy => format!("add to your policy ({})", config.join(crate::autonomy::POLICY_FILE).display()),
    };
    format!("{head} — proposed by {}: {}\n{}", p.by, p.why, lines.join("\n"))
}

/// The person's word on proposal `id`: `apply` makes the change in their name, `reject` drops it.
pub fn decide(root: &Path, state: &Path, config: &Path, id: &str, word: &str, by: &str, known: &dyn Fn(&str) -> bool) -> Result<Value, String> {
    if !by.starts_with("person:") {
        return Err(format!("a proposal is the person's to apply or reject, not {by}'s"));
    }
    let p = locked(state, |s| s.items.iter().find(|p| p.id == id).cloned().ok_or(format!("no proposal {id}")))?;
    if p.state != State::Proposed {
        return Err(format!("{id} is already {:?}", p.state).to_lowercase());
    }
    // An answer on a channel is `person:<user>@<channel>`: whoever can write there. A rule of
    // the policy, or a label that widens, is applied only at the terminal or the console.
    if word == "apply" && by.contains('@') {
        let widens = match p.what {
            What::Policy => Some("a rule of the policy".to_owned()),
            What::Label => {
                let before = label_file(root, &p.compartment).and_then(|f| fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display())))?;
                crate::label::widens(&before, &p.text).map(|w| format!("a label that widens {w}"))
            }
        };
        if let Some(what) = widens {
            return Err(format!("{id} is {what}: applied at the terminal or the console (cpt queue answer), not on a channel"));
        }
    }
    let result = match word {
        "reject" => json!({ "proposal": id, "rejected": true }),
        "apply" => match p.what {
            What::Label => {
                let v = crate::label::set(root, &p.compartment, &p.text, Some(&p.base_sha256), known, by)?;
                json!({ "proposal": id, "label": v })
            }
            What::Policy => {
                let (before, after) = policy_with(config, &p.text)?;
                if sha(&before) != p.base_sha256 {
                    return Err(format!("the policy changed since {id} was written: ask for it again"));
                }
                let path = config.join(crate::autonomy::POLICY_FILE);
                let tmp = config.join(".autonomy.toml.cpt-tmp");
                fs::write(&tmp, &after).and_then(|_| fs::rename(&tmp, &path)).map_err(|e| format!("{}: {e}", path.display()))?;
                if root.join(crate::ROOT_FILE).is_file() {
                    crate::audit::append(root, &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "policy-changed", "allowed": true,
                        "before_sha256": sha(&before), "sha256": sha(&after), "proposal": id, "proposed_by": p.by, "by": by }))?;
                }
                json!({ "proposal": id, "policy": path, "sha256": sha(&after) })
            }
        },
        _ => return Err("apply or reject".into()),
    };
    locked(state, |s| {
        if let Some(x) = s.items.iter_mut().find(|x| x.id == id) {
            x.state = if word == "apply" { State::Applied } else { State::Rejected };
            x.decided_by = Some(by.into());
        }
        Ok(())
    })?;
    Ok(result)
}
