//! The frame of a compartment: the most its label may become without asking the person.
//!
//! `<config>/controls/frames/<compartment>.toml` is written as a label of that compartment.
//! It is the person's: like every file under `controls/` no rule accepts a change to it
//! ([`crate::ext::PERSONS_TO_ACCEPT`]), and one that is not accepted as it is counts for
//! nothing. Proposing one is anybody's ([`crate::proposal::propose_frame`]).
//!
//! [`judge`] is the one place where a change is held against it. It compares the whole label
//! the change would leave, not the change, so small changes do not add up past the frame.
//! What the person took away since they set the frame is asked too, though the frame holds it
//! ([`taken`]).
//!
//! What may come to be decided by rules has a frame of its own ([`rules`]).
//!
//! What a rule may be asked of a change is decided here too ([`asked`]).
//!
//! Nothing is applied on its verdict alone: it is a mark the person reads beside a proposal. Whatever
//! comes to apply changes inside the frame has to be a decision of the person's of its own.
//!
//! Models: `docs/formal/boundaries/settings_frame.py`, `frame_taken_away.py`.
pub mod lent;
pub mod rules;
pub mod taken;

use crate::label::{widens, Label};
use serde::Serialize;
use std::path::Path;

/// Where the frames are, in cpt's config folder.
pub const DIR: &str = "controls/frames";

/// The file of compartment `id`'s frame, relative to the config folder.
pub fn relative(id: &str) -> String {
    format!("{DIR}/{id}.toml")
}

/// Whether `file` is where a frame is written, and of which compartment.
pub fn compartment_of(file: &str) -> Option<&str> {
    named_in(DIR, file)
}

fn named_in<'a>(dir: &str, file: &'a str) -> Option<&'a str> {
    file.strip_prefix(dir)?.strip_prefix('/')?.strip_suffix(".toml").filter(|n| !n.contains('/'))
}

/// `file` as a frame, of a label or of rules: what it has to be, for `text`. `None`: no frame.
pub fn check_file(file: &str, text: &str) -> Option<Result<(), String>> {
    compartment_of(file).map(|id| check(id, text)).or_else(|| rules::compartment_of(file).map(|id| rules::check(id, text)))
}

/// Whether `file` is where a frame is written, of a label or of rules.
pub fn is_frame(file: &str) -> bool {
    compartment_of(file).or_else(|| rules::compartment_of(file)).is_some()
}

/// `text` is a frame of compartment `id`: a label of it that cpt reads.
pub fn check(id: &str, text: &str) -> Result<(), String> {
    let l = Label::parse(text).map_err(|e| format!("a frame is written as a label: {e}"))?;
    if l.compartment.as_str() != id {
        return Err(format!("the frame says compartment {:?}, and its file is {id:?}'s", l.compartment.as_str()));
    }
    Ok(())
}

/// The frame's text as it is written now (`None`: there is none), accepted or not.
pub fn written(config: &Path, id: &str) -> Result<Option<String>, crate::CptError> {
    Ok(crate::ext::config_get(config, &relative(id))?["text"].as_str().map(str::to_owned))
}

/// A frame as it may be used.
pub enum Frame {
    None,
    /// Accepted by the person as it is.
    Set {
        text: String,
        taken: taken::Taken,
    },
    /// There is one, and it says nothing (why): not accepted as it is, or not readable.
    Unusable(String),
}

/// What `read` makes of the person's file `file` (a frame), only as they accepted it. `None`:
/// there is none. One that is there and may not be used is the error, never none: a program may
/// write the file, and would lift the frame by doing so.
fn accepted<T>(config: &Path, state: &Path, file: &str, read: impl FnOnce(&str) -> Result<T, String>) -> Result<Option<T>, String> {
    let Some(text) = crate::ext::config_get(config, file).map_err(|e| e.message)?["text"].as_str().map(str::to_owned) else {
        // Taken away without the person: the frame they set is not lifted by that.
        if crate::ext::knows_file(state, file) {
            return Err("the file you accepted is gone (cpt ext accept, or set it again)".into());
        }
        return Ok(None);
    };
    crate::ext::require_accepted_file(state, file, &crate::audit::sha256_hex(text.as_bytes()))
        .map_err(|_| "you have not accepted it as it is now (cpt ext accept)".to_owned())?;
    read(&text).map(Some)
}

/// Compartment `id`'s frame. What cannot be read or was not accepted is not a frame.
pub fn of(root: &Path, config: &Path, state: &Path, id: &str) -> Frame {
    match accepted(config, state, &relative(id), |text| check(id, text).and_then(|()| Ok((text.to_owned(), taken::of(root, id)?)))) {
        Ok(None) => Frame::None,
        Ok(Some((text, Some(taken)))) => Frame::Set { text, taken },
        Ok(Some((_, None))) => Frame::Unusable("cpt does not know what you took away since: set it with cpt label frame propose".into()),
        Err(why) => Frame::Unusable(why),
    }
}

/// `cpt label frame show`: compartment `id`'s frame, whether it counts, and what it holds
/// beyond the label as it is (the lines the person decided by).
pub fn show(root: &Path, config: &Path, state: &Path, id: &str) -> Result<serde_json::Value, crate::CptError> {
    let label = crate::label::text_of(root, id)?;
    let (set, error, text, asked) = match of(root, config, state, id) {
        Frame::None => (false, None, None, Vec::new()),
        Frame::Set { text, mut taken } => {
            taken.see(&label);
            let asked = taken.back(&label, &text);
            (true, None, Some(text), asked)
        }
        Frame::Unusable(why) => (false, Some(why), None, Vec::new()),
    };
    // What of the label as it is the frame does not hold: the person widened it since.
    let past = text.as_deref().and_then(|t| widens(t, &label));
    let beyond = text.as_deref().map(|t| crate::proposal::changes(&label, t)).unwrap_or_default();
    Ok(serde_json::json!({ "compartment": id, "file": relative(id), "set": set, "error": error, "text": text, "beyond": beyond, "past": past,
        "asked": asked.iter().map(ToString::to_string).collect::<Vec<_>>() }))
}

/// How a changed label stands against the frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", content = "why", rename_all = "lowercase")]
pub enum Verdict {
    /// It widens nothing, and leaves a label that was inside the frame inside it.
    Narrows,
    /// It widens the label, and the whole of it stays inside the frame.
    Inside,
    /// What of the whole label the frame does not hold.
    Over(String),
    /// It stays inside the frame, and gives back what the person took away (what).
    Taken(String),
    /// It widens the label, and no frame is set.
    None,
    /// There is a frame and it cannot be used (why): nothing is said of the change, also of one
    /// that narrows. A program may write the file, and would lift the frame by doing so.
    Unusable(String),
}

/// Hold `after`, the whole label a change would leave in place of `before`, against `frame`.
pub fn judge(frame: &Frame, before: &str, after: &str) -> Verdict {
    let narrows = widens(before, after).is_none();
    let (frame, taken) = match frame {
        Frame::None if narrows => return Verdict::Narrows,
        Frame::None => return Verdict::None,
        Frame::Unusable(why) => return Verdict::Unusable(why.clone()),
        Frame::Set { text, taken } => (text, taken),
    };
    // Nothing to compare with: the repair of a broken label is the person's.
    if Label::parse(before).is_err() {
        return Verdict::Over("a label that does not parse now (its repair)".into());
    }
    match widens(frame, after) {
        None if narrows => Verdict::Narrows,
        None => {
            // Also what was taken away by hand since cpt last wrote the label.
            let mut taken = taken.clone();
            taken.see(before);
            match taken.back(before, after) {
                back if back.is_empty() => Verdict::Inside,
                back => Verdict::Taken(taken::said(&back)),
            }
        }
        // The person's own label may be past the frame: a narrowing of it need not reach the
        // frame at once. One that was inside stays inside, also by steps that each only
        // narrow (a role taken away and added again with fewer limits).
        Some(_) if narrows && widens(frame, before).is_some() => Verdict::Narrows,
        Some(what) => Verdict::Over(what),
    }
}

/// What a rule is asked of this change ([`crate::autonomy::FRAME_NARROW`], `FRAME_WIDEN`), if a
/// rule may be asked at all. Only where the person set a frame, and the label comes out inside
/// it.
///
/// A rule's widening only adds entries to a list (`allow`, `devices`): it is given for a time, and
/// taking the entries out again leaves the label as it was ([`lent`]).
///
/// A rule's narrowing has to be one that can be taken back: what ends the compartment, or hands
/// over or backs up its data, is the person's, also where it only narrows (an earlier last day
/// may close it, a backup place taken away keeps its last day from being made good). So is a
/// role added, though one that only reads counts as narrowing: it may be one the person took
/// away. Without those, steps that each narrow never add up to more than the first label.
pub fn asked(frame: &Frame, before: &str, after: &str) -> Option<&'static str> {
    let Frame::Set { text, .. } = frame else { return None };
    match judge(frame, before, after) {
        Verdict::Inside => lent::entries(before, after).map(|_| crate::autonomy::FRAME_WIDEN),
        Verdict::Narrows if widens(text, after).is_none() => {
            let (b, a) = (Label::parse(before).ok()?, Label::parse(after).ok()?);
            let ends = b.until != a.until || b.warn != a.warn || b.grace != a.grace || b.end != a.end;
            let copies = b.backup != a.backup || b.handover != a.handover;
            let adds = a.role.keys().any(|r| !b.role.contains_key(r));
            (!ends && !copies && !adds && !crate::proposal::changes(before, after).is_empty()).then_some(crate::autonomy::FRAME_NARROW)
        }
        _ => None,
    }
}

/// What a proposal's reader sees of `v` after the change itself ("" where no frame is set:
/// every widening is the person's then, as the change already says).
pub fn mark(v: &Verdict) -> String {
    match v {
        Verdict::Narrows | Verdict::None => String::new(),
        Verdict::Inside => ", INSIDE the frame you set".into(),
        Verdict::Over(what) => format!(", OVER the frame you set ({what})"),
        Verdict::Taken(what) => format!(", inside the frame you set but it GIVES BACK what you took away ({what})"),
        Verdict::Unusable(why) => format!(", and its frame is not used: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(body: &str) -> Frame {
        Frame::Set { text: label(body), taken: taken::Taken::from(&label("")) }
    }

    fn label(body: &str) -> String {
        format!("compartment = \"a\"\n{body}")
    }

    #[test]
    fn the_whole_label_is_held_against_the_frame_not_the_change() {
        let frame = set("allow = [\"claude\", \"codex\"]\n[talk]\nmessages = 5\n");
        let talk = |n: u32| label(&format!("allow = [\"claude\"]\n[talk]\nmessages = {n}\n"));
        assert_eq!(judge(&frame, &talk(4), &talk(5)), Verdict::Inside);
        // One more, as small a step as the last.
        assert_eq!(judge(&frame, &talk(5), &talk(6)), Verdict::Over("talk".into()));
        assert_eq!(judge(&frame, &label("allow = []\n"), &label("allow = [\"codex\"]\n")), Verdict::Inside);
        assert_eq!(judge(&frame, &label("allow = []\n"), &label("allow = [\"web\"]\n")), Verdict::Over("allow".into()));
        assert_eq!(judge(&frame, &label("allow = [\"codex\"]\n"), &label("allow = []\n")), Verdict::Narrows);
    }

    #[test]
    fn without_a_frame_that_can_be_used_nothing_that_widens_is_inside() {
        let (less, more) = (label("allow = []\n"), label("allow = [\"claude\"]\n"));
        assert_eq!(judge(&Frame::None, &less, &more), Verdict::None);
        assert_eq!(judge(&Frame::None, &more, &less), Verdict::Narrows);
        for (a, b) in [(&less, &more), (&more, &less)] {
            assert_eq!(judge(&Frame::Unusable("x".into()), a, b), Verdict::Unusable("x".into()));
        }
        assert!(matches!(judge(&set("allow = [\"claude\"]\n"), "allow = [", &less), Verdict::Over(_)));
        assert!(matches!(judge(&set("allow = [\"claude\"]\n"), &less, "allow = ["), Verdict::Over(_)));
    }

    #[test]
    fn a_label_past_the_frame_may_be_narrowed_towards_it_and_not_widened() {
        let frame = set("allow = [\"claude\"]\n");
        let all = label("allow = [\"claude\", \"codex\", \"web\"]\n");
        let two = label("allow = [\"claude\", \"codex\"]\n");
        assert_eq!(judge(&frame, &all, &two), Verdict::Narrows);
        assert_eq!(judge(&frame, &two, &all), Verdict::Over("allow".into()));
    }

    #[test]
    fn a_rule_is_asked_only_of_a_narrowing_that_can_be_taken_back() {
        use crate::autonomy::{FRAME_NARROW, FRAME_WIDEN};
        const ROLE: &str = "[role.w]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n";
        let end = "until = \"2027-03-31\"\n";
        let text = format!("{end}allow = [\"claude\", \"codex\"]\n{ROLE}[talk]\nmessages = 5\n");
        let frame = set(&text);
        let asked = |before: &str, after: &str| asked(&frame, &label(before), &label(after));
        let two = format!("{end}allow = [\"claude\", \"codex\"]\n");
        let one = format!("{end}allow = [\"claude\"]\n");
        assert_eq!(asked(&two, &one), Some(FRAME_NARROW));
        assert_eq!(asked(&one, &two), Some(FRAME_WIDEN));
        assert_eq!(asked(&format!("{one}{ROLE}"), &one), Some(FRAME_NARROW));
        // A role that only reads, added; the same label in other words; an end given or moved up.
        assert_eq!(judge(&frame, &label(&one), &label(&format!("{one}{ROLE}"))), Verdict::Narrows);
        assert_eq!(asked(&one, &format!("{one}{ROLE}")), None);
        assert_eq!(asked(&one, &format!("# x\n{one}")), None);
        for sooner in ["until = \"2027-01-02\"\n", "until = \"2027-03-31\"\nend = \"close\"\n", "until = \"2027-03-31\"\nwarn = \"1d\"\n"] {
            let after = format!("{sooner}allow = [\"claude\"]\n");
            assert_eq!(judge(&frame, &label(&two), &label(&after)), Verdict::Narrows, "{sooner}");
            assert_eq!(asked(&two, &after), None, "{sooner}");
        }
        // Past the frame still, no frame, or none that can be used.
        let past = |more: &str| format!("{end}allow = [\"claude\", \"web\"{more}]\n");
        assert_eq!(asked(&past(", \"codex\""), &past("")), None);
        for none in [Frame::None, Frame::Unusable("x".into())] {
            assert_eq!(super::asked(&none, &label(&two), &label(&one)), None);
        }
    }

    #[test]
    fn what_the_person_took_away_is_asked_though_the_frame_holds_it() {
        let at = |allow: &str, rest: &str| label(&format!("allow = [{allow}]\n{rest}"));
        let talk = |n: u32| at("\"claude\"", &format!("[talk]\nmessages = {n}\n"));
        let mut t = taken::Taken::from(&at("\"claude\"", ""));
        let judged = |t: &taken::Taken, before: &str, after: &str| {
            let text = at("\"claude\", \"codex\", \"web\"", "[talk]\nmessages = 9\n[role.w]\nconnections = []\nshell = false\n");
            judge(&Frame::Set { text, taken: t.clone() }, before, after)
        };
        let (both, one) = (at("\"claude\", \"codex\"", ""), at("\"claude\"", ""));
        assert_eq!(judged(&t, &one, &both), Verdict::Inside);
        t.see(&both);
        // By hand: nothing was kept when it was taken away.
        assert_eq!(judged(&t, &one, &both), Verdict::Taken("allow \"codex\"".into()));
        t.see(&one);
        assert_eq!(judged(&t, &one, &both), Verdict::Taken("allow \"codex\"".into()));
        // The other entry was never there to be taken; and the rest of a change does not hide it.
        assert_eq!(judged(&t, &one, &at("\"claude\", \"web\"", "")), Verdict::Inside);
        assert_eq!(judged(&t, &one, &at("\"claude\", \"web\", \"codex\"", "")), Verdict::Taken("allow \"codex\"".into()));
        // A number lowered is asked at any step back up, and narrowing it never.
        t.see(&talk(5));
        t.see(&talk(3));
        assert_eq!(judged(&t, &talk(3), &talk(4)), Verdict::Taken("talk".into()));
        assert_eq!(judged(&t, &talk(3), &talk(2)), Verdict::Narrows);
        // A label that does not parse in between says nothing, and hides nothing.
        let role = at("\"claude\"", "[role.w]\nconnections = []\nshell = false\n");
        t.see(&role);
        t.see("allow = [");
        t.see(&one);
        assert_eq!(judged(&t, &one, &role), Verdict::Taken("role.w".into()));
    }

    /// Every order of changes the verdict would let through, over labels that differ in lists,
    /// numbers, limits that may be absent, and a role that comes and goes.
    #[test]
    fn no_order_of_changes_leaves_the_frame() {
        let role = |llms: &str| format!("[role.r]\n{llms}connections = []\nwrite = []\nshell = false\ndevices = []\n");
        let mut labels = Vec::new();
        for allow in ["", "\"claude\"", "\"claude\", \"codex\"", "\"claude\", \"codex\", \"web\""] {
            for talk in ["", "[talk]\nmessages = 2\n", "[talk]\nmessages = 3\n", "[talk]\nmessages = 4\n"] {
                for r in [String::new(), role("llms = [\"claude\"]\n"), role(""), role("").replace("write = []", "write = [\"work\"]")] {
                    labels.push(label(&format!("allow = [{allow}]\n{talk}{r}")));
                }
            }
        }
        let limited = role("llms = [\"claude\"]\n");
        // The gap this closes: each of these two steps only narrows, and together they lift a
        // role's limit.
        let (with, without, lifted) =
            (label(&format!("allow = [\"claude\"]\n{limited}")), label("allow = [\"claude\"]\n"), label(&format!("allow = [\"claude\"]\n{}", role(""))));
        assert!(widens(&with, &without).is_none() && widens(&without, &lifted).is_none() && widens(&with, &lifted).is_some());

        for bound in [label(&format!("allow = [\"claude\", \"codex\"]\n[talk]\nmessages = 3\n{limited}")), labels[0].clone(), labels[20].clone()] {
            let frame = Frame::Set { text: bound.clone(), taken: taken::Taken::default() };
            let taken = |a: &str, b: &str| matches!(judge(&frame, a, b), Verdict::Narrows | Verdict::Inside);
            let mut inside = 0;
            for before in labels.iter().filter(|l| widens(&bound, l).is_none()) {
                for after in &labels {
                    if taken(before, after) {
                        inside += 1;
                        assert_eq!(widens(&bound, after), None, "{before}\n->\n{after}");
                    }
                }
            }
            assert!(inside > 0);
            // From a label of the person's past the frame: what is taken narrows it or is inside.
            for before in &labels {
                for after in labels.iter().filter(|b| taken(before, b)) {
                    assert!(widens(before, after).is_none() || widens(&bound, after).is_none(), "{before}\n->\n{after}");
                }
            }
        }
    }
}
