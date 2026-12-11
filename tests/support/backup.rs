//! A tree with a compartment backing up outside it, shared by the backup and restore tests.
#![allow(dead_code)]

use crate::support::day;
use cpt::*;
use serde_json::Value;
use std::path::PathBuf;

pub const NDA: &str = "nda-ba";

pub struct T {
    _tmp: tempfile::TempDir,
    pub base: PathBuf,
    pub root: PathBuf,
}

impl T {
    /// work/ a (company-a, backing up to <base>/backup/nas), b (company-b, whose share A
    /// reads under agreement nda-ba, with `terms` added to it).
    pub fn new(place: &str, terms: &str) -> Self {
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
    pub fn label(&self, place: &str) {
        self.w("a/.label.toml", &format!("compartment = \"company-a\"\nallow = [\"claude\"]\n[backup.nas]\npath = '{}'\n{place}", self.place().display()));
    }
    pub fn terms(&self, terms: &str) {
        self.w(AGREEMENTS_FILE, &format!("[[agreement]]\nid = \"{NDA}\"\nowner = \"company-b\"\nreader = \"company-a\"\npath = \"share/company-a\"\n{terms}"));
    }
    pub fn place(&self) -> PathBuf {
        self.base.join("backup/nas")
    }
    pub fn w(&self, rel: &str, text: &str) {
        crate::support::write(&self.root, rel, text);
    }
    pub fn a() -> CompartmentId {
        CompartmentId::new("company-a").unwrap()
    }
    pub fn plan(&self) -> Result<backup::Plan, CptError> {
        backup::plan(&self.root, None, &T::a(), "nas", &day(0), true)
    }
    pub fn pack(&self) -> backup::Packed {
        backup::pack(&self.root, &self.plan().unwrap(), "person:me").unwrap()
    }
    /// A's work/answer.md, written by a session that read B's price: it carries nda-ba.
    pub fn answer_from_b(&self) {
        self.w("b/share/company-a/price.md", "B's price");
        crate::support::carry(&self.root, "company-a", "ra", "a", "b/share/company-a/price.md", "a/work/answer.md");
        self.w("a/work/answer.md", "built on B's price");
    }
    pub fn log(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap()
    }
}
