//! Proofs about the person's policy with Cedar's symbolic compiler. They need cvc5 (the
//! `CVC5` variable or `cvc5` on PATH); without it these tests say so and pass.
use std::fs;
#[path = "support/tree.rs"]
mod tree;

fn have_cvc5() -> bool {
    std::env::var_os("CVC5").is_some() || std::process::Command::new("cvc5").arg("--version").output().is_ok()
}

fn policy(dir: &std::path::Path, toml: &str, cedar: Option<&str>) -> cpt::autonomy::Policy {
    fs::create_dir_all(dir.join("controls")).unwrap();
    fs::write(dir.join("autonomy.toml"), toml).unwrap();
    if let Some(c) = cedar {
        fs::write(dir.join("controls/g.cedar"), c).unwrap();
    }
    cpt::autonomy::load(dir).unwrap()
}

#[test]
fn a_property_holds_or_comes_back_with_a_counterexample() {
    if !have_cvc5() {
        eprintln!("cvc5 not found: the proofs are not run");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let p = policy(
        t.path(),
        "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"share\"\nto = [\"company-c\"]\nkeys = [\"k\"]\nmode = \"live\"\n",
        Some("@id(\"two-keys\") forbid (principal, action == Cpt::Action::\"share\", resource) unless { context.keys_named >= 2 };"),
    );
    let never_to_a =
        "@id(\"never-to-a\") permit (principal, action == Cpt::Action::\"share\", resource) when { context has to && context.to == \"company-a\" };";
    let r = cpt::analyze::prove(&p, Some(never_to_a), None, "cvc5").unwrap();
    assert!(r.ok, "{r:?}");
    // One key under a pack that asks for two: the rule can never go live, and the proof says so.
    assert!(r.can_go_live.is_empty(), "{r:?}");
    // Without the pack, one key is enough: a property asking for two keys fails, with an example.
    let p = policy(t.path(), "owner = \"P\"\npacks = []\n[[rule]]\ndecision = \"share\"\nkeys = [\"k\"]\nmode = \"live\"\n", None);
    let two = "@id(\"share-needs-two-keys\") permit (principal, action == Cpt::Action::\"share\", resource) when { context.keys_named < 2 };";
    let r = cpt::analyze::prove(&p, Some(two), None, "cvc5").unwrap();
    assert!(!r.ok);
    let f = r.failed.iter().find(|f| f.property == "share-needs-two-keys").unwrap();
    assert!(f.counterexample.as_deref().unwrap().contains("keys_named: 1"), "{f:?}");
    assert_eq!(r.can_go_live, vec!["share"]);
}

/// A built-in solver is resolved once and started by that path: what was looked for on
/// PATH is what runs, and a PATH of relative folders finds nothing.
#[cfg(unix)]
#[test]
fn a_built_in_solver_runs_as_the_program_found_on_path() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().canonicalize().unwrap();
    fs::write(dir.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let bin = dir.join("bin");
    let seen = dir.join("argv0");
    tree::program(
        &bin.join("cvc5"),
        &format!(
            "#!/bin/sh\nprintf '%s' \"$0\" > '{}'\nwhile IFS= read -r line; do case \"$line\" in '(check-sat)') echo unknown ;; esac; done\n",
            seen.display()
        ),
    );
    let verify = |path: &std::ffi::OsStr| {
        tree::cpt()
            .args(["autonomy", "verify", "--prove"])
            .env("CPT_CONFIG_DIR", &dir)
            .env("CPT_STATE_DIR", &dir)
            .env("CPT_SMT", "cvc5")
            .env_remove("CVC5")
            .env("PATH", path)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let o = verify(bin.as_os_str());
    let report: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
    assert_eq!(report["solver"], "cvc5", "{report}");
    assert_eq!(fs::read_to_string(&seen).unwrap(), bin.join("cvc5").display().to_string());
    let o = verify(std::ffi::OsStr::new("bin"));
    let err = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains("cvc5 is not found"), "{err}");
}

#[cfg(unix)]
#[test]
fn operator_solver_speaks_smtlib_and_unknown_remains_inconclusive() {
    let t = tempfile::tempdir().unwrap();
    let p = policy(t.path(), "owner = \"P\"\n", None);
    let manifest = t.path().join(cpt::analyze::SOLVERS_FILE);
    let program = t.path().join("test solver");
    fs::write(
        &program,
        r#"#!/bin/sh
test "$1" = "literal arg" || exit 9
while IFS= read -r line; do
    case "$line" in
        '(check-sat)') printf '%s\n' unknown ;;
    esac
done
"#,
    )
    .unwrap();
    cpt::platform::make_executable(&program).unwrap();
    let declaration = format!("[solvers.local]\nprotocol = \"smtlib2-stdio\"\ncommand = [{}, \"literal arg\"]\n", serde_json::to_string(&program).unwrap());
    fs::write(&manifest, &declaration).unwrap();
    let prove = || cpt::analyze::prove_with_config(&p, None, None, "local", Some((t.path(), t.path())));
    let accept = || cpt::ext::accept(None, t.path(), t.path(), "person:test").unwrap();
    assert!(prove().unwrap_err().contains("pending approval"));
    assert!(!cpt::ext::standing(None, t.path(), t.path()).unwrap().accepted);
    assert!(prove().unwrap_err().contains("pending approval"));
    assert!(cpt::ext::rule_may_accept(cpt::analyze::SOLVERS_FILE).is_err());
    accept();
    let r = prove().unwrap();
    assert_eq!(r.solver, "local");
    assert!(!r.ok && !r.complete);
    assert!(r.inconclusive.iter().any(|f| f.note.as_deref().is_some_and(|e| e.to_lowercase().contains("unknown"))), "{r:?}");
    let o = tree::cpt()
        .args(["autonomy", "verify", "--prove"])
        .env("CPT_CONFIG_DIR", t.path())
        .env("CPT_STATE_DIR", t.path())
        .env("CPT_SMT", "local")
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
    assert_eq!(report["solver"], "local");
    assert_eq!(report["ok"], false);
    assert_eq!(o.status.code(), Some(1));

    fs::write(&manifest, declaration.replace("smtlib2-stdio", "http")).unwrap();
    assert!(prove().unwrap_err().contains("pending approval"));
    accept();
    assert!(prove().unwrap_err().contains("smtlib2-stdio"));
    fs::write(&manifest, "[solvers.local]\nprotocol = \"smtlib2-stdio\"\ncommand = [\"./solver\"]\n").unwrap();
    accept();
    assert!(prove().unwrap_err().contains("absolute executable path"));

    fs::write(&manifest, &declaration).unwrap();
    let linked = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&manifest, linked.path().join(cpt::analyze::SOLVERS_FILE)).unwrap();
    let err = cpt::analyze::prove_with_config(&p, None, None, "local", Some((linked.path(), t.path()))).unwrap_err();
    assert!(err.contains("regular operator configuration file"), "{err}");
}

#[test]
fn a_session_cannot_start_a_custom_solver_from_substituted_config() {
    let t = tempfile::tempdir().unwrap();
    policy(t.path(), "owner = \"P\"\n", None);
    for env in ["CPT_SESSION", "CPT_RUN"] {
        let o = tree::cpt()
            .args(["autonomy", "verify", "--prove", "--solver", "local"])
            .env("CPT_CONFIG_DIR", t.path())
            .env("CPT_STATE_DIR", t.path())
            .env(env, "test")
            .output()
            .unwrap();
        assert!(!o.status.success());
        assert!(String::from_utf8_lossy(&o.stderr).contains("outside cpt run"), "{o:?}");
    }
}

/// z3 has no time limit of its own: cpt runs it bounded (one deadline for the proof, its
/// answers capped, its standard error sent nowhere). What it proves is what symcc's own
/// solver proves with the same z3 (here, declared as the operator's solver).
#[cfg(unix)]
#[test]
fn z3_runs_bounded_and_proves_what_symccs_own_solver_proves() {
    let Ok(z3) = cpt_client::platform::program_on_path("z3") else {
        eprintln!("z3 not found: the proof is not run");
        return;
    };
    let t = tempfile::tempdir().unwrap();
    let p = policy(t.path(), "owner = \"P\"\npacks = []\n[[rule]]\ndecision = \"share\"\nkeys = [\"k\"]\nmode = \"live\"\n", None);
    let two = "@id(\"share-needs-two-keys\") permit (principal, action == Cpt::Action::\"share\", resource) when { context.keys_named < 2 };";
    fs::write(
        t.path().join(cpt::analyze::SOLVERS_FILE),
        format!("[solvers.local-z3]\nprotocol = \"smtlib2-stdio\"\ncommand = [{}, \"-in\", \"-smt2\"]\n", serde_json::to_string(&z3).unwrap()),
    )
    .unwrap();
    cpt::ext::accept(None, t.path(), t.path(), "person:test").unwrap();
    let ours = cpt::analyze::prove(&p, Some(two), None, "z3").unwrap();
    let theirs = cpt::analyze::prove_with_config(&p, Some(two), None, "local-z3", Some((t.path(), t.path()))).unwrap();
    assert_eq!(ours.solver, "z3");
    let mut ours = serde_json::to_value(&ours).unwrap();
    let mut theirs = serde_json::to_value(&theirs).unwrap();
    ours["solver"] = serde_json::Value::Null;
    theirs["solver"] = serde_json::Value::Null;
    assert_eq!(ours, theirs);
    assert!(ours["checked"].as_u64().unwrap() > 100, "{ours}");
}
