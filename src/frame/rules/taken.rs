//! The rules the person took away, or made narrower, since they accepted the frame of a
//! compartment's rules: a proposal that gives one back is asked, though the frame holds it, as
//! for labels ([`crate::frame::taken`]).
//!
//! Kept by frame under cpt's state folder, where no session writes, from the moment the person
//! accepts the frame until they accept another text of it. The policy is also edited by hand:
//! it is held against the rules seen last whenever it is read. What was both added and taken
//! away by hand in between is not seen. Nor are the rules of `autonomy.cedar`.
//!
//! Model: `docs/formal/boundaries/rule_frame_taken.py`.
use super::{compartment_of, inside, rule_id, Mode, Rule};
use crate::autonomy::names_operation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DIR: &str = "rule-frames";
/// The rules of a policy, as JSON, and as many taken away.
const MAX: u64 = 8 << 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Taken {
    /// The sha256 of the frame it is kept for.
    frame: String,
    /// The live rules that act in the compartment, as they were seen last.
    seen: Vec<Rule>,
    items: Vec<Rule>,
}

/// Whether `a` alone decides all that `b` does.
pub(crate) fn holds(a: &Rule, b: &Rule) -> bool {
    inside(std::slice::from_ref(a), std::iter::once(b)).is_ok()
}

/// Whether it is plain that no request is for both.
fn apart(a: &Rule, b: &Rule) -> bool {
    let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
    let exact = |l: &[String]| l.iter().all(|x| !x.contains('*'));
    let lists = |a: &[String], b: &[String]| !a.is_empty() && !b.is_empty() && exact(a) && exact(b) && !a.iter().any(|x| b.contains(x));
    // One takes only operations that are taken by name, and the other names none.
    let named = |a: &Rule, b: &Rule| a.what.is_empty() && !b.what.is_empty() && b.what.iter().all(|w| !names_operation(&b.decision, None, w));
    let spends = match (&a.spend, &b.spend) {
        (Some(a), Some(b)) => a.currency != b.currency || lists(&a.payees, &b.payees),
        (None, None) => false,
        _ => true,
    };
    a.decision != b.decision
        || differ(&a.recipe, &b.recipe)
        || lists(&a.to, &b.to)
        || lists(&a.tools, &b.tools)
        || lists(&a.what, &b.what)
        || named(a, b)
        || named(b, a)
        || spends
        || a.adhoc_minutes.is_some() != b.adhoc_minutes.is_some()
}

/// Whether some request may be for both.
pub(crate) fn overlap(a: &Rule, b: &Rule) -> bool {
    !apart(a, b)
}

impl Taken {
    fn from(frame: &str, now: Vec<Rule>) -> Taken {
        Taken { frame: frame.into(), seen: now, items: Vec::new() }
    }

    /// The live rules are `now`. What no one of them decides alone any more was taken away;
    /// what one does again was given back.
    fn see(&mut self, now: Vec<Rule>) {
        let gone = |r: &Rule| !now.iter().any(|n| holds(n, r));
        self.items.retain(gone);
        for r in std::mem::take(&mut self.seen) {
            if gone(&r) && !self.items.contains(&r) {
                self.items.push(r);
            }
        }
        self.seen = now;
    }

    /// The first of what was taken away that `proposed` would give back some of.
    fn back(&self, proposed: &[Rule]) -> Option<&Rule> {
        self.items.iter().find(|t| proposed.iter().any(|p| p.mode == Mode::Live && !apart(t, p)))
    }
}

/// The live rules of `written` that act in compartment `id`.
pub(super) fn live<'a>(written: &'a [Rule], id: &'a str) -> impl Iterator<Item = &'a Rule> {
    written.iter().filter(move |r| r.mode == Mode::Live && (r.compartment == id || r.compartment == "*"))
}

fn file(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

fn read(path: &Path) -> Result<Option<Taken>, String> {
    match cpt_client::files::read_file_at_most(path, MAX) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write(path: &Path, t: &Taken) -> Result<(), String> {
    crate::channel::write_json(path, &serde_json::to_value(t).map_err(|e| format!("what was taken away of the rules: {e}"))?)
}

/// What of the rules taken away since the frame `sha256` was accepted `proposed` gives back, in
/// words; `written`: the rules of the policy as they are.
pub(super) fn back(state: &Path, id: &str, sha256: &str, written: &[Rule], proposed: &[Rule]) -> Result<Option<String>, String> {
    let Some(mut t) = read(&file(state, id))?.filter(|t| t.frame == sha256) else {
        return Err("cpt does not know which rules you took away since: accept it again (cpt ext accept)".into());
    };
    t.see(live(written, id).cloned().collect());
    Ok(t.back(proposed).map(|r| format!("{} of {}", rule_id(r), r.decision)))
}

/// The person accepted the operator's files `files` (path and sha256): each frame of rules
/// among them that is another than the one kept starts from the policy as it is. They are
/// accepted by then: one whose record cannot be written is said, and is not used ([`back`]).
pub fn accepted(config: &Path, state: &Path, files: &BTreeMap<String, String>) {
    if let Err(e) = start(config, state, files) {
        crate::diag::note("frame", format!("the frame of rules is accepted and not used yet: {e}"));
    }
}

fn start(config: &Path, state: &Path, files: &BTreeMap<String, String>) -> Result<(), String> {
    for (id, sha256) in files.iter().filter_map(|(f, h)| compartment_of(f).map(|id| (id, h))) {
        let path = file(state, id);
        let written = crate::proposal::rules_of(&crate::proposal::policy_text(config)?)?;
        let now: Vec<Rule> = live(&written, id).cloned().collect();
        let t = match read(&path) {
            // The same frame: what was taken away stays so.
            Ok(Some(mut t)) if t.frame == *sha256 => {
                t.see(now);
                t
            }
            _ => Taken::from(sha256, now),
        };
        write(&path, &t)?;
    }
    Ok(())
}

/// The policy is `text`, which cpt is about to write over: what it has by hand since is seen
/// first, and nothing is written where that cannot be kept. Under the proposals' lock, as every
/// such write.
pub fn writing(state: &Path, text: &str) -> Result<(), String> {
    let written = crate::proposal::rules_of(text)?;
    let Ok(dir) = std::fs::read_dir(state.join(DIR)) else { return Ok(()) };
    for path in dir.flatten().map(|e| e.path()) {
        let Some(id) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")) else { continue };
        // One that cannot be read stays as it is, and its frame is not used.
        let Ok(Some(mut t)) = read(&path) else { continue };
        t.see(live(&written, id).cloned().collect());
        write(&path, &t)?;
    }
    Ok(())
}

/// cpt wrote the policy: it is `text` now. What cannot be kept is said and stops nothing: what
/// was there before is kept ([`writing`]), to hold the next text against.
pub fn wrote(state: &Path, text: &str) {
    if let Err(e) = writing(state, text) {
        crate::diag::note("frame", format!("which rules were taken away is not recorded yet: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(rest: &str) -> Rule {
        toml::from_str(&format!("decision = \"act\"\ncompartment = \"a\"\nmode = \"live\"\n{rest}")).unwrap()
    }

    #[test]
    fn what_was_taken_away_stays_so_until_a_rule_decides_it_again() {
        let (ten, five) = (rule("daily = 10"), rule("daily = 5"));
        let mut t = Taken::from("f", vec![ten.clone()]);
        assert!(t.back(std::slice::from_ref(&ten)).is_none());
        // Made narrower: any more of it is giving back.
        t.see(vec![five.clone()]);
        assert_eq!(t.back(&[rule("daily = 1")]), Some(&ten));
        t.see(vec![]);
        assert_eq!(t.items.len(), 2);
        // A wider one of the person's gives both back.
        t.see(vec![rule("daily = 20")]);
        assert!(t.items.is_empty());
        // Said again in other words, nothing is taken away.
        t.see(vec![Rule { why: Some("x".into()), ..rule("daily = 20") }]);
        assert!(t.items.is_empty());
    }

    #[test]
    fn a_rule_for_something_else_gives_nothing_back() {
        let mut t = Taken::from("f", vec![rule("tools = [\"post\"]")]);
        t.see(vec![]);
        for (p, back) in [
            ("tools = [\"post\"]", true),
            ("tools = [\"p*\"]", true),
            ("", true),
            ("tools = [\"read\"]", false),
            ("what = [\"made\"]", false),
            ("spend = { currency = \"JPY\", each = 1, month = 1, payees = [\"x\"] }", false),
        ] {
            assert_eq!(t.back(&[rule(p)]).is_some(), back, "{p}");
        }
        assert!(t.back(&[Rule { mode: Mode::Shadow, ..rule("") }]).is_none());
    }
}
