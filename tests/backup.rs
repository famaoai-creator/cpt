//! Backing a compartment up outside the tree (`cpt backup`): what a generation holds, the
//! basis for another compartment's information in it, its disposal reaching the backups,
//! the generations kept, and the audit log copied.

use cpt::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

#[path = "support/tree.rs"]
mod support;
use support::day;

const NDA: &str = "nda-ba";

struct T {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl T {
    /// work/ a (company-a, backing up to <base>/backup/nas), b (company-b, whose share A
    /// reads under agreement nda-ba, with `terms` added to it).
    fn new(place: &str, terms: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), base, _tmp: tmp };
        t.w(ROOT_FILE, "");
        t.label(place);
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n");
        t.w("a/out/report.md", "the report");
        t.w("a/work/draft.md", "a draft");
        t.terms(terms);
        t
    }
    fn label(&self, place: &str) {
        self.w("a/.label.toml", &format!("compartment = \"company-a\"\nallow = [\"claude\"]\n[backup.nas]\npath = '{}'\n{place}", self.place().display()));
    }
    fn terms(&self, terms: &str) {
        self.w(AGREEMENTS_FILE, &format!("[[agreement]]\nid = \"{NDA}\"\nowner = \"company-b\"\nreader = \"company-a\"\npath = \"share/company-a\"\n{terms}"));
    }
    fn place(&self) -> PathBuf {
        self.base.join("backup/nas")
    }
    fn w(&self, rel: &str, text: &str) {
        support::write(&self.root, rel, text);
    }
    fn a() -> CompartmentId {
        CompartmentId::new("company-a").unwrap()
    }
    fn plan(&self) -> Result<backup::Plan, CptError> {
        backup::plan(&self.root, None, &T::a(), "nas", &day(0), true)
    }
    fn pack(&self) -> backup::Packed {
        backup::pack(&self.root, &self.plan().unwrap(), "person:me").unwrap()
    }
    /// A's work/answer.md, written by a session that read B's price: it carries nda-ba.
    fn answer_from_b(&self) {
        self.w("b/share/company-a/price.md", "B's price");
        support::carry(&self.root, "company-a", "ra", "a", "b/share/company-a/price.md", "a/work/answer.md");
        self.w("a/work/answer.md", "built on B's price");
    }
    fn log(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap()
    }
}

#[test]
fn a_generation_holds_the_label_and_every_area_and_verify_finds_a_change() {
    let t = T::new("", "");
    let p = t.pack();
    let dir = t.place().join(&p.id);
    assert_eq!(fs::read_to_string(dir.join("own/out/report.md")).unwrap(), "the report");
    assert!(dir.join("own/.label.toml").is_file(), "the label always goes");
    assert!(p.covers.is_some(), "it holds all of it");
    let m: Value = serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!((m["schema"].as_str(), m["kind"].as_str()), (Some(backup::SCHEMA), Some("backup")));
    assert!(m["audit_head"]["head"].is_string(), "where the log stood");
    assert!(m["secrets"].as_array().unwrap().is_empty(), "only names, and none here");
    let v = backup::verify(&dir, Some(&t.root)).unwrap();
    assert!(v.ok && v.recorded == Some("matches"), "{v:?}");

    fs::write(dir.join("own/out/report.md"), "another report").unwrap();
    let v = backup::verify(&dir, None).unwrap();
    assert!(!v.ok && v.problems.iter().any(|p| p.contains("own/out/report.md: changed")), "{v:?}");
}

#[test]
fn backed_up_holds_until_the_compartment_changes() {
    let t = T::new("", "");
    assert!(!backup::backed_up(&t.root, &T::a()).unwrap(), "never backed up");
    t.pack();
    assert!(backup::backed_up(&t.root, &T::a()).unwrap());
    t.w("a/out/report.v2.md", "a new version");
    assert!(!backup::backed_up(&t.root, &T::a()).unwrap(), "out/ changed since");
    t.pack();
    assert!(backup::backed_up(&t.root, &T::a()).unwrap());
    // A place that takes only some areas never covers the compartment.
    t.label("include = [\"out\"]\n");
    t.pack();
    let last = backup::generations(&t.root, &T::a()).unwrap().pop().unwrap();
    assert_eq!(last.covers, None);
}

#[test]
fn a_backup_leaves_out_an_agreements_information_without_a_claim_or_the_owners_consent() {
    let t = T::new("", "");
    t.answer_from_b();
    let p = t.plan().unwrap();
    let r = p.refused.iter().find(|r| r.path == "work/answer.md").expect("it stays out");
    assert!(r.why.contains("backup = true") && r.why.contains("[backup.nas.claims]"), "{}", r.why);
    assert_eq!(p.covers, None, "not all of it");
    assert!(p.files.iter().any(|f| f.path == "own/work/draft.md"), "the rest goes");
}

#[test]
fn a_persons_claim_lets_an_agreements_information_in_apart_and_is_recorded() {
    let t = T::new("[backup.nas.claims]\nnda-ba = \"NDA 5: copies to our own storage are allowed\"\n", "");
    t.answer_from_b();
    let p = t.pack();
    let dir = t.place().join(&p.id);
    assert_eq!(fs::read_to_string(dir.join("agreements/nda-ba/work/answer.md")).unwrap(), "built on B's price");
    assert!(!dir.join("own/work/answer.md").exists(), "apart from the compartment's own");
    let line = t.log().into_iter().rev().find(|l| l["event"] == "backup").unwrap();
    let part = &line["parts"][0];
    assert_eq!((part["agreement"].as_str(), part["basis"].as_str()), (Some(NDA), Some("claim")));
    assert_eq!(part["claim_sha256"].as_str().map(str::len), Some(64), "the claim, by its digest");
    // Without claims (a pack wants the owner's consent for a rule's backups): it stays out.
    let p = backup::plan(&t.root, None, &T::a(), "nas", &day(0), false).unwrap();
    assert!(p.refused.iter().any(|r| r.why.contains("owner's consent")), "{:?}", p.refused);
}

#[test]
fn the_owners_word_wins_over_a_claim() {
    let claim = "[backup.nas.claims]\nnda-ba = \"NDA 5\"\n";
    let t = T::new(claim, "backup = false\n");
    t.answer_from_b();
    let p = t.plan().unwrap();
    assert!(p.refused.iter().any(|r| r.why.contains("backup = false")), "{:?}", p.refused);
    // The owner's consent needs no claim.
    let t = T::new("", "backup = true\n");
    t.answer_from_b();
    let p = t.plan().unwrap();
    assert!(p.refused.is_empty() && p.owner_consent && p.claimed == 0, "{p:?}");
}

#[test]
fn a_claim_changed_since_the_plan_stops_the_generation() {
    let t = T::new("[backup.nas.claims]\nnda-ba = \"NDA 5\"\n", "");
    t.answer_from_b();
    let p = t.plan().unwrap();
    t.label("[backup.nas.claims]\nnda-ba = \"NDA 6\"\n");
    let e = backup::pack(&t.root, &p, "person:me").unwrap_err();
    assert!(e.to_string().contains("plan again"), "{e}");
    assert!(!t.place().exists() || fs::read_dir(t.place()).unwrap().count() == 0, "nothing made");
}

#[test]
fn disposing_of_an_agreement_removes_its_part_from_every_backup() {
    let t = T::new("[backup.nas.claims]\nnda-ba = \"NDA 5\"\n", "");
    t.answer_from_b();
    let (g1, g2) = (t.pack(), t.pack());
    // The agreement ends: no generation takes it any more, and its disposal reaches them.
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    let p = t.plan().unwrap();
    assert!(p.refused.iter().any(|r| r.why.contains("has ended")), "{:?}", p.refused);
    let h = dispose::holdings(&t.root, NDA, &day(0)).unwrap();
    assert_eq!(h.backups.len(), 2, "{:?}", h.backups);
    // One generation is gone by hand: the log records no disposal of it.
    fs::remove_dir_all(t.place().join(&g2.id).join("agreements/nda-ba")).unwrap();
    let v = backup::verify(&t.place().join(&g2.id), Some(&t.root)).unwrap();
    assert!(v.problems.iter().any(|p| p.contains("records no disposal")), "{v:?}");
    let d = dispose::dispose(&t.root, NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.removed.len(), 2, "{:?}", d.backups);
    assert!(d.backups.unreached.is_empty());
    for g in [&g1, &g2] {
        let dir = t.place().join(&g.id);
        assert!(!dir.join("agreements/nda-ba").exists());
        let v = backup::verify(&dir, Some(&t.root)).unwrap();
        assert!(v.ok && v.removed_parts == vec!["agreements/nda-ba".to_owned()], "{v:?}");
    }
    assert!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().is_empty(), "nothing left");
}

#[test]
fn a_disposal_that_cannot_reach_a_backup_says_so_and_tries_again() {
    let t = T::new("[backup.nas.claims]\nnda-ba = \"NDA 5\"\n", "");
    t.answer_from_b();
    t.pack();
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    // The disk is not there now.
    let away = t.base.join("away");
    fs::rename(t.base.join("backup"), &away).unwrap();
    let d = dispose::dispose(&t.root, NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.unreached.len(), 1, "{:?}", d.backups);
    assert_eq!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().backups.len(), 1, "still to dispose of");
    fs::rename(&away, t.base.join("backup")).unwrap();
    let d = dispose::dispose(&t.root, NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.removed.len(), 1);
}

#[test]
fn keep_removes_the_oldest_generations() {
    let t = T::new("keep = 2\n", "");
    let first = t.pack();
    t.pack();
    let third = t.pack();
    assert!(!t.place().join(&first.id).exists());
    assert_eq!(third.removed, vec![first.id.clone()]);
    assert_eq!(backup::generations(&t.root, &T::a()).unwrap().len(), 2);
    assert!(t.log().iter().any(|l| l["event"] == "backup-removed" && l["id"] == first.id.as_str()));
}

#[test]
fn a_backup_to_a_path_inside_the_tree_is_refused() {
    let t = T::new("", "");
    let inside = t.root.join("b/copies");
    t.w("a/.label.toml", &format!("compartment = \"company-a\"\nallow = [\"claude\"]\n[backup.nas]\npath = '{}'\n", inside.display()));
    let e = t.plan().unwrap_err();
    assert!(e.to_string().contains("inside the managed tree"), "{e}");
}

#[test]
fn the_audit_log_is_copied_with_its_head() {
    let t = T::new("", "");
    t.pack();
    let dest = t.base.join("backup/log");
    let c = backup::audit_copy(&t.root, "nas", &dest, "person:me").unwrap();
    let head: Value = serde_json::from_slice(&fs::read(dest.join("head.json")).unwrap()).unwrap();
    assert_eq!((head["lines"].as_u64(), head["head"].as_str()), (Some(c.lines), Some(c.head.as_str())));
    // The copy holds the log as it was: its last line is the one before the copy's own record.
    let v = audit::verify(&t.root).unwrap();
    assert_eq!(c.lines + 1, v.lines);
    assert!(fs::read_to_string(dest.join("audit.jsonl")).unwrap().lines().count() as u64 <= c.lines);
    let e = backup::audit_copy(&t.root, "nas", &t.root.join("b/log"), "person:me").unwrap_err();
    assert!(e.to_string().contains("inside the managed tree"), "{e}");
}
