//! Handing a compartment over to a place outside the tree (`cpt handover`), the bundles'
//! check, and the close that waits for a handover.

use cpt::intake::{Compartment, Ctx, Reader, Source};
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// An absolute folder on this system, for a label's place that is never written to.
fn abs() -> String {
    std::env::temp_dir().join("srv").display().to_string()
}

struct T {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    state: PathBuf,
}

impl T {
    /// work/ a (company-a, handing over to <base>/handover/customer), b (company-b, reads A's
    /// share by agreement nda-ab).
    fn new(a_extra: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), base, _tmp: tmp };
        t.w(ROOT_FILE, "");
        t.label(a_extra);
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n");
        t.w("a/out/report.md", "the report");
        t.w("a/work/draft.md", "a draft");
        t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ba\"\nowner = \"company-b\"\nreader = \"company-a\"\npath = \"share/company-a\"\n");
        fs::create_dir_all(&t.state).unwrap();
        t
    }
    fn label(&self, extra: &str) {
        self.w(
            "a/.label.toml",
            &format!(
                "compartment = \"company-a\"\nallow = [\"claude\"]\n{extra}[handover.customer]\npath = '{}'\ninclude = [\"out\", \"work\", \"audit\"]\n",
                self.place().display()
            ),
        );
    }
    fn place(&self) -> PathBuf {
        self.base.join("handover/customer")
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn a() -> CompartmentId {
        CompartmentId::new("company-a").unwrap()
    }
    fn plan(&self) -> Result<handover::Plan, CptError> {
        handover::plan(&self.root, None, &T::a(), "customer")
    }
    fn pack(&self) -> handover::Packed {
        handover::pack(&self.root, &self.plan().unwrap(), "person:me").unwrap()
    }
    /// A session of `who` reads `from` and then writes `to`: `to` carries what it read.
    fn carry(&self, who: &str, from: &str, to: &str) {
        for (tool, rel) in [("Read", from), ("Write", to)] {
            let input = if tool == "Read" { json!({ "file_path": self.root.join(rel) }) } else { json!({ "file_path": self.root.join(rel), "content": "x" }) };
            let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s", "cwd": self.root.join(who), "tool_name": tool, "tool_input": input });
            let env = hook::HookEnv { session: Some("company-a"), run: Some("ra"), ..Default::default() };
            assert_eq!(hook::pre_tool_use(&payload.to_string(), &env), None, "{tool} {rel}");
        }
    }
}

#[test]
fn a_bundle_holds_what_the_place_takes_and_verify_finds_a_file_changed_after_pack() {
    let t = T::new("");
    let p = t.pack();
    assert_eq!(p.files, 3, "out, work and the log's lines: {p:?}");
    assert!(p.out_sha256.is_some(), "the whole of out/ went");
    let dir = t.place().join(&p.id);
    assert_eq!(fs::read_to_string(dir.join("files/out/report.md")).unwrap(), "the report");
    let m: Value = serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!((m["schema"].as_str(), m["compartment"].as_str()), (Some(handover::SCHEMA), Some("company-a")));
    // The log names the manifest by its SHA-256: the sender's proof.
    let line = handover::packed(&t.root, &p.id).unwrap();
    assert_eq!(line["manifest_sha256"].as_str(), Some(p.manifest_sha256.as_str()));
    let v = handover::verify(&dir, Some(&t.root)).unwrap();
    assert!(v.ok && v.recorded == Some("matches"), "{v:?}");

    // Changed, added or removed after the pack: found.
    fs::write(dir.join("files/out/report.md"), "another report").unwrap();
    fs::write(dir.join("files/extra.md"), "x").unwrap();
    let v = handover::verify(&dir, None).unwrap();
    assert!(!v.ok, "{v:?}");
    assert!(v.problems.iter().any(|p| p.contains("files/out/report.md: changed")), "{:?}", v.problems);
    assert!(v.problems.iter().any(|p| p.contains("files/extra.md: not in the manifest")), "{:?}", v.problems);
    // A manifest rewritten to match is not the one the log recorded.
    let mut m = m;
    m["files"] = json!([]);
    fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    let v = handover::verify(&dir, Some(&t.root)).unwrap();
    assert_eq!(v.recorded, Some("differs"));
}

#[test]
fn handover_refuses_a_file_marked_by_another_compartment() {
    let t = T::new("");
    t.w("b/share/company-a/price.md", "B's price");
    t.carry("a", "b/share/company-a/price.md", "a/work/answer.md");
    t.w("a/work/answer.md", "built on B's price");
    let p = t.plan().unwrap();
    let r = p.refused.iter().find(|r| r.path == "work/answer.md").expect("it stays");
    assert!(r.why.contains("company-b (nda-ba)") && r.why.contains("cpt release"), "{}", r.why);
    assert!(!p.files.iter().any(|f| f.path.ends_with("answer.md")));
    assert!(p.files.iter().any(|f| f.path == "files/work/draft.md"), "the rest goes");
}

#[test]
fn handover_never_packs_secrets_memory_or_transcripts() {
    // They are no part a place may take.
    for part in ["secrets", "memory", "transcripts", "agents"] {
        let l = Label::parse(&format!("compartment = \"c\"\n[handover.x]\npath = '{}'\ninclude = [\"{part}\"]\n", abs()));
        assert!(l.is_err(), "{part}");
    }
    // And they are outside the compartment's folder: a bundle of every part holds none.
    let t = T::new("");
    t.w("a/.cpt-secret", "token");
    let p = t.plan().unwrap();
    assert!(p.files.iter().all(|f| f.path.starts_with("files/out/") || f.path.starts_with("files/work/") || f.path == "audit.jsonl"), "{:?}", p.files);
}

#[test]
fn handover_to_a_path_inside_the_tree_is_refused() {
    let t = T::new("");
    let inside = t.root.join("elsewhere");
    t.w("a/.label.toml", &format!("compartment = \"company-a\"\n[handover.customer]\npath = '{}'\n", inside.display()));
    let e = t.plan().unwrap_err();
    assert!(e.message.contains("inside the managed tree") && e.message.contains("cpt share"), "{e}");
    // Not through a link either.
    let link = t.base.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&t.root, &link).unwrap();
    t.w("a/.label.toml", &format!("compartment = \"company-a\"\n[handover.customer]\npath = '{}'\n", link.join("x").display()));
    #[cfg(unix)]
    assert!(t.plan().unwrap_err().message.contains("inside the managed tree"));
    // A place added to the label widens it: a rule never writes one.
    let w = label::widens("compartment = \"company-a\"\n", &format!("compartment = \"company-a\"\n[handover.x]\npath = '{}'\n", abs()));
    assert_eq!(w.as_deref(), Some("handover"));
}

#[test]
fn handed_over_means_the_last_bundle_holds_out_as_it_is_and_its_ack_where_asked() {
    let t = T::new("");
    assert!(!handover::handed_over(&t.root, &T::a()).unwrap());
    t.pack();
    assert!(handover::handed_over(&t.root, &T::a()).unwrap());
    // out/ grew: not any more, until another bundle.
    t.w("a/out/late.md", "late");
    assert!(!handover::handed_over(&t.root, &T::a()).unwrap());
    let p = t.pack();
    assert!(handover::handed_over(&t.root, &T::a()).unwrap());
    // A place that asks for an ack: only once the other side has it.
    let text = fs::read_to_string(t.root.join("a/.label.toml")).unwrap() + "ack = true\n";
    fs::write(t.root.join("a/.label.toml"), text).unwrap();
    assert!(!handover::handed_over(&t.root, &T::a()).unwrap());
    assert!(handover::ack(&t.root, &p.id, "person:me").unwrap());
    assert!(!handover::ack(&t.root, &p.id, "person:me").unwrap(), "once");
    assert!(handover::handed_over(&t.root, &T::a()).unwrap());
    assert_eq!(handover::list(&t.root, Some(&T::a())).unwrap().len(), 3);
}

#[test]
fn end_handover_closes_only_after_the_last_bundle_covers_out() {
    let ended = clock::date(clock::now_unix() - 3 * 86_400);
    let t = T::new(&format!("until = \"{ended}\"\nend = \"handover\"\n"));
    let l = Label::parse(&fs::read_to_string(t.root.join("a/.label.toml")).unwrap()).unwrap();
    assert_eq!(l.end, expiry::End::Handover);
    assert!(expiry::End::Handover > expiry::End::Close, "moving end on to handover narrows");
    // A label whose places take no out/ cannot end in a handover.
    let no_out = format!("compartment = \"c\"\nuntil = \"{ended}\"\nend = \"handover\"\n[handover.x]\npath = '{}'\ninclude = [\"work\"]\n", abs());
    assert!(Label::parse(&no_out).unwrap_err().contains("takes out/"));
    // The tick asks close; this close (as cpt autonomy tick's) closes only once handed over.
    let state = tempfile::tempdir().unwrap();
    let closes = std::cell::Cell::new(0);
    let close = |c: &CompartmentId, _: &Label| -> Result<Value, String> {
        if !handover::handed_over(&t.root, c)? {
            return Err("not handed over".into());
        }
        closes.set(closes.get() + 1);
        Ok(json!({}))
    };
    let out = expiry::tick(&t.root, state.path(), &clock::date(clock::now_unix()), clock::now_unix(), &close).unwrap();
    assert!(out.iter().any(|e| e["end"] == "handover" && e["not_done"] == "not handed over"), "{out:?}");
    t.pack();
    expiry::tick(&t.root, state.path(), &clock::date(clock::now_unix()), clock::now_unix(), &close).unwrap();
    assert_eq!(closes.get(), 1);
}

#[test]
fn a_bundle_can_be_made_in_the_grace_and_after_it_but_not_once_closed() {
    let t = T::new(&format!("until = \"{}\"\ngrace = \"5d\"\n", clock::date(clock::now_unix() - 86_400)));
    assert!(t.plan().is_ok(), "in its grace");
    let t = T::new(&format!("until = \"{}\"\n", clock::date(clock::now_unix() - 3 * 86_400)));
    assert!(t.plan().is_ok(), "past it: the handover is what is left to do");
    let text = fs::read_to_string(t.root.join("a/.label.toml")).unwrap().replace("allow", "status = \"closed\"\nallow");
    fs::write(t.root.join("a/.label.toml"), text).unwrap();
    assert!(t.plan().unwrap_err().message.contains("closed"));
}

struct NoPull;
impl Reader for NoPull {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Err("no pull here".into())
    }
}

/// A tree that receives into `d` (company-d) a drop source of handed-over bundles.
fn receiver() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("archive");
    fs::create_dir_all(root.join("d")).unwrap();
    fs::write(root.join(ROOT_FILE), "").unwrap();
    fs::write(
        root.join("d/.label.toml"),
        "compartment = \"company-d\"\n[intake.from-old]\nkind = \"drop\"\nhandover = true\n[recipe.read]\non = [\"from-old\"]\ngoal = \"Read {path}\"\nartifact = [\"work/{sid}.md\"]\n",
    )
    .unwrap();
    (tmp, root, base.join("state"))
}

fn copy(from: &Path, to: &Path) {
    for e in fs::read_dir(from).unwrap().flatten() {
        let p = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            fs::create_dir_all(&p).unwrap();
            copy(&e.path(), &p);
        } else {
            fs::copy(e.path(), p).unwrap();
        }
    }
}

#[test]
fn a_drop_source_refuses_a_bundle_whose_manifest_does_not_match() {
    let t = T::new("");
    let p = t.pack();
    let (_keep, root, state) = receiver();
    let inbox = root.join("d/inbox/from-old");
    fs::create_dir_all(inbox.join(&p.id)).unwrap();
    copy(&t.place().join(&p.id), &inbox.join(&p.id));
    // A second bundle, changed on the way.
    let bad = inbox.join("tampered");
    fs::create_dir_all(&bad).unwrap();
    copy(&t.place().join(&p.id), &bad);
    fs::write(bad.join("files/out/report.md"), "changed on the way").unwrap();
    // A loose file is no bundle.
    fs::write(inbox.join("loose.md"), "x").unwrap();
    let ctx = Ctx { root: &root, state: &state, now: 1000, force: false };
    let o = &intake::poll(&ctx, None, &NoPull).unwrap()[0];
    assert_eq!(o.landed, 3, "the good bundle's three files, not its manifest: {o:?}");
    assert_eq!(o.refused_bundles, 2, "{o:?}");
    let works: Vec<work::Work> = work::load(&root, &CompartmentId::new("company-d").unwrap()).unwrap().into_values().collect();
    assert!(works.iter().all(|w| w.opened_by == format!("handover:{}", p.id)), "its source: the bundle");
    assert!(works.iter().all(|w| !w.goal.contains("tampered")));
    // The person is told of the refused bundle, once.
    let told = queue::all(&state).unwrap();
    assert!(told.iter().any(|q| q.title.contains("tampered") && q.title.contains("changed since it was packed")), "{told:?}");
    intake::poll(&Ctx { root: &root, state: &state, now: 1001, force: false }, None, &NoPull).unwrap();
    assert_eq!(queue::all(&state).unwrap().len(), told.len());
}
