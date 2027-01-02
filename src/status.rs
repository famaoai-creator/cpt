//! `cpt status`: how this machine's cpt stands, in one answer. Each item is one of the checks
//! the operations guide lists, made with the function its own command uses, and says what to
//! run next when it is not well. Reading only: no lock is taken, nothing is mended, built,
//! recorded or told to the person, so it can run from a monitor at any time.

use serde::Serialize;
use serde_json::Value;
use std::path::Path;

pub const SCHEMA: &str = "cpt.status/1";

/// One check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    /// Which check: a fixed word (`audit`, `loops`, ...).
    pub name: &'static str,
    pub ok: bool,
    /// What was found, in a line.
    pub reason: String,
    /// The command to run when it is not well (`None` when it is).
    pub next: Option<String>,
}

fn well(name: &'static str, reason: impl Into<String>) -> Item {
    Item { name, ok: true, reason: line(&reason.into()), next: None }
}

fn unwell(name: &'static str, reason: impl Into<String>, next: &str) -> Item {
    Item { name, ok: false, reason: line(&reason.into()), next: Some(next.to_owned()) }
}

/// What a file or a tool said, as one short line: it is shown on a terminal.
fn line(s: &str) -> String {
    cpt_client::clip(&crate::name::shown(&s.replace('\n', " ")), 300)
}

/// The first of `names` and how many more, for a reason that stays one line.
fn some_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    }
}

/// A folder of cpt's (`what`: configuration or state): known, and a folder if it is there.
fn folder(name: &'static str, what: &str, dir: Option<&Path>, var: &str) -> Item {
    let Some(dir) = dir else {
        return unwell(name, format!("cpt's {what} folder is not known: neither {var} nor HOME is set"), &format!("set {var} (or HOME) where cpt is started"));
    };
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => well(name, dir.display().to_string()),
        Ok(_) => unwell(name, format!("{} is not a folder", dir.display()), &format!("move {} away, or set {var}", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => well(name, format!("{} (not made yet: cpt makes it when first needed)", dir.display())),
        Err(e) => unwell(name, format!("{}: {e}", dir.display()), &format!("make {} readable for this user", dir.display())),
    }
}

/// The checks that need no managed tree: cpt's two folders and the operator's files.
fn of_machine(config: Option<&Path>, state: Option<&Path>, now: i64, out: &mut Vec<Item>) {
    out.push(folder("config", "configuration", config, "CPT_CONFIG_DIR"));
    out.push(folder("state", "state", state, "CPT_STATE_DIR"));
    let (Some(config), Some(state)) = (config, state) else { return };
    // The operator's files as the person accepted them (cpt ext status), without taking
    // them as accepted on a first look.
    out.push(match crate::ext::preview(config, state) {
        Ok(s) if s.accepted => well("extensions", "the operator's files are as the person accepted them"),
        Ok(s) => {
            let changed: Vec<String> = s.added.iter().chain(&s.changed).chain(&s.removed).cloned().collect();
            unwell(
                "extensions",
                format!(
                    "{} of the operator's files changed since they were accepted ({}): what starts agents or runs extensions is refused",
                    changed.len(),
                    some_of(&changed)
                ),
                "cpt ext status",
            )
        }
        Err(e) => unwell("extensions", e, "cpt ext status"),
    });
    out.push(match crate::autonomy::accepted::preview(config, state) {
        Ok(s) if !s.accepted => unwell(
            "policy",
            format!(
                "the rules ({} or {}) were changed outside cpt: what the change allows is not in force",
                crate::autonomy::POLICY_FILE,
                crate::autonomy::CEDAR_FILE
            ),
            "cpt autonomy changes",
        ),
        Ok(s) => well(
            "policy",
            match (s.by.as_deref(), s.at) {
                (Some(crate::autonomy::accepted::FIRST_USE), Some(at)) => {
                    format!("the rules are as cpt first saw them ({at}); you have not accepted them yourself yet (cpt autonomy accept)")
                }
                (Some(_), _) => "the rules are as you accepted them".into(),
                (None, _) => "nothing is recorded of the rules yet: they are taken as they are when cpt first uses them".into(),
            },
        ),
        Err(e) => unwell("policy", e, "cpt autonomy changes"),
    });
    match crate::loops::read(config) {
        Err(e) => out.push(unwell("loops", e, "cpt loop list")),
        Ok(loops) => {
            let stalled: Vec<String> =
                loops.iter().filter_map(|l| crate::loops::status(state, l, now)["stalled"].as_str().map(|why| format!("{}: {why}", l.name))).collect();
            let scheduled = loops.iter().filter(|l| crate::loops::record(state, &l.name).installed_at.is_some()).count();
            out.push(if stalled.is_empty() {
                well("loops", format!("{} loop(s), {scheduled} scheduled, none stalled", loops.len()))
            } else {
                unwell("loops", format!("{} of {} loop(s) stalled ({})", stalled.len(), loops.len(), some_of(&stalled)), "cpt loop status")
            });
            out.push(match crate::loops::watch_late(state, &loops, now) {
                None if scheduled == 0 => well("loop-watch", "no loop is scheduled, so there is nothing to watch"),
                None => well("loop-watch", "the watch that tells a stalled loop runs"),
                Some(why) => unwell("loop-watch", why, "cpt loop watch schedule install"),
            });
        }
    }
}

/// The audit log and its index: the open segment's chain, as `cpt run` checks it before
/// each launch, and the index as it is on disk. Whether the log verifies.
fn of_log(root: &Path, out: &mut Vec<Item>) -> bool {
    let log = crate::audit::verify_open_snapshot(root);
    out.push(match &log {
        Ok(v) => well("audit", format!("{} line(s), {} sealed segment(s), {} kept; the open segment verifies", v.lines, v.segments, v.kept)),
        Err(e) => unwell("audit", format!("{e} (nothing starts while the log does not verify)"), "cpt audit verify"),
    });
    out.push(match crate::index::standing(root) {
        crate::index::Standing::Absent => well("index", "not built yet: the next command that needs it builds it from the log"),
        crate::index::Standing::Current(n) => well("index", format!("holds all {n} line(s) of the log")),
        crate::index::Standing::Behind(n) => well("index", format!("holds {n} line(s); the next command that needs it takes in the rest")),
        crate::index::Standing::Damaged(why) => unwell("index", format!("{why} (it is only a copy of what the log holds)"), "cpt audit verify"),
    });
    log.is_ok()
}

/// The checks of one managed tree.
fn of_tree(root: &Path, state: Option<&Path>, now: i64, out: &mut Vec<Item>) {
    let broken: Vec<String> = crate::intake::broken_labels(root).into_iter().map(|(dir, e)| format!("{dir}: {e}")).collect();
    out.push(if broken.is_empty() {
        well("labels", "every label reads")
    } else {
        unwell("labels", format!("{} label(s) do not read ({}): nothing runs for those folders", broken.len(), some_of(&broken)), "cpt label show")
    });
    let log_verifies = of_log(root, out);
    let Some(state) = state else { return };
    out.push(match crate::intake::status(root, state, now) {
        Err(e) => unwell("intake", e, "cpt intake status"),
        Ok(rows) => {
            let of = |r: &Value| format!("{}/{}", r["compartment"].as_str().unwrap_or("?"), r["source"].as_str().unwrap_or("?"));
            let stalled: Vec<String> = rows.iter().filter(|r| r["stalled"] == true).map(of).collect();
            let unarmed: Vec<String> = rows.iter().filter(|r| r["armed"] == false && r["source"].is_string()).map(of).collect();
            if !stalled.is_empty() {
                unwell("intake", format!("{} of {} source(s) stalled ({})", stalled.len(), rows.len(), some_of(&stalled)), "cpt intake status")
            } else if !unarmed.is_empty() {
                unwell("intake", format!("{} of {} source(s) cannot run yet ({})", unarmed.len(), rows.len(), some_of(&unarmed)), "cpt intake status")
            } else {
                well("intake", format!("{} source(s), none stalled", rows.len()))
            }
        }
    });
    out.push(backups(root, now, log_verifies));
}

/// What is said when cpt cannot tell whether a session calls (`why`: what it could not
/// read): the caller, and of the tree only its audit log and index, whose answers name no
/// compartment. A log that does not verify is the usual reason the launches cannot be
/// read, so this is where the person learns of it.
pub fn items_unclear(root: Option<&Path>, why: &str) -> Vec<Item> {
    let mut out = vec![unwell(
        "caller",
        format!("cpt cannot tell that no agent session calls it (it could not read the {why}): the checks that name compartments are left out"),
        "cpt caller",
    )];
    if let Some(root) = root {
        of_log(root, &mut out);
    }
    out
}

/// Places a label asks a generation for every so often (`every`), and whether one is
/// overdue: none yet, or the last older than twice the period (one missed turn is not yet
/// a stopped backup).
fn backups(root: &Path, now: i64, log_reads: bool) -> Item {
    let compartments = match crate::run::compartments(root) {
        Ok(c) => c,
        Err(e) => return unwell("backups", e, "cpt label show"),
    };
    let mut wanted: Vec<(String, String, i64)> = Vec::new();
    for (c, dir) in compartments {
        // A label that does not read is the `labels` item's.
        let Ok(label) = crate::label::read(&dir) else { continue };
        if label.status != crate::label::Status::Active {
            continue;
        }
        for (to, place) in &label.backup {
            if let Some(every) = place.every.as_deref().and_then(|e| crate::backup::every_secs(e).ok()) {
                wanted.push((c.to_string(), to.clone(), every));
            }
        }
    }
    if wanted.is_empty() {
        return well("backups", "no label asks for a generation every so often");
    }
    if !log_reads {
        return unwell("backups", "when the last generations were made is in the audit log, which does not verify", "cpt audit verify");
    }
    let lines = match crate::backup::list(root, None) {
        Ok(l) => l,
        Err(e) => return unwell("backups", e, "cpt audit verify"),
    };
    let overdue: Vec<String> = wanted
        .iter()
        .filter(|(c, to, every)| {
            let mine: Vec<Value> = lines.iter().filter(|l| l["compartment"].as_str() == Some(c)).cloned().collect();
            crate::backup::last_at(&mine, to).is_none_or(|t| now - t > 2 * every)
        })
        .map(|(c, to, _)| format!("{c} -> {to}"))
        .collect();
    if overdue.is_empty() {
        well("backups", format!("{} place(s) with a period, each with a generation in time", wanted.len()))
    } else {
        unwell("backups", format!("{} of {} place(s) have no generation in time ({})", overdue.len(), wanted.len(), some_of(&overdue)), "cpt backup list")
    }
}

/// Every check: the machine's, then the tree's (`root`: the managed tree of the current
/// folder, if it is in one).
pub fn items(root: Option<&Path>, config: Option<&Path>, state: Option<&Path>, now: i64) -> Vec<Item> {
    let mut out = Vec::new();
    of_machine(config, state, now, &mut out);
    match root {
        Some(root) => {
            out.push(well("tree", root.display().to_string()));
            of_tree(root, state, now, &mut out);
        }
        None => out.push(unwell(
            "tree",
            "this folder is in no managed tree, so its labels, audit log, intake and backups are not looked at",
            "cd <the managed tree>",
        )),
    }
    out
}

/// The answer (`cpt.status/1`).
pub fn report(root: Option<&Path>, items: &[Item], now: i64) -> Value {
    serde_json::json!({ "schema": SCHEMA, "ok": items.iter().all(|i| i.ok), "at": crate::clock::rfc3339(now), "root": root, "items": items })
}

/// The answer for a person at a terminal: one line per check, and under one that is not
/// well the command to run next.
pub fn text(items: &[Item]) -> String {
    let mut out = String::new();
    for i in items {
        out.push_str(&format!("{}  {:<11} {}\n", if i.ok { "ok " } else { "BAD" }, i.name, i.reason));
        if let Some(next) = &i.next {
            out.push_str(&format!("     next: {next}\n"));
        }
    }
    let bad = items.iter().filter(|i| !i.ok).count();
    out.push_str(&if bad == 0 { "all well\n".to_owned() } else { format!("{bad} of {} not well\n", items.len()) });
    out
}
