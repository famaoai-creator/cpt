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
    /// cpt's state folder: the agents' folders under `agents/`.
    pub state: PathBuf,
    /// The operator's folder (`backup.toml`: workers, audit places).
    pub config: PathBuf,
}

impl T {
    /// work/ a (company-a, backing up to <base>/backup/nas), b (company-b, whose share A
    /// reads under agreement nda-ba, with `terms` added to it).
    pub fn new(place: &str, terms: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), base, _tmp: tmp };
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
    /// The operator's files as the person at a terminal uses them.
    pub fn accepted(&self) -> cpt::ext::Accepted {
        cpt::ext::require(Some(&self.root), &self.config, &self.state, true).unwrap()
    }
    /// The folders a plan reads: the operator's and the state.
    pub fn folders(&self) -> backup::Folders<'_> {
        backup::Folders { config: Some(&self.config), state: Some(&self.state) }
    }
    /// The sample worker (adapters/bundle-put-folder) declared as `[put.second]`, putting
    /// into `<base>/second`, with `extra` lines; and nas puts through it.
    pub fn second(&self, extra: &str) -> PathBuf {
        let exe = crate::support::package_exe("cpt-bundle-put-folder");
        let sha = runtime::sha256_file(&exe).unwrap();
        let dest = self.base.join("second");
        crate::support::write(
            &self.config,
            backup::CONFIG_FILE,
            &format!(
                "[put.second]\ncommand = [{:?}]\nsha256 = \"{sha}\"\nenv = {{ CPT_PUT_DIR = {:?} }}\n{extra}",
                exe.display().to_string(),
                dest.display().to_string()
            ),
        );
        dest
    }
    pub fn a() -> CompartmentId {
        CompartmentId::new("company-a").unwrap()
    }
    pub fn plan(&self) -> Result<backup::Plan, CptError> {
        backup::plan(&self.root, self.folders(), &T::a(), "nas", &day(0), true)
    }
    pub fn pack(&self) -> backup::Packed {
        backup::pack(&self.root, &self.plan().unwrap(), "person:me", &self.accepted()).unwrap()
    }
    /// A's work/answer.md, written by a session that read B's price: it carries nda-ba.
    pub fn answer_from_b(&self) {
        self.w("b/share/company-a/price.md", "B's price");
        crate::support::carry(&self.root, "company-a", "ra", "a", "b/share/company-a/price.md", "a/work/answer.md");
        self.w("a/work/answer.md", "built on B's price");
    }
    /// A's Claude folder in the state (the agent's memory lies under it).
    pub fn home(&self) -> PathBuf {
        self.state.join("agents/company-a")
    }
    /// An agent session in A (run `run`, conversation `conv`) reads B's price: its transcript
    /// lies in A's Claude folder, and it writes `note` into the agent's memory.
    pub fn session_reads_b(&self, run: &str, conv: &str, note: &str) {
        self.w("b/share/company-a/price.md", "B's price");
        crate::support::write(&self.home(), &format!("projects/-work-a/{conv}.jsonl"), "the transcript, with B's price");
        let serde_json::Value::Object(m) = serde_json::json!({ "agent_home": self.home() }) else { panic!() };
        life::start_with(&self.root, &T::a(), run, "claude", 0, m).unwrap();
        let env = hook::HookEnv { session: Some("company-a"), run: Some(run), agent_home: Some(&self.home()), ..Default::default() };
        let call = |event: &str, tool: &str, file: Option<PathBuf>| {
            let payload = serde_json::json!({ "cwd": self.root.join("a"), "session_id": conv, "hook_event_name": event, "tool_name": tool,
                                              "tool_input": { "file_path": file, "content": "x" } });
            assert_eq!(hook::check(&adapter::builtin::claude::Claude, &payload.to_string(), &env, &self.root.join("a")), None, "{event} {tool}");
        };
        call("SessionStart", "", None);
        call("PreToolUse", "Read", Some(self.root.join("b/share/company-a/price.md")));
        let f = self.home().join(note);
        call("PreToolUse", "Write", Some(f.clone()));
        crate::support::write(&self.home(), note, "derived from B's price");
    }
    pub fn log(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap()
    }
}
