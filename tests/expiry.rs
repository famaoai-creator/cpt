//! A compartment's last day (`until`), its read-only grace, and what they close.

use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

/// A day relative to today (UTC): `day(-1)` is yesterday.
fn day(n: i64) -> String {
    clock::date(clock::now_unix() + n * 86_400)
}

impl Tree {
    /// root/ a (company-a, shares to-b with b), b (company-b).
    fn new(a_extra: &str, b_extra: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        let t = Tree { _tmp: tmp, root };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", &format!("compartment = \"company-a\"\nallow = [\"web\"]\n{a_extra}"));
        t.w("a/work/notes.md", "A");
        t.w("a/to-b/plan.md", "A shares this with B");
        t.w("b/.label.toml", &format!("compartment = \"company-b\"\n{b_extra}"));
        t.w("b/own.md", "B");
        t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
        t
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn judge(&self, session: &str, access: Access, rel: &str) -> Decision {
        let s = CompartmentId::new(session).unwrap();
        access::judge(Some(&s), access, &self.p(rel), &self.root).unwrap().1
    }
    fn hook(&self, cwd: &str, tool: &str, input: Value) -> Option<String> {
        let payload = json!({ "cwd": self.p(cwd), "tool_name": tool, "tool_input": input });
        hook::pre_tool_use_unpinned(&payload.to_string(), None)
    }
}

use Access::{Read, Write};

#[test]
fn a_compartment_past_its_until_refuses_every_session() {
    let t = Tree::new(&format!("until = \"{}\"\n", day(-1)), "");
    for access in [Read, Write] {
        let d = t.judge("company-a", access, "a/work/notes.md");
        assert!(!d.allowed, "{access:?}");
        assert!(d.reason.contains("ended on"), "{}", d.reason);
    }
    // Its last day is included.
    let t = Tree::new(&format!("until = \"{}\"\n", day(0)), "");
    assert!(t.judge("company-a", Write, "a/work/notes.md").allowed);
}

#[test]
fn during_grace_a_session_reads_but_never_writes_or_reaches_out() {
    let t = Tree::new(&format!("until = \"{}\"\ngrace = \"5d\"\n", day(-1)), "");
    assert!(t.judge("company-a", Read, "a/work/notes.md").allowed);
    let w = t.judge("company-a", Write, "a/work/notes.md");
    assert!(!w.allowed && w.reason.contains("grace"), "{}", w.reason);
    // Through the hook: the file tools read; writing, the shell and the web are refused.
    assert_eq!(t.hook("a", "Read", json!({"file_path": "work/notes.md"})), None);
    assert!(t.hook("a", "Write", json!({"file_path": "work/new.md", "content": "x"})).is_some());
    let shell = t.hook("a", "Bash", json!({"command": "ls"})).expect("no shell in the grace");
    assert!(shell.contains("grace"), "{shell}");
    assert!(t.hook("a", "WebFetch", json!({"url": "https://example.com", "prompt": "x"})).is_some());
    // Past the grace, not even a read.
    let t = Tree::new(&format!("until = \"{}\"\ngrace = \"2d\"\n", day(-3)), "");
    assert!(t.hook("a", "Read", json!({"file_path": "work/notes.md"})).is_some());
}

#[test]
fn an_agreement_stops_when_either_compartment_expires() {
    let open = Tree::new("", "");
    assert!(open.judge("company-b", Read, "a/to-b/plan.md").allowed, "the agreement opens it while both are open");
    // The owner past its until (even in its grace): nothing of it is read by others.
    let owner = Tree::new(&format!("until = \"{}\"\ngrace = \"5d\"\n", day(-1)), "");
    assert!(!owner.judge("company-b", Read, "a/to-b/plan.md").allowed);
    // The reader past its until: the agreement opens nothing to it, even in its grace.
    let reader = Tree::new("", &format!("until = \"{}\"\ngrace = \"5d\"\n", day(-1)));
    let d = reader.judge("company-b", Read, "a/to-b/plan.md");
    assert!(!d.allowed && d.reason.contains("past its until"), "{}", d.reason);
    assert!(reader.judge("company-b", Read, "b/own.md").allowed, "its own folder it still reads");
}

#[test]
fn a_session_does_not_start_in_an_ended_compartment_and_starts_read_only_in_its_grace() {
    let a = |extra: &str| Label::parse(&format!("compartment = \"company-a\"\n{extra}")).unwrap();
    assert_eq!(a(&format!("until = \"{}\"\n", day(-1))).phase(&day(0)), expiry::Phase::Ended);
    assert_eq!(a(&format!("until = \"{}\"\ngrace = \"2d\"\n", day(-1))).phase(&day(0)), expiry::Phase::Grace);
    let (name, role) = hook::grace_role(None);
    assert_eq!(name, "grace");
    assert_eq!(role.write.as_deref(), Some(&[][..]));
    assert!(!role.shell());
    assert!(!role.allows("web", false));
    assert!(role.allows("claude", true), "the LLM stays, to read with");
}

#[test]
fn tick_tells_records_once_and_closes_an_expired_compartment_only_through_close() {
    let state_dir = tempfile::tempdir().unwrap();
    let state = state_dir.path();
    let soon = Tree::new(&format!("until = \"{}\"\nwarn = \"5d\"\n", day(2)), "");
    let never = |_: &CompartmentId, _: &Label| -> Result<Value, String> { Err("no rule".into()) };
    let out = expiry::tick(&soon.root, state, &day(0), clock::now_unix(), &never).unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(queue::asked(state, &format!("expiry:warn:company-a:{}", day(2))).unwrap());
    assert!(expiry::tick(&soon.root, state, &day(0), clock::now_unix(), &never).unwrap().is_empty(), "told once");

    // In its grace: recorded once, whoever ticks.
    let grace = Tree::new(&format!("until = \"{}\"\ngrace = \"3d\"\nend = \"close\"\n", day(-1)), "");
    for _ in 0..2 {
        expiry::tick(&grace.root, state, &day(0), clock::now_unix(), &never).unwrap();
    }
    let graced = audit::read(&grace.root, None, None).unwrap().into_iter().filter(|l| l["event"] == "compartment-grace").count();
    assert_eq!(graced, 1);

    // Past its grace with end = close: close is asked; without a rule, the person is told.
    let ended = Tree::new(&format!("until = \"{}\"\ngrace = \"1d\"\nend = \"close\"\n", day(-3)), "");
    let out = expiry::tick(&ended.root, state, &day(0), clock::now_unix(), &never).unwrap();
    assert!(out.iter().any(|e| e["not_done"] == "no rule"), "{out:?}");
    assert!(queue::asked(state, &format!("expiry:ended:company-a:{}", day(-3))).unwrap());
    let closed = std::cell::Cell::new(0);
    let close = |c: &CompartmentId, _: &Label| -> Result<Value, String> {
        closed.set(closed.get() + 1);
        Ok(json!({ "compartment": c }))
    };
    expiry::tick(&ended.root, state, &day(0), clock::now_unix(), &close).unwrap();
    assert_eq!(closed.get(), 1, "a rule's close is asked for the ended compartment only");
    let expired = audit::read(&ended.root, None, None).unwrap().into_iter().filter(|l| l["event"] == "compartment-expired").count();
    assert_eq!(expired, 1);

    // end = stop: nothing is closed; the person is asked.
    let stop = Tree::new(&format!("until = \"{}\"\n", day(-2)), "");
    let state2 = tempfile::tempdir().unwrap();
    expiry::tick(&stop.root, state2.path(), &day(0), clock::now_unix(), &close).unwrap();
    assert_eq!(closed.get(), 1);
    assert!(queue::asked(state2.path(), &format!("expiry:ended:company-a:{}", day(-2))).unwrap());
}

#[test]
fn a_session_is_told_when_its_compartment_ends_soon() {
    let l = |extra: &str| Label::parse(&format!("compartment = \"company-a\"\n{extra}")).unwrap();
    assert!(expiry::notice(&l(&format!("until = \"{}\"\n", day(30))), &day(0)).is_none());
    let soon = expiry::notice(&l(&format!("until = \"{}\"\ngrace = \"2d\"\n", day(3))), &day(0)).unwrap();
    assert!(soon.contains("ends on") && soon.contains("2 days"), "{soon}");
    assert!(expiry::notice(&l(&format!("until = \"{}\"\ngrace = \"2d\"\n", day(-1))), &day(0)).unwrap().contains("only read"));
}

#[test]
fn the_agenda_shows_a_compartment_until_as_expires() {
    let t = Tree::new(&format!("until = \"{}\"\ngrace = \"2d\"\n", day(10)), "");
    let a = CompartmentId::new("company-a").unwrap();
    let items = agenda::list(&t.root, Some(std::slice::from_ref(&a)), &agenda::Window::default()).unwrap();
    let it = items.iter().find(|i| i.id == "compartment:company-a").expect("its end is on the agenda");
    assert_eq!(it.kind, "expires");
    assert_eq!(it.start, day(10));
}
