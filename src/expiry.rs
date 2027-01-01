//! A compartment's last day (`until` in its label), the read-only grace after it (`grace`),
//! how early the person hears of it (`warn`), and what follows (`end`).
//!
//! ```toml
//! until = "2027-03-31"   # its last day (UTC, the day included), as an agreement's until
//! warn = "14d"           # how many days before, the person and its sessions are told (default 14d)
//! grace = "3d"           # read-only days after until (default none)
//! end = "close"          # once the grace is over: stop (default) | close
//! ```
//!
//! Whether a compartment has ended is not stored: it follows from its label and today
//! ([`crate::clock::today`], never earlier than the audit log's last day), each time it is
//! used. A compartment past its `until` is in its grace (its own sessions read it, nothing
//! more) and, past its grace, used by nobody, as one that is not active.

use crate::label::{Label, Status};
use serde::{Deserialize, Serialize};

/// What follows the end of a compartment's grace (see [`crate::autonomy`]'s tick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum End {
    /// Nothing: the compartment stays unused, and the person is asked to close or extend it.
    #[default]
    Stop,
    /// `cpt close`, when a `close` rule decides it (else the person is asked, as for `stop`).
    Close,
    /// A bundle to its `[handover.*]` place first (`cpt handover pack`, by a `handover`
    /// rule), then `close` once it is handed over (see [`crate::handover::handed_over`]).
    Handover,
}

impl End {
    /// `stop` < `close` < `handover`: a later one holds the compartment tighter, so a rule may move it on,
    /// and only the person moves it back.
    pub fn rank(self) -> u8 {
        self as u8
    }
}

/// Where a compartment is on a given day, and what each place allows: decided in
/// `cpt-core`, from the phase this module works out of the label and the day.
pub use cpt_core::expiry::{Phase, Use, GRACE_TOOLS};

/// Writes a [`Phase`] out by its name (`open`, `grace`, ...), for a `serialize_with`.
pub fn serialize_phase<S: serde::Serializer>(p: &Phase, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(p.as_str())
}

/// The default `warn`: two weeks.
pub const WARN_DAYS: i64 = 14;

/// Whole days of a `"3d"`: at least a day, and whole days only.
pub fn days(what: &str, v: &str) -> Result<i64, String> {
    let secs = crate::intake::duration(v).map_err(|e| format!("{what}: {e}"))?;
    if secs < 86_400 || secs % 86_400 != 0 {
        return Err(format!("{what}: whole days, at least one (3d)"));
    }
    Ok(secs / 86_400)
}

/// The checks of `until`, `warn` and `grace` (called by `Label::parse`).
pub fn check(l: &Label) -> Result<(), String> {
    if let Some(u) = &l.until {
        if !crate::clock::is_date(u) || crate::clock::parse(u).is_none() {
            return Err(format!("until {u:?}: a date, YYYY-MM-DD"));
        }
    }
    if let Some(w) = &l.warn {
        days("warn", w)?;
    }
    if let Some(g) = &l.grace {
        days("grace", g)?;
        if l.until.is_none() {
            return Err("grace follows until: give the compartment an until too".into());
        }
    }
    if l.end != End::Stop && l.until.is_none() {
        return Err("end follows until: give the compartment an until too".into());
    }
    if l.end == End::Handover && !l.handover.values().any(|d| d.include.contains(&crate::handover::Part::Out)) {
        return Err("end = \"handover\" needs a place that takes out/: a person writes [handover.<name>] in the label".into());
    }
    Ok(())
}

/// Days of grace a label gives (0 without one).
pub fn grace_days(l: &Label) -> i64 {
    l.grace.as_deref().and_then(|g| days("grace", g).ok()).unwrap_or(0)
}

/// Days of warning a label gives.
pub fn warn_days(l: &Label) -> i64 {
    l.warn.as_deref().and_then(|w| days("warn", w).ok()).unwrap_or(WARN_DAYS)
}

/// `YYYY-MM-DD` `n` days after (or before, negative) `date`.
pub fn add_days(date: &str, n: i64) -> Option<String> {
    crate::clock::parse(date).map(|t| crate::clock::date(t + n * 86_400))
}

/// The last day of its grace (its `until` without one).
pub fn grace_end(l: &Label) -> Option<String> {
    let u = l.until.as_deref()?;
    add_days(u, grace_days(l))
}

/// The day from which the person is warned.
pub fn warn_from(l: &Label) -> Option<String> {
    add_days(l.until.as_deref()?, -warn_days(l))
}

/// Where `l` is on `today` (`YYYY-MM-DD`).
pub fn phase(l: &Label, today: &str) -> Phase {
    match l.status {
        // A restore putting the files back: no session uses it, as while closing.
        Status::Closing | Status::Restoring => return Phase::Closing,
        Status::Closed => return Phase::Closed,
        Status::Active => {}
    }
    if cpt_core::expiry::within(l.until.as_deref(), today) {
        return Phase::Open;
    }
    match grace_end(l) {
        Some(g) if cpt_core::expiry::within(Some(&g), today) => Phase::Grace,
        _ => Phase::Ended,
    }
}

/// Why a compartment that is not open is not used, in the words a session or person reads.
pub fn why(l: &Label, p: Phase) -> String {
    let c = &l.compartment;
    let until = l.until.as_deref().unwrap_or("?");
    match p {
        Phase::Open => format!("compartment '{c}' is open"),
        Phase::Grace => format!(
            "compartment '{c}' ended on {until}; until {} its own sessions only read it (its grace). Tell the person \
             if it should go on: only the person, or a label rule with what = [\"widen\"], extends its until",
            grace_end(l).unwrap_or_default()
        ),
        Phase::Ended => {
            format!("compartment '{c}' ended on {until}; no session uses it. Only the person, or a label rule with what = [\"widen\"], extends its until")
        }
        Phase::Closing | Phase::Closed => format!("compartment '{c}' is {}; no session uses it", l.status),
    }
}

/// The label of compartment `c` of the tree `root`, and where it is today.
pub fn of(root: &std::path::Path, c: &crate::label::CompartmentId) -> Result<(Label, Phase), String> {
    let l = crate::life::read_label(&crate::life::folder_of(root, c).map_err(|e| e.to_string())?)?;
    let p = l.phase(&crate::clock::today(root)?);
    Ok((l, p))
}

/// What a session is told at its start of its compartment's end: within `warn` of its
/// `until`, or in its grace. `None`: nothing to tell.
pub fn notice(l: &Label, today: &str) -> Option<String> {
    let until = l.until.as_deref()?;
    match phase(l, today) {
        Phase::Open if warn_from(l).is_some_and(|w| today >= w.as_str()) => Some(format!(
            "This compartment ends on {until}{}. Deliver what you are working on before then; only the person extends its until.",
            match grace_days(l) {
                0 => String::new(),
                n => format!(" (then {n} days in which its sessions only read)"),
            }
        )),
        Phase::Grace => Some(why(l, Phase::Grace)),
        _ => None,
    }
}

/// What a tick did for one compartment.
pub type Event = serde_json::Value;

/// Marks that a compartment's step was taken once (`grace`, `expired`), whoever ticks: the
/// first to create the mark takes it. Kept under the state folder, per compartment and until.
fn once(state: &std::path::Path, c: &crate::label::CompartmentId, until: &str, step: &str) -> Result<bool, String> {
    let dir = state.join("expiry");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mark = dir.join(format!("{c}@{until}.{step}"));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&mark) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(format!("{}: {e}", mark.display())),
    }
}

fn unmark(state: &std::path::Path, c: &crate::label::CompartmentId, until: &str, step: &str) {
    let _ = std::fs::remove_file(state.join("expiry").join(format!("{c}@{until}.{step}")));
}

/// Tell the person once (a note in their queue), by subject.
fn inform(
    root: &std::path::Path,
    state: &std::path::Path,
    c: &crate::label::CompartmentId,
    subject: &str,
    title: &str,
    now: i64,
) -> Result<Option<String>, String> {
    if crate::queue::asked(root, state, subject)? {
        return Ok(None);
    }
    crate::queue::put_referenced(Some(root), state, c, crate::queue::Kind::Inform, title, &[], "cpt", false, false, now, Some(subject), true)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// What `cpt autonomy tick` does with the compartments' ends, on `today`:
///
/// * within `warn` of its `until`, the person is told once;
/// * in its grace, the log says so once (`compartment-grace`);
/// * past its grace, the log says so once (`compartment-expired`), and its `end` follows:
///   `stop` tells the person to close or extend it; `close` asks `close` (a rule: see
///   `cpt autonomy tick`), which answers with what it did or why it did not, and the
///   person is told when no rule closes it; `handover` asks `close` as well, which hands
///   it over first (see `cpt autonomy tick`).
pub fn tick(
    root: &std::path::Path,
    state: &std::path::Path,
    today: &str,
    now: i64,
    close: &dyn Fn(&crate::label::CompartmentId, &Label) -> Result<serde_json::Value, String>,
) -> Result<Vec<Event>, String> {
    let scan = crate::run::CompartmentScan::scan(root)?;
    tick_in(root, state, today, now, close, &scan)
}

/// [`tick`], using the compartment folders of a walk the caller already made. Every label
/// is read again here; the walk only avoids finding the same folders repeatedly.
pub fn tick_in(
    root: &std::path::Path,
    state: &std::path::Path,
    today: &str,
    now: i64,
    close: &dyn Fn(&crate::label::CompartmentId, &Label) -> Result<serde_json::Value, String>,
    scan: &crate::run::CompartmentScan,
) -> Result<Vec<Event>, String> {
    let mut out = Vec::new();
    for (id, dir) in scan.dirs() {
        let text = match crate::label::read_text(dir) {
            Ok(t) => t,
            // A label too long to read could hide an end that has passed: the person is told.
            Err(e) if crate::label::too_large(&e) => {
                let title = format!("'{id}''s end is not followed: {e}");
                if let Some(q) = inform(root, state, id, &format!("expiry:unread:{id}"), &title, now)? {
                    out.push(serde_json::json!({ "compartment": id, "not_read": e.to_string(), "question": q }));
                }
                continue;
            }
            Err(_) => continue,
        };
        let Ok(l) = Label::parse(&text) else { continue };
        // `dir` was a compartment when the walk found it. Before an expiry acts there,
        // establish that it still resolves to this compartment and that the label did not
        // change between the two reads.
        let Ok(current) = crate::intake::compartment_here(root, dir, id) else { continue };
        if current.label != l {
            continue;
        }
        let Some(until) = l.until.clone() else { continue };
        let label_sha = crate::audit::sha256_hex(text.as_bytes());
        match phase(&l, today) {
            Phase::Open => {
                if warn_from(&l).is_some_and(|w| today >= w.as_str()) {
                    let title = format!(
                        "'{id}' ends on {until}{}: then nothing uses it. Extend its until (cpt label set) if it should go on",
                        match grace_days(&l) {
                            0 => String::new(),
                            n => format!(", then its sessions only read for {n} days"),
                        }
                    );
                    if let Some(q) = inform(root, state, id, &format!("expiry:warn:{id}:{until}"), &title, now)? {
                        out.push(serde_json::json!({ "compartment": id, "until": until, "told": "ends soon", "question": q }));
                    }
                }
            }
            Phase::Grace => {
                if once(state, id, &until, "grace")? {
                    let ev = serde_json::json!({ "tool": "cpt autonomy tick", "access": "life", "allowed": true, "event": "compartment-grace",
                        "compartment": id, "until": until, "grace_end": grace_end(&l), "label_sha256": label_sha });
                    if let Err(e) = crate::audit::append(root, &ev) {
                        unmark(state, id, &until, "grace");
                        return Err(e.into());
                    }
                    out.push(serde_json::json!({ "compartment": id, "until": until, "phase": "grace" }));
                }
            }
            Phase::Ended => {
                if once(state, id, &until, "expired")? {
                    let ev = serde_json::json!({ "tool": "cpt autonomy tick", "access": "life", "allowed": true, "event": "compartment-expired",
                        "compartment": id, "until": until, "grace": l.grace, "label_sha256": label_sha });
                    if let Err(e) = crate::audit::append(root, &ev) {
                        unmark(state, id, &until, "expired");
                        return Err(e.into());
                    }
                    out.push(serde_json::json!({ "compartment": id, "until": until, "phase": "ended" }));
                }
                let ask_person = |why: &str| -> Result<Option<String>, String> {
                    inform(
                        root,
                        state,
                        id,
                        &format!("expiry:ended:{id}:{until}"),
                        &format!("'{id}' ended on {until} and nothing uses it: close it (cpt close {id}) or extend its until (cpt label set). {why}"),
                        now,
                    )
                };
                match l.end {
                    End::Stop => {
                        if let Some(q) = ask_person("")? {
                            out.push(serde_json::json!({ "compartment": id, "end": "stop", "question": q }));
                        }
                    }
                    End::Close | End::Handover => match close(id, &l) {
                        Ok(done) => out.push(serde_json::json!({ "compartment": id, "end": l.end, "closed": done })),
                        Err(why) => {
                            let q = ask_person(&format!("No rule closed it: {why}"))?;
                            out.push(serde_json::json!({ "compartment": id, "end": l.end, "not_done": why, "question": q }));
                        }
                    },
                }
            }
            Phase::Closing | Phase::Closed => {}
        }
    }
    Ok(out)
}

/// Whether the compartment in phase `p` allows `u` (see [`cpt_core::expiry::allows`]); the
/// refusal is [`why`].
pub fn allows(l: &Label, p: Phase, u: Use) -> Result<(), String> {
    if cpt_core::expiry::allows(p, u) {
        Ok(())
    } else {
        Err(why(l, p))
    }
}

/// [`allows`] `u` today, by the clock of the tree at `root` (see [`crate::clock::today`]).
pub fn allows_now(root: &std::path::Path, l: &Label, u: Use) -> Result<(), String> {
    allows(l, l.phase(&crate::clock::today(root)?), u)
}

/// Whether the compartment is open today: neither past its `until` nor closed.
pub fn open_now(root: &std::path::Path, l: &Label) -> Result<bool, String> {
    Ok(l.phase(&crate::clock::today(root)?).open())
}

/// What a label's change widens of its life (for [`crate::label`]'s `wider`): a later or
/// removed `until`, a longer `grace`, an `end` moved back. `warn` only tells, and widens nothing.
pub fn wider(old: &Label, new: &Label) -> impl Iterator<Item = &'static str> {
    let until = match (&old.until, &new.until) {
        (Some(_), None) => true,
        (Some(o), Some(n)) => n > o,
        (None, _) => false,
    };
    let grace = grace_days(new) > grace_days(old);
    let end = new.end.rank() < old.end.rank();
    [(until, "until"), (grace, "grace"), (end, "end")].into_iter().filter(|(w, _)| *w).map(|(_, what)| what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(extra: &str) -> Label {
        Label::parse(&format!("compartment = \"c\"\n{extra}")).unwrap()
    }

    #[test]
    fn the_grace_keeps_own_reads_read_tools_and_a_narrowed_session_only() {
        let l = label("until = \"2027-03-31\"\ngrace = \"2d\"\n");
        for u in [Use::OwnRead, Use::Tool("list"), Use::Tool("write"), Use::Session, Use::Any] {
            assert!(allows(&l, Phase::Open, u).is_ok(), "{u:?} while open");
            assert!(allows(&l, Phase::Ended, u).unwrap_err().contains("ended on 2027-03-31"), "{u:?} once ended");
        }
        for (u, ok) in [
            (Use::OwnRead, true),
            (Use::Tool("list"), true),
            (Use::Tool("inspect"), true),
            (Use::Session, true),
            (Use::Tool("write"), false),
            (Use::Tool(""), false),
            (Use::Any, false),
        ] {
            assert_eq!(allows(&l, Phase::Grace, u).is_ok(), ok, "{u:?} in the grace");
        }
        for p in [Phase::Closing, Phase::Closed] {
            for u in [Use::OwnRead, Use::Tool("list"), Use::Session, Use::Any] {
                assert!(allows(&l, p, u).unwrap_err().contains("no session uses it"), "{u:?} while {p:?}");
            }
        }
    }

    #[test]
    fn a_compartment_is_open_through_its_until_then_in_grace_then_ended() {
        let l = label("until = \"2027-03-31\"\ngrace = \"2d\"\n");
        assert_eq!(phase(&l, "2027-03-31"), Phase::Open, "the last day is included");
        assert_eq!(phase(&l, "2027-04-01"), Phase::Grace);
        assert_eq!(phase(&l, "2027-04-02"), Phase::Grace);
        assert_eq!(phase(&l, "2027-04-03"), Phase::Ended);
        let no_grace = label("until = \"2027-03-31\"\n");
        assert_eq!(phase(&no_grace, "2027-04-01"), Phase::Ended);
        assert_eq!(phase(&label(""), "2999-01-01"), Phase::Open, "without until it does not end");
        assert_eq!(phase(&label("until = \"2027-03-31\"\nstatus = \"closed\"\n"), "2020-01-01"), Phase::Closed);
    }

    #[test]
    fn a_label_with_a_bad_until_grace_or_end_is_refused() {
        let bad = |t: &str| Label::parse(&format!("compartment = \"c\"\n{t}")).unwrap_err();
        assert!(bad("until = \"2027-02-30\"\n").contains("until"));
        assert!(bad("until = \"2027-03-31\"\ngrace = \"12h\"\n").contains("whole days"));
        assert!(bad("grace = \"3d\"\n").contains("until"));
        assert!(bad("end = \"close\"\n").contains("until"));
        assert!(bad("until = \"2027-03-31\"\nend = \"later\"\n").contains("end"));
    }

    #[test]
    fn a_rule_may_shorten_until_and_only_the_person_extends_it() {
        let old = label("until = \"2027-03-31\"\ngrace = \"3d\"\nend = \"close\"\n");
        assert_eq!(wider(&old, &label("until = \"2027-03-01\"\ngrace = \"1d\"\nend = \"close\"\nwarn = \"30d\"\n")).next(), None);
        assert_eq!(wider(&old, &label("until = \"2027-04-30\"\ngrace = \"3d\"\nend = \"close\"\n")).next(), Some("until"));
        assert_eq!(wider(&old, &label("")).next(), Some("until"), "taking until away is the person's");
        assert_eq!(wider(&old, &label("until = \"2027-03-31\"\ngrace = \"5d\"\nend = \"close\"\n")).next(), Some("grace"));
        assert_eq!(wider(&old, &label("until = \"2027-03-31\"\ngrace = \"3d\"\n")).next(), Some("end"));
        assert_eq!(wider(&label(""), &label("until = \"2027-03-31\"\nend = \"close\"\n")).next(), None, "giving an end narrows");
    }

    #[test]
    fn grace_and_warning_days_count_from_until() {
        let l = label("until = \"2027-03-31\"\ngrace = \"3d\"\nwarn = \"10d\"\n");
        assert_eq!(grace_end(&l).as_deref(), Some("2027-04-03"));
        assert_eq!(warn_from(&l).as_deref(), Some("2027-03-21"));
        assert_eq!(warn_from(&label("until = \"2027-03-31\"\n")).as_deref(), Some("2027-03-17"));
    }
}
