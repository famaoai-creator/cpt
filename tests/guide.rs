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
    assert!(first["manual"].as_str().unwrap().contains("~/cpt"));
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

#[test]
fn personal_setup_is_explicit_and_never_replaces_an_existing_label() {
    let t = Tree::new();
    let token = tree::console_grant(&t.state, &t.root);
    let new = |id: &str| t.cpt("").env("CPT_CONSOLE_GRANT", &token).args(["new", id, "--personal"]).output().unwrap();
    assert!(!t.cpt("").args(["new", "self", "--personal"]).env("CPT_SESSION", "a").output().unwrap().status.success());
    assert!(!new("common").status.success());
    let made = new("self");
    assert!(made.status.success(), "{made:?}");
    assert!(cpt::label::read(&t.root.join("self")).unwrap().personal);
    assert!(new("self").status.success());
    assert!(!new("other").status.success());
    assert!(!t.root.join("other").exists());
    let existing = Tree::new();
    existing.label("self", "self", "allow=[]");
    let out =
        existing.cpt("").env("CPT_CONSOLE_GRANT", tree::console_grant(&existing.state, &existing.root)).args(["new", "self", "--personal"]).output().unwrap();
    assert!(!out.status.success());
    assert!(!cpt::label::read(&existing.root.join("self")).unwrap().personal);
}

#[test]
fn input_guidance_links_routes_without_showing_private_content() {
    let t = Tree::new();
    assert_eq!(guide(&t, "", &[])["input_flow"]["stage"], "create-personal");
    t.label("self", "self", "allow=[]");
    assert_eq!(guide(&t, "", &[])["input_flow"]["stage"], "review-personal");
    t.label("self", "self", "personal=true\n[intake.mic]\nkind='device'\ndevice='microphone'\nseconds=5");
    t.label(
        "team",
        "team",
        "[intake.voice]\nkind='routed'\nfrom='self/mic'\n[recipe.notes]\non=['voice']\ngoal='PRIVATE {path}'\nartifact=['work/notes/{sid}.md']",
    );
    let v = guide(&t, "", &[]);
    let flow = &v["input_flow"];
    assert_eq!(flow["stage"], "inspect", "{v}");
    assert_eq!(flow["sources"][0]["uses_focus"], true);
    assert_eq!(flow["sources"][1]["from"], "self/mic");
    assert_eq!(flow["sources"][1]["manual_recipes"][0], "notes");
    assert!(!v.to_string().contains("PRIVATE"));
}

#[test]
fn concurrent_personal_creations_have_only_one_winner() {
    let t = Tree::new();
    let make = |id: &str| cpt::life::new_personal(&t.root, &cpt::CompartmentId::new(id).unwrap(), "person", &Default::default(), "person").is_ok();
    std::thread::scope(|s| {
        let a = s.spawn(|| make("alice"));
        let b = s.spawn(|| make("bob"));
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
}

#[test]
fn root_review_requires_an_active_explicit_target_outside_sessions() {
    use cpt::work;
    let t = Tree::new();
    t.labels(&[("team", ""), ("other", "")]);
    let token = tree::console_grant(&t.state, &t.root);
    for name in ["team", "other"] {
        let place = work::Place { root: t.root.clone(), dir: t.root.join(name), compartment: cpt::CompartmentId::new(name).unwrap() };
        let id = work::open(&place, "draft", vec![work::Criterion::Ask("ok?".into())], "person:t").unwrap();
        work::deliver(&place, &id, "", "agent").unwrap();
    }
    let review = |name: &str| {
        let mut cmd = t.cpt("");
        cmd.env("CPT_CONSOLE_GRANT", &token).args(["work", "review", "--compartment", name, "w1", "--verdict", "rework", "--note", "edit"]);
        cmd
    };
    assert!(!review("missing").output().unwrap().status.success());
    assert!(!review("team").env("CPT_SESSION", "other").output().unwrap().status.success());
    let result = review("team").output().unwrap();
    assert!(result.status.success(), "{result:?}");
    for (name, expected) in [("team", "open"), ("other", "delivered")] {
        let o = t.cpt("").args(["work", "list", "--compartment", name]).output().unwrap();
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["items"][0]["status"], expected, "{v}");
    }
}

#[test]
fn legacy_creation_rules_do_not_designate_the_operators_personal_compartment() {
    let t = Tree::new();
    let make = || t.cpt("").args(["new", "mine", "--personal"]).output().unwrap();
    tree::write(&t.config, "autonomy.toml", "owner='P'\n[[rule]]\ndecision='new'\nmode='live'\nwhat=['personal']\n");
    assert!(!make().status.success());
    assert!(!t.root.join("mine").exists());
    for what in ["", "what=['*']", "what=['personal']"] {
        tree::write(
            &t.config,
            "autonomy.toml",
            &format!("owner='P'\n[[rule]]\ndecision='new'\nmode='live'\n{what}\n[[rule]]\ndecision='label'\nmode='live'\nwhat=['widen']\n"),
        );
        let result = make();
        assert_eq!(result.status.success(), what.contains("personal"), "{what} {result:?}");
        assert_eq!(t.root.join("mine").exists(), result.status.success());
    }
}

#[test]
fn a_focus_needs_an_active_matching_receiver_even_beyond_the_display_limit() {
    let t = Tree::new();
    let many = (0..70).map(|n| format!("[intake.mail{n}]\nkind='drop'\n")).collect::<String>();
    t.label("a", "a", &many);
    t.label("self", "self", "personal=true\n[intake.mic]\nkind='device'\ndevice='microphone'\nseconds=5");
    t.label("team", "team", "[intake.other]\nkind='drop'");
    let id = cpt::CompartmentId::new("team").unwrap();
    cpt::intake::set_focus(&t.root, &t.state, Some(&id), cpt::clock::now_unix(), 600, "private-author").unwrap();
    let flow = || guide(&t, "", &["--compartment", "team"])["input_flow"].clone();
    let missing = flow();
    assert_eq!(missing["truncated"], true);
    assert_eq!(missing["sources"].as_array().unwrap().len(), 64);
    assert_eq!(missing["sources"][0]["source"], "mic");
    assert_eq!(missing["sources"][0]["focus_receiver"], Value::Null);
    assert!(!missing.to_string().contains("private-author"));
    t.label("team", "team", "[intake.voice]\nkind='routed'\nfrom='self/mic'");
    let ready = flow();
    assert_eq!(ready["sources"][0]["focus_receiver"], "voice");
    assert_eq!(ready["sources"][1]["from"], "self/mic");
    t.label("team", "team", "status='closed'\n[intake.voice]\nkind='routed'\nfrom='self/mic'");
    assert_eq!(guide(&t, "", &[])["input_flow"]["sources"][0]["focus_receiver"], Value::Null);
}

#[test]
fn inactive_personal_labels_block_setup_without_becoming_input_sources() {
    let t = Tree::new();
    t.label("mine", "mine", "personal=true\nstatus='closed'\n[intake.private]\nkind='drop'");
    let v = guide(&t, "", &[]);
    assert_eq!(v["input_flow"]["stage"], "inactive-personal", "{v}");
    assert!(!v["input_flow"].to_string().contains("private"));
}

#[test]
fn guide_limits_each_recipe_list_and_signals_omissions() {
    let t = Tree::new();
    let recipes = (0..25).map(|i| format!("[recipe.run{i}]\non=['in']\ngoal='Read {{path}}'\nartifact=['work/{i}/{{sid}}.md']\n")).collect::<String>();
    t.label("team", "team", &format!("[intake.in]\nkind='drop'\n{recipes}"));
    let v = guide(&t, "", &[]);
    let row = &v["input_flow"]["sources"][0];
    assert_eq!(row["recipes_truncated"], true, "{v}");
    assert_eq!(row["recipes"].as_array().unwrap().len(), 16);
    assert_eq!(row["manual_recipes"], row["recipes"]);
}

#[test]
fn invalid_upstream_text_is_not_a_display_identifier() {
    let t = Tree::new();
    t.label("team", "team", "[intake.rx]\nkind='routed'\nfrom='self/PRIVATE path'");
    let v = guide(&t, "", &[]);
    assert!(!v["input_flow"].to_string().contains("PRIVATE"));
}
