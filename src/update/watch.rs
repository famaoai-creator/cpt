//! The watch over an installed update: the loops that ran well before it must run well after
//! it, and cpt must put no new hold. Kept by the `cpt update run` that installed the build,
//! which is still the version before: a new one that cannot start cannot put itself back.
//! What it watches is written down before the swap, so a run that is cut (a signal, a
//! restart) leaves it to the next `cpt update run` of the update.

use super::{digest, lock, put_back, Install, Update, DIR};
use crate::loops::Loop;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What is watched of one install.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Watched {
    install: Install,
    /// Just before the swap (unix seconds).
    at: i64,
    /// The loops that must run well, and how many runs each had: each ran well lately, and
    /// comes round twice within the watch (one start refused or one run failed does not
    /// decide).
    loops: BTreeMap<String, u64>,
    /// The other loops, which say nothing about the new one within the watch.
    not_judged: Vec<String>,
    /// The scopes held before, and those the rehearsal foresaw and the person took in.
    held: Vec<String>,
}

/// How an install stands.
enum Word {
    Well,
    /// Not yet, and for what.
    Wait(String),
    Bad(String),
}

fn path(state: &Path, name: &str) -> PathBuf {
    state.join(DIR).join(format!("{name}.watch.json"))
}

pub(super) fn pending(state: &Path, name: &str) -> bool {
    path(state, name).exists()
}

pub(super) fn forget(state: &Path, name: &str) -> Result<(), String> {
    super::remove_any(&path(state, name))
}

impl Watched {
    /// Write down what is watched, before the swap and under every loop's lock.
    pub(super) fn begin(u: &Update, state: &Path, loops: &[Loop], install: Install, foreseen: &[super::rehearse::Item], now: i64) -> Result<(), String> {
        let own = u.own_loops(loops);
        let (mut judged, mut not_judged) = (BTreeMap::new(), Vec::new());
        for l in loops.iter().filter(|l| !own.contains(&l.name)) {
            match crate::loops::record_kept(state, &l.name) {
                Ok(r) if r.failures == 0 && r.ok_at.is_some_and(|ok| now - ok <= 2 * l.every) && 2 * l.every <= u.watch => {
                    judged.insert(l.name.clone(), r.runs);
                }
                _ => not_judged.push(l.name.clone()),
            }
        }
        let mut held: Vec<String> = crate::autonomy::holds(state)?.into_iter().map(|h| h.scope).collect();
        held.extend(foreseen.iter().filter_map(|i| i.hold.clone()));
        let w = Watched { install, at: now, loops: judged, not_judged, held };
        crate::channel::write_json(&path(state, &u.name), &json!(w))
    }

    /// `last`: the watch is over, and what has not run well by now did not.
    fn judge(&self, config: &Path, state: &Path, last: bool) -> Result<Word, String> {
        let new: Vec<String> = crate::autonomy::holds(state)?
            .iter()
            .filter(|h| h.by_cpt() && !h.scope.starts_with("update:") && !self.held.contains(&h.scope))
            .filter(|h| crate::clock::parse(&h.at).is_some_and(|at| at >= self.at))
            .map(|h| format!("{} ({})", h.scope, h.reason))
            .collect();
        if let Some(first) = new.first() {
            let more = if new.len() > 1 { format!(" and {} more", new.len() - 1) } else { String::new() };
            return Ok(Word::Bad(format!("cpt put a new hold: {first}{more}")));
        }
        let loops = crate::loops::read(config)?;
        let mut missing = Vec::new();
        for l in &loops {
            let Some(before) = self.loops.get(&l.name) else { continue };
            let r = crate::loops::record_kept(state, &l.name)?;
            // By the count: a run that ended in the second of the swap was the one before's.
            let ended = r.runs > *before;
            let going = r.started_at.is_some_and(|s| s >= self.at && r.finished_at.is_none_or(|end| end < s));
            // Held by someone since: it does not run, whatever version is there.
            if (ended && r.failures == 0) || (last && going) || crate::autonomy::held(state, &l.scopes())?.is_some() {
                continue;
            }
            let why = match r.error {
                _ if going => "its run goes on".into(),
                Some(e) if ended => e,
                _ => "not started".into(),
            };
            missing.push(format!("{} ({why})", l.name));
        }
        Ok(match (missing.is_empty(), last) {
            (true, _) => Word::Well,
            (false, false) => Word::Wait(missing.join(", ")),
            (false, true) => Word::Bad(format!("no good run since of loop {}", missing.join(", "))),
        })
    }
}

/// Watch the install of `u` that is not settled yet, if there is one, until its loops ran
/// well or it is put back. `None`: there is nothing to settle.
pub fn settle(root: &Path, config: &Path, state: &Path, u: &Update) -> Result<Option<Value>, String> {
    if !pending(state, &u.name) {
        return Ok(None);
    }
    let Some(_one) = lock(state, &u.name)? else {
        return Ok(Some(json!({ "name": u.name, "deferred": "another run of this update is going" })));
    };
    let Some(w): Option<Watched> = crate::channel::read_json(&path(state, &u.name)).map_err(|e| format!("{e}; look at it, then remove it"))? else {
        return Ok(None);
    };
    // Not swapped after all, or another one was put there since: nothing of it to judge.
    if digest(&u.target)? != w.install.to {
        forget(state, &u.name)?;
        return Ok(None);
    }
    // Seconds watched, not the clock's: a machine that sleeps runs no loop meanwhile.
    let mut left = u.watch;
    loop {
        let waits = match w.judge(config, state, left <= 0)? {
            Word::Well => {
                let watched = json!({ "loops": w.loops.keys().collect::<Vec<_>>(), "not_judged": w.not_judged });
                crate::audit::append(root, &w.install.row(u, "update-watched", watched.clone()))?;
                forget(state, &u.name)?;
                let mut v = w.install.installed(u);
                v["watched"] = watched;
                return Ok(Some(v));
            }
            Word::Bad(why) => {
                let loops = crate::loops::read(config)?;
                if let Some(_loops) = crate::loops::lock_all(state, &loops, &u.own_loops(&loops))? {
                    // Someone put another one there meanwhile: it is not this one's to undo.
                    if digest(&u.target)? != w.install.to {
                        forget(state, &u.name)?;
                        return Ok(None);
                    }
                    return undo(root, config, state, u, &w.install, &why).map(Some);
                }
                format!("{why}; it is put back once no loop runs")
            }
            Word::Wait(what) => what,
        };
        if crate::interrupt::by().is_some() {
            let mut v = w.install.installed(u);
            v["watching"] = json!(format!("stopped while it waited for {waits}; the next cpt update run {} goes on", u.name));
            return Ok(Some(v));
        }
        std::thread::sleep(Duration::from_secs(1));
        left -= 1;
    }
}

/// Put the version before back, under every loop's lock.
fn undo(root: &Path, config: &Path, state: &Path, u: &Update, i: &Install, why: &str) -> Result<Value, String> {
    let (previous, failed) = (u.aside(state, "previous"), u.aside(state, "failed"));
    // Held first: cut short from here on, the build is not installed again.
    let (check, held) = ("watch", format!("update:{}", u.name));
    crate::autonomy::hold(root, state, &held, &format!("{check} check of {} failed: {}", i.commit, cpt_client::clip(why, 300)), "cpt")?;
    if digest(&previous)? != i.from {
        return Err(format!(
            "{why}; it cannot be put back: {} is not the version that was there before. Put one in place, then cpt unhold {held}",
            previous.display()
        ));
    }
    put_back(&u.target, &previous, &failed)?;
    if let Some(rel) = &u.governed {
        crate::ext::accept_under(Some(root), config, state, rel, &i.by, &held)?;
    }
    let v = i.failed(root, state, u, check, why, true)?;
    forget(state, &u.name)?;
    Ok(v)
}
