//! Run against the sibling CLI after building CPT, or set CPT_TEST_BIN.
use cpt_client::{env, layout};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn a_plan_tracks_only_requested_openings_and_does_not_create_missing_scopes() {
    let planner = Path::new(env!("CARGO_BIN_EXE_cpt-compartment-plan"));
    let sibling = planner.with_file_name(format!("cpt{}", std::env::consts::EXE_SUFFIX));
    let cpt = match std::env::var_os("CPT_TEST_BIN") {
        _ if sibling.is_file() => sibling,
        Some(path) => Path::new(&path).canonicalize().unwrap(),
        None => {
            cpt_client::diag::note("skip", "build cpt or set CPT_TEST_BIN to run compartment plan integration");
            return;
        }
    };
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("tree");
    for name in ["customer-a", "unrelated"] {
        let folder = root.join(name);
        std::fs::create_dir_all(folder.join("work")).unwrap();
        std::fs::write(folder.join(layout::LABEL_FILE), format!("compartment = \"{name}\"\n")).unwrap();
    }
    std::fs::write(root.join(layout::ROOT_FILE), "").unwrap();
    let command = |exe: &Path| {
        let mut cmd = Command::new(exe);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CPT_") {
                cmd.env_remove(key);
            }
        }
        cmd.env(env::CONFIG_DIR, base.join("config")).env(env::STATE_DIR, base.join("state"));
        cmd.env("PATH", cpt.parent().unwrap());
        cmd
    };
    let opened =
        command(&cpt).current_dir(root.join("customer-a")).args(["work", "open", "--goal", "private-text", "--artifact", "work/result.md"]).output().unwrap();
    assert!(opened.status.success(), "{opened:?}");
    let work: Value = serde_json::from_slice(&opened.stdout).unwrap();
    let mut request: Value = serde_json::from_str(include_str!("../examples/client-office.json")).unwrap();
    request["compartments"][0]["track"] = json!([{"work":work["work"],"opened_sha256":work["opened_sha256"]}]);
    let mut child = command(planner).current_dir(&root).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["compartments"][0]["tracked"][0]["status"], "open");
    assert_eq!(v["compartments"][1]["next"], "check_or_create");
    assert_eq!(v["handoffs"][0]["next"], "check_compartments");
    assert!(!v.to_string().contains("unrelated") && !v.to_string().contains("private-text"));
    assert!(!root.join("accounting").exists());

    // --init emits a valid template with compartments, tracked Work, and active agreements
    // that pipes straight back into cpt-compartment-plan read-only.
    std::fs::write(
        root.join(".cpt-agreements.toml"),
        "[[agreement]]\nid = \"demo-link\"\nowner = \"customer-a\"\nreader = \"unrelated\"\npath = \"share/unrelated\"\n",
    )
    .unwrap();
    // Pending extensions can mask the adoption status in the next-action hint.
    let kit = base.join("config/kits/brief");
    std::fs::create_dir_all(&kit).unwrap();
    std::fs::write(
        kit.join("kit.toml"),
        r#"schema = "cpt.kit/1"
name = "brief"
version = 1
[request]
label = """[intake.notes]
kind = "drop"
"""
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("customer-a").join(layout::LABEL_FILE),
        r#"compartment = "customer-a"
[intake.notes]
kind = "drop"
"#,
    )
    .unwrap();
    let init_out = command(planner).current_dir(&root).arg("--init").output().unwrap();
    assert!(init_out.status.success(), "{init_out:?}");
    let template: Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(template["schema"], "cpt.compartment-template/1");
    assert_eq!(template["compartments"].as_array().unwrap().len(), 2);
    assert_eq!(template["compartments"][0]["kits"], json!(["brief"]));
    assert_eq!(template["compartments"][1]["kits"], json!([]));
    assert_eq!(template["compartments"][0]["track"][0]["work"], work["work"]);
    assert_eq!(template["compartments"][0]["track"][0]["opened_sha256"], work["opened_sha256"]);
    assert_eq!(template["handoffs"], json!([{"owner":"customer-a","reader":"unrelated","agreement":"demo-link"}]));
    let mut check = command(planner).current_dir(&root).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    check.stdin.take().unwrap().write_all(&init_out.stdout).unwrap();
    let check_out = check.wait_with_output().unwrap();
    assert!(check_out.status.success(), "{check_out:?}");
    let plan: Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(plan["schema"], "cpt.compartment-plan/1");
    assert_eq!(plan["read_only"], true);
    assert_eq!(plan["handoffs"][0]["agreement"], "demo-link");
}
