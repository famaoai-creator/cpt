//! Loops: a program the OS runs again and again for a compartment; cpt runs it once at a
//! time, stops it on a hold or past its timeout, records it, and tells the person when one
//! stops.
#![cfg(unix)]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;

struct T {
    _t: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let root = base.join("tree");
        fs::create_dir_all(root.join("acme")).unwrap();
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("acme/.label.toml"), "compartment = \"acme\"\n").unwrap();
        let config = base.join("config");
        fs::create_dir_all(&config).unwrap();
        T { root, state: base.join("state"), config, _t: t }
    }

    /// One loop `x`: `sh -c <script>`, and the person's accept of the operator's files.
    fn define(&self, script: &str, extra: &str) {
        let text = format!("[loop.x]\ncompartment = \"acme\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", {:?}, \"{{cpt}}\"]\nevery = \"5m\"\n{extra}", script);
        fs::write(self.config.join("loops.toml"), text).unwrap();
        cpt::ext::accept(Some(&self.root), &self.config, &self.state, "person:test").unwrap();
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let o = tree::cpt().args(args).current_dir(&self.root).env("CPT_STATE_DIR", &self.state).env("CPT_CONFIG_DIR", &self.config).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    fn mark(&self) -> PathBuf {
        self.root.join("ran")
    }
}

fn lines(p: &Path) -> usize {
    fs::read_to_string(p).map(|t| t.lines().count()).unwrap_or(0)
}

#[test]
fn an_external_scheduler_can_run_an_exported_job() {
    let t = T::new();
    t.define("echo done > ran", "");
    let (ok, job, err) = t.cpt(&["loop", "schedule", "x", "export"]);
    assert!(ok, "{err}");
    assert_eq!(job["schema"], "cpt.schedule-job/1");
    assert_eq!(job["every_seconds"], 300);
    assert!(!t.mark().exists());
    // The scheduler has none of this process's cpt variables: only the job's own.
    let mut scheduled = Command::new(job["program"].as_str().unwrap());
    tree::without_cpt_env(&mut scheduled);
    let result = scheduled
        .args(job["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()))
        .current_dir(job["working_directory"].as_str().unwrap())
        .envs(job["environment"].as_object().unwrap().iter().map(|(k, v)| (k, v.as_str().unwrap())))
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(t.mark().is_file());
    for (command, first) in [(vec!["loop", "watch", "schedule", "export"], "loop"), (vec!["intake", "schedule", "export"], "intake")] {
        let (ok, job, err) = t.cpt(&command);
        assert!(ok, "{err}");
        assert_eq!(job["schema"], "cpt.schedule-job/1");
        assert_eq!(job["args"][0], first);
    }
}

#[test]
fn a_loop_runs_as_the_person_accepted_it_and_is_recorded() {
    let t = T::new();
    let mark = t.mark();
    t.define(&format!("echo \"$0\" >> {}", mark.display()), "");
    // Changed after the accept: nothing runs on its own.
    fs::write(t.config.join("loops.toml"), fs::read_to_string(t.config.join("loops.toml")).unwrap() + "# changed\n").unwrap();
    let (ok, _, err) = t.cpt(&["loop", "run", "x"]);
    assert!(!ok && err.contains("cpt ext accept"), "{err}");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();

    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    assert!(ok, "{err}");
    assert_eq!(v["run"]["exit"], 0, "{v}");
    // {cpt} is this cpt.
    assert!(fs::read_to_string(&mark).unwrap().trim().ends_with("cpt"), "{}", fs::read_to_string(&mark).unwrap());
    let (ok, v, _) = t.cpt(&["loop", "status"]);
    assert!(ok, "{v}");
    let item = &v["items"][0];
    assert_eq!(item["record"]["runs"], 1);
    assert!(item["record"]["ok_at"].is_i64() && item["stalled"].is_null(), "{item}");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["tool"] == "cpt loop" && l["event"] == "run" && l["name"] == "x"));

    // A hold stops it: anyone may hold, the run is skipped and says why.
    for scope in ["loop:x", "compartment:acme", "all"] {
        cpt::autonomy::hold(&t.root, &t.state, scope, "pause", "person:test").unwrap();
        let (ok, v, _) = t.cpt(&["loop", "run", "x"]);
        assert!(ok && v["run"]["skipped"].as_str().unwrap().contains(scope), "{v}");
        cpt::autonomy::unhold(&t.root, &t.state, scope, "person:test").unwrap();
    }
    assert_eq!(lines(&mark), 1);

    // The schedule is shown to anyone; installing it is a person's (or a rule's).
    let (ok, v, _) = t.cpt(&["loop", "schedule", "x"]);
    let text = v["files"][0]["text"].as_str().unwrap_or_default();
    assert!(ok && v["every_seconds"] == 300 && text.contains("loop") && text.contains("run"), "{v}");
    let (ok, _, err) = t.cpt(&["loop", "schedule", "x", "install"]);
    assert!(!ok && err.contains("for a person"), "{err}");
    // A session does not run loops.
    let o = tree::cpt()
        .args(["loop", "run", "x"])
        .current_dir(&t.root)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SESSION", "acme")
        .output()
        .unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("outside cpt run"));
}

#[test]
fn one_run_at_a_time() {
    let t = T::new();
    // Hold the first run until the second CLI returns, regardless of CLI startup time.
    t.define("echo start >> ran; while [ ! -f release ]; do sleep 0.1; done", "timeout = \"15s\"\n");
    let mut first =
        tree::cpt().args(["loop", "run", "x"]).current_dir(&t.root).env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", &t.config).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while lines(&t.mark()) == 0 {
        assert!(first.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline, "first run did not start");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    fs::write(t.root.join("release"), "").unwrap();
    assert!(first.wait().unwrap().success());
    assert!(ok && v["run"]["skipped"].as_str().unwrap().contains("still going"), "{err} {v}");
    assert_eq!(lines(&t.mark()), 1);
}

#[test]
fn a_run_past_its_timeout_is_stopped_with_its_descendants() {
    let t = T::new();
    let mark = t.mark();
    t.define("echo start >> ran; (sleep 3; echo descendant >> ran) & wait; echo end >> ran", "timeout = \"1s\"\n");
    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    assert!(!ok && v["run"]["error"].as_str().unwrap().contains("timeout"), "{err} {v}");
    std::thread::sleep(std::time::Duration::from_secs(3));
    // Stopped: it never wrote its end.
    assert_eq!(fs::read_to_string(&mark).unwrap(), "start\n");
    let r = cpt::loops::record(&t.state, "x");
    assert!(r.error.unwrap().contains("timeout") && r.failures == 1);
}

#[test]
fn a_run_past_its_timeout_is_asked_to_end_before_it_is_killed() {
    let t = T::new();
    let mark = t.mark();
    // It cleans up when asked, taking a moment for it.
    t.define("trap 'sleep 1; echo cleaned >> ran; exit 0' TERM; echo start >> ran; while :; do sleep 0.1; done", "timeout = \"1s\"\n");
    let started = std::time::Instant::now();
    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    assert!(!ok && v["run"]["error"].as_str().unwrap().contains("timeout"), "{err} {v}");
    assert!(started.elapsed() < std::time::Duration::from_secs(1 + 10), "{:?}", started.elapsed());
    assert_eq!(fs::read_to_string(&mark).unwrap(), "start\ncleaned\n");
}

#[test]
fn a_loop_that_stops_is_told_once_in_its_compartments_queue() {
    let t = T::new();
    t.define("exit 3", "");
    let mut informed = Vec::new();
    for _ in 0..2 {
        let (ok, v, _) = t.cpt(&["loop", "run", "x"]);
        assert!(!ok && v["run"]["exit"] == 3, "{v}");
        informed.extend(v["informed"].as_array().unwrap().clone());
    }
    // The second failure stalls it, and the run that saw it tells the person.
    assert_eq!(informed.len(), 1, "{informed:?}");
    let (ok, v, _) = t.cpt(&["loop", "status", "x"]);
    assert!(!ok && v["items"][0]["stalled"].as_str().unwrap().contains("2 times"), "{v}");
    // Once: the next look finds it told.
    assert!(cpt::loops::inform_stalled(&t.state, &t.config, cpt::clock::now_unix()).unwrap().is_empty());
    // The same stall with its log kept elsewhere (the schedule installed again): still told
    // once, and the look is not refused (the question's words do not change under its subject).
    cpt::loops::mark_log(&t.state, "x", Some(Path::new("/Users/me/Library/Logs/cpt/loop-x-1234abcd.log"))).unwrap();
    assert!(cpt::loops::inform_stalled(&t.state, &t.config, cpt::clock::now_unix()).unwrap().is_empty());
    let (ok, v, err) = t.cpt(&["loop", "watch"]);
    assert!(ok && v["informed"].as_array().unwrap().is_empty(), "{err} {v}");
    let q = cpt::queue::all(&t.state).unwrap();
    assert!(q.iter().any(|q| q.compartment.as_str() == "acme" && q.title.own().is_some_and(|t| t.contains("loop x") && t.contains("has stopped"))), "{q:?}");

    // Installed and never started by the OS: told after two of its turns (and a minute),
    // not only after stall_after.
    let t = T::new();
    t.define("exit 0", "");
    let l = cpt::loops::read(&t.config).unwrap().remove(0);
    cpt::loops::mark_installed(&t.state, "x", Some(1000)).unwrap();
    let r = cpt::loops::record(&t.state, "x");
    assert!(cpt::loops::stalled(&l, &r, 1000 + 2 * l.every + 60).is_none());
    assert!(cpt::loops::stalled(&l, &r, 1000 + 2 * l.every + 61).unwrap().contains("never started by the OS"));
}

#[test]
fn a_loop_notice_ends_by_itself_when_the_loop_runs_again() {
    let t = T::new();
    t.define("exit 3", "");
    for _ in 0..2 {
        t.cpt(&["loop", "run", "x"]);
    }
    let notice = |t: &T| cpt::queue::all(&t.state).unwrap().into_iter().find(|q| q.title.own().is_some_and(|t| t.contains("loop x"))).unwrap();
    assert_eq!(notice(&t).state, cpt::queue::State::Open);
    // A look while it still stalls ends nothing.
    cpt::loops::inform_stalled(&t.state, &t.config, cpt::clock::now_unix()).unwrap();
    assert_eq!(notice(&t).state, cpt::queue::State::Open);
    // It runs fine: the notice no longer waits, and says why.
    t.define("exit 0", "");
    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    assert!(ok, "{err} {v}");
    let q = notice(&t);
    assert_eq!(q.state, cpt::queue::State::Closed, "{q:?}");
    let a = q.answer.unwrap();
    assert!(a.by == "cpt" && a.note.own().is_some_and(|n| n.contains("no longer stalls")), "{a:?}");
    // Not told again for the stall that is over.
    assert!(cpt::loops::inform_stalled(&t.state, &t.config, cpt::clock::now_unix()).unwrap().is_empty());
}

#[test]
fn a_hold_notice_ends_by_itself_when_the_hold_is_lifted() {
    let t = T::new();
    cpt::autonomy::hold(&t.root, &t.state, "compartment:acme", "the base broke", "program:factory").unwrap();
    let now = cpt::clock::now_unix();
    assert_eq!(cpt::queue::inform_holds(&t.root, &t.state, now).unwrap().len(), 1);
    let notice = |t: &T| cpt::queue::all(&t.state).unwrap().into_iter().find(|q| q.subject.starts_with("hold:")).unwrap();
    // Held still: it waits.
    cpt::queue::sync(&t.root, &t.state, now).unwrap();
    assert_eq!(notice(&t).state, cpt::queue::State::Open);
    cpt::autonomy::unhold(&t.root, &t.state, "compartment:acme", "person:test").unwrap();
    cpt::queue::sync(&t.root, &t.state, now).unwrap();
    let q = notice(&t);
    assert_eq!(q.state, cpt::queue::State::Closed, "{q:?}");
    assert_eq!(q.answer.unwrap().note.own(), Some("the hold was lifted"));
    // Told once: a look after it ended does not tell it again.
    assert!(cpt::queue::inform_holds(&t.root, &t.state, now).unwrap().is_empty());
}

#[test]
fn the_watch_tells_a_stalled_loop_with_no_other_cpt_run_coming_by() {
    let t = T::new();
    t.define("exit 0", "");
    // The loop was scheduled long ago and its OS job never ran (the machine slept, the job
    // was removed by hand): nothing else in cpt runs, only the watch.
    cpt::loops::mark_installed(&t.state, "x", Some(1000)).unwrap();
    let (ok, v, err) = t.cpt(&["loop", "list"]);
    assert!(ok, "list is not a check: {err}");
    assert!(v["watch"]["late"].as_str().unwrap().contains("watch is not"), "{v}");
    let (ok, v, err) = t.cpt(&["loop", "status", "x"]);
    assert!(!ok && v["watch"]["late"].is_string(), "{err} {v}");

    let (ok, v, err) = t.cpt(&["loop", "watch"]);
    assert!(ok, "{err}");
    assert_eq!(v["stalled"][0], "x", "{v}");
    assert_eq!(v["informed"].as_array().unwrap().len(), 1, "{v}");
    // Once per stall.
    let (_, v, _) = t.cpt(&["loop", "watch"]);
    assert!(v["informed"].as_array().unwrap().is_empty(), "{v}");
    assert!(cpt::queue::all(&t.state).unwrap().iter().any(|q| q.title.own().is_some_and(|t| t.contains("loop x") && t.contains("has stopped"))));
    // The inform sends the person to the status, which says where the output is: the
    // state's log, or the place the install kept (macOS keeps a job's log off an external disk).
    let log = t.state.join("loops/x.log");
    assert!(cpt::queue::all(&t.state).unwrap().iter().any(|q| q.title.own().is_some_and(|t| t.contains("cpt loop status x"))));
    let (_, v, _) = t.cpt(&["loop", "status", "x"]);
    assert_eq!(v["items"][0]["log"], &*log.to_string_lossy(), "{v}");
    cpt::loops::mark_log(&t.state, "x", Some(Path::new("/Users/me/Library/Logs/cpt/loop-x-1234abcd.log"))).unwrap();
    let (_, v, _) = t.cpt(&["loop", "status", "x"]);
    assert_eq!(v["items"][0]["log"], "/Users/me/Library/Logs/cpt/loop-x-1234abcd.log", "{v}");
    // It ran: no longer late.
    let (_, v, _) = t.cpt(&["loop", "list"]);
    assert!(v["watch"]["late"].is_null() && v["watch"]["last_at"].is_i64(), "{v}");

    // Its OS job is shown to anyone; installing it is a person's (or a rule's).
    let (ok, v, _) = t.cpt(&["loop", "watch", "schedule"]);
    let text = v["files"][0]["text"].as_str().unwrap_or_default();
    assert!(ok && v["every_seconds"] == 600 && text.contains("watch"), "{v}");
    // Its OS job's name is one no loop's can take, a loop named watch included.
    fs::write(t.config.join("loops.toml"), "[loop.watch]\ncompartment = \"acme\"\nprogram = \"/bin/sh\"\nevery = \"5m\"\n").unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (_, l, _) = t.cpt(&["loop", "schedule", "watch"]);
    assert!(v["name"].as_str().unwrap().contains("loopwatch-") && l["name"] != v["name"], "{v} {l}");
    let (ok, _, err) = t.cpt(&["loop", "watch", "schedule", "install"]);
    assert!(!ok && err.contains("for a person"), "{err}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn scheduler_state_and_retry_follow_the_host() {
    use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};

    let t = T::new();
    let home = t._t.path().join("home");
    let bin = t._t.path().join("bin");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&bin).unwrap();
    let command = bin.join(if cfg!(target_os = "macos") { "launchctl" } else { "systemctl" });
    fs::write(
        &command,
        r#"#!/bin/sh
# A job taken away stays listed while its run ends (`slow-end`): here, for two more looks.
listed() {
    test ! -e "$HOME/registered" || return 0
    test -e "$HOME/ending" || return 1
    echo x >>"$HOME/ending"
    test "$(wc -l <"$HOME/ending")" -gt 2 || return 0
    rm "$HOME/ending"; return 1
}
case "$1 $2" in
    "print "*)
        test ! -e "$HOME/unavailable" || exit 1
        ! listed || exit 0
        echo 'Could not find service' >&2; exit 113 ;;
    "--user show")
        test ! -e "$HOME/unavailable" || exit 1
        if listed; then
            printf 'LoadState=loaded\nUnitFileState=enabled\nActiveState=active\n'
        else
            printf 'LoadState=not-found\nUnitFileState=\nActiveState=inactive\n'
        fi ;;
    "bootstrap "*|"--user enable")
        test ! -e "$HOME/fail-install" || exit 1
        test ! -e "$HOME/ending" || exit 5
        touch "$HOME/registered" ;;
    "bootout "*|"--user disable")
        test ! -e "$HOME/fail-remove" || exit 1
        rm "$HOME/registered"
        test ! -e "$HOME/slow-end" || touch "$HOME/ending" ;;
    "--user daemon-reload") exit 0 ;;
    *) exit 2 ;;
esac
"#,
    )
    .unwrap();
    cpt::platform::make_executable(&command).unwrap();
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let terminal = ptsname(&master, Vec::new()).unwrap();
    let schedule = |args: &[&str]| {
        tree::cpt()
            .args(args)
            .stdin(fs::File::open(terminal.to_str().unwrap()).unwrap())
            .current_dir(&t.root)
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("CPT_STATE_DIR", &t.state)
            .env("CPT_CONFIG_DIR", &t.config)
            .output()
            .unwrap()
    };
    let run = |action| schedule(&["intake", "schedule", action]);
    let show = || {
        let output = run("show");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    fs::write(home.join("fail-install"), "").unwrap();
    assert!(!run("install").status.success());
    let plan = show();
    assert_eq!(plan["registration"], "absent");
    let file = Path::new(plan["files"][0]["path"].as_str().unwrap());
    assert!(file.is_file());
    fs::remove_file(home.join("fail-install")).unwrap();
    assert!(run("install").status.success());
    assert_eq!(show()["registration"], "installed");
    // Registered again while the run it had is ending: put in place once the OS let go of it.
    fs::write(home.join("slow-end"), "").unwrap();
    let again = run("install");
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
    assert_eq!(show()["registration"], "installed");
    fs::remove_file(home.join("slow-end")).unwrap();
    fs::write(home.join("unavailable"), "").unwrap();
    assert_eq!(show()["registration"], "unknown");
    assert!(!run("remove").status.success());
    fs::remove_file(home.join("unavailable")).unwrap();
    fs::write(home.join("fail-remove"), "").unwrap();
    assert!(!run("remove").status.success());
    assert!(file.is_file());
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|r| r["event"] == "schedule_failed" && r["action"] == "remove" && r["next_action"].is_string()));
    assert!(!log.iter().any(|r| r["event"] == "schedule" && r["action"] == "remove"));
    fs::remove_file(home.join("fail-remove")).unwrap();
    assert!(run("remove").status.success());
    assert!(!file.exists());
    assert_eq!(show()["registration"], "absent");

    t.define("exit 0", GROUP);
    // The stub tracks one OS job. Keep the shared watch installed separately.
    cpt::loops::mark_watch_installed(&t.state, Some(100)).unwrap();
    let group = |action| schedule(&["loop", "group", "resident", "schedule", action]);
    let installed = group("install");
    assert!(installed.status.success(), "{}", String::from_utf8_lossy(&installed.stderr));
    let x = cpt::loops::record(&t.state, "x");
    let a = cpt::loops::record(&t.state, "a");
    assert_eq!(x.schedule_group.as_deref(), Some("resident"));
    assert!(x.installed_at.is_some() && x.installed_at == a.installed_at);
    assert_eq!(x.log, a.log);
    let by_member = schedule(&["loop", "schedule", "x", "show"]);
    let by_group = group("show");
    assert!(by_member.status.success() && by_group.status.success());
    assert_eq!(by_member.stdout, by_group.stdout);
    assert!(schedule(&["loop", "schedule", "x", "install"]).status.success());
    // A run that is going is not cut by registering its job again: launchd would end it with
    // the job, so the job stays as it is; systemd leaves the run alone.
    let over_a_run = |args: &[&str]| {
        let o = schedule(args);
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert_eq!(o.status.success(), !cfg!(target_os = "macos"), "{err}");
        assert_eq!(err.contains("is going and would be cut"), cfg!(target_os = "macos"), "{err}");
        assert!(home.join("registered").exists());
    };
    let going = cpt::loops::group_lock(&t.state, "resident").unwrap().unwrap();
    over_a_run(&["loop", "group", "resident", "schedule", "install"]);
    drop(going);
    assert!(group("install").status.success());
    assert!(!schedule(&["loop", "schedule", "x", "remove"]).status.success());
    assert!(group("remove").status.success());
    for name in ["x", "a"] {
        let r = cpt::loops::record(&t.state, name);
        assert!(r.installed_at.is_none() && r.log.is_none() && r.schedule_group.is_none());
    }
    t.define("exit 0", "");
    assert!(schedule(&["loop", "schedule", "x", "install"]).status.success());
    let going = cpt::loops::lock_all(&t.state, &cpt::loops::read(&t.config).unwrap(), &[]).unwrap().unwrap();
    over_a_run(&["loop", "schedule", "x", "install"]);
    drop(going);
    assert!(schedule(&["loop", "schedule", "x", "install"]).status.success());
}

#[test]
fn a_pinned_loop_runs_the_program_that_was_pinned_and_nothing_else() {
    let t = T::new();
    let mark = t.mark();
    let prog = t.config.join("bin/loop.sh");
    fs::create_dir_all(prog.parent().unwrap()).unwrap();
    fs::write(&prog, format!("#!/bin/sh\necho ran >> {}\n", mark.display())).unwrap();
    fs::set_permissions(&prog, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let sha = cpt::runtime::sha256_file(&prog).unwrap();
    fs::write(
        t.config.join("loops.toml"),
        format!("[loop.x]\ncompartment = \"acme\"\nprogram = {:?}\nevery = \"5m\"\nsha256 = \"{sha}\"\n", prog.display().to_string()),
    )
    .unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (ok, v, err) = t.cpt(&["loop", "run", "x"]);
    assert!(ok && v["run"]["exit"] == 0, "{err} {v}");
    assert!(mark.is_file(), "the pinned loop ran");

    // Rewritten after the accept: it does not run, whether or not it still resembles itself.
    fs::write(&prog, format!("#!/bin/sh\necho changed >> {}\n", mark.display())).unwrap();
    fs::set_permissions(&prog, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (_, v, _) = t.cpt(&["loop", "run", "x"]);
    assert!(v["run"]["error"].to_string().contains("pinned"), "{v}");
    assert_eq!(lines(&mark), 1, "the changed program never ran");
}

#[test]
fn a_different_exit_code_during_the_same_stall_does_not_break_the_watch() {
    let t = T::new();
    t.define("exit 3", "");
    for _ in 0..2 {
        assert_eq!(t.cpt(&["loop", "run", "x"]).1["run"]["exit"], 3);
    }
    let original = cpt::queue::all(&t.state).unwrap();
    assert_eq!(original.len(), 1);
    t.define("exit 4", "");
    let (_, run, err) = t.cpt(&["loop", "run", "x"]);
    assert_eq!(run["run"]["exit"], 4, "{err}");
    let (ok, watch, err) = t.cpt(&["loop", "watch"]);
    assert!(ok && watch["informed"].as_array().unwrap().is_empty(), "{err} {watch}");
    let current = cpt::queue::all(&t.state).unwrap();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].id, original[0].id);
    assert_eq!(current[0].title, original[0].title);
    assert_eq!(cpt::loops::record(&t.state, "x").error.as_deref(), Some("exit 4"));
}

#[test]
fn concurrent_observers_only_report_the_notice_they_created() {
    let t = T::new();
    t.define("exit 0", "");
    cpt::loops::mark_installed(&t.state, "x", Some(1)).unwrap();
    let ready = std::sync::Barrier::new(4);
    let reports = std::thread::scope(|scope| {
        let observers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    ready.wait();
                    cpt::loops::inform_stalled(&t.state, &t.config, 1000).unwrap()
                })
            })
            .collect();
        observers.into_iter().flat_map(|task| task.join().unwrap()).collect::<Vec<_>>()
    });
    let queue = cpt::queue::all(&t.state).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(reports, [queue[0].id.clone()]);
}

/// What the OS job appends to the loop's log is one JSON line a run, with when it began and
/// the run's id (the audit log's line of the run names the same id); a log over its size is
/// moved aside before the run writes.
#[test]
fn a_scheduled_run_is_one_line_with_its_id_and_a_log_over_its_size_is_moved_aside() {
    let t = T::new();
    t.define("echo done > ran", "");
    let logs = t.state.join("loops");
    fs::create_dir_all(&logs).unwrap();
    fs::write(logs.join("x.log"), vec![b'x'; (8 << 20) + 1]).unwrap();
    let o = tree::cpt().args(["loop", "run", "x"]).current_dir(&t.root).env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", &t.config).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(out.lines().count(), 1, "one line a run: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["schema"], "cpt.loop-run/1");
    assert!(v["at"].as_str().is_some_and(|at| cpt::clock::parse(at).is_some()), "{v}");
    let id = v["run"]["id"].as_str().unwrap();
    assert!(id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
    let recorded = cpt::audit::read(&t.root, None, None).unwrap().into_iter().find(|l| l["event"] == "run" && l["tool"] == "cpt loop").unwrap();
    assert_eq!(recorded["loop_run"], id);
    assert!(!logs.join("x.log").exists() && fs::metadata(logs.join("x.log.1")).unwrap().len() > 8 << 20, "moved aside, not emptied");
    // A log within its size stays where it is.
    fs::write(logs.join("x.log"), "short\n").unwrap();
    assert!(t.cpt(&["loop", "run", "x"]).0);
    assert_eq!(fs::read_to_string(logs.join("x.log")).unwrap(), "short\n");
}

/// What cpt says beside its answer, where stderr is not a terminal: one `cpt.diagnostic/1`
/// line each. `CPT_LOG=debug` adds the start and the end of the run, with the run's id and
/// the loop's compartment; without it (or with a word cpt does not know) nothing is added.
#[test]
fn off_a_terminal_a_diagnostic_is_one_json_line_and_cpt_log_adds_the_debug_ones() {
    let t = T::new();
    t.define("echo done > ran", "");
    let run = |log: Option<&str>| -> (Value, Vec<Value>) {
        let mut c = tree::cpt();
        c.args(["loop", "run", "x"]).current_dir(&t.root).env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", &t.config);
        if let Some(l) = log {
            c.env(cpt_client::env::LOG, l);
        }
        let o = c.output().unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(o.status.success(), "{err}");
        // Every line cpt wrote there is a diagnostic: none is a bare sentence.
        (serde_json::from_slice(&o.stdout).unwrap(), err.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect())
    };
    for quiet in [None, Some("verbose"), Some("")] {
        assert!(run(quiet).1.iter().all(|d| d["level"] != "debug"), "{quiet:?}");
    }
    let (answer, said) = run(Some("debug"));
    let schema_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.diagnostic-1.schema.json");
    for d in &said {
        schema::validate(&schema_file, d);
    }
    let of_the_run: Vec<&Value> = said.iter().filter(|d| d["event"] == "loop.run").collect();
    assert_eq!(of_the_run.len(), 2, "{said:?}");
    let id = answer["run"]["id"].as_str().unwrap();
    for d in &of_the_run {
        assert!(d["level"] == "debug" && d["program"] == "cpt" && d["compartment"] == "acme", "{d}");
        assert!(cpt::clock::parse(d["at"].as_str().unwrap()).is_some(), "{d}");
        assert!(d["message"].as_str().unwrap().starts_with(&format!("loop x run {id}: ")), "{d}");
        assert!(d.get("run").is_none(), "no launch, no run: {d}");
    }
    assert!(of_the_run[1]["message"].as_str().unwrap().contains("exit 0 after "), "{}", of_the_run[1]);
}

const GROUP: &str = r#"
[loop.a]
compartment = "acme"
program = "/bin/sh"
args = ["-c", "echo a >> {root}/ran"]
[loop_group.resident]
members = ["x", "a"]
every = "5m"
"#;

#[test]
fn group_uses_member_records_and_respects_holds_and_overlap() {
    let t = T::new();
    t.define("echo x >> ran; echo private; echo private >&2", GROUP);
    let run = ["loop", "group", "resident", "run"];
    let status = ["loop", "group", "resident", "status"];
    let (ok, job, err) = t.cpt(&["loop", "group", "resident", "schedule", "export"]);
    assert!(ok, "{err}");
    assert_eq!(job["args"], serde_json::json!(run));
    assert_eq!(job["every_seconds"], 300);
    assert!(!t.cpt(&["loop", "schedule", "x", "export"]).0);
    assert!(!t.cpt(&["loop", "run", "x"]).0);
    assert!(!t.cpt(&status).0);
    let guard = cpt::loops::group_lock(&t.state, "resident").unwrap().unwrap();
    assert!(t.cpt(&run).1["run"]["skipped"].is_string());
    assert!(!t.mark().exists());
    drop(guard);
    let (ok, v, err) = t.cpt(&run);
    assert!(ok && !err.contains("private"), "{err}");
    schema::validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.loop-run-1.schema.json"), &v);
    assert_eq!(v["run"]["members"][0]["name"], "x");
    assert_eq!(fs::read_to_string(t.mark()).unwrap(), "x\na\n");
    let (ok, v, err) = t.cpt(&status);
    assert!(ok, "{v} {err}");
    schema::validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.loops-1.schema.json"), &v);
    assert_eq!(v["items"][1]["age_minutes"], 0);
    cpt::autonomy::hold(&t.root, &t.state, "loop:x", "pause", "person:test").unwrap();
    assert!(t.cpt(&run).1["run"]["members"][0]["skipped"].is_string());
    assert_eq!(fs::read_to_string(t.mark()).unwrap(), "x\na\na\n");
    assert_eq!(cpt::loops::record(&t.state, "x").runs, 1);
    cpt::loops::mark_installed(&t.state, "x", Some(100)).unwrap();
    assert!(!t.cpt(&run).0);
    assert_eq!(lines(&t.mark()), 3);
    cpt::loops::mark_installed(&t.state, "x", None).unwrap();
    fs::write(t.config.join("loops.toml"), fs::read_to_string(t.config.join("loops.toml")).unwrap() + "# changed").unwrap();
    assert!(t.cpt(&run).2.contains("cpt ext accept"));
}

#[test]
fn group_continues_after_timeout_and_reports_failure() {
    let t = T::new();
    t.define("sleep 10", &format!("timeout = \"1s\"\n{GROUP}"));
    let out = tree::cpt()
        .args(["loop", "group", "resident", "run"])
        .current_dir(&t.root)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["run"]["members"][0]["error"].as_str().unwrap().contains("timeout"));
    assert_eq!(fs::read_to_string(t.mark()).unwrap(), "a\n");
    assert!(!t.cpt(&["loop", "group", "resident", "status"]).0);
}

#[test]
fn groups_require_unique_existing_members_and_one_interval() {
    let text = GROUP.replace("\"x\", ", "");
    assert_eq!(cpt::loops::parse(&text).unwrap()[0].every, 300);
    for bad in [
        GROUP.to_string(),
        text.replace("[loop.a]", "[loop.a]\nsha256 = 123"),
        text.replace("[loop.a]", "[loop.a]\ntimeout = 123"),
        text.replace("echo a", "echo\\na"),
        text.replace("[\"a\"]", "[]"),
        text.replace("[\"a\"]", "[\"a\",\"a\"]"),
        text.replace("[loop.a]", "[loop.a]\nevery = \"6m\""),
        text.replace("[loop.a]", "[loop.a]\ntimeout = \"none\""),
        format!("{text}\n[loop_group.other]\nmembers=[\"a\"]\nevery=\"5m\""),
    ] {
        assert!(cpt::loops::parse(&bad).is_err(), "{bad}");
    }
    let mut r = cpt::loops::Record::default();
    r.finish(50, Ok(0));
    r.finish(40, Ok(0));
    assert_eq!(r.ok_at, Some(50));
}
