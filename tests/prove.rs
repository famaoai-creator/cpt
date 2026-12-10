//! Proofs about the person's policy with Cedar's symbolic compiler. They need cvc5 (the
//! `CVC5` variable or `cvc5` on PATH); without it these tests say so and pass.
use std::fs;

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
