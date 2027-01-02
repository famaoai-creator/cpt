//! Run with an existing CPT binary via CPT_TEST_BIN, or with cargo test --workspace.
#![cfg(unix)]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn accepted(output: Output) -> Vec<u8> {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

fn report(output: Output) -> Value {
    serde_json::from_slice(&accepted(output)).unwrap()
}

#[test]
fn minutes_checks_follow_the_artifact_and_leave_review_to_a_person() {
    let workflow = Path::new(env!("CARGO_BIN_EXE_cpt-workflow"));
    let cpt = match std::env::var_os("CPT_TEST_BIN") {
        Some(path) => PathBuf::from(path).canonicalize().expect("CPT_TEST_BIN must identify a built CPT executable"),
        None => {
            let sibling = workflow.with_file_name("cpt");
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
    let compartment = tree.join("example-co");
    let config = temp.join("config");
    let work_dir = compartment.join("work");
    fs::create_dir_all(&work_dir).unwrap();
    fs::create_dir_all(config.join("ext")).unwrap();
    fs::create_dir_all(temp.join("state")).unwrap();
    fs::write(tree.join(cpt_client::layout::ROOT_FILE), "").unwrap();
    fs::write(compartment.join(cpt_client::layout::LABEL_FILE), "compartment = \"example-co\"\nallow = []\n").unwrap();
    let common = tree.join("common");
    fs::create_dir_all(&common).unwrap();
    fs::write(common.join(cpt_client::layout::LABEL_FILE), "compartment = \"common\"\nallow = []\n").unwrap();
    let command = |program: &Path| {
        let mut command = Command::new(program);
        // None of the caller's cpt variables (a session's, a real cpt's folders): only these.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CPT_") {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&compartment)
            .env(cpt_client::env::CONFIG_DIR, &config)
            .env(cpt_client::env::STATE_DIR, temp.join("state"))
            .env("PYTHONDONTWRITEBYTECODE", "1");
        command
    };
    let cpt_command = |args: &[&str]| command(&cpt).args(args).output().unwrap();
    // CPT identifies a person through the terminal on standard input. Keep the
    // terminal open during each explicit operator command and capture its JSON.
    let person = |args: &[&str]| {
        let wrapper = "import pty, subprocess, sys; master, terminal = pty.openpty(); sys.exit(subprocess.call(sys.argv[1:], stdin=terminal))";
        command(Path::new("python3")).args(["-c", wrapper]).arg(&cpt).args(args).output().unwrap()
    };
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits/meeting-minutes").canonicalize().unwrap();
    accepted(person(&["kit", "install", kit.to_str().unwrap()]));
    // This checkout may lie in a compartment of its own (a matter's tree of the software
    // factory), whose files are not example-co's to take: from a place of no compartment.
    let format = temp.join("minutes-format.toml");
    fs::copy(kit.join("examples/minutes-format.toml"), &format).unwrap();
    accepted(person(&["def", "add", "example-co", format.to_str().unwrap()]));
    let definition = temp.join("minutes-format.json");
    let definition_json = accepted(cpt_command(&["def", "show", "example-co", "cpt.minutes-format/1", "default"]));
    fs::write(&definition, &definition_json).unwrap();

    let kit_bin = config.join("kits/meeting-minutes/bin");
    let settings = include_str!("../../../kits/meeting-minutes/examples/workflow-check.toml")
        .replace("/path/to/cpt-config/kits/meeting-minutes/bin", kit_bin.to_str().unwrap())
        .replace("/path/to/operator/minutes-format.json", definition.to_str().unwrap());
    fs::write(config.join("ext/workflow.toml"), format!("{settings}\n[cpt]\nscopes = [\"example-co\"]\n")).unwrap();
    accepted(person(&["ext", "accept"]));

    let minutes = work_dir.join("minutes.md");
    let fixtures = kit.join("eval/fixtures");
    fs::copy(fixtures.join("minutes-missing-section.md"), &minutes).unwrap();
    let human = "決定事項と宿題の記載を、録音または文字起こしと照合したか？";
    let opened = report(person(&["work", "open", "--goal", "Record the meeting", "--artifact", "work/minutes.md", "--ask", human]));
    let id = opened["work"].as_str().unwrap();
    let run = |action: &str| {
        let output = command(workflow).arg(&cpt).arg(&compartment).args([action, id, "minutes"]).output().unwrap();
        report(output)
    };
    assert_eq!(run("review-check")["status"], "incomplete");
    let checked = run("check");
    assert_eq!(checked["status"], "findings", "{checked}");
    assert!(checked["findings"].as_array().unwrap().iter().any(|finding| finding["rule"] == "section-missing"), "{checked}");
    let review = run("review-check");
    assert_eq!(review["findings"], checked["findings"]);
    assert_eq!(review["human"], human);

    fs::copy(fixtures.join("minutes-good.md"), &minutes).unwrap();
    assert_eq!(run("review-check")["status"], "incomplete");
    let checked = run("check");
    assert_eq!(checked["status"], "passed", "{checked}");
    assert!(checked["findings"].as_array().unwrap().is_empty());
    assert_eq!(run("review-check")["status"], "passed");

    // Tool failures and changed inspection inputs cannot reuse the previous pass.
    fs::write(&definition, "{}").unwrap();
    assert_eq!(run("review-check")["status"], "incomplete");
    assert_eq!(run("check")["status"], "incomplete");
    fs::write(&definition, definition_json).unwrap();
    assert_eq!(run("check")["status"], "passed");

    // Only CPT's explicit review answers the human criterion and accepts the work.
    accepted(cpt_command(&["work", "evidence", id, "0"]));
    accepted(cpt_command(&["work", "deliver", id]));
    let review = run("review-check");
    assert_eq!(review["status"], "passed");
    assert_eq!(review["human"], human);
    assert_eq!(report(cpt_command(&["work", "show", id]))["status"], "delivered");
    accepted(person(&["work", "review", id, "--verdict", "rework", "--note", "Verify the source before approval"]));
    let revised = run("review-check");
    assert_eq!(revised["revision"], 1);
    assert_eq!(revised["status"], "incomplete");
    // A revision is delivered with something changed.
    let text = fs::read_to_string(&minutes).unwrap();
    fs::write(&minutes, format!("{text}\n")).unwrap();
    assert_eq!(run("check")["status"], "passed");
    accepted(cpt_command(&["work", "evidence", id, "0"]));
    accepted(cpt_command(&["work", "deliver", id]));
    assert!(!person(&["work", "review", id, "--verdict", "accept"]).status.success());
    accepted(person(&["work", "review", id, "--verdict", "accept", "--answer", "1=yes"]));
    assert_eq!(report(cpt_command(&["work", "show", id]))["status"], "accepted");
    // Intake can open a recipe Work without a Workflow attempt.
    let label = compartment.join(cpt_client::layout::LABEL_FILE);
    let mut contents = fs::read_to_string(&label).unwrap();
    contents.push_str(
        r#"
[intake.transcripts]
kind = "drop"
[recipe.minutes]
on = ["transcripts"]
goal = "Write the minutes for {path}"
artifact = ["work/recipe-minutes.md"]
"#,
    );
    fs::write(label, contents).unwrap();
    accepted(cpt_command(&["intake", "put", "example-co", "transcripts", "--name", "meeting.txt", "--text", "A meeting transcript"]));
    accepted(person(&["intake", "poll", "--no-run"]));
    let list = report(cpt_command(&["work", "list"]));
    let recipe_work = list["items"].as_array().unwrap().iter().find(|row| row["recipe"].as_str().is_some_and(|s| s.starts_with("minutes@"))).unwrap();
    fs::copy(fixtures.join("minutes-good.md"), work_dir.join("recipe-minutes.md")).unwrap();
    let checked = report(command(workflow).arg(&cpt).arg(&compartment).args(["check", recipe_work["work"].as_str().unwrap(), "minutes"]).output().unwrap());
    assert_eq!(checked["status"], "passed");

    // A different managed tree also belongs to sessions. Even an operator's
    // configuration cannot turn a file there into a host checker input.
    let other = temp.join("other-tree");
    fs::create_dir(&other).unwrap();
    fs::write(other.join(cpt_client::layout::ROOT_FILE), "").unwrap();
    let other_format = other.join("format.json");
    fs::copy(&definition, &other_format).unwrap();
    let config_file = config.join("ext/workflow.toml");
    let current = fs::read_to_string(&config_file).unwrap();
    fs::write(config_file, current.replace(definition.to_str().unwrap(), other_format.to_str().unwrap())).unwrap();
    accepted(person(&["ext", "accept"]));
    let refused = command(workflow).arg(&cpt).arg(&compartment).args(["check", id, "minutes"]).output().unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("outside CPT-managed folders"));
}
