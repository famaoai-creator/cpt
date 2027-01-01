//! The cpt-guide kit (kits/cpt-guide): made from the repository's documents, it installs as a
//! skill every compartment's session gets, its links lead to pages it holds, and it carries no
//! plan or record of a change.
#![cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
#[path = "support/tree.rs"]
mod tree;

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn run(out: &Path, version: &str) -> Output {
    Command::new("python3").arg("-B").arg(repo().join("kits/cpt-guide/bin/build-guide.py")).arg(out).args(["--version", version]).output().unwrap()
}

fn build(out: &Path, version: &str) -> PathBuf {
    let o = run(out, version);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    out.to_path_buf()
}

fn files(skill: &Path) -> Vec<PathBuf> {
    cpt::skills::fingerprint(skill).unwrap().0
}

#[test]
fn the_guide_holds_the_usage_documents_and_its_links_stay_inside() {
    let t = tempfile::tempdir().unwrap();
    let skill = build(&t.path().join("kit"), "1").join("skills/cpt-guide");
    let held: Vec<String> = files(&skill).iter().map(|f| f.to_string_lossy().into_owned()).collect();
    for e in fs::read_dir(repo().join("docs/reference")).unwrap().flatten() {
        let page = format!("docs/reference/{}", e.file_name().to_string_lossy());
        assert!(held.contains(&page), "{page} is not in the guide");
    }
    assert!(held.contains(&"docs/answering-people.md".to_owned()));
    let index = fs::read_to_string(skill.join("SKILL.md")).unwrap();
    assert!(!index.contains("{{"), "{index}");
    for page in &held {
        assert!(page == "SKILL.md" || index.contains(&format!("({page})")), "{page} is not in the skill's list");
        for other in ["development/", "changes/", "reviews/", "formal/"] {
            assert!(!page.contains(other), "{page} is a plan or a record, not how CPT works");
        }
        let (text, at) = (fs::read_to_string(skill.join(page)).unwrap(), skill.join(page));
        for rest in text.split("](").skip(1) {
            let target = rest.split(')').next().unwrap().split('#').next().unwrap();
            // Only what names a document is a link here; code has brackets of its own.
            if target.ends_with(".md") && !target.contains(':') {
                assert!(at.parent().unwrap().join(target).is_file(), "{page}: {target} is not in the guide");
            }
        }
    }
}

#[test]
fn a_session_of_any_compartment_gets_the_guide_and_an_upgrade_replaces_it() {
    let t = tree::Tree::new();
    t.labels(&[("common", ""), ("a", "")]);
    let first = build(&t.base.join("one"), "1");
    cpt::kit::install(Some(&t.root), &t.config, &first, "person:test").unwrap();

    let a = cpt::CompartmentId::new("a").unwrap();
    let given = || cpt::skills::for_session(&t.root, &a, &t.root.join("a"), "claude").unwrap().0;
    assert_eq!(given().iter().map(|s| (s.name.as_str(), s.from.is_common())).collect::<Vec<_>>(), [("cpt-guide", true)]);

    let second = build(&t.base.join("two"), "2");
    let page = second.join("skills/cpt-guide/docs/recipes.md");
    fs::write(&page, "# newer\n").unwrap();
    cpt::kit::upgrade(Some(&t.root), &t.config, "cpt-guide", &second, "person:test").unwrap();
    assert_eq!(fs::read_to_string(given()[0].src.join("docs/recipes.md")).unwrap(), "# newer\n");
}

#[test]
fn it_writes_only_into_a_new_folder() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("mine.txt"), "mine").unwrap();
    let o = run(t.path(), "1");
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("is not empty"), "{o:?}");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
}
