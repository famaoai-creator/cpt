//! Synthetic external MCP workloads. Run explicitly, serially, on a quiet host.
#![cfg(unix)]
#[path = "support/tree.rs"]
mod tree;
use serde_json::json;
use tree::Tree;

fn fixture() -> Tree {
    let t = Tree::new();
    t.label("demo", "demo", "allow = [\"test-client\"]\n");
    t.write("demo/work/report.txt", "initial");
    t
}

fn exercise(t: &Tree, case: &str) {
    let c = cpt::CompartmentId::new("demo").unwrap();
    let python = cpt_client::platform::program_on_path("python3").unwrap();
    let mut cmd = std::process::Command::new(python);
    cmd.args(["-I", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/external_work_load.py")]).arg(env!("CARGO_BIN_EXE_cpt")).arg(case).current_dir(&t.root);
    tree::without_cpt_env(&mut cmd);
    cmd.env("CPT_CONFIG_DIR", &t.config).env("CPT_STATE_DIR", &t.state);
    for _ in 0..if case == "race" { 8 } else { 1 } {
        let (g, key) = cpt::external::grant(&t.root, &t.state, &c, "test-client", None, cpt::external::Mode::Tools, 1, "person:test").unwrap();
        cmd.arg(cpt::external::write_token_file(&t.state, &g.id, &key).unwrap());
    }
    let status = cmd.status().unwrap();
    let verified = cpt::audit::verify(&t.root).unwrap();
    let bytes = std::fs::metadata(cpt::audit::log_path(&t.root)).unwrap().len();
    println!("{}", json!({"case":case,"verified_lines":verified.lines,"audit_bytes":bytes}));
    assert!(status.success());
}

#[test]
#[ignore = "seeds 20,000 synthetic work records"]
fn scale() {
    let t = fixture();
    let mut count = 0;
    for n in [100, 1000, 10000, 20000] {
        for i in count + 1..=n {
            let goal = if i == 1 { "Quarterly report".to_owned() } else { format!("Draft {i}") };
            cpt::audit::append(
                &t.root,
                &json!({"access":"work","tool":"cpt work","allowed":true,"event":"open",
                "compartment":"demo","work":format!("w{i}"),"by":"person:test","goal":goal,
                "criteria":[cpt::work::Criterion::Ask("Ready?".into())]}),
            )
            .unwrap();
            if i % 2000 == 0 {
                eprintln!("seeded {i}");
            }
        }
        count = n;
        exercise(&t, &n.to_string());
    }
}

#[test]
#[ignore = "runs concurrent clients on isolated data"]
fn race() {
    exercise(&fixture(), "race");
}

#[test]
#[ignore = "runs repeated calls over one long-lived connection"]
fn soak() {
    exercise(&fixture(), "soak");
}

#[test]
#[ignore = "scripted end-to-end tasks with no inference"]
fn workflow() {
    exercise(&fixture(), "workflow");
}
