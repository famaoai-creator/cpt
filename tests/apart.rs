//! The tests' own way of starting cpt (tests/support/tree.rs) keeps the caller's cpt out:
//! run from a shell that operates a real cpt, or from inside a session, the cpt a test
//! starts sees none of that shell's `CPT_*` variables and reads none of its folders.
use serde_json::Value;
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

fn answer(c: &mut Command) -> Value {
    let out = c.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// One test: it changes this process's environment, which the tests of a file share.
#[test]
fn a_callers_cpt_variables_and_folders_do_not_reach_the_cpt_a_test_starts() {
    let t = tree::Tree::new();
    t.label("b", "company-b", "");
    // This process as a session of a real cpt would have it: the session's variables, and
    // that cpt's folders (never made here: nothing may write them either).
    let real = t.base.join("real");
    for (k, v) in [("CPT_SESSION", "company-b"), ("CPT_RUN", "r1"), ("CPT_ROLE", "implementer")] {
        std::env::set_var(k, v);
    }
    std::env::set_var("CPT_ROOT", &t.root);
    std::env::set_var("CPT_AGENT_HOME", real.join("home"));
    std::env::set_var("CPT_CONFIG_DIR", real.join("config"));
    std::env::set_var("CPT_STATE_DIR", real.join("state"));
    let outside = |v: &Value| assert_eq!((v["session"].clone(), v["by"].clone()), (Value::Bool(false), Value::Null), "{v}");

    // `tree::cpt()`, and a tree's own.
    outside(&answer(tree::cpt().arg("caller").current_dir(t.root.join("b"))));
    outside(&answer(t.cpt("b").arg("caller")));
    let v = answer(tree::cpt().args(["ext", "files"]).current_dir(t.root.join("b")));
    let config = v["config"].as_str().unwrap();
    assert!(!std::path::Path::new(config).starts_with(&real), "{v}");
    let v = answer(t.cpt("b").args(["ext", "files"]));
    assert_eq!(v["config"].as_str().map(std::path::PathBuf::from), Some(t.config.clone()), "{v}");
    // A command that starts cpt through something else.
    let mut sh = Command::new("/bin/sh");
    tree::apart(&mut sh);
    outside(&answer(sh.args(["-c", "exec \"$0\" caller", env!("CARGO_BIN_EXE_cpt")]).current_dir(t.root.join("b"))));

    // The client passes this process's session on, as a program under a session means it
    // to; apart, it passes none of this process's cpt variables, only those given to it.
    let client = cpt_client::Cpt::new(env!("CARGO_BIN_EXE_cpt")).in_dir(t.root.join("b"));
    assert_eq!(answer(&mut client.command(&["caller"]))["session"], true);
    assert_eq!(client.require_operator("this test").unwrap_err().kind, "people_only");
    let client = client.apart();
    outside(&answer(&mut client.command(&["caller"])));
    let client = client.env(cpt_client::env::CONFIG_DIR, &t.config).env(cpt_client::env::STATE_DIR, &t.state);
    client.require_operator("this test").unwrap();
    let v = answer(&mut client.command(&["ext", "files"]));
    assert_eq!(v["config"].as_str().map(std::path::PathBuf::from), Some(t.config.clone()), "{v}");

    // The box's probe starts cpt inside the box: with none of this process's cpt variables.
    let seen = t.base.join("probe-env");
    let probe = t.base.join("probe.sh");
    tree::program(&probe, &format!("#!/bin/sh\nenv > '{}'\nexit 1\n", seen.display()));
    let none = |_: &cpt::platform::Confine, inner: &[String]| Ok(inner.to_vec());
    let _ = cpt::platform::probe_with(&none, false, Some(&[probe.display().to_string()]));
    let env = std::fs::read_to_string(&seen).unwrap();
    assert!(env.contains("PATH=") && !env.lines().any(|l| l.starts_with("CPT_")), "{env}");
    assert!(!real.exists(), "something was written in the caller's folders");
}
