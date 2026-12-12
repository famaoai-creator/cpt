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

    // The client passes this process's variables on: before, a session; after
    // `apart_here`, none of them, and the own folders.
    let client = cpt_client::Cpt::new(env!("CARGO_BIN_EXE_cpt")).in_dir(t.root.join("b"));
    assert_eq!(answer(&mut client.command(&["caller"]))["session"], true);
    tree::apart_here();
    outside(&answer(&mut client.command(&["caller"])));
    client.require_operator("this test").unwrap();
    let v = answer(&mut client.command(&["ext", "files"]));
    assert!(!std::path::Path::new(v["config"].as_str().unwrap()).starts_with(&real), "{v}");
    assert!(!real.exists(), "something was written in the caller's folders");
}
