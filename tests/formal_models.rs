//! The formal models' folder (docs/formal): a change adds a model by adding one file, so two
//! changes that each add one merge with git alone; check_all.py finds each model, makes the
//! table from what the files say, and refuses a model that says nothing or takes a number.
#![cfg(unix)]
use std::fs;
use std::path::Path;
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

/// A model as the README asks for it, that passes.
const MODEL: &str = r#""""What it is about, in a line.

Code: src/some.rs `one`,
  `other`
Property: one | the other, never both
Result: holds in all 3 states
"""
import sys

if __name__ == "__main__":
    sys.exit(0)
"#;

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// A repository with the folder's shared files as they are here, and none of its models
/// (running them all is the operator's check, not this test's).
fn repository(dir: &Path) {
    let formal = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal");
    for f in ["check_all.py", "explore.py", "README.md", "work/README.md"] {
        tree::write(dir, &format!("docs/formal/{f}"), &fs::read_to_string(formal.join(f)).unwrap());
    }
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "base"]);
}

/// check_all.py of the repository at `dir`: whether it passed, and all it said.
fn check_all(dir: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new("python3").arg("docs/formal/check_all.py").args(args).current_dir(dir).output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn two_branches_that_each_add_a_model_merge_with_git_alone() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    for name in ["lease_renewal", "queue_order"] {
        git(dir, &["checkout", "-q", "-b", name, "main"]);
        tree::write(dir, &format!("docs/formal/work/{name}.py"), MODEL);
        // Each branch is whole by itself: nothing else is to be written for its model.
        let (ok, said) = check_all(dir, &[]);
        assert!(ok && said.contains("1 models, 0 failed"), "{said}");
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", name]);
    }
    git(dir, &["checkout", "-q", "main"]);
    git(dir, &["merge", "-q", "--no-edit", "lease_renewal"]);
    git(dir, &["merge", "-q", "--no-edit", "queue_order"]);

    let (ok, said) = check_all(dir, &[]);
    assert!(ok && said.contains("2 models, 0 failed"), "{said}");
    let (ok, table) = check_all(dir, &["--list"]);
    assert!(ok, "{table}");
    for name in ["lease_renewal", "queue_order"] {
        let row = format!(
            "| `work/{name}.py` | src/some.rs `one`, `other` | one \\| the other, never both | holds in all 3 states | `python3 docs/formal/work/{name}.py` |"
        );
        assert!(table.contains(&row), "{table}");
    }
}

#[test]
fn a_new_model_without_its_description_or_with_a_number_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    let refused = |name: &str, text: &str, why: &str| {
        let rel = format!("docs/formal/work/{name}.py");
        tree::write(dir, &rel, text);
        for args in [&[][..], &["--list"]] {
            let (ok, said) = check_all(dir, args);
            assert!(!ok && said.contains(&format!("FAIL work/{name}.py: ")) && said.contains(why), "{args:?}: {said}");
        }
        fs::remove_file(dir.join(rel)).unwrap();
    };
    refused("queue_order", &MODEL.replace("Property:", "About:"), "lacks Property:");
    refused("queue_order", &MODEL.replace("Result: holds in all 3 states", "Result:"), "lacks Result:");
    refused("queue_order", "if __name__ == \"__main__\":\n    pass\n", "lacks Code:, Property:, Result:");
    refused("e99_queue_order", MODEL, "has no number");

    // A numbered model from before keeps its name; its README describes it.
    tree::write(dir, "docs/formal/work/e14_rounds.py", "if __name__ == \"__main__\":\n    pass\n");
    let (ok, said) = check_all(dir, &[]);
    assert!(ok && said.contains("ok   work/e14_rounds.py"), "{said}");
}

#[test]
fn ci_rejects_skipped_models_even_when_local_checks_allow_them() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    tree::write(dir, "docs/formal/work/example_z3.py", MODEL);
    // -S leaves site packages out even on machines with z3 installed.
    for (args, success) in [(vec![], true), (vec!["--require-all"], false)] {
        let o = Command::new("python3").args(["-I", "-S", "docs/formal/check_all.py"]).args(args).current_dir(dir).output().unwrap();
        assert_eq!(o.status.success(), success);
        assert!(String::from_utf8_lossy(&o.stdout).contains("0 models, 0 failed, 1 skipped"));
    }
}
