//! Proofs about the person's policy with Cedar's symbolic compiler. They need cvc5 (the
//! `CVC5` variable or `cvc5` on PATH); without it these tests say so and pass.
use std::fs;
use std::process::Command;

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
    let o = Command::new(env!("CARGO_BIN_EXE_cpt"))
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
        let o = Command::new(env!("CARGO_BIN_EXE_cpt"))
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
