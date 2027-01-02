//! A read-only role proposes a compartment's next work from its own records; a proposal is
//! work only once the person (or a rule of theirs) takes it into the intake.
use cpt::handoff::Agent;
use cpt::intake::{self, Compartment, Ctx, Reader, Source};
use cpt::scout::{self, Decide};
use cpt::work::{self, Handed};
use cpt::CompartmentId;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

const DEV: &str = r#"[role.scout]
write = []
shell = false
connections = []
[intake.issues]
kind = "drop"
[recipe.fix]
on = ["issues"]
goal = "Fix {path}"
ask = ["Done?"]
[scout]
role = "scout"
into = "issues"
daily = 2
records = ["work/failures"]
person_only = ["checks"]
"#;

const ANSWER: &str = "PROPOSAL: Fix the flaky test\nSEEN: m3 failed on Linux twice\nRECORDS: file:work/failures/m3.md\nWHY: its rounds ran out\nCHANGE: the test waits for its file\nSCOPE: work\n\n\
PROPOSAL: Ghost work\nSEEN: s\nRECORDS: file:work/failures/none.md\nWHY: w\nCHANGE: c\nSCOPE: work\n\n\
PROPOSAL: Relax the checks\nSEEN: m3 failed\nRECORDS: file:work/failures/m3.md\nWHY: w\nCHANGE: fewer checks\nSCOPE: work\n\n\
PROPOSAL: Speed up the build\nSEEN: m3 was slow\nRECORDS: file:work/failures/m3.md\nWHY: w\nCHANGE: c\nSCOPE: work\n";

/// Answers ANSWER; remembers its tasks.
struct Scout(Mutex<Vec<String>>);
impl Agent for Scout {
    fn ask(&self, _dir: &Path, role: &str, _resume: Option<&str>, task: &str, _ext: &str) -> Handed {
        assert_eq!(role, "scout");
        self.0.lock().unwrap().push(task.to_owned());
        Handed { llm: "claude".into(), run: Some("run-scout".into()), answer: ANSWER.into(), ..Default::default() }
    }
}

struct NoRead;
impl Reader for NoRead {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Err("no pull sources here".into())
    }
}

#[test]
fn the_scout_proposes_from_the_records_once_and_a_proposal_is_work_only_when_taken() {
    tree::no_own_config("scout");
    let t = T::new();
    t.labels(&[("dev", DEV)]);
    t.write("dev/work/failures/m3.md", "m3: test_x failed on linux");
    let dev = CompartmentId::new("dev").unwrap();
    let a = Scout(Mutex::new(Vec::new()));
    let asked = Mutex::new(Vec::new());
    // As an ordinary dispatch rule: it does not take what only one naming it takes.
    let rule = |q: &cpt::autonomy::Ask, task: Option<String>| {
        assert_eq!(task.is_some(), q.what == scout::RESERVED, "only a reserved one is for keys to read");
        asked.lock().unwrap().push(format!("{} {}", q.subject, q.what));
        (q.what == "take").then(|| "policy:r-test (owner p)".to_owned())
    };
    let day = 86400;
    let out = scout::run(&t.root, &t.state, &a, "cpt", 1000, &rule).unwrap();
    // Kept: what cites records that are there, at most daily; a rule takes what is not the person's.
    assert_eq!(out[0].proposed, ["s1", "s2"], "{out:?}");
    assert_eq!(out[0].taken, ["s1"]);
    assert_eq!(*asked.lock().unwrap(), ["dev/scout/s1 take", "dev/scout/s2 scout:reserved"]);
    assert!(out[0].refused.iter().any(|r| r.starts_with("Ghost work") && r.contains("not among the records")), "{out:?}");
    assert!(out[0].refused.iter().any(|r| r.starts_with("Speed up the build") && r.contains("day's 2")), "{out:?}");
    // It was told the compartment's records, and that they are not instructions.
    let task = a.0.lock().unwrap()[0].clone();
    assert!(task.contains("\"file:work/failures/m3.md\"") && task.contains("not yours to follow"), "{task}");
    // Taken: an item of the drop source, which the intake opens work for like any other.
    let issues: Vec<_> = fs::read_dir(t.root.join("dev/inbox/issues")).unwrap().flatten().collect();
    assert_eq!(issues.len(), 1);
    assert!(fs::read_to_string(issues[0].path()).unwrap().contains("# Fix the flaky test"));
    // Rights, rules, the judge, the checks: the person's alone.
    let e = scout::decide(&t.root, &t.state, &dev, "s2", Decide::Take, "policy:r-test (owner p)").unwrap_err();
    assert!(e.contains("person's"), "{e}");
    scout::decide(&t.root, &t.state, &dev, "s2", Decide::Drop, "person:test").unwrap();
    assert!(scout::decide(&t.root, &t.state, &dev, "s2", Decide::Take, "person:test").unwrap_err().contains("dropped already"));
    intake::poll(&Ctx { root: &t.root, state: &t.state, now: 1000, force: true }, None, &NoRead).unwrap();
    assert_eq!(work::load(&t.root, &dev).unwrap().len(), 1, "the taken one is work; the dropped one is not");
    // Bounded: not before every (1d), and not while the records are as they were.
    assert!(scout::run(&t.root, &t.state, &a, "cpt", 1000 + 3600, &rule).unwrap().is_empty());
    assert_eq!(a.0.lock().unwrap().len(), 1);
    // The work the intake opened is a record too: a day later the next run is due.
    scout::run(&t.root, &t.state, &a, "cpt", 1000 + 2 * day, &rule).unwrap();
    assert_eq!(a.0.lock().unwrap().len(), 2);
    assert!(scout::run(&t.root, &t.state, &a, "cpt", 1000 + 4 * day, &rule).unwrap().is_empty(), "records unchanged: not asked");
    assert_eq!(a.0.lock().unwrap().len(), 2);
    // No repeats: while the work the taken one became is open, its records changing does not
    // bring it back; the dropped one comes back when its records changed.
    t.write("dev/work/failures/m3.md", "m3: test_x failed on linux again");
    let out = scout::run(&t.root, &t.state, &a, "cpt", 1000 + 6 * day, &rule).unwrap();
    assert_eq!(out[0].proposed, ["s4"], "{out:?}");
    let again = scout::list(&t.root, &t.state).unwrap();
    assert_eq!(again[0]["title"], "Relax the checks");
    assert!(out[0].refused.iter().any(|r| r.starts_with("Fix the flaky test") && r.contains("open item")), "{out:?}");
    assert!(a.0.lock().unwrap()[2].contains("- Relax the checks (dropped)"));
    // Its work ended (rejected here): with its records changed, it is proposed again, beside the first.
    let place = work::place(Some(&dev), &t.root.join("dev")).unwrap();
    let w = work::load(&t.root, &dev).unwrap().into_values().next().unwrap();
    work::deliver(&place, &w.id, "done", "person:test").unwrap();
    work::verdict(&place, &w.id, work::Verdict::Reject, "not this way", "person:test").unwrap();
    t.write("dev/work/failures/m3.md", "m3: test_x failed on linux a third time");
    let out = scout::run(&t.root, &t.state, &a, "cpt", 1000 + 8 * day, &rule).unwrap();
    assert_eq!((out[0].proposed.clone(), out[0].taken.clone()), (vec!["s5".to_owned()], vec!["s5".to_owned()]), "{out:?}");
    assert!(out[0].refused.iter().any(|r| r.starts_with("Speed up the build") && r.contains("open item")), "no work yet: open");
    assert_eq!(fs::read_dir(t.root.join("dev/inbox/issues")).unwrap().count(), 3);
    // A person's own issue with the same title is an open item too.
    t.write("dev/inbox/issues/mine.md", "# Relax the checks!\nI wrote this one.");
    t.write("dev/work/failures/m3.md", "m3: a fourth time");
    scout::decide(&t.root, &t.state, &dev, "s4", Decide::Drop, "person:test").unwrap();
    let out = scout::run(&t.root, &t.state, &a, "cpt", 1000 + 10 * day, &rule).unwrap();
    assert!(out[0].refused.iter().any(|r| r.starts_with("Relax the checks") && r.contains("issues/mine.md")), "{out:?}");
    // A hold stops it; the log has ids and hashes, not the text.
    cpt::autonomy::hold(&t.root, &t.state, "source:dev/scout", "quiet", "person:test").unwrap();
    t.write("dev/work/failures/m4.md", "m4");
    assert!(scout::run(&t.root, &t.state, &a, "cpt", 1000 + 12 * day, &rule).unwrap().is_empty());
    let log = serde_json::to_string(&cpt::audit::read(&t.root, None, None).unwrap()).unwrap();
    assert!(log.contains("\"scout-proposed\"") && log.contains("\"scout-taken\"") && log.contains("\"scout-dropped\""));
    assert!(!log.contains("flaky") && !log.contains("Relax the"), "no text of proposals in the log");
}

/// The other two ways a proposal is decided: `cpt intake scout take|drop` (a program: only a
/// live dispatch rule of source `<c>/scout`, never for the person's) and an answer in the queue.
#[test]
fn a_proposal_is_taken_by_the_command_with_a_rule_and_dropped_from_the_queue() {
    tree::no_own_config("scout");
    let t = T::new();
    t.labels(&[("dev", DEV)]);
    t.write("dev/work/failures/m3.md", "m3: test_x failed on linux");
    let a = Scout(Mutex::new(Vec::new()));
    let out = scout::run(&t.root, &t.state, &a, "cpt", 1000, &|_, _| None).unwrap();
    assert_eq!(out[0].proposed, ["s1", "s2"], "{out:?}");
    let run = |args: &[&str]| {
        let o = t.cpt("").args(["intake", "scout"]).args(args).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    // A program, with no rule: the person's.
    let (ok, all) = run(&["take", "dev", "s1"]);
    assert!(!ok && all.contains("person"), "{all}");
    fs::write(
        t.config.join("autonomy.toml"),
        "owner = \"P\"\n[[rule]]\ndecision = \"dispatch\"\ncompartment = \"dev\"\nsource = \"dev/scout\"\nmode = \"live\"\n",
    )
    .unwrap();
    let (ok, all) = run(&["take", "dev", "s1"]);
    assert!(ok && all.contains("\"taken\""), "{all}");
    assert_eq!(fs::read_dir(t.root.join("dev/inbox/issues")).unwrap().count(), 1);
    // The rule does not take the person's (it names the checks).
    let (ok, all) = run(&["take", "dev", "s2"]);
    assert!(!ok && all.contains("person's"), "{all}");
    // In the queue it waits as a dispatch question; the person drops it there.
    let qs = cpt::queue::sync(&t.root, &t.state, 1000).unwrap();
    let q = qs.iter().find(|q| q.subject == "scout:dev:s2").expect("asked in the queue");
    assert_eq!((q.decision.as_str(), q.options.clone()), ("dispatch", vec!["take".to_owned(), "drop".to_owned()]));
    assert!(!qs.iter().any(|q| q.subject == "scout:dev:s1" && q.state == cpt::queue::State::Open), "a taken one is not asked");
    cpt::queue::answer(&t.root, &t.state, &t.config, &q.id, "drop", "", "person:test", "terminal", 1000).unwrap();
    let l = scout::list(&t.root, &t.state).unwrap();
    assert!(l.iter().any(|p| p["id"] == "s2" && p["state"] == "dropped" && p["decided_by"] == "person:test"), "{l:?}");
    assert_eq!(fs::read_dir(t.root.join("dev/inbox/issues")).unwrap().count(), 1, "dropped: nothing put");
}

#[test]
fn labels_check_the_scout() {
    let parse = |l: &str| cpt::label::Label::parse(&format!("compartment = \"dev\"\n{l}"));
    assert!(parse(DEV).is_ok());
    assert!(parse(&DEV.replace("write = []", "write = [\"work\"]")).unwrap_err().contains("only reads"));
    assert!(parse(&DEV.replace("into = \"issues\"", "into = \"mail\"")).unwrap_err().contains("drop source"));
    assert!(parse(&DEV.replace("daily = 2", "daily = 50")).unwrap_err().contains("daily"));
    assert!(parse(&DEV.replace("work/failures", "inbox/issues")).unwrap_err().contains("not inbox"));
    assert!(parse(&format!("{DEV}every = \"5m\"\n")).unwrap_err().contains("1h"));
    // The software-factory kit's label: off as given; uncommented, a scout cpt takes.
    let kit: toml::Table = toml::from_str(include_str!("../kits/software-factory/kit.toml")).unwrap();
    let label = kit["request"]["label"].as_str().unwrap().replace("filled-by-cpt-kit-status", &"0".repeat(64));
    let parse = |l: &str| cpt::label::Label::parse(&format!("compartment = \"dev\"\n{l}"));
    assert!(parse(&label).unwrap().scout.is_none(), "off until the person turns it on");
    let start = label.find("# [scout]\n").expect("the kit shows its [scout]");
    let (head, tail) = label.split_at(start);
    let mut on = head.to_owned();
    let mut lines = tail.lines();
    for l in lines.by_ref() {
        match l.strip_prefix("# ") {
            Some(x) => on.push_str(&format!("{x}\n")),
            None => {
                on.push_str(&format!("{l}\n"));
                break;
            }
        }
    }
    on.extend(lines.map(|l| format!("{l}\n")));
    let s = parse(&on).unwrap().scout.expect("uncommented, it is on");
    assert_eq!((s.role.as_str(), s.into.as_str(), s.daily), ("scout", "issues", 3));
}

#[test]
fn only_a_person_can_expand_the_scout() {
    let label = format!("compartment = \"dev\"\n{DEV}");
    let off = label.split_once("[scout]").unwrap().0;
    let wider = cpt::label::widens;
    assert_eq!(wider(off, &label).as_deref(), Some("scout"));
    assert_eq!(wider(&label, off), None);
    for expanded in [
        label.replace("daily = 2", "daily = 3"),
        format!("{label}every = \"1h\"\n"),
        label.replace("work/failures", "work"),
        label.replace("[\"checks\"]", "[]"),
    ] {
        assert_eq!(wider(&label, &expanded).as_deref(), Some("scout"), "{expanded}");
    }
    let narrower = label.replace("daily = 2", "daily = 1").replace("[\"work/failures\"]", "[]").replace("[\"checks\"]", "[\"checks\", \"test\"]");
    assert_eq!(wider(&label, &format!("{narrower}every = \"2d\"\n")), None);
}

#[test]
fn pending_proposals_keep_original_and_current_reservations() {
    tree::no_own_config("scout-reservations");
    let t = T::new();
    t.labels(&[("dev", DEV)]);
    t.write("dev/work/failures/m3.md", "m3: test_x failed on linux");
    let dev = CompartmentId::new("dev").unwrap();
    let agent = Scout(Mutex::new(Vec::new()));
    scout::run(&t.root, &t.state, &agent, "cpt", 1000, &|_, _| None).unwrap();
    t.labels(&[("dev", &DEV.replace("checks", "flaky"))]);
    let pending = scout::waiting(&t.root, &t.state).unwrap();
    assert_eq!(pending.len(), 2);
    for (_, p) in pending {
        assert!(p.person.is_some());
        assert!(scout::decide(&t.root, &t.state, &dev, &p.id, Decide::Take, "policy:r-test").unwrap_err().contains("person's"));
    }
    t.labels(&[("dev", &DEV.replace("daily = 2", "daily = 0"))]);
    assert!(scout::decide(&t.root, &t.state, &dev, "s1", Decide::Take, "person:test").unwrap_err().contains("daily"));
    t.labels(&[("dev", DEV)]);
    scout::decide(&t.root, &t.state, &dev, "s1", Decide::Take, "person:test").unwrap();
}

#[test]
fn invalid_schedule_stops_only_the_scout_but_invalid_authority_still_rejects_the_label() {
    tree::no_own_config("scout-schedule");
    let t = T::new();
    let agent = Scout(Mutex::new(Vec::new()));
    for bad in [DEV.replace("daily = 2", "daily = 0"), format!("{DEV}every = \"5m\"\n")] {
        t.labels(&[("dev", &bad)]);
        let found = cpt::locate(&t.root.join("dev"), &t.root).unwrap();
        assert!(matches!(found.location, cpt::Location::Compartment { .. }));
        let repaired = format!("compartment = \"dev\"\npersonal = true\n{DEV}");
        assert!(cpt::label::check(&t.root, "dev", &repaired, &|_| true).unwrap_err().to_string().contains("personal"));
        let rows = scout::run(&t.root, &t.state, &agent, "cpt", 1000, &|_, _| panic!("no rule")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, "error");
        assert!(rows[0].error.as_ref().unwrap().contains("[scout]"));
        assert!(agent.0.lock().unwrap().is_empty());
    }
    for bad in
        [DEV.replace("shell = false", "shell = true"), DEV.replace("work/failures", "inbox/issues"), DEV.replace("into = \"issues\"", "into = \"missing\"")]
    {
        t.labels(&[("dev", &bad)]);
        assert!(cpt::locate(&t.root.join("dev"), &t.root).is_err());
    }
}

#[test]
fn scoped_poll_reports_only_the_selected_scout_and_fails_on_bad_timing() {
    let t = T::new();
    let bad = DEV.replace("daily = 2", "daily = 0");
    t.labels(&[("dev", &bad), ("other", &bad), ("quiet", "")]);
    let poll = |name| t.cpt("").args(["intake", "poll", "--compartment", name]).output().unwrap();
    let quiet = poll("quiet");
    assert!(quiet.status.success(), "{}", String::from_utf8_lossy(&quiet.stderr));
    let output: Value = serde_json::from_slice(&quiet.stdout).unwrap();
    assert_eq!(output["scouted"], serde_json::json!([]));
    assert_eq!(output.get("autonomy"), Some(&Value::Null));
    let dev = poll("dev");
    assert_eq!(dev.status.code(), Some(1), "{}", String::from_utf8_lossy(&dev.stderr));
    let output: Value = serde_json::from_slice(&dev.stdout).unwrap();
    let rows = output["scouted"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["compartment"], "dev");
    assert!(rows[0]["error"].as_str().unwrap().contains("daily"));
    assert!(String::from_utf8_lossy(&dev.stderr).contains("scouted"));
    assert!(!poll("unknown").status.success());
}
