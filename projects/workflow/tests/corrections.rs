//! The person's corrections, end to end with the CPT binary: `cpt-work-coverage --corrections`
//! lists one compartment's, and the knowledge-factory kit's `correction-flags.py` puts them in
//! that compartment's inbox/flags/ only, as pointers. Run with an existing CPT binary via
//! CPT_TEST_BIN, or with cargo test --workspace.
#![cfg(unix)]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn json(output: Output) -> Value {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn a_correction_becomes_a_pointer_flag_in_its_own_compartment_only() {
    let coverage = Path::new(env!("CARGO_BIN_EXE_cpt-work-coverage"));
    let cpt = match std::env::var_os("CPT_TEST_BIN") {
        Some(path) => PathBuf::from(path).canonicalize().expect("CPT_TEST_BIN must identify a built CPT executable"),
        None => {
            let sibling = coverage.with_file_name("cpt");
            if !sibling.is_file() {
                eprintln!("skipping the CLI integration test because CPT is unavailable; build CPT or set CPT_TEST_BIN");
                return;
            }
            sibling
        }
    };
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path().canonicalize().unwrap();
    let tree = temp.join("tree");
    let config = temp.join("config");
    fs::create_dir_all(config.join("ext")).unwrap();
    fs::create_dir_all(temp.join("state")).unwrap();
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join(cpt_client::layout::ROOT_FILE), "").unwrap();
    for c in ["company-a", "company-b"] {
        fs::create_dir_all(tree.join(c).join("work")).unwrap();
        let label = format!("compartment = \"{c}\"\nallow = []\n[intake.reviews]\nkind = \"drop\"\n[intake.flags]\nkind = \"drop\"\n");
        fs::write(tree.join(c).join(cpt_client::layout::LABEL_FILE), label).unwrap();
    }
    fs::write(config.join("ext/knowledge-factory.toml"), "[cpt]\nscopes = [\"company-a\", \"company-b\"]\n").unwrap();
    let command = |program: &Path, dir: &Path| {
        let mut command = Command::new(program);
        // None of the caller's cpt variables (a session's, a real cpt's folders): only these.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CPT_") {
                command.env_remove(key);
            }
        }
        command
            .current_dir(dir)
            .env(cpt_client::env::CONFIG_DIR, &config)
            .env(cpt_client::env::STATE_DIR, temp.join("state"))
            .env("PYTHONDONTWRITEBYTECODE", "1");
        command
    };
    let program = |dir: &Path, args: &[&str]| command(&cpt, dir).args(args).output().unwrap();
    // CPT identifies a person through the terminal on standard input.
    let person = |dir: &Path, args: &[&str]| {
        let wrapper = "import pty, subprocess, sys; master, terminal = pty.openpty(); sys.exit(subprocess.call(sys.argv[1:], stdin=terminal))";
        command(Path::new("python3"), dir).args(["-c", wrapper]).arg(&cpt).args(args).output().unwrap()
    };
    json(person(&tree, &["ext", "accept"]));
    let (a, b) = (tree.join("company-a"), tree.join("company-b"));

    // company-a: the person reviews a round in the console and sends the work back.
    for dir in [&a, &b] {
        fs::write(dir.join("work/report.md"), "# Report\n\nRevenue for 2026.\n").unwrap();
        json(person(dir, &["work", "open", "--goal", "Write the report", "--artifact", "work/report.md"]));
        json(program(dir, &["work", "evidence", "w1", "0"]));
        json(program(dir, &["work", "deliver", "w1"]));
    }
    fs::create_dir_all(a.join("inbox/reviews")).unwrap();
    fs::write(a.join("inbox/reviews/report--w1--review-001.json"), r#"{"edits":[{"line":3,"before":"Revenue for 2026.","after":"Revenue for FY2026."}]}"#)
        .unwrap();
    json(program(&a, &["intake", "poll", "--now", "--no-run", "--compartment", "company-a"]));
    json(person(&a, &["work", "review", "w1", "--verdict", "rework", "--note", "the fiscal year starts in April"]));
    // company-b: accepted, no correction.
    json(person(&b, &["work", "review", "w1", "--verdict", "accept"]));

    let corrections = |dir: &Path, c: &str| command(coverage, dir).args(["--corrections", c]).output().unwrap();
    let v = json(corrections(&a, "company-a"));
    let list = v["corrections"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{v}");
    assert_eq!((list[0]["work"].as_str(), list[0]["event"].as_str()), (Some("w1"), Some("rework")));
    assert_eq!(list[0]["review_rounds"], serde_json::json!(["report--w1--review-001.json"]));
    assert!(!v.to_string().contains("fiscal") && !v.to_string().contains("FY2026"), "pointers only: {v}");
    assert_eq!(json(corrections(&b, "company-b"))["corrections"], serde_json::json!([]));
    // One compartment's corrections are not read from another's folder.
    let out = corrections(&b, "company-a");
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("run inside the requested compartment"));

    // The kit's program: a flag in company-a's inbox, none in company-b's, none twice.
    let flags = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits/knowledge-factory/bin/correction-flags.py").canonicalize().unwrap();
    let run = |dir: &Path| {
        let out = command(Path::new("python3"), dir).arg(&flags).arg(&cpt).arg(dir).arg("--coverage").arg(coverage).output().unwrap();
        json(out)
    };
    let v = run(&a);
    assert_eq!(v["put"].as_array().unwrap().len(), 1, "{v}");
    let name = v["put"][0].as_str().unwrap().to_owned();
    assert!(name.starts_with("corr-w1-"), "{name}");
    let text = fs::read_to_string(a.join("inbox/flags").join(&name)).unwrap();
    assert!(text.contains("source: correction\nwork: w1\nevent: rework\n") && text.contains("rounds: [report--w1--review-001.json]"), "{text}");
    assert!(!text.contains("fiscal") && !text.contains("FY2026") && !text.contains("person:"), "{text}");
    assert_eq!(run(&b)["put"], serde_json::json!([]));
    assert!(fs::read_dir(b.join("inbox/flags")).map(|d| d.count() == 0).unwrap_or(true), "company-a's correction never reaches company-b");
    assert_eq!(run(&a)["put"], serde_json::json!([]), "the cursor moved past the flag");

    // By contract: what the kit asks for, and the person writes.
    const CONTRACT: &str = "cpt.work-corrections-read/1";
    let kit = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits/knowledge-factory/kit.toml")).unwrap();
    assert!(kit.contains(&format!("[uses.corrections]\ncontract = \"{CONTRACT}\"\nneed = \"optional\"\n")), "{kit}");
    let own = |scopes: &str| {
        let text = format!("[cpt]\nscopes = [{scopes}]\n[cpt.uses.corrections]\ncontract = \"{CONTRACT}\"\nneed = \"optional\"\n");
        fs::write(config.join("ext/knowledge-factory.toml"), text).unwrap();
        json(person(&tree, &["ext", "accept"]));
    };
    let flag = |dir: &Path, more: &[&str]| command(Path::new("python3"), dir).arg(&flags).arg(&cpt).arg(dir).args(more).output().unwrap();
    let refused = |out: Output, said: &str| {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.code() == Some(2) && out.stdout.is_empty() && err.contains(said), "{err}");
    };
    fs::write(a.join("work/report.md"), "# Report\n\nRevenue for FY2026.\n").unwrap();
    json(program(&a, &["work", "evidence", "w1", "0"]));
    json(program(&a, &["work", "deliver", "w1"]));
    json(person(&a, &["work", "review", "w1", "--verdict", "rework", "--note", "and it ends in March"]));
    own("\"company-a\", \"company-b\"");
    // Declared, and nobody provides it: said, and the program beside cpt does not stand in.
    refused(flag(&a, &[]), "absent");
    refused(flag(&a, &["--coverage", coverage.to_str().unwrap()]), "leave --coverage out");
    let provides = |sha256: &str| {
        let command = serde_json::json!([coverage, "provide", cpt]);
        let text = format!("[cpt]\nscopes = [\"company-a\"]\n[cpt.provides.\"{CONTRACT}\"]\ncommand = {command}\nsha256 = \"{sha256}\"\n");
        fs::write(config.join("ext/work-coverage.toml"), text).unwrap();
        json(person(&tree, &["ext", "accept"]));
    };
    provides(&"0".repeat(64));
    refused(flag(&a, &[]), "changed");
    provides(&cpt_client::sha256_file(coverage).unwrap());
    let v = json(flag(&a, &[]));
    assert_eq!(v["put"].as_array().unwrap().len(), 1, "{v}");
    assert!(a.join("inbox/flags").join(v["put"][0].as_str().unwrap()).is_file());
    assert_eq!(json(flag(&a, &[]))["put"], serde_json::json!([]));
    refused(flag(&b, &[]), "out-of-scope");
}
