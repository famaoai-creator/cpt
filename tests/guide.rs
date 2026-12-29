#[path = "support/tree.rs"]
mod tree;
use serde_json::Value;
use tree::Tree;

fn guide(t: &Tree, dir: &str, args: &[&str]) -> Value {
    let o = t.cpt(dir).arg("guide").args(args).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.guide/1");
    v
}

#[test]
fn first_steps_are_scoped_and_never_accept_changes() {
    let t = Tree::new();
    let first = guide(&t, "..", &[]);
    assert_eq!(first["stage"], "root");
    assert!(first["next"].as_str().unwrap().contains("--json"));
    assert!(first["manual"].as_str().unwrap().contains(".cpt-root.toml"));
    t.label("common", "common", "");
    let empty = guide(&t, "", &[]);
    assert_eq!(empty["stage"], "create");
    assert_eq!(empty["next"], first["next"]);
    assert!(empty["manual"].as_str().unwrap().contains("cpt new"));
    t.label("client", "a", "").label("other", "b", "allow = [\"codex\"]");
    assert_eq!(guide(&t, "", &[])["stage"], "select");
    let a = guide(&t, "client", &[]);
    assert_eq!(a["stage"], "allow");
    assert!(a["next"].as_str().unwrap().contains("cpt do --compartment a --what '<goal>' --json"));
    assert_eq!(a["compartment"], "a");
    assert!(a["manual"].as_str().unwrap().contains("work open"));
    let b = guide(&t, "", &["--compartment", "b"]);
    assert_eq!(b["allowed_llms"][0]["connection"], "codex");
    assert!(matches!(b["stage"].as_str(), Some("plan" | "program")));
    assert!(!t.cpt("").args(["guide", "--compartment", "missing"]).status().unwrap().success());
    assert!(!t.cpt("").env("CPT_SESSION", "a").arg("guide").status().unwrap().success());
    std::fs::write(t.config.join("connections.toml"), "# operator edit").unwrap();
    assert_eq!(guide(&t, "client", &[])["stage"], "extensions");
    assert!(!t.state.join("ext").exists());
    assert!(!t.root.join(".cpt").exists());
}

#[test]
fn kit_setup_and_approval_are_separate() {
    let t = Tree::new();
    t.label("a", "a", "");
    let kit = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/meeting-minutes");
    let install = || t.cpt("").args(["kit", "install"]).arg(&kit).output().unwrap();
    let first = install();
    assert!(!first.status.success() && String::from_utf8_lossy(&first.stderr).contains("cpt new common"));
    t.label("common", "common", "");
    let added = install();
    assert!(added.status.success(), "{added:?}");
    let v = guide(&t, "a", &["--kit", "meeting-minutes"]);
    assert_eq!(v["kit"]["missing_required"][0], "cpt.minutes-format/1");
    assert_eq!(v["stage"], "extensions");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let v = guide(&t, "a", &["--kit", "meeting-minutes"]);
    assert_eq!(v["stage"], "kit");
    let overview = || guide(&t, "a", &[])["kit_overview"]["kits"][0].clone();
    assert_eq!(overview()["next"], "adopt");
    assert_eq!(
        v["next"],
        "cpt kit adopt meeting-minutes --compartment a (then cpt queue for what is proposed; cpt kit status meeting-minutes --compartment a shows what is missing)"
    );

    let status = t.cpt("").args(["kit", "status", "meeting-minutes", "--compartment", "a"]).output().unwrap();
    assert_eq!(status.status.code(), Some(1));
    let s: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(s["extensions_accepted"], true);
    t.label("a", "a", s["requests"][0]["text"].as_str().unwrap());
    assert_eq!(overview()["next"], "define");
    let def = kit.join("examples/minutes-format.toml");
    let run = |args: &[&str]| {
        let o = t.cpt("").args(args).output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    cpt::defs::put(&t.root, &cpt::CompartmentId::new("a").unwrap(), &std::fs::read_to_string(def).unwrap(), cpt::defs::Put::Add, "person:test").unwrap();
    assert_eq!(guide(&t, "a", &["--kit", "meeting-minutes"])["stage"], "allow");
    assert_eq!(overview()["next"], "configured");
    run(&["intake", "put", "a", "transcripts", "--name", "weekly.md", "--text", "[10:00] Review the estimate next week."]);
    run(&["intake", "poll", "--no-run", "--compartment", "a"]);
    let works = run(&["work", "list", "--compartment", "a"]);
    assert!(works.contains("minutes@1"), "{works}");
}

#[test]
fn nearest_label_wins_and_invalid_nesting_never_falls_back() {
    let t = Tree::new();
    t.label("outer", "a", "inner = ['inner']").label("outer/inner", "z", "").label("common", "common", "");
    assert_eq!(guide(&t, "outer/inner", &[])["compartment"], "z");
    assert_eq!(guide(&t, "common", &[])["stage"], "select");
    t.label("outer", "a", "");
    assert!(!t.cpt("outer/inner").arg("guide").output().unwrap().status.success());
    assert_eq!(guide(&t, "common", &[])["stage"], "select");
}

#[test]
fn diagnose_connections_without_returning_config_lines_or_waiting_for_stdin() {
    let t = Tree::new();
    t.label("a", "a", "");
    std::fs::write(t.config.join("connections.toml"), "token = 'PRIVATE_EXAMPLE").unwrap();
    let answer = guide(&t, "a", &[]);
    assert!(!answer.to_string().contains("PRIVATE_EXAMPLE"));
    assert_eq!(answer["stage"], "connections");
    assert_eq!(answer["next"], "cpt connections list");
    assert_eq!(answer["extensions_accepted"], false);
}

#[test]
fn keep_requested_kit_through_selection_and_missing_install() {
    let t = Tree::new();
    t.labels(&[("a", ""), ("b", "")]);
    let args = ["--kit", "meeting-minutes"];
    assert!(guide(&t, "", &args)["next"].as_str().unwrap().ends_with("--kit meeting-minutes"));
    let answer = guide(&t, "b", &args);
    assert_eq!(answer["stage"], "install");
    assert_eq!(answer["requested_kit"], "meeting-minutes");
    assert!(!t.cpt("a").args(["guide", "--kit", "../other"]).output().unwrap().status.success());
}

#[test]
fn kit_overview_distinguishes_custom_labels_and_broken_installations() {
    let t = Tree::new();
    t.label(
        "a",
        "a",
        "[intake.transcripts]\nkind = \"drop\"\n[recipe.minutes]\non = [\"transcripts\"]\ngoal = \"Custom\"\nartifact = [\"work/custom/{sid}.md\"]\n",
    );
    t.label("common", "common", "");
    let kit = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/meeting-minutes");
    cpt::kit::install(Some(&t.root), &t.config, &kit, "person:test").unwrap();
    tree::w(&t.config.join("kits/broken/kit.toml"), "INVALID-SECRET");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let v = guide(&t, "a", &[]);
    let rows = &v["kit_overview"]["kits"];
    assert_eq!(rows[0]["next"], "inspect", "{v}");
    assert_eq!(rows[1]["next"], "conflict", "{v}");
    assert!(!v.to_string().contains("INVALID-SECRET"));
}
