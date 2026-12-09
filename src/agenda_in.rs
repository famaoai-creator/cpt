//! Calendars coming in: what an intake source brings (a calendar's events, as JSON items or
//! `.ics` files) becomes a proposal for the compartment's agenda, which a person accepts or
//! declines. Nothing from outside is put on the agenda by itself.
//!
//! A source says it carries a calendar with `[intake.<name>.agenda]` in the label of the
//! compartment it lands in (the receiver's choice). Each event is matched to the agenda entry
//! it made before (the reference `intake:<source>/<event>`), so a moved event proposes a
//! change, and an event the calendar cancelled proposes a cancellation.
//!
//! Proposals are kept in `<state>/agenda/<compartment>.json` (outside the tree: sessions do not
//! read them); the audit log keeps what was proposed and decided, with a hash, not the text.

use crate::agenda::{self, Item, Spec, Window};
use crate::audit::{self, sha256_hex};
use crate::clock;
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The proposals one compartment keeps, at most (the oldest decided ones go first).
const KEEP: usize = 2000;
/// Events read from one item or file, at most.
const MAX_EVENTS: usize = 500;
/// The largest file read.
const MAX_BYTES: u64 = 4 << 20;
/// Audit access of proposals (not folded into the agenda itself).
pub const ACCESS: &str = "agenda-proposal";

/// `[intake.<name>.agenda]`: where an item says what. Every field has a default that reads
/// Google Calendar's events; `.ics` files are read as iCalendar whatever it says.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Map {
    /// JSON pointers tried in order.
    #[serde(default, deserialize_with = "one_or_many")]
    pub title: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub start: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub end: Vec<String>,
    /// The field that says an event was cancelled, and its words for it.
    #[serde(default)]
    pub cancelled: Option<Cancelled>,
    /// The kind of entry (`event`, `due`, `reminder`; `event`).
    #[serde(default)]
    pub kind: Option<String>,
    /// The zone of times that come without one (`+09:00`): an `.ics` file's `TZID` times
    /// and floating times. Without it such times are refused.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cancelled {
    pub field: String,
    #[serde(default, deserialize_with = "one_or_many")]
    pub is: Vec<String>,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum X {
        One(String),
        Many(Vec<String>),
    }
    Ok(match X::deserialize(d)? {
        X::One(s) => vec![s],
        X::Many(v) => v,
    })
}

fn or<'a>(v: &'a [String], default: &'a [&'a str]) -> Vec<&'a str> {
    if v.is_empty() {
        default.to_vec()
    } else {
        v.iter().map(String::as_str).collect()
    }
}

impl Map {
    pub fn check(&self) -> Result<(), String> {
        for p in self
            .title
            .iter()
            .chain(&self.start)
            .chain(&self.end)
            .chain(self.cancelled.as_ref().map(|c| &c.field))
        {
            if !(p.is_empty() || p.starts_with('/')) || p.len() > 200 {
                return Err(format!("agenda: {p:?} is a JSON pointer (/start/dateTime)"));
            }
        }
        if let Some(k) = &self.kind {
            if !agenda::KINDS.contains(&k.as_str()) {
                return Err(format!("agenda: kind {k:?}: {}", agenda::KINDS.join(", ")));
            }
        }
        if let Some(z) = &self.zone {
            if offset(z).is_none() {
                return Err(format!("agenda: zone {z:?}: Z or ±hh:mm"));
            }
        }
        Ok(())
    }
    fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("event")
    }
}

/// One event as the calendar says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Which event (an item's id, an `.ics` UID).
    pub key: String,
    pub title: String,
    /// `YYYY-MM-DD` or RFC 3339 with its zone.
    pub start: String,
    pub end: Option<String>,
    pub cancelled: bool,
}

fn offset(z: &str) -> Option<&str> {
    let b = z.as_bytes();
    (z == "Z"
        || (b.len() == 6
            && matches!(b[0], b'+' | b'-')
            && b[3] == b':'
            && b[1..3].iter().chain(&b[4..]).all(u8::is_ascii_digit)))
    .then_some(z)
}

/// A title as the agenda keeps it: one line, at most 200 characters.
fn title_of(t: &str) -> String {
    let t: String = t
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        "(no title)".into()
    } else {
        t.chars().take(200).collect()
    }
}

/// A time as the agenda takes it: a date, or a time with its zone (`zone` for one without).
fn time_of(t: &str, zone: Option<&str>) -> Result<String, String> {
    let t = t.trim();
    if clock::is_date(t) || clock::parse(t).is_some() {
        return Ok(t.to_owned());
    }
    // A time with no zone: the label's, if it gives one.
    let b = t.as_bytes();
    let local = b.len() >= 16
        && clock::is_date(&t[..10])
        && b[10] == b'T'
        && t[11..].bytes().all(|c| c.is_ascii_digit() || c == b':');
    match (local, zone) {
        (true, Some(z)) if clock::parse(&format!("{t}{z}")).is_some() => Ok(format!("{t}{z}")),
        (true, _) => Err(format!(
            "{t:?} has no zone: give the source's agenda a zone (\"+09:00\")"
        )),
        _ => Err(format!("{t:?} is not a date or a time")),
    }
}

/// A date end as calendars write it (the day after the last one) as the agenda keeps it
/// (the last day); none when the event is that one day.
fn last_day(start: &str, end: &str) -> Option<String> {
    let last = clock::date(clock::parse(end)? - 86_400);
    (last.as_str() > start).then_some(last)
}

fn event(
    key: &str,
    title: &str,
    start: &str,
    end: Option<&str>,
    cancelled: bool,
    zone: Option<&str>,
) -> Result<Event, String> {
    let start = time_of(start, zone)?;
    let end = match end.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) if clock::is_date(e) && clock::is_date(&start) => last_day(&start, e),
        Some(e) => Some(time_of(e, zone)?),
        None => None,
    };
    Ok(Event {
        key: key.to_owned(),
        title: title_of(title),
        start,
        end,
        cancelled,
    })
}

/// The event of one JSON item.
pub fn from_json(key: &str, item: &Value, m: &Map) -> Result<Event, String> {
    let first = |ps: Vec<&str>| {
        ps.into_iter().find_map(|p| {
            item.pointer(p)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
    };
    let title = first(or(&m.title, &["/summary", "/title", "/subject"])).unwrap_or_default();
    let start =
        first(or(&m.start, &["/start/dateTime", "/start/date", "/start"])).ok_or("no start")?;
    let end = first(or(&m.end, &["/end/dateTime", "/end/date", "/end"]));
    let (field, words) = match &m.cancelled {
        Some(c) => (c.field.as_str(), c.is.clone()),
        None => ("/status", vec!["cancelled".to_owned()]),
    };
    let cancelled = item
        .pointer(field)
        .and_then(Value::as_str)
        .is_some_and(|s| words.iter().any(|w| w.eq_ignore_ascii_case(s.trim())));
    event(key, title, start, end, cancelled, m.zone.as_deref())
}

/// The events of an iCalendar file (`VEVENT`s; a recurring event's rule is not expanded:
/// its first time, and each moved occurrence, are events of their own).
pub fn from_ics(text: &str, m: &Map) -> Result<Vec<Event>, String> {
    // Lines folded with a leading space or tab are one.
    let mut lines: Vec<String> = Vec::new();
    for l in text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        match (
            l.strip_prefix(' ').or_else(|| l.strip_prefix('\t')),
            lines.last_mut(),
        ) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(l.to_owned()),
        }
    }
    let unescape = |v: &str| {
        v.replace("\\n", " ")
            .replace("\\N", " ")
            .replace("\\,", ",")
            .replace("\\;", ";")
            .replace("\\\\", "\\")
    };
    let mut out = Vec::new();
    let mut cur: Option<Vec<(String, Vec<String>, String)>> = None;
    for l in lines {
        if l.eq_ignore_ascii_case("BEGIN:VEVENT") {
            cur = Some(Vec::new());
            continue;
        }
        if l.eq_ignore_ascii_case("END:VEVENT") {
            let Some(props) = cur.take() else { continue };
            let get = |n: &str| props.iter().find(|(k, _, _)| k == n);
            let Some((_, _, uid)) = get("UID") else {
                continue;
            };
            let key = match get("RECURRENCE-ID") {
                Some((_, _, r)) => format!("{uid}@{r}"),
                None => uid.clone(),
            };
            let time = |n: &str| -> Result<Option<String>, String> {
                let Some((_, params, v)) = get(n) else {
                    return Ok(None);
                };
                let v = v.trim();
                let b = v.as_bytes();
                let date = |s: &str| format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..8]);
                if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
                    return Ok(Some(date(v)));
                }
                if b.len() >= 15
                    && b[8] == b'T'
                    && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit)
                {
                    let t = format!("{}T{}:{}:{}", date(v), &v[9..11], &v[11..13], &v[13..15]);
                    if v.ends_with('Z') {
                        return Ok(Some(format!("{t}Z")));
                    }
                    let tz = params.iter().find_map(|p| p.strip_prefix("TZID="));
                    return match m.zone.as_deref() {
                        Some(z) => Ok(Some(format!("{t}{z}"))),
                        None => Err(format!(
                            "{n} {v} is in {}: give the source's agenda a zone (\"+09:00\")",
                            tz.unwrap_or("local time")
                        )),
                    };
                }
                Err(format!("{n} {v:?} is not an iCalendar date or time"))
            };
            let start = time("DTSTART")?.ok_or_else(|| format!("event {key}: no DTSTART"))?;
            let end = time("DTEND")?;
            let title = get("SUMMARY")
                .map(|(_, _, v)| unescape(v))
                .unwrap_or_default();
            let cancelled =
                get("STATUS").is_some_and(|(_, _, v)| v.trim().eq_ignore_ascii_case("CANCELLED"));
            out.push(event(
                &key,
                &title,
                &start,
                end.as_deref(),
                cancelled,
                None,
            )?);
            if out.len() > MAX_EVENTS {
                return Err(format!("more than {MAX_EVENTS} events in one file"));
            }
            continue;
        }
        if let Some(props) = cur.as_mut() {
            // NAME;PARAM=..;PARAM=..:VALUE (a value may hold ':').
            let Some((head, value)) = l.split_once(':') else {
                continue;
            };
            let mut parts = head.split(';');
            let name = parts.next().unwrap_or_default().to_ascii_uppercase();
            props.push((name, parts.map(str::to_owned).collect(), value.to_owned()));
        }
    }
    Ok(out)
}

/// What a proposal would do to the agenda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Add,
    Change,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Proposed,
    Accepted,
    Declined,
    /// The calendar said something newer (or went back to what the agenda says).
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub compartment: String,
    /// The intake source it came from.
    pub source: String,
    /// The reference the entry carries: `intake:<source>/<event>`.
    pub r#ref: String,
    pub action: Action,
    /// The entry it changes or cancels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub kind: String,
    pub title: String,
    pub start: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// What the agenda says now (for a change or a cancellation).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub was: Value,
    pub sha256: String,
    pub at: i64,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<i64>,
}

fn path(state: &Path, c: &str) -> PathBuf {
    state.join("agenda").join(format!("{c}.json"))
}

/// One writer of a compartment's proposals at a time (an intake proposing, the person or a
/// rule deciding): each reads, changes and saves the whole file under it.
fn lock(state: &Path, c: &str) -> Result<std::fs::File, String> {
    let d = state.join("agenda");
    crate::platform::create_private_dir(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(d.join(format!("{c}.lock"))).map_err(|e| e.to_string())?;
    f.lock().map_err(|e| format!("cannot lock the agenda proposals of {c}: {e}"))?;
    Ok(f)
}

fn load(state: &Path, c: &str) -> Result<Vec<Proposal>, String> {
    match std::fs::read(path(state, c)) {
        Ok(b) => {
            serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path(state, c).display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path(state, c).display())),
    }
}

fn save(state: &Path, c: &str, mut p: Vec<Proposal>) -> Result<(), String> {
    if p.len() > KEEP {
        let mut decided: Vec<usize> = (0..p.len())
            .filter(|&i| p[i].state != State::Proposed)
            .collect();
        decided.truncate(p.len() - KEEP);
        let drop: std::collections::HashSet<usize> = decided.into_iter().collect();
        p = p
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !drop.contains(i))
            .map(|(_, x)| x)
            .collect();
    }
    crate::channel::write_json(&path(state, c), &json!(p))
}

/// The reference an entry from this event carries (one word).
pub fn reference(source: &str, key: &str) -> String {
    format!("intake:{source}/{}", crate::intake::sid(key))
}

/// What the calendar says, to compare with an entry.
fn same(e: &Event, kind: &str, i: &Item) -> bool {
    i.kind == kind
        && i.title == e.title
        && i.start == e.start
        && i.end.as_deref() == e.end.as_deref()
}

/// Read what landed at `rel` in compartment `c` (its bytes, when given) and propose what its
/// events change. The number of new proposals.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    dir: &Path,
    source: &str,
    id: &str,
    bytes: Option<&[u8]>,
    rel: &str,
    m: &Map,
    now: i64,
) -> Result<usize, String> {
    let owned;
    let bytes = match bytes {
        Some(b) => b,
        None => {
            let p = dir.join(rel);
            if std::fs::metadata(&p).map_err(|e| e.to_string())?.len() > MAX_BYTES {
                return Err("too large to read as a calendar".into());
            }
            owned = std::fs::read(&p).map_err(|e| e.to_string())?;
            &owned
        }
    };
    let events = if rel.to_ascii_lowercase().ends_with(".ics") {
        from_ics(&String::from_utf8_lossy(bytes), m)?
    } else {
        let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        vec![from_json(id, &v, m)?]
    };
    // The agenda and the proposals are read under the lock: an accept in between (its
    // entry, its decision) is not undone by this save.
    let _lock = lock(state, c.as_str())?;
    let entries = agenda::list(
        root,
        Some(std::slice::from_ref(c)),
        &Window {
            closed: true,
            ..Window::default()
        },
    )?;
    let mut all = load(state, c.as_str())?;
    let mut made = 0;
    for e in events {
        let r = reference(source, &e.key);
        let kind = m.kind().to_owned();
        // The entry this event made: one that is not cancelled, else the latest.
        let mine: Vec<&Item> = entries.iter().filter(|i| i.refs.contains(&r)).collect();
        let entry = mine
            .iter()
            .find(|i| i.state != "cancelled")
            .or(mine.last())
            .copied();
        let action = match entry {
            Some(i) if i.state != "cancelled" => match (e.cancelled, same(&e, &kind, i)) {
                (true, _) => Some(Action::Cancel),
                (false, true) => None,
                (false, false) => Some(Action::Change),
            },
            _ => (!e.cancelled).then_some(Action::Add),
        };
        let sha = sha256_hex(
            json!([action, entry.map(|i| &i.id), kind, e.title, e.start, e.end])
                .to_string()
                .as_bytes(),
        );
        // What waited on this event is out of date now (or the same as this).
        if all.iter().any(|p| {
            p.r#ref == r && p.sha256 == sha && matches!(p.state, State::Proposed | State::Declined)
        }) {
            continue;
        }
        for p in all
            .iter_mut()
            .filter(|p| p.r#ref == r && p.state == State::Proposed)
        {
            p.state = State::Superseded;
            p.decided_at = Some(now);
        }
        let Some(action) = action else { continue };
        let pid = format!(
            "ap-{}",
            &sha256_hex(format!("{c}|{r}|{sha}|{now}").as_bytes())[..12]
        );
        let p = Proposal {
            id: pid.clone(),
            compartment: c.to_string(),
            source: source.to_owned(),
            r#ref: r.clone(),
            action,
            entry: entry.map(|i| i.id.clone()),
            kind,
            title: e.title,
            start: e.start,
            end: e.end,
            was: entry.map(|i| json!({ "title": i.title, "start": i.start, "end": i.end, "state": i.state })).unwrap_or(Value::Null),
            sha256: sha.clone(),
            at: now,
            state: State::Proposed,
            decided_by: None,
            decided_at: None,
        };
        audit::append(
            root,
            &json!({ "tool": "cpt intake", "access": ACCESS, "allowed": true, "event": "agenda-proposed", "compartment": c.as_str(),
                     "proposal": pid, "source": source, "ref": r, "action": action, "entry": p.entry, "sha256": sha }),
        )?;
        all.push(p);
        made += 1;
    }
    save(state, c.as_str(), all)?;
    Ok(made)
}

/// An open entry of compartment `c`'s agenda that a calendar scheduled: its id, the
/// calendar source, and its start and end (unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendared {
    pub entry: String,
    pub source: String,
    pub start_unix: i64,
    pub end_unix: i64,
    /// The neighbours on the same agenda (other timed events, not cancelled): the latest end
    /// of those starting before this one, and the earliest start of those starting after
    /// it. A recording's margins stop at them, so two meetings are never recorded as one.
    pub before_end: Option<i64>,
    pub after_start: Option<i64>,
    /// Who accepted the calendar's proposal onto the agenda (`person:…`, or a rule's
    /// `policy:…`; empty if not kept). A record rule follows a rule's accept only when it says so.
    pub accepted_by: String,
}

/// The one open entry of `c`'s agenda carrying `intake:<source>/<event>` (`event` as
/// [`reference`] names it), whose time is still the time the calendar proposed and was
/// accepted (an entry moved by hand, or one whose proposal is no longer kept, is not). An
/// error says why there is none.
pub fn calendared(root: &Path, state: &Path, c: &CompartmentId, event: &str) -> Result<Calendared, String> {
    let tail = format!("/{event}");
    let entries = agenda::list(root, Some(std::slice::from_ref(c)), &Window { closed: true, ..Window::default() })?;
    let mine: Vec<(&Item, &str)> = entries
        .iter()
        .filter(|i| i.state == "open")
        .filter_map(|i| i.refs.iter().find_map(|r| r.strip_prefix("intake:")?.strip_suffix(tail.as_str()).filter(|s| !s.is_empty() && !s.contains('/'))).map(|s| (i, s)))
        .collect();
    let [(item, source)] = mine.as_slice() else {
        return Err(if mine.is_empty() {
            format!("no open entry of {c}'s agenda comes from a calendar event {event}")
        } else {
            format!("more than one open entry of {c}'s agenda comes from calendar event {event}")
        });
    };
    let (Some(end_unix), false, "event") = (item.end_unix, item.all_day, item.kind.as_str()) else {
        return Err(format!("agenda entry {} is not an event with a time and an end", item.id));
    };
    let r = format!("intake:{source}{tail}");
    let accepted = load(state, c.as_str())?.into_iter().rev().find(|p| p.r#ref == r && p.state == State::Accepted);
    match accepted {
        Some(p) if p.action != Action::Cancel && p.start == item.start && p.end == item.end => {
            let others = || {
                entries.iter().filter(|i| i.id != item.id && i.state != "cancelled" && i.kind == "event" && !i.all_day).filter_map(|i| Some((i.start_unix, i.end_unix?)))
            };
            Ok(Calendared {
                entry: item.id.clone(),
                source: (*source).to_owned(),
                start_unix: item.start_unix,
                end_unix,
                before_end: others().filter(|(s, _)| *s < item.start_unix).map(|(_, e)| e).max(),
                after_start: others().map(|(s, _)| s).filter(|s| *s > item.start_unix).min(),
                accepted_by: p.decided_by.clone().unwrap_or_default(),
            })
        }
        Some(_) => Err(format!("agenda entry {} does not keep the time its calendar proposed", item.id)),
        None => Err(format!("agenda entry {} was not accepted from its calendar's proposal (or it is no longer kept)", item.id)),
    }
}

/// The proposals waiting on the person (of these compartments).
pub fn waiting(state: &Path, compartments: &[CompartmentId]) -> Result<Vec<Proposal>, String> {
    let mut out = Vec::new();
    for c in compartments {
        out.extend(
            load(state, c.as_str())?
                .into_iter()
                .filter(|p| p.state == State::Proposed),
        );
    }
    out.sort_by(|a, b| a.start.cmp(&b.start));
    Ok(out)
}

/// The proposal `pid`, in whichever compartment it waits.
pub fn find(state: &Path, root: &Path, pid: &str) -> Result<Proposal, String> {
    for c in crate::run::compartments(root)? {
        if let Some(p) = load(state, c.0.as_str())?.into_iter().find(|p| p.id == pid) {
            return Ok(p);
        }
    }
    Err(format!("no agenda proposal {pid}"))
}

/// Under [`lock`].
fn decided(state: &Path, p: &Proposal, to: State, by: &str, now: i64) -> Result<(), String> {
    let mut all = load(state, &p.compartment)?;
    let x = all.iter_mut().find(|x| x.id == p.id).ok_or("gone")?;
    if x.state != State::Proposed {
        return Err(format!("{} is not waiting", p.id));
    }
    x.state = to;
    x.decided_by = Some(by.to_owned());
    x.decided_at = Some(now);
    save(state, &p.compartment, all)
}

/// Accept a proposal: do what it proposes (as the person, with what they change of it).
/// The entry.
pub fn accept(root: &Path, state: &Path, pid: &str, edit: &Spec, by: &str) -> Result<Item, String> {
    let c = find(state, root, pid)?.compartment;
    // Checked, done and decided under one lock: two accepts (the person and a rule, the
    // queue and the terminal) make one entry.
    let _lock = lock(state, &c)?;
    let p = load(state, &c)?.into_iter().find(|p| p.id == pid).ok_or_else(|| format!("no agenda proposal {pid}"))?;
    if p.state != State::Proposed {
        return Err(format!("{pid} is not waiting (it is {:?})", p.state).to_lowercase());
    }
    let spec = Spec {
        kind: edit.kind.clone().or(Some(p.kind.clone())),
        title: edit.title.clone().or(Some(p.title.clone())),
        at: edit.at.clone().or(Some(p.start.clone())),
        end: edit.end.clone().or(Some(p.end.clone().unwrap_or_default())),
        refs: None,
        note: None,
    };
    let item = match (p.action, &p.entry) {
        (Action::Add, _) => {
            let mut refs = vec![p.r#ref.clone()];
            refs.extend(edit.refs.clone().unwrap_or_default());
            let s = Spec {
                end: spec.end.filter(|e| !e.is_empty()),
                refs: Some(refs),
                note: edit
                    .note
                    .clone()
                    .or(Some(format!("{} から取り込み", p.source))),
                ..spec
            };
            let id = agenda::add(root, &p.compartment, &s, by)?;
            agenda::list(
                root,
                None,
                &Window {
                    closed: true,
                    ..Window::default()
                },
            )?
            .into_iter()
            .find(|i| i.id == id)
            .ok_or("added, but not found")?
        }
        (Action::Change, Some(e)) => agenda::change(root, e, &spec, by)?,
        (Action::Cancel, Some(e)) => agenda::mark(
            root,
            e,
            "cancelled",
            Some(&format!("{} で取りやめ", p.source)),
            by,
        )?,
        _ => return Err(format!("{pid} names no entry")),
    };
    decided(state, &p, State::Accepted, by, clock::now_unix())?;
    audit::append(
        root,
        &json!({ "tool": "cpt agenda", "access": ACCESS, "allowed": true, "event": "agenda-proposal-accepted", "compartment": p.compartment,
                 "proposal": pid, "entry": item.id, "edited": edit.title.is_some() || edit.at.is_some() || edit.end.is_some() || edit.kind.is_some(), "by": by }),
    )?;
    Ok(item)
}

/// Decline a proposal: the agenda stays as it is; the same proposal is not made again.
pub fn decline(
    root: &Path,
    state: &Path,
    pid: &str,
    reason: Option<&str>,
    by: &str,
) -> Result<Proposal, String> {
    let p = find(state, root, pid)?;
    let _lock = lock(state, &p.compartment)?;
    decided(state, &p, State::Declined, by, clock::now_unix())?;
    audit::append(
        root,
        &json!({ "tool": "cpt agenda", "access": ACCESS, "allowed": true, "event": "agenda-proposal-declined", "compartment": p.compartment,
                 "proposal": pid, "reason_sha256": reason.map(|r| sha256_hex(r.as_bytes())), "by": by }),
    )?;
    find(state, root, pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_events_read_as_the_agenda_keeps_them() {
        let m = Map::default();
        let timed = json!({"id": "e1", "summary": " 定例\n会議 ", "status": "confirmed",
            "start": {"dateTime": "2026-12-08T10:00:00+09:00"}, "end": {"dateTime": "2026-12-08T11:00:00+09:00"}});
        let e = from_json("e1", &timed, &m).unwrap();
        assert_eq!(
            (
                e.title.as_str(),
                e.start.as_str(),
                e.end.as_deref(),
                e.cancelled
            ),
            (
                "定例 会議",
                "2026-12-08T10:00:00+09:00",
                Some("2026-12-08T11:00:00+09:00"),
                false
            )
        );
        // A whole day ends the next day in Google's words: the agenda keeps no end.
        let day = json!({"summary": "休み", "start": {"date": "2026-12-24"}, "end": {"date": "2026-12-25"}, "status": "cancelled"});
        let e = from_json("e2", &day, &m).unwrap();
        assert_eq!(
            (e.start.as_str(), e.end, e.cancelled),
            ("2026-12-24", None, true)
        );
        let days = json!({"summary": "出張", "start": {"date": "2026-12-24"}, "end": {"date": "2026-12-27"}});
        assert_eq!(
            from_json("e3", &days, &m).unwrap().end.as_deref(),
            Some("2026-12-26")
        );
        let local = json!({"summary": "x", "start": "2026-12-08T10:00"});
        assert!(from_json("e4", &local, &m).is_err(), "no zone");
        let zoned = Map {
            zone: Some("+09:00".into()),
            ..Map::default()
        };
        assert_eq!(
            from_json("e4", &local, &zoned).unwrap().start,
            "2026-12-08T10:00+09:00"
        );
    }

    #[test]
    fn ics_events_are_read() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a@x\r\nSUMMARY:Review\\, with\r\n  the team\r\nDTSTART:20261208T010000Z\r\nDTEND:20261208T020000Z\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b@x\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261225\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c@x\r\nDTSTART;TZID=Asia/Tokyo:20261209T100000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(
            from_ics(ics, &Map::default())
                .unwrap_err()
                .contains("Asia/Tokyo"),
            "a TZID time needs the label's zone"
        );
        let ev = from_ics(
            ics,
            &Map {
                zone: Some("+09:00".into()),
                ..Map::default()
            },
        )
        .unwrap();
        assert_eq!(ev.len(), 3);
        assert_eq!(
            (
                ev[0].key.as_str(),
                ev[0].title.as_str(),
                ev[0].start.as_str()
            ),
            ("a@x", "Review, with the team", "2026-12-08T01:00:00Z")
        );
        assert_eq!(
            (ev[1].start.as_str(), ev[1].end.as_deref(), ev[1].cancelled),
            ("2026-12-24", None, true)
        );
        assert_eq!(
            (ev[2].start.as_str(), ev[2].title.as_str()),
            ("2026-12-09T10:00:00+09:00", "(no title)")
        );
    }
}
