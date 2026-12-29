//! What changed, as it changes: the console follows cpt's audit log (`cpt audit follow`)
//! and tells the open pages (`GET /api/events`, server-sent events) that something changed,
//! and in which compartments, so a page reads its panels again at once instead of at its
//! next refresh.
//!
//! * It says only that something changed and where: never what (the page reads that through
//!   the same API, with the same checks, as on any refresh).
//! * Everything cpt changes is on its audit log (works, decisions, sends, holds, and an
//!   extension's own store), so every panel, built in or an extension's, is covered without
//!   telling the console what it shows.
//! * A page that misses changes (it lagged behind the few kept) is told to read everything.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The changes kept for pages that are behind.
const KEPT: usize = 512;

#[derive(Default)]
struct State {
    /// The number of the last change (0: none yet).
    seq: u64,
    /// The last changes: (number, compartment, if the line names one).
    recent: VecDeque<(u64, Option<String>)>,
    /// Whether the audit log is being followed now.
    following: bool,
}

#[derive(Default)]
pub struct Live {
    state: Mutex<State>,
    changed: Condvar,
}

/// What a page is told: the changes after the one it saw.
#[derive(Debug, PartialEq)]
pub struct Changes {
    pub seq: u64,
    /// The compartments named; `all` when a change named none, or the page fell behind.
    pub compartments: Vec<String>,
    pub all: bool,
}

impl Changes {
    pub fn json(&self) -> Value {
        json!({ "seq": self.seq, "compartments": self.compartments, "all": self.all })
    }
}

/// The compartment an audit line is about, if it names one.
pub fn compartment_of(event: &Value) -> Option<String> {
    ["compartment", "scope"]
        .iter()
        .find_map(|k| event[*k].as_str())
        // A hold's scope (all, compartment:<c>, ext:...) is not a compartment: every panel.
        .filter(|c| !c.is_empty() && !["operator", "all"].contains(c) && !c.contains(':'))
        .map(str::to_owned)
}

impl Live {
    /// A change cpt logged (an audit line's event).
    pub fn note(&self, event: &Value) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.seq += 1;
        let n = s.seq;
        s.recent.push_back((n, compartment_of(event)));
        while s.recent.len() > KEPT {
            s.recent.pop_front();
        }
        drop(s);
        self.changed.notify_all();
    }

    fn set_following(&self, on: bool) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).following = on;
    }

    pub fn following(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).following
    }

    /// The last change's number.
    pub fn seq(&self) -> u64 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).seq
    }

    /// The changes after `seen`, waiting up to `timeout` for one; None when there was none.
    pub fn wait(&self, seen: u64, timeout: Duration) -> Option<Changes> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (s, _) = self.changed.wait_timeout_while(s, timeout, |s| s.seq <= seen).unwrap_or_else(|e| e.into_inner());
        if s.seq <= seen {
            return None;
        }
        let behind = s.recent.front().is_none_or(|(n, _)| *n > seen + 1);
        let mut compartments: Vec<String> = Vec::new();
        let mut all = behind;
        for (_, c) in s.recent.iter().filter(|(n, _)| *n > seen) {
            match c {
                Some(c) if !compartments.contains(c) => compartments.push(c.clone()),
                Some(_) => {}
                None => all = true,
            }
        }
        Some(Changes { seq: s.seq, compartments, all })
    }

    /// Follow the audit log in the background, from its end, for as long as the console runs
    /// (cpt audit follow; started again a few seconds after it ends).
    /// The follower ends when its input closes: this process holds the other end (in
    /// `child`), so a console that is killed leaves none behind.
    /// The end is found here, before this returns: the server answers no page until then,
    /// so every line written after a page read its panels is followed (found in the
    /// thread, lines written before it got there would never be told).
    pub fn start(self: &Arc<Self>, client: cpt_client::Cpt) {
        let live = self.clone();
        let mut from: u64 = client.call(&["audit", "show", "-n", "1"], "cpt.audit-show/1").ok().and_then(|a| a.value["line"].as_u64()).unwrap_or(0);
        std::thread::spawn(move || loop {
            let at = from.to_string();
            let child = client
                .command(&["audit", "follow", "--until-stdin-closes", "--from", &at])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut child) = child {
                live.set_following(true);
                if let Some(out) = child.stdout.take() {
                    for line in BufReader::new(out).lines() {
                        let Ok(line) = line else { break };
                        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                        if let Some(n) = v["line"].as_u64() {
                            from = n;
                        }
                        live.note(&v["event"]);
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            live.set_following(false);
            std::thread::sleep(Duration::from_secs(3));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_told_where_things_changed_and_to_read_all_when_it_fell_behind() {
        let l = Live::default();
        assert_eq!(l.wait(0, Duration::from_millis(10)), None);
        l.note(&json!({ "tool": "cpt store", "scope": "tenant" }));
        l.note(&json!({ "tool": "cpt work", "compartment": "acme" }));
        l.note(&json!({ "tool": "cpt store", "scope": "tenant" }));
        let c = l.wait(0, Duration::from_millis(10)).unwrap();
        assert_eq!((c.seq, c.compartments.clone(), c.all), (3, vec!["tenant".to_owned(), "acme".to_owned()], false));
        assert_eq!(l.wait(2, Duration::from_millis(10)).unwrap().compartments, ["tenant"]);
        assert_eq!(l.wait(3, Duration::from_millis(10)), None);
        // A line about no compartment (a hold on everything, a rule): every panel.
        l.note(&json!({ "tool": "cpt hold", "scope": "all" }));
        l.note(&json!({ "tool": "cpt autonomy" }));
        assert!(l.wait(4, Duration::from_millis(10)).unwrap().all);
        // Behind what is kept: everything.
        for _ in 0..KEPT + 5 {
            l.note(&json!({ "compartment": "a" }));
        }
        assert!(l.wait(1, Duration::from_millis(10)).unwrap().all);
        assert!(!l.wait(l.seq() - 1, Duration::from_millis(10)).unwrap().all);
    }

    #[test]
    fn a_waiting_page_wakes_when_a_change_comes() {
        let l = Arc::new(Live::default());
        let w = l.clone();
        let t = std::thread::spawn(move || w.wait(0, Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(50));
        l.note(&json!({ "compartment": "acme" }));
        assert_eq!(t.join().unwrap().unwrap().compartments, ["acme"]);
    }
}
