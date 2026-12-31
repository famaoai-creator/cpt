use serde_json::Value;
use std::{fs, path::Path};
#[path = "support/tree.rs"]
mod tree;

fn cpt(cwd: &Path, args: &[&str]) -> std::process::Output {
    tree::cpt().current_dir(cwd).args(args).env("CPT_CONFIG_DIR", cwd.join(".test-config")).env("CPT_STATE_DIR", cwd.join(".test-state")).output().unwrap()
}

#[test]
fn project_reads_are_scope_checked_and_preserve_agreement_origin() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("tree");
    let put = |path: &str, content: &str| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    };
    put(".cpt-root.toml", "");
    put("a/.label.toml", "compartment = 'a'\ninner = ['knowledge/inner']\n");
    put("a/knowledge/note.md", "A note");
    put("a/knowledge/inner/.label.toml", "compartment = 'inner'\n");
    put("a/knowledge/inner/knowledge/hidden.md", "inner secret");
    put("b/.label.toml", "compartment = 'b'\n");
    put("b/knowledge/note.md", "B secret");
    put("b/share/a/shared.md", "shared B material");
    put("common/.label.toml", "compartment = 'common'\n");
    put("common/knowledge/common.md", "common note");
    put(".cpt-agreements.toml", "[[agreement]]\nid = 'b-a'\nowner = 'b'\nreader = 'a'\npath = 'share/a'\n");
    let a = root.join("a");

    let out = cpt(&a, &["knowledge", "snapshot"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let rows = String::from_utf8(out.stdout).unwrap();
    let rows: Vec<Value> = rows.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["compartment"], "a");
    assert_eq!(rows[1]["text"], "A note");
    assert_eq!(rows[2]["text"], "common note");
    assert!(!cpt(&a, &["knowledge", "snapshot", "--note", "b", "note.md"]).status.success());

    let out = cpt(&a, &["read", "--local", "--json", "../b/share/a/shared.md"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let read: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(read["derived_from"], serde_json::json!([{ "owner": "b", "agreement": "b-a" }]));
    assert!(!cpt(&a, &["read", "--local", "--json", "../b/knowledge/note.md"]).status.success());

    let other = temp.path().join("other");
    fs::create_dir_all(other.join("a")).unwrap();
    fs::write(other.join(".cpt-root.toml"), "").unwrap();
    fs::write(other.join("a/.label.toml"), "compartment = 'a'").unwrap();
    let path = other.join("a/note.md");
    fs::write(&path, "other tree secret").unwrap();
    assert!(!cpt(&a, &["read", "--local", "--json", path.to_str().unwrap()]).status.success());
}

#[test]
fn a_referenced_work_is_idempotent_across_operator_processes_and_conflicts_across_scopes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join(".cpt-root.toml"), "").unwrap();
    for compartment in ["a", "b"] {
        fs::create_dir_all(root.join(compartment)).unwrap();
        fs::write(root.join(compartment).join(".label.toml"), format!("compartment = {compartment:?}")).unwrap();
    }
    let hash = "b".repeat(64);
    let args = ["work", "open", "--goal", "imported", "--artifact", "work/output.md", "--ref", "kyberion:source:issue-1", "--source-sha256", &hash];
    let [first, second] = std::thread::scope(|threads| {
        let one = threads.spawn(|| cpt(&root.join("a"), &args));
        let two = threads.spawn(|| cpt(&root.join("a"), &args));
        [one.join().unwrap(), two.join().unwrap()]
    });
    assert!(first.status.success() && second.status.success());
    let one: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let two: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(one["schema"], "cpt.work-open/1");
    assert_eq!(one["work"], "w1");
    assert_eq!(one["work"], two["work"]);
    assert!(!cpt(&root.join("b"), &args).status.success());
}

#[test]
fn knowledge_use_is_attested_against_the_exact_accepted_artifact_and_source() {
    use cpt::{knowledge, work, CompartmentId};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("a");
    fs::create_dir_all(dir.join("work")).unwrap();
    fs::create_dir_all(dir.join("knowledge")).unwrap();
    fs::write(root.join(".cpt-root.toml"), "").unwrap();
    fs::write(dir.join(".label.toml"), "compartment = 'a'").unwrap();
    fs::write(dir.join("knowledge/note.md"), "knowledge v1").unwrap();
    let artifact = dir.join("work/report.md");
    fs::write(&artifact, "accepted report").unwrap();
    let place = work::Place { root, dir: dir.clone(), compartment: CompartmentId::new("a").unwrap() };
    let id = work::open(&place, "Apply the knowledge", vec![work::Criterion::Artifact(artifact)], "person:test").unwrap();
    work::evidence(&place, &id, 0, "", "person:test").unwrap();
    let hash = cpt::audit::sha256_hex(b"knowledge v1");
    let usage = || knowledge::record_use(&place, &id, 0, "a", "note.md", &hash, "person:test");
    assert!(usage().is_err());
    work::deliver(&place, &id, "", "person:test").unwrap();
    let path = work::verdict(&place, &id, work::Verdict::Accept, "", "person:test").unwrap().remove(0);
    let receipt = usage().unwrap();
    assert!(receipt.get("citation").is_none());
    assert_eq!(receipt["work"], id);
    assert_eq!(receipt["source"]["sha256"], hash);
    assert_eq!(receipt["artifact"]["sha256"], cpt::audit::sha256_hex(b"accepted report"));
    assert_eq!(usage().unwrap(), receipt);
    fs::write(&path, "edited").unwrap();
    assert!(usage().unwrap_err().contains("differs"));
    fs::write(&path, "accepted report").unwrap();
    fs::write(dir.join("knowledge/note.md"), "knowledge v2").unwrap();
    assert!(usage().unwrap_err().contains("unavailable"));
    let log = cpt::audit::read(&place.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|event| event["event"] == "knowledge-used").count(), 1);
    let text = "heading\nRevenue rose 17%.\n";
    fs::write(dir.join("knowledge/note.md"), text).unwrap();
    let pin = cpt::audit::sha256_hex(text.as_bytes());
    for (i, (line, marker, matches)) in
        [("Revenue rose 17%.", pin.as_str(), true), ("Revenue rose 18%.", pin.as_str(), false), ("Revenue rose 17%.", hash.as_str(), false)]
            .into_iter()
            .enumerate()
    {
        let file = dir.join(format!("work/cite-{i}.md"));
        fs::write(&file, format!("Report\n\n> {line}\n[cpt-note:{marker}]\n")).unwrap();
        let w = work::open(&place, "Quote", vec![work::Criterion::Artifact(file)], "person:test").unwrap();
        work::evidence(&place, &w, 0, "", "person:test").unwrap();
        work::deliver(&place, &w, "", "person:test").unwrap();
        work::verdict(&place, &w, work::Verdict::Accept, "", "person:test").unwrap();
        let r = knowledge::record_use(&place, &w, 0, "a", "note.md", &pin, "person:test").unwrap();
        assert_eq!(r.get("citation").is_some(), matches);
        if matches {
            assert_eq!(r["citation"], serde_json::json!({"kind":"exact-line","note_line":2,"artifact_line":3}));
        }
        assert!(!r.to_string().contains("Revenue"));
    }
}

#[cfg(unix)]
#[test]
fn document_extraction_publishes_new_work_files_and_keeps_agreement_provenance() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let a = root.join("a");
    let b = root.join("b");
    fs::write(root.join(".cpt-root.toml"), "").unwrap();
    fs::create_dir_all(a.join("work")).unwrap();
    fs::create_dir_all(a.join("out")).unwrap();
    fs::create_dir_all(b.join("share/a")).unwrap();
    fs::create_dir_all(b.join("work")).unwrap();
    fs::write(a.join(".label.toml"), "compartment = 'a'").unwrap();
    fs::write(b.join(".label.toml"), "compartment = 'b'").unwrap();
    fs::write(root.join(".cpt-agreements.toml"), "[[agreement]]\nid = 'b-a'\nowner = 'b'\nreader = 'a'\npath = 'share/a'\n").unwrap();
    let source = "../b/share/a/report.md";
    fs::write(b.join("share/a/report.md"), "hello shared report\n").unwrap();
    let extract = |target: &str| cpt(&a, &["read", "--local", "--into", target, source]);
    assert!(!extract("out/skip.txt").status.success());
    symlink(b.join("work"), a.join("work/redirect")).unwrap();
    assert!(!extract("work/redirect/skip.txt").status.success());
    assert!(!b.join("work/skip.txt").exists());

    let [one, two] = std::thread::scope(|threads| {
        let first = threads.spawn(|| extract("work/report.txt"));
        let second = threads.spawn(|| extract("work/report.txt"));
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_ne!(one.status.success(), two.status.success());
    let result: Value = serde_json::from_slice(if one.status.success() { &one.stdout } else { &two.stdout }).unwrap();
    assert_eq!(result["schema"], "cpt.document-artifact/1");
    assert!(result.get("text").is_none());
    let artifact = a.join("work/report.txt");
    let bytes = fs::read(&artifact).unwrap();
    assert_eq!(bytes, b"hello shared report\n");
    assert_eq!(result["artifact"]["sha256"], cpt::audit::sha256_hex(&bytes));
    assert_eq!(serde_json::to_value(cpt::origin::of_path(&root, &artifact).unwrap()).unwrap(), serde_json::json!([{"owner":"b","agreement":"b-a"}]));
    assert!(!extract("work/report.txt").status.success());
    assert_eq!(fs::read(&artifact).unwrap(), bytes);
}

#[test]
fn recipe_adoption_measures_only_new_work_after_the_audit_checkpoint() {
    use cpt::{process_evidence, work, CompartmentId};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let directory = root.join("a");
    fs::create_dir_all(directory.join("work")).unwrap();
    fs::write(root.join(".cpt-root.toml"), "").unwrap();
    fs::write(
        directory.join(".label.toml"),
        "compartment = 'a'\n[intake.docs]\nkind = 'drop'\n[recipe.reply]\non = ['docs']\ngoal = 'example'\nartifact = ['work/output.md']\nversion = 2\n",
    )
    .unwrap();
    let label: cpt::Label = cpt::Label::parse(&fs::read_to_string(directory.join(".label.toml")).unwrap()).unwrap();
    let digest = cpt::audit::sha256_hex(&serde_json::to_vec(&label.recipe["reply"]).unwrap());
    let place = work::Place { root, dir: directory.clone(), compartment: CompartmentId::new("a").unwrap() };
    let recipe = work::FromRecipe {
        recipe: "reply@2".into(),
        recipe_sha256: Some(digest.clone()),
        run: None,
        rounds: 1,
        review: None,
        orchestrate: None,
        item: None,
        item_sha256: None,
    };
    let register = |name: &str| {
        work::open_from(&place, "example", vec![work::Criterion::Artifact(directory.join("work").join(name))], "person:test", Some(&recipe)).unwrap()
    };
    let before = register("before.md");
    let snapshot = process_evidence::observations(&place, "reply@2", 0, None).unwrap();
    let cutoff = snapshot["cutoff_seq"].as_u64().unwrap();
    let evidence_hash = "c".repeat(64);
    assert!(process_evidence::adopt(&place, "reply@2", &"a".repeat(64), &evidence_hash, cutoff, "person:test").is_err());
    let adopted = process_evidence::adopt(&place, "reply@2", &digest, &evidence_hash, cutoff, "person:test").unwrap();
    assert_eq!(process_evidence::adopt(&place, "reply@2", &digest, &evidence_hash, cutoff, "person:test").unwrap(), adopted);
    let after = register("after.md");
    let fixed = process_evidence::observations(&place, "reply@2", 0, Some(cutoff)).unwrap();
    assert_eq!(fixed["items"].as_array().unwrap().len(), 1);
    assert_eq!(fixed["items"][0]["work"], before);
    assert!(fixed["adoption"].is_null());
    let measured = process_evidence::measure(&place, "reply@2").unwrap();
    assert_eq!(measured["items"].as_array().unwrap().len(), 1);
    assert_eq!(measured["items"][0]["work"], after);
    assert_eq!(measured["adoption"]["recipe_sha256"], digest);
}
