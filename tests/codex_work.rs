//! Opt-in live transport evaluation. No model turn or real operator configuration.
#![cfg(unix)]
#[path = "support/tree.rs"]
mod tree;

#[test]
#[ignore = "requires an installed Codex app-server and Python 3"]
fn external_work_pilot() {
    use cpt::work::{self, Criterion};
    let t = tree::Tree::new();
    t.label("demo", "demo", "allow = [\"codex\"]\n");
    t.write("demo/work/report.txt", "Quarterly report v1");
    let c = cpt::CompartmentId::new("demo").unwrap();
    let (g, token) = cpt::external::grant(&t.root, &t.state, &c, "codex", None, cpt::external::Mode::Tools, 1, "person:test").unwrap();
    let file = cpt::external::write_token_file(&t.state, &g.id, &token).unwrap();
    let place = work::Place { root: t.root.clone(), compartment: c.clone(), dir: t.root.join("demo") };
    let id = work::open(&place, "Review quarterly report", vec![Criterion::Artifact("work/report.txt".into())], "person:test").unwrap();
    work::evidence(&place, &id, 0, "v1 verified", "person:test").unwrap();
    t.write("demo/work/report.txt", "Quarterly report v2: revised totals");
    cpt::agenda::add(
        &t.root,
        "demo",
        &cpt::agenda::Spec { title: Some("Quarterly review".into()), at: Some("2032-02-01".into()), ..Default::default() },
        "person:test",
    )
    .unwrap();
    cpt::ledger::raise(&place, "report", "Confirm reporting period", None, None, "person:test", Default::default()).unwrap();

    let python = cpt_client::platform::program_on_path("python3").unwrap();
    let codex = cpt_client::platform::program_on_path("codex").unwrap();
    let run = |case: &str| {
        let status = std::process::Command::new(&python)
            .args(["-I", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/codex_work.py")])
            .arg(&t.base)
            .arg(env!("CARGO_BIN_EXE_cpt"))
            .arg(&file)
            .arg(&codex)
            .arg(case)
            .current_dir(&t.base)
            .status()
            .unwrap();
        assert!(status.success(), "pilot failed at {case}");
    };
    for size in [3, 25, 100] {
        for i in work::load(&t.root, &c).unwrap().len()..size {
            work::open(&place, &format!("Review draft {i}"), vec![Criterion::Ask("Ready?".into())], "person:test").unwrap();
        }
        run(&size.to_string());
    }
    cpt::autonomy::hold(&t.root, &t.state, "compartment:demo", "test hold", "person:test").unwrap();
    run("hold");
}
