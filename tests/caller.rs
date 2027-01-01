//! `cpt caller` (cpt.caller/1): whether the caller runs inside an agent session, as cpt
//! decides it for its own commands — from a launch's variables, or, with those removed,
//! from a running launch's agent among the caller's parents. Programs built on cpt ask it
//! through `cpt_client::Cpt::require_operator` instead of guessing from variables.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (root, state, config) = (base.join("work"), base.join("state"), base.join("config"));
        for (p, text) in [
            (root.join(cpt::ROOT_FILE), ""),
            (root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n"),
            (config.join("connections.toml"), ""),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fs::create_dir_all(&state).unwrap();
        T { _tmp: tmp, root, state, config }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = tree::cpt();
        c.args(args)
            .current_dir(self.root.join("b"))
            .env_remove("CPT_ROOT")
            .env_remove("CPT_ROLE")
            .env_remove("CPT_AGENT_HOME")
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null());
        c
    }

    fn client(&self) -> cpt_client::Cpt {
        cpt_client::Cpt::new(env!("CARGO_BIN_EXE_cpt"))
            .apart()
            .in_dir(self.root.join("b"))
            .env(cpt_client::env::STATE_DIR, &self.state)
            .env(cpt_client::env::CONFIG_DIR, &self.config)
    }
}

fn answer(c: &mut Command) -> Value {
    let out = c.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.caller/1", "{v}");
    v
}

#[test]
fn outside_every_session_the_caller_is_the_operator() {
    let t = T::new();
    let v = answer(&mut t.command(&["caller"]));
    assert_eq!((v["session"].clone(), v["by"].clone()), (Value::Bool(false), Value::Null), "{v}");
    t.client().require_operator("this test").unwrap();
}

#[test]
fn a_sessions_variable_makes_it_a_session() {
    let t = T::new();
    let v = answer(t.command(&["caller"]).env("CPT_RUN", "r1"));
    assert_eq!((v["session"].clone(), v["by"].clone()), (Value::Bool(true), Value::from("variables")), "{v}");
    let v = answer(t.command(&["caller"]).env("CPT_SESSION", "company-b"));
    assert_eq!(v["session"], true, "{v}");
}

#[cfg(unix)]
#[test]
fn removing_the_variables_does_not_hide_a_running_agent() {
    let t = T::new();
    // The agent asks cpt with every session variable removed; cpt still finds it among
    // the caller's parents.
    let agent = t.state.join("agent.sh");
    let seen = t.state.join("seen.json");
    tree::program(
        &agent,
        &format!(
            "#!/bin/sh\nenv -u CPT_SESSION -u CPT_RUN -u CPT_ROOT -u CPT_ROLE -u CPT_AGENT_HOME '{}' caller > '{}'\n",
            env!("CARGO_BIN_EXE_cpt"),
            seen.display()
        ),
    );
    // The first use accepts the operator's files as they are.
    let status = t.command(&["run"]).env("CPT_CLAUDE", &agent).status().unwrap();
    assert!(status.success());
    let v: Value = serde_json::from_str(&fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!((v["session"].clone(), v["by"].clone()), (Value::Bool(true), Value::from("parents")), "{v}");
}

#[cfg(unix)]
#[test]
fn removing_variables_outside_any_tree_does_not_hide_a_running_agent() {
    let t = T::new();
    let outside = tempfile::tempdir().unwrap();
    let agent = t.state.join("agent.sh");
    let seen = t.state.join("seen.json");
    tree::program(
        &agent,
        &format!(
            "#!/bin/sh\ncd '{}' && env -u CPT_SESSION -u CPT_RUN -u CPT_ROOT -u CPT_ROLE -u CPT_AGENT_HOME '{}' caller > '{}'\n",
            outside.path().display(),
            env!("CARGO_BIN_EXE_cpt"),
            seen.display()
        ),
    );
    let status = t.command(&["run"]).env("CPT_CLAUDE", &agent).status().unwrap();
    assert!(status.success());
    let v: Value = serde_json::from_str(&fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!((v["session"].clone(), v["by"].clone()), (Value::Bool(true), Value::from("parents")), "{v}");
}

/// The agent's program is resolved once, to an absolute path, and started by that path: a
/// bare name on PATH, never a relative path (it would lead wherever cpt runs).
#[cfg(unix)]
#[test]
fn a_launch_starts_the_agent_by_the_absolute_path_it_resolved() {
    let t = T::new();
    let bin = t.state.join("bin");
    let seen = t.state.join("argv0");
    tree::program(&bin.join("fake-claude"), &format!("#!/bin/sh\nprintf '%s' \"$0\" > '{}'\n", seen.display()));
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
    let out = t.command(&["run"]).env("CPT_CLAUDE", "fake-claude").env("PATH", &path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(&seen).unwrap(), bin.join("fake-claude").display().to_string());
    // The same program by a path relative to where cpt runs: refused before anything starts.
    tree::program(&t.root.join("b/fake-claude"), "#!/bin/sh\nexit 0\n");
    let out = t.command(&["run"]).env("CPT_CLAUDE", "./fake-claude").output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("CPT_CLAUDE") && err.contains("relative path"), "{err}");
}

/// A sign-in starts no session, so no SessionEnd comes: it is no crash, and the first launch
/// after it does not warn of one. A session that ends without its hook still is. What
/// follows `--` is the agent's, `--help` too.
#[cfg(unix)]
#[test]
fn a_sign_in_is_recorded_as_ended_and_a_session_without_its_end_as_aborted() {
    let t = T::new();
    let (agent, seen) = (t.state.join("agent.sh"), t.state.join("args"));
    tree::program(&agent, &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", seen.display()));
    let run = |extra: &[&str]| {
        let out = t.command(&[&["run"], extra].concat()).env("CPT_CLAUDE", &agent).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{err}");
        err
    };
    run(&["--", "auth", "login", "--help"]);
    assert!(fs::read_to_string(&seen).unwrap().trim_end().ends_with(" auth login --help"), "the agent was asked, not cpt");
    let after_sign_in = run(&["--", "a prompt"]);
    assert!(!after_sign_in.contains("aborted"), "{after_sign_in}");
    let after_crash = run(&["--", "auth", "status"]);
    assert!(after_crash.contains("marked aborted"), "{after_crash}");
    let listed = t.command(&["sessions"]).output().unwrap();
    let v: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let how: Vec<&str> = v["items"].as_array().unwrap().iter().map(|r| r["status"].as_str().unwrap()).collect();
    assert_eq!(how, ["ended", "aborted", "ended"], "{v}");
    assert_eq!(v["items"][0]["reason"], "an account command, not a session");
    // cpt's own help is still cpt's, before the `--`.
    let own = t.command(&["run", "--help"]).output().unwrap();
    assert!(String::from_utf8_lossy(&own.stdout).starts_with("cpt run"), "{own:?}");
}

/// Grok Build signs in with `login`, not Claude's `auth`. The command starts no session.
#[cfg(unix)]
#[test]
fn a_grok_sign_in_is_recorded_as_ended_and_a_session_without_its_end_as_aborted() {
    let t = T::new();
    fs::write(t.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"grok\"]\n").unwrap();
    let (agent, seen) = (t.state.join("grok.sh"), t.state.join("grok-args"));
    tree::program(&agent, &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", seen.display()));
    let run = |extra: &[&str]| {
        let out = t.command(&[&["run", "--llm", "grok"], extra].concat()).env("CPT_GROK", &agent).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{err}");
        err
    };
    run(&["--", "login", "--help"]);
    let args = fs::read_to_string(&seen).unwrap();
    assert!(args.trim_end().ends_with(" login --help"), "the agent was asked, not cpt: {args}");
    let after_sign_in = run(&["--", "a prompt"]);
    assert!(!after_sign_in.contains("aborted"), "{after_sign_in}");
    let after_crash = run(&["--", "whoami", "--format", "json"]);
    assert!(after_crash.contains("marked aborted"), "{after_crash}");
    let args = fs::read_to_string(&seen).unwrap();
    assert!(args.trim_end().ends_with(" whoami --format json"), "whoami reached Grok, not cpt: {args}");
    let listed = t.command(&["sessions"]).output().unwrap();
    let v: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let how: Vec<&str> = v["items"].as_array().unwrap().iter().map(|r| r["status"].as_str().unwrap()).collect();
    assert_eq!(how, ["ended", "aborted", "ended"], "{v}");
    assert_eq!(v["items"][0]["reason"], "an account command, not a session");
}

/// A sign-in does not wait for the look at the compartment's files (gigabytes, with build
/// output): no session starts that could write there. With another compartment's
/// information carried in, the look is kept: the sweep settles that launch against it, and
/// without it every later launch would stop.
#[cfg(unix)]
#[test]
fn a_sign_in_looks_at_no_files_unless_it_carries_information_in() {
    let t = T::new();
    let agent = t.state.join("agent.sh");
    tree::program(&agent, "#!/bin/sh\nexit 0\n");
    fs::create_dir_all(t.root.join("a")).unwrap();
    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-a\"\nallow = [\"claude\"]\n").unwrap();
    fs::write(t.root.join(cpt::AGREEMENTS_FILE), "[[agreement]]\nid = \"nda\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"share/company-b\"\n")
        .unwrap();
    // The snapshots there after a launch; the next launch's sweep takes those of ended ones.
    let looks = |args: &[&str]| {
        let out = t.command(args).env("CPT_CLAUDE", &agent).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let Ok(dir) = fs::read_dir(t.state.join("snapshots")) else { return 0 };
        dir.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()
    };
    assert_eq!(looks(&["run", "--", "auth", "login"]), 0, "a sign-in");
    assert_eq!(looks(&["run", "--", "a prompt"]), 1, "a session");
    assert_eq!(looks(&["run", "--carries", "company-a:nda", "--", "auth", "status"]), 1, "a sign-in that carries information in");
    // Settled and ended, so the compartment goes on. (The one snapshot is that launch's: kept
    // a while once other information came in, so that a crash can settle it again.)
    assert_eq!(looks(&["run", "--", "auth", "status"]), 1);
    let listed = t.command(&["sessions"]).output().unwrap();
    let v: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let how: Vec<&str> = v["items"].as_array().unwrap().iter().map(|r| r["status"].as_str().unwrap()).collect();
    assert_eq!(how, ["ended", "aborted", "ended", "ended"], "{v}");
}

#[test]
fn require_operator_refuses_a_session_with_kind_people_only() {
    let t = T::new();
    // A session cpt finds is refused (here by the variable the program's cpt sees).
    let e = t.client().env(cpt_client::env::SESSION, "company-b").require_operator("this test").unwrap_err();
    assert_eq!(e.kind, "people_only", "{e:?}");
    assert!(e.message.contains("inside an agent session"), "{e:?}");
}

#[test]
fn launches_that_cannot_be_read_are_not_a_way_out() {
    let t = T::new();
    // The tree's launches cannot be read (the index's place is not a file): nothing is
    // known, and what cannot be told apart from a session is treated as one — before the
    // fix the read error was swallowed and the caller passed as the operator.
    fs::create_dir_all(t.root.join(".cpt/index.db")).unwrap();
    assert_launches_unclear(&t);
}

fn assert_launches_unclear(t: &T) {
    let v = answer(&mut t.command(&["caller"]));
    assert_eq!(v["session"], true, "{v}");
    assert_eq!(v["by"], Value::Null, "{v}");
    assert_eq!(v["unclear"], "launches", "{v}");
    assert_eq!(v["person"], false, "{v}");
    let e = t.client().require_operator("this test").unwrap_err();
    assert_eq!(e.kind, "people_only", "{e:?}");
    assert!(e.message.contains("cannot tell"), "{e:?}");
}

#[test]
fn an_invalid_audit_directory_is_not_a_new_tree() {
    let t = T::new();
    fs::write(t.root.join(".cpt"), "").unwrap();
    assert_launches_unclear(&t);
}

#[cfg(unix)]
#[test]
fn a_dangling_audit_directory_is_not_a_new_tree() {
    let t = T::new();
    std::os::unix::fs::symlink(t.root.join("missing"), t.root.join(".cpt")).unwrap();
    assert_launches_unclear(&t);
}

#[test]
fn invalid_root_markers_do_not_hide_an_outer_tree_or_prove_absence() {
    let t = T::new();
    fs::create_dir(t.root.join("b").join(cpt::ROOT_FILE)).unwrap();
    assert_eq!(answer(&mut t.command(&["caller"]))["session"], false);
    fs::remove_file(t.root.join(cpt::ROOT_FILE)).unwrap();
    assert_launches_unclear(&t);
}

#[test]
fn session_variables_take_precedence_over_an_unreadable_index() {
    let t = T::new();
    fs::write(t.root.join(".cpt"), "").unwrap();
    let v = answer(t.command(&["caller"]).env("CPT_ROLE", "test"));
    assert_eq!(v["session"], true);
    assert_eq!(v["person"], false);
    assert_eq!(v["by"], "variables");
    assert_eq!(v["unclear"], Value::Null);
}
