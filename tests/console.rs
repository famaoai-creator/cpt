//! The person's console: a cpt run by the console the person granted at a terminal acts
//! for the person; nothing else does (another parent, a wrong or expired secret, no grant).
#![cfg(unix)]

use serde_json::json;
use std::fs;
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn tree() -> T {
    let t = T::new();
    t.label("company-a", "company-a", "allow = [\"claude\"]\n");
    t
}

/// A grant for `pid` as `cpt console grant` keeps it (made here: no terminal in tests).
fn plant(t: &T, id: &str, pid: u32, expires_in: i64) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let g = json!({ "id": id, "sha256": cpt::audit::sha256_hex(SECRET.as_bytes()), "pid": pid, "pid_started": cpt::life::process_started(pid),
                    "root": t.root, "by": "person:t", "created": now, "expires": now + expires_in });
    fs::create_dir_all(t.state.join("console-grants")).unwrap();
    fs::write(t.state.join(format!("console-grants/{id}.json")), g.to_string()).unwrap();
}

fn cpt(t: &T, args: &[&str], grant: Option<&str>) -> std::process::Output {
    let mut c = tree::cpt();
    c.args(args)
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", t.root.parent().unwrap())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(g) = grant {
        c.env("CPT_CONSOLE_GRANT", g);
    }
    c.output().unwrap()
}

fn changed(t: &T) {
    // First use accepts what is there; then the operator changes a file.
    assert!(cpt(t, &["ext", "status"], None).status.success());
    fs::write(t.config.join("models.toml"), "[model.\"x\"]\ncontext = 1000\n").unwrap();
    let st: serde_json::Value = serde_json::from_slice(&cpt(t, &["ext", "status"], None).stdout).unwrap();
    assert_eq!(st["accepted"], false);
}

#[test]
fn the_granted_console_acts_for_the_person() {
    let t = tree();
    changed(&t);
    let token = format!("g-0a1b.{SECRET}");
    // Without a grant, not a person (no terminal here).
    let o = cpt(&t, &["ext", "accept"], None);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("for a person"), "{}", String::from_utf8_lossy(&o.stderr));
    // A grant for this test process: the cpt it runs is the person's.
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let o = cpt(&t, &["ext", "accept"], Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let st: serde_json::Value = serde_json::from_slice(&cpt(&t, &["ext", "status"], None).stdout).unwrap();
    assert_eq!(st["accepted"], true);
    let list: serde_json::Value = serde_json::from_slice(&cpt(&t, &["console", "list"], Some(&token)).stdout).unwrap();
    assert_eq!(list["this"], true);
    assert_eq!(list["items"][0]["grant"], "g-0a1b");
}

#[test]
fn nothing_else_acts_for_the_person() {
    let t = tree();
    changed(&t);
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let refused = |o: std::process::Output| !o.status.success() && String::from_utf8_lossy(&o.stderr).contains("for a person");
    // A wrong secret, an id that is not a grant.
    assert!(refused(cpt(&t, &["ext", "accept"], Some("g-0a1b.ffff"))));
    assert!(refused(cpt(&t, &["ext", "accept"], Some(&format!("g-0a1c.{SECRET}")))));
    // The right secret, but the console did not run this cpt itself (a shell between).
    let o = Command::new("/bin/sh")
        .args(["-c", "\"$0\" ext accept; exit $?"])
        .arg(env!("CARGO_BIN_EXE_cpt"))
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", format!("g-0a1b.{SECRET}"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(refused(o), "only the granted process's own children");
    // Under an agent session, never.
    let mut c = tree::cpt();
    c.args(["ext", "accept"])
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", format!("g-0a1b.{SECRET}"))
        .env("CPT_RUN", "r-1")
        .stdin(Stdio::null());
    assert!(!c.output().unwrap().status.success());
    // Expired.
    plant(&t, "g-0a1d", std::process::id(), -1);
    assert!(refused(cpt(&t, &["ext", "accept"], Some(&format!("g-0a1d.{SECRET}")))));
    // For another tree.
    let other = tree();
    plant(&other, "g-0a1e", std::process::id(), 3600);
    fs::copy(other.state.join("console-grants/g-0a1e.json"), t.state.join("console-grants/g-0a1e.json")).unwrap();
    assert!(refused(cpt(&t, &["ext", "accept"], Some(&format!("g-0a1e.{SECRET}")))));
    // Grant bound to a tree does not act outside any tree (cwd outside managed tree).
    let outside = tempfile::tempdir().unwrap();
    let o = tree::cpt()
        .args(["ext", "accept"])
        .current_dir(outside.path())
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", t.root.parent().unwrap())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", format!("g-0a1b.{SECRET}"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(refused(o), "a grant for one tree must not act outside it");
    // A forged secret with a valid grant id cannot revoke another grant.
    let o = cpt(&t, &["console", "revoke", "g-0a1b"], Some("g-0a1b.ffff"));
    assert!(!o.status.success(), "forged grant token must not revoke");
    assert!(t.state.join("console-grants/g-0a1b.json").is_file());
    // A session cannot list console grants.
    let o = tree::cpt()
        .args(["console", "list"])
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_SESSION", "company-a")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!o.status.success(), "session must not list console grants");
    // A grant is not made without a person at a terminal.
    let o = cpt(&t, &["console", "grant", "--pid", &std::process::id().to_string()], None);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("person at a terminal"));
}

fn send(t: &T, args: &[&str], input: &serde_json::Value, grant: Option<&str>) -> std::process::Output {
    use std::io::Write;
    let mut c = tree::cpt();
    c.args(args)
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", t.root.parent().unwrap())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(g) = grant {
        c.env("CPT_CONSOLE_GRANT", g);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    ch.wait_with_output().unwrap()
}

#[test]
fn the_person_changes_a_label_through_cpt() {
    let t = tree();
    fs::write(
        t.config.join("connections.toml"),
        "[b-sonnet]\nkind = \"llm\"\nagent = \"claude\"\nmodel = \"claude-sonnet-5-5\"\nmodels = [\"claude-sonnet-5-5\"]\n",
    )
    .unwrap();
    let token = format!("g-0a1b.{SECRET}");
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let shown: serde_json::Value = serde_json::from_slice(&cpt(&t, &["label", "show"], None).stdout).unwrap();
    let was = shown["items"][0]["sha256"].as_str().unwrap().to_owned();
    let new =
        "compartment = \"company-a\"\nallow = [\"claude\", \"b-sonnet\"]\n\n[role.reviewer]\nllms = [\"b-sonnet\"]\nwrite = [\"review\"]\nshell = false\n";
    // Not without the person.
    let o = send(&t, &["label", "set", "company-a"], &json!({ "text": new, "was": was }), None);
    assert!(!o.status.success());
    // What does not hold is not written.
    for (text, why) in [
        ("compartment = \"company-z\"\nallow = []\n", "compartment"),
        ("compartment = \"company-a\"\nallow = [\"nowhere\"]\n", "not defined"),
        ("compartment = \"company-a\"\nallow = [\"claude\"]\n[role.r]\nllms = [\"codex\"]\n", "not in allow"),
    ] {
        let o = send(&t, &["label", "set", "company-a"], &json!({ "text": text, "was": was }), Some(&token));
        assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains(why), "{why}: {}", String::from_utf8_lossy(&o.stderr));
    }
    let o = send(&t, &["label", "set", "company-a"], &json!({ "text": new, "was": "00" }), Some(&token));
    assert!(String::from_utf8_lossy(&o.stderr).contains("changed since it was read"));
    let o = send(&t, &["label", "set", "company-a"], &json!({ "text": new, "was": was }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(fs::read_to_string(t.root.join("company-a/.label.toml")).unwrap(), new);
    let log = fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert!(log.contains("label-changed"), "recorded");
    // The contracts and windows, as cpt sees them.
    let c: serde_json::Value = serde_json::from_slice(&cpt(&t, &["connections"], None).stdout).unwrap();
    let b = c["items"].as_array().unwrap().iter().find(|x| x["name"] == "b-sonnet").unwrap();
    assert_eq!((b["model"].as_str(), b["builtin"].as_bool()), (Some("claude-sonnet-5-5"), Some(false)));
    let ok: serde_json::Value =
        serde_json::from_slice(&send(&t, &["connections", "check"], &json!({ "text": "[claude]\nkind = \"llm\"\n" }), None).stdout).unwrap();
    assert_eq!(ok["ok"], false, "a built-in name is not defined");
    let m: serde_json::Value = serde_json::from_slice(&cpt(&t, &["models"], None).stdout).unwrap();
    assert!(m["builtin"].as_array().unwrap().iter().any(|x| x["model"] == "claude-sonnet-5-5"));
}

#[test]
fn the_person_keeps_an_agenda_per_compartment() {
    let t = tree();
    fs::create_dir_all(t.root.join("company-b")).unwrap();
    fs::write(t.root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n").unwrap();
    fs::create_dir_all(t.root.join("company-a/shared")).unwrap();
    fs::write(
        t.root.join(".cpt-agreements.toml"),
        "[[agreement]]\nid = \"nda\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"shared\"\nuntil = \"2099-01-31\"\n",
    )
    .unwrap();
    let token = format!("g-0a1b.{SECRET}");
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let run = |args: &[&str]| -> Result<serde_json::Value, String> {
        let o = cpt(&t, args, Some(&token));
        if o.status.success() {
            Ok(serde_json::from_slice(&o.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&o.stderr).into_owned())
        }
    };
    // Not without the person.
    assert!(!cpt(&t, &["agenda", "add", "--compartment", "company-a", "--title", "x", "--at", "2026-12-24"], None).status.success());
    // What does not hold is refused.
    for (args, why) in [
        (vec!["--compartment", "company-z", "--title", "x", "--at", "2026-12-24"], "no compartment"),
        (vec!["--compartment", "company-a", "--title", "x", "--at", "2026-12-24T09:00"], "zone"),
        (vec!["--compartment", "company-a", "--title", "x", "--at", "2026-12-24", "--end", "2026-12-23"], "ends before"),
        (vec!["--compartment", "company-a", "--title", "x", "--at", "2026-12-24", "--ref", "work:w9"], "no work w9"),
        (vec!["--compartment", "company-a", "--title", "x", "--at", "2026-12-24", "--kind", "party"], "kind"),
    ] {
        let mut a = vec!["agenda", "add"];
        a.extend(args);
        let e = run(&a).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
    let late = run(&["agenda", "add", "--compartment", "company-a", "--title", "見積もりの回答", "--at", "2020-01-10", "--ref", "case:estimate"]).unwrap();
    assert_eq!((late["overdue"].as_bool(), late["state"].as_str()), (Some(true), Some("open")));
    let meet = run(&[
        "agenda",
        "add",
        "--compartment",
        "company-b",
        "--title",
        "定例",
        "--kind",
        "event",
        "--at",
        "2099-01-05T10:00+09:00",
        "--end",
        "2099-01-05T11:00+09:00",
    ])
    .unwrap();
    assert_eq!(meet["start_unix"], 4_071_258_000i64, "10:00 at +09:00 is 01:00 UTC");
    let (a, b) = (late["id"].as_str().unwrap().to_owned(), meet["id"].as_str().unwrap().to_owned());
    // The person sees both compartments (and the agreement's end in each); a session its own only.
    let all = run(&["agenda", "--to", "2099-12-31"]).unwrap();
    let ids: Vec<&str> = all["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&a.as_str()) && ids.contains(&b.as_str()) && ids.iter().filter(|i| **i == "agreement:nda").count() == 2, "{ids:?}");
    let mut c = tree::cpt();
    c.args(["agenda", "--to", "2099-12-31"])
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_SESSION", "company-b")
        .stdin(Stdio::null());
    let o = c.output().unwrap();
    let own: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&o.stderr)));
    assert!(own["items"].as_array().unwrap().iter().all(|i| i["compartment"] == "company-b"), "{own}");
    c.args(["--compartment", "company-a"]);
    assert!(!c.output().unwrap().status.success(), "a session does not read another compartment's agenda");
    // Changes are kept, not overwritten.
    let changed = run(&["agenda", "change", &a, "--title", "見積もりの回答（再）", "--at", "2099-02-01"]).unwrap();
    assert_eq!((changed["title"].as_str(), changed["overdue"].as_bool()), (Some("見積もりの回答（再）"), Some(false)));
    assert!(run(&["agenda", "cancel", &a]).unwrap_err().contains("--reason"));
    run(&["agenda", "done", &a]).unwrap();
    let back = run(&["agenda", "reopen", &a]).unwrap();
    let events: Vec<&str> = back["history"].as_array().unwrap().iter().map(|h| h["event"].as_str().unwrap()).collect();
    assert_eq!(events, ["agenda-add", "agenda-change", "agenda-done", "agenda-reopen"]);
    run(&["agenda", "cancel", &b, "--reason", "中止"]).unwrap();
    let open = run(&["agenda", "--to", "2099-12-31"]).unwrap();
    assert!(!open["items"].as_array().unwrap().iter().any(|i| i["id"] == b.as_str()), "cancelled: out of the default view");
    // A program set up in one compartment's folder reads that compartment's agenda.
    let mut here = tree::cpt();
    here.args(["agenda", "--here", "--to", "2099-12-31", "--all"])
        .current_dir(t.root.join("company-b"))
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::null());
    let o = here.output().unwrap();
    let mine: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&o.stderr)));
    assert!(mine["items"].as_array().unwrap().iter().all(|i| i["compartment"] == "company-b"), "{mine}");
    assert!(mine["items"].as_array().unwrap().iter().any(|i| i["id"] == b.as_str()));
    here.current_dir(&t.root);
    assert!(!here.output().unwrap().status.success(), "--here outside a compartment's folder");
    let closed = run(&["agenda", "--to", "2099-12-31", "--all"]).unwrap();
    assert!(closed["items"].as_array().unwrap().iter().any(|i| i["id"] == b.as_str() && i["state"] == "cancelled"));
    assert!(fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap().contains("agenda-cancel"));
}

#[test]
fn a_dropped_calendar_waits_on_the_person_in_the_agenda_and_the_queue() {
    let t = tree();
    fs::write(t.root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = [\"claude\"]\n[intake.cal]\nkind = \"drop\"\n[intake.cal.agenda]\n")
        .unwrap();
    fs::create_dir_all(t.root.join("company-a/inbox/cal")).unwrap();
    fs::write(
        t.root.join("company-a/inbox/cal/a.ics"),
        "BEGIN:VEVENT\nUID:x1\nSUMMARY:Kickoff\nDTSTART:20991208T010000Z\nDTEND:20991208T020000Z\nEND:VEVENT\n",
    )
    .unwrap();
    let token = format!("g-0a1c.{SECRET}");
    plant(&t, "g-0a1c", std::process::id(), 3600);
    let json = |o: std::process::Output| -> serde_json::Value {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    };
    // `first` defaults to a baseline for pull sources only; a drop folder lands what is in it.
    json(cpt(&t, &["intake", "poll", "--now", "--no-run"], None));
    let a = json(cpt(&t, &["agenda", "--to", "2099-12-31"], None));
    assert!(a["items"].as_array().unwrap().is_empty(), "{a}");
    let p = &a["proposals"][0];
    assert_eq!((p["action"].as_str(), p["title"].as_str(), p["start"].as_str()), (Some("add"), Some("Kickoff"), Some("2099-12-08T01:00:00Z")));
    let q = json(cpt(&t, &["queue"], None));
    assert!(q.to_string().contains(&format!("agenda:company-a:{}", p["id"].as_str().unwrap())), "{q}");
    // Not without the person.
    let pid = p["id"].as_str().unwrap();
    assert!(!cpt(&t, &["agenda", "accept", pid], None).status.success());
    let e = json(cpt(&t, &["agenda", "accept", pid, "--title", "キックオフ"], Some(&token)));
    assert_eq!((e["title"].as_str(), e["start"].as_str()), (Some("キックオフ"), Some("2099-12-08T01:00:00Z")));
    let a = json(cpt(&t, &["agenda", "--to", "2099-12-31"], None));
    assert!(a["proposals"].as_array().unwrap().is_empty() && a["items"].as_array().unwrap().len() == 1, "{a}");
    let q = json(cpt(&t, &["queue", "list", "--all"], None));
    let subject = format!("agenda:company-a:{pid}");
    let mine: Vec<&serde_json::Value> = q["items"].as_array().unwrap().iter().filter(|x| x["subject"] == subject.as_str()).collect();
    assert!(!mine.is_empty() && mine.iter().all(|x| x["state"] != "open"), "the question closes: {q}");
}

#[test]
fn a_face_asks_cpt_what_a_label_would_widen_before_the_person_sets_it() {
    let t = tree();
    let before = fs::read_to_string(t.root.join("company-a/.label.toml")).unwrap();
    let ask = |text: &str| -> serde_json::Value {
        let o = send(&t, &["label", "check", "company-a"], &json!({ "text": text }), None);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    };
    // Read only, and without the person: it writes nothing.
    let wider = ask("compartment = \"company-a\"\nallow = [\"claude\", \"codex\"]\n");
    assert_eq!(wider["ok"], true);
    assert!(wider["widens"].as_str().is_some_and(|w| !w.is_empty()), "{wider}");
    assert_eq!(fs::read_to_string(t.root.join("company-a/.label.toml")).unwrap(), before);
    // The same text: nothing wider.
    assert!(ask(&before)["widens"].is_null());
    // What set would refuse, check refuses with the same reason.
    let bad = ask("compartment = \"company-z\"\nallow = []\n");
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().unwrap().contains("compartment"), "{bad}");
}

#[test]
fn the_agents_and_their_choices_come_from_cpt() {
    let t = tree();
    fs::write(t.config.join("models.toml"), "[model.\"gpt-6.2\"]\nagent = \"codex\"\ntier = \"deep\"\n").unwrap();
    let v: serde_json::Value = serde_json::from_slice(&cpt(&t, &["agents"], None).stdout).unwrap();
    assert_eq!(v["schema"], "cpt.agents/1");
    let names: Vec<&str> = v["items"].as_array().unwrap().iter().filter_map(|a| a["name"].as_str()).collect();
    assert!(names.contains(&"claude") && names.contains(&"codex"), "{names:?}");
    let codex = v["items"].as_array().unwrap().iter().find(|a| a["name"] == "codex").unwrap();
    assert_eq!(codex["models"][0]["model"], "gpt-6.2");
}

/// `cpt autonomy mode`: the person's, from the console too; only the one key changes, a held
/// rule does not escape its hold by the new id, and a program or a session cannot.
#[test]
fn a_shadow_rule_is_made_live_by_the_person_alone_and_not_while_held() {
    let t = tree();
    let policy = t.config.join("autonomy.toml");
    fs::write(&policy, "# mine\r\nowner = \"t\"\r\n\r\n[[rule]] # dues\r\ndecision = \"agenda\"\r\nmode = \"shadow\" # until March\r\ncompartment = \"company-a\"\r\ndaily = 5 # a day\r\n\r\n[[rule]]\r\ndecision = \"schedule\"\r\n")
        .unwrap();
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let token = format!("g-0a1b.{SECRET}");
    let json = |o: &std::process::Output| -> serde_json::Value {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    };
    let rule = |decision: &str| -> (String, String) {
        let v = json(&cpt(&t, &["autonomy", "show"], None));
        let r = v["policy"]["rules"].as_array().unwrap().iter().find(|r| r["decision"] == decision).unwrap().clone();
        (r["id"].as_str().unwrap().to_owned(), r["mode"].as_str().unwrap().to_owned())
    };
    let (id, mode) = rule("agenda");
    assert_eq!(mode, "shadow");
    // No grant: a program, refused; nothing changed.
    let before = fs::read_to_string(&policy).unwrap();
    assert!(!cpt(&t, &["autonomy", "mode", &id, "live"], None).status.success());
    // Held: the hold would be left behind with the old id.
    let scope = format!("rule:{id}");
    assert!(cpt(&t, &["hold", &scope, "--reason", "looking"], None).status.success());
    let o = cpt(&t, &["autonomy", "mode", &id, "live"], Some(&token));
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("is held (looking)"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(fs::read_to_string(&policy).unwrap(), before);
    assert!(cpt(&t, &["unhold", &scope], Some(&token)).status.success());
    // The person: the one key, comments and the other rule as they were.
    let v = json(&cpt(&t, &["autonomy", "mode", &id, "live"], Some(&token)));
    let (now, mode) = rule("agenda");
    assert_eq!((v["was"].as_str(), v["rule"].as_str(), mode.as_str()), (Some(id.as_str()), Some(now.as_str()), "live"));
    assert!(v["changed"] == true && v["kept_in_shadow_by"].is_null() && now != id, "{v}");
    let text = fs::read_to_string(&policy).unwrap();
    assert_eq!(text, before.replace("mode = \"shadow\" # until", "mode = \"live\" # until"), "one word of the file, its line ends as they were");
    assert_eq!((text.matches("mode = \"live\"").count(), rule("schedule").1.as_str()), (1, "shadow"));
    // And back: the id it had. A rule that is not there is said so.
    assert_eq!(json(&cpt(&t, &["autonomy", "mode", &now, "shadow"], Some(&token)))["rule"], id.as_str());
    assert_eq!(json(&cpt(&t, &["autonomy", "mode", &id, "shadow"], Some(&token)))["changed"], false);
    let o = cpt(&t, &["autonomy", "mode", "r-000000000000", "live"], Some(&token));
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("no rule r-000000000000"));
    // A live rule behind a shadow one of the same decision is told so; the shadow one can be
    // taken out, by the person alone and not while held, and the rest stays as it was.
    let whole = fs::read_to_string(&policy).unwrap();
    let v = json(&cpt(&t, &["autonomy", "allow", "schedule", "--compartment", "company-a", "--live"], Some(&token)));
    let first = rule("schedule").0;
    assert!(v["kept_in_shadow_by"].as_str().is_some_and(|k| k.contains(&first)), "{v}");
    let added = v["rule"].as_str().unwrap().to_owned();
    assert!(!cpt(&t, &["autonomy", "remove", &added], None).status.success());
    let scope = format!("rule:{added}");
    assert!(cpt(&t, &["hold", &scope, "--reason", "looking"], None).status.success());
    assert!(!cpt(&t, &["autonomy", "remove", &added], Some(&token)).status.success());
    assert!(cpt(&t, &["unhold", &scope], Some(&token)).status.success());
    let v = json(&cpt(&t, &["autonomy", "remove", &added], Some(&token)));
    assert_eq!((v["schema"].as_str(), v["removed"].as_bool()), (Some("cpt.autonomy-remove/1"), Some(true)), "{v}");
    assert_eq!(fs::read_to_string(&policy).unwrap().trim_end(), whole.trim_end());
    assert!(!cpt(&t, &["autonomy", "remove", &added], Some(&token)).status.success());
    // The same rule again is not proposed: it would change nothing, twice.
    let config = t.config.clone();
    let again = cpt::proposal::propose_policy(
        &t.root,
        &config,
        &t.state,
        &cpt::CompartmentId::new("company-a").unwrap(),
        "[[rule]]\ndecision = \"schedule\"\n",
        "w",
        "program",
        1,
    );
    assert!(again.unwrap_err().contains("already"));
    let o = cpt(&t, &["audit", "show", "-n", "50"], None);
    let log = String::from_utf8_lossy(&o.stdout);
    assert!(log.contains("policy-changed"), "{log}");
}

/// What the console's panels for making full use of cpt offer: with the grant each gets past
/// "a person at a terminal" to the thing itself (which is not there), without it none does.
#[test]
fn the_grant_reaches_what_the_console_offers_and_nothing_does_without_it() {
    let t = tree();
    fs::write(t.config.join("autonomy.toml"), "owner = \"t\"\n").unwrap();
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let token = format!("g-0a1b.{SECRET}");
    for args in [
        &["autonomy", "mode", "r-000000000000", "live"][..],
        &["autonomy", "remove", "r-000000000000"],
        &["matter", "abandon", "company-a/m1", "--reason", "x"],
        &["knowledge", "promote", "company-a", "n.md"],
        &["mcp", "revoke", "x-0a1b"],
        &["act", "settle", "company-a/a1", "made", "--reason", "looked"],
    ] {
        let o = cpt(&t, args, Some(&token));
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(!said.contains("people_only") && !said.contains("\"kind\":\"usage\""), "{args:?}: {said}");
        let o = cpt(&t, args, None);
        assert!(!o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stdout));
    }
}

/// A work decided where it was looked at (`cpt work review`) leaves its question in the queue
/// with who decided and how: what counts what the person decides reads it there.
#[test]
fn a_work_reviewed_outside_the_queue_closes_its_question_with_the_verdict() {
    use cpt::work;
    let t = tree();
    plant(&t, "g-0a1b", std::process::id(), 3600);
    let token = format!("g-0a1b.{SECRET}");
    let place = work::Place { root: t.root.clone(), dir: t.root.join("company-a"), compartment: cpt::CompartmentId::new("company-a").unwrap() };
    let id = work::open(&place, "report", vec![work::Criterion::Ask("is it right".into())], "person:t").unwrap();
    work::deliver(&place, &id, "", "agent").unwrap();
    let find = |state: cpt::queue::State| cpt::queue::sync(&t.root, &t.state, cpt::clock::now_unix()).unwrap().into_iter().find(|q| q.state == state);
    assert_eq!(find(cpt::queue::State::Open).expect("it waits").subject, format!("work:company-a:{id}"));
    let mut c = tree::cpt();
    let o = c
        .args(["work", "review", &id, "--verdict", "rework", "--note", "say why"])
        .current_dir(t.root.join("company-a"))
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", &token)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let a = find(cpt::queue::State::Closed).expect("closed").answer.unwrap();
    assert!(a.word == "rework" && a.by.starts_with("person"), "{a:?}");
}

#[test]
fn only_the_named_regular_grant_is_usable_or_listed() {
    let t = tree();
    let dir = t.state.join("console-grants");
    plant(&t, "g-a1", std::process::id(), 3600);
    let original = dir.join("g-a1.json");
    let bytes = fs::read(&original).unwrap();
    let valid: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    fs::write(dir.join("g-a2.json"), &bytes).unwrap();
    std::os::unix::fs::symlink(&original, dir.join("g-a3.json")).unwrap();
    let backup = dir.join("saved.backup");
    let mut old = valid.clone();
    old["expires"] = json!(0);
    fs::write(&backup, old.to_string()).unwrap();
    let list = |id: &str| {
        let output = cpt(&t, &["console", "list"], Some(&format!("{id}.{SECRET}")));
        assert!(output.status.success());
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(list("g-a2")["this"], false);
    assert_eq!(list("g-a3")["this"], false);
    assert_eq!(list("g-a1")["items"].as_array().unwrap().len(), 1);
    assert!(backup.exists(), "cleanup must leave unrelated files alone");
    assert_eq!(list("g-a1")["this"], true);
    for (field, value) in [
        ("id", json!("g-a2")),
        ("created", json!(valid["created"].as_u64().unwrap() + 1800)),
        ("expires", json!(valid["created"].as_u64().unwrap() + 24 * 3600 + 1)),
        ("pid_started", json!("wrong-start")),
    ] {
        let mut changed = valid.clone();
        changed[field] = value;
        fs::write(&original, changed.to_string()).unwrap();
        let view = list("g-a1");
        assert_eq!(view["this"], false, "{field}");
        assert_eq!(view["items"], json!([]), "{field}");
    }
    let mut huge = bytes.clone();
    huge.resize(128 * 1024, b' ');
    fs::write(&original, huge).unwrap();
    assert_eq!(list("g-a1")["this"], false);
    fs::remove_file(&original).unwrap();
    fs::write(dir.join("record"), bytes).unwrap();
    std::os::unix::fs::symlink(dir.join("record"), &original).unwrap();
    assert_eq!(list("g-a1")["this"], false);
}

#[test]
fn failed_grant_audit_does_not_leave_a_live_record() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("tree");
    let state = d.path().join("state");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(cpt::audit::AUDIT_DIR), "cannot create the audit directory").unwrap();
    let pid = cpt::platform::parents(std::process::id(), 1)[0];
    assert!(cpt::console::grant(&root, &state, pid, 1, "person:test").is_err());
    assert_eq!(fs::read_dir(state.join("console-grants")).unwrap().count(), 0);
}

#[test]
fn a_state_alias_is_ok_but_a_linked_grant_directory_is_not() {
    let t = tree();
    plant(&t, "g-a1", std::process::id(), 3600);
    let alias = t.state.with_file_name("state-alias");
    std::os::unix::fs::symlink(&t.state, &alias).unwrap();
    assert_eq!(cpt::console::list(&alias).len(), 1);
    let dir = t.state.join("console-grants");
    let elsewhere = t.state.join("elsewhere");
    fs::rename(&dir, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    assert!(cpt::console::list(&t.state).is_empty());
    assert!(cpt::console::revoke(Some(&t.root), &t.state, "g-a1", "person:t").is_err());
    let pid = cpt::platform::parents(std::process::id(), 1)[0];
    assert!(cpt::console::grant(&t.root, &t.state, pid, 1, "person:t").is_err());
    assert!(elsewhere.join("g-a1.json").is_file());
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 1);
}

#[test]
fn concurrent_revocations_end_the_grant_once() {
    let t = tree();
    plant(&t, "g-a1", std::process::id(), 3600);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let revoke = || {
            start.wait();
            cpt::console::revoke(Some(&t.root), &t.state, "g-a1", "person:t").unwrap()
        };
        let other = s.spawn(revoke);
        assert_ne!(revoke(), other.join().unwrap());
    });
    assert!(cpt::console::list(&t.state).is_empty());
    let log = fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert_eq!(log.matches("console-revoke").count(), 1);
}

#[test]
fn a_live_grant_cannot_outvote_session_evidence_and_recovers_after_exit() {
    let t = tree();
    let pid = std::process::id();
    let c = cpt::CompartmentId::new("company-a").unwrap();
    plant(&t, "g-99", pid, 3600);
    let token = format!("g-99.{SECRET}");
    let admitted = || {
        let output = cpt(&t, &["console", "list"], Some(&token));
        output.status.success() && serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["this"] == true
    };
    assert!(admitted());
    cpt::life::start(&t.root, &c, "r-test", "test", pid).unwrap();
    cpt::life::record_active_launch(&t.state, &t.root, "r-test", pid, None).unwrap();
    assert!(!admitted());
    cpt::life::end(&t.root, "r-test", "hook").unwrap();
    assert!(!admitted(), "early end leaves a live marker");
    let path = t.state.join("active-launches/r-test.json");
    fs::write(&path, b"{").unwrap();
    assert!(!admitted(), "unreadable session evidence");
    // A mismatched start identifies a different process now using that pid.
    cpt::life::record_active_launch(&t.state, &t.root, "r-test", pid, Some("old-start")).unwrap();
    if cpt::life::process_started(pid).is_some() {
        assert!(admitted());
        assert!(!path.exists());
    } else {
        assert!(!admitted());
        cpt::life::clear_active_launch(&t.state, "r-test");
    }
    assert!(cpt::console::revoke(Some(&t.root), &t.state, "g-99", "person:test").unwrap());
    assert!(!admitted());
    cpt::audit::verify(&t.root).unwrap();
}
