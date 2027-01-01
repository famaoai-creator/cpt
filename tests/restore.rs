//! Putting a backup generation back (`cpt restore`): only files, never the log or the clock;
//! never what was disposed of; restored files carry their origins again; a new compartment,
//! the missing files, or a person's replacement; and a new tree's audit log from its copy.

use cpt::restore::{self, How, Mode};
use cpt::*;
use serde_json::Value;
use std::fs;

#[path = "support/tree.rs"]
mod support;
use support::day;
#[path = "support/backup.rs"]
mod fixture;
use fixture::{NDA, T};

const CLAIM: &str = "[backup.nas.claims]\nnda-ba = \"NDA 5: copies to our own storage are allowed\"\n";

fn id(s: &str) -> CompartmentId {
    CompartmentId::new(s).unwrap()
}

/// Plan and restore generation `g` by `mode`, as the person.
fn run(t: &T, g: &str, mode: Mode) -> Result<restore::Restored, CptError> {
    let p = restore::plan(&t.root, t.folders(), g, &mode, &day(0))?;
    restore::restore(&t.root, t.folders(), &p, "person:me", Some(&t.accepted()))
}

#[test]
fn restore_as_makes_a_new_compartment_and_never_rewrites_the_audit_log() {
    let t = T::new("", "");
    let g = t.pack().id;
    let before = t.log();
    let r = run(&t, &g, Mode::As(id("company-a2"))).unwrap();
    assert!(r.placed.contains(&"work/draft.md".to_owned()) && r.placed.contains(&".label.toml".to_owned()), "{r:?}");
    let dir = t.root.join("company-a2");
    assert_eq!(fs::read_to_string(dir.join("out/report.md")).unwrap(), "the report");
    let label = Label::parse(&fs::read_to_string(dir.join(".label.toml")).unwrap()).unwrap();
    assert_eq!((label.compartment.as_str(), label.status), ("company-a2", label::Status::Active), "the generation's label, renamed");
    // The compartment it was made of is untouched, and the log only grew.
    assert_eq!(fs::read_to_string(t.root.join("a/work/draft.md")).unwrap(), "a draft");
    let after = t.log();
    assert_eq!(&after[..before.len()], &before[..], "the lines before the restore stay as they were");
    assert!(after.iter().any(|l| l["event"] == "restore" && l["generation"] == g.as_str() && l["mode"] == "as"));
    audit::verify(&t.root).unwrap();
    // The name is taken now.
    let e = restore::plan(&t.root, t.folders(), &g, &Mode::As(id("company-a2")), &day(0)).unwrap_err();
    assert!(e.to_string().contains("exists"), "{e}");
}

#[test]
fn another_compartments_information_goes_back_only_under_the_name_its_agreement_binds() {
    let t = T::new(CLAIM, "");
    t.answer_from_b();
    let g = t.pack().id;
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::As(id("company-a2")), &day(0)).unwrap();
    assert!(p.refused.iter().any(|r| r.path == "agreements/nda-ba" && r.why.contains("binds 'company-a'")), "{:?}", p.refused);
    assert!(!p.place.iter().any(|x| x.path == "work/answer.md"));
    // Into company-a itself it goes back, as a missing file.
    fs::remove_file(t.root.join("a/work/answer.md")).unwrap();
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap();
    let x = p.place.iter().find(|x| x.path == "work/answer.md").expect("it goes back");
    assert_eq!((x.agreement.as_deref(), x.how), (Some(NDA), How::New));
}

#[test]
fn restore_missing_never_overwrites_and_places_a_differing_file_beside() {
    let t = T::new("", "");
    t.w("a/work/notes.md", "notes");
    let g = t.pack().id;
    fs::remove_file(t.root.join("a/work/notes.md")).unwrap();
    t.w("a/work/draft.md", "a newer draft");
    t.w("a/out/report.md", "a report changed in place");
    let r = run(&t, &g, Mode::Missing).unwrap();
    assert_eq!(fs::read_to_string(t.root.join("a/work/notes.md")).unwrap(), "notes", "missing: back");
    assert_eq!(fs::read_to_string(t.root.join("a/work/draft.md")).unwrap(), "a newer draft", "never overwritten");
    let b = format!("work/draft.restored-{g}.md");
    assert_eq!(r.beside, vec![b.clone()]);
    assert_eq!(fs::read_to_string(t.root.join("a").join(&b)).unwrap(), "a draft");
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap();
    assert!(p.kept.iter().any(|k| k.path == "out/report.md" && k.why.contains("versions")), "{:?}", p.kept);
    assert!(p.kept.iter().any(|k| k.path == "work/draft.md" && k.why.contains("there too")), "the copy beside is there now");
    assert_eq!(p.label, "kept");
}

#[test]
fn restore_does_not_bring_back_what_ended_or_was_disposed_of() {
    let t = T::new(CLAIM, "");
    t.answer_from_b();
    let g = t.pack().id;
    // Ended: it stays out.
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    fs::remove_file(t.root.join("a/work/answer.md")).unwrap();
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap();
    assert!(p.refused.iter().any(|r| r.why.contains("has ended")), "{:?}", p.refused);
    // Disposed of while the place was away: the part is still in the generation.
    let away = t.base.join("backup/away");
    fs::rename(t.place(), &away).unwrap();
    let d = dispose::dispose(&t.root, None, NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.unreached.len(), 1);
    fs::rename(&away, t.place()).unwrap();
    // Even in force again, what was disposed of since the generation never comes back.
    t.terms(&format!("until = \"{}\"\n", day(30)));
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap();
    assert!(p.refused.iter().any(|r| r.why.contains("disposed of since")), "{:?}", p.refused);
    assert!(!p.place.iter().any(|x| x.agreement.is_some()));
}

#[test]
fn a_generation_that_does_not_check_out_is_not_restored() {
    let t = T::new("", "");
    let g = t.pack().id;
    fs::write(t.place().join(&g).join("own/work/draft.md"), "changed in the backup").unwrap();
    let e = restore::plan(&t.root, t.folders(), &g, &Mode::As(id("company-a2")), &day(0)).unwrap_err();
    assert!(e.to_string().contains("does not check out") && e.to_string().contains("changed"), "{e}");
    let e = restore::plan(&t.root, t.folders(), "company-a-19990101-b1", &Mode::Missing, &day(0)).unwrap_err();
    assert!(e.to_string().contains("no backup generation"), "{e}");
}

#[test]
fn restore_replace_backs_up_first_and_puts_the_generation_back() {
    let t = T::new("", "");
    let g = t.pack().id;
    t.w("a/work/later.md", "written later");
    t.w("a/work/draft.md", "a newer draft");
    t.w("a/out/report.v2.md", "a new version");
    let r = run(&t, &g, Mode::Replace).unwrap();
    assert_eq!(fs::read_to_string(t.root.join("a/work/draft.md")).unwrap(), "a draft");
    assert!(!t.root.join("a/work/later.md").exists());
    assert_eq!(r.removed, vec!["work/later.md".to_owned()]);
    assert!(t.root.join("a/out/report.v2.md").is_file(), "out/ keeps its versions");
    // What it held first is a generation of its own.
    let before = r.before.expect("backed up first");
    assert!(t.place().join(&before).join("own/work/later.md").is_file());
    assert!(t.place().join(&g).is_dir(), "the generation restored is kept");
    let l = Label::parse(&fs::read_to_string(t.root.join("a/.label.toml")).unwrap()).unwrap();
    assert_eq!(l.status, label::Status::Active);
    assert!(t.log().iter().any(|l| l["event"] == "restoring") && t.log().iter().any(|l| l["event"] == "restored" && l["access"] == "compartment"));
}

#[test]
fn restore_refuses_while_a_session_runs() {
    let t = T::new("", "");
    let g = t.pack().id;
    fs::remove_file(t.root.join("a/work/draft.md")).unwrap();
    life::start(&t.root, &T::a(), "ra", "claude", std::process::id()).unwrap();
    for mode in [Mode::Missing, Mode::Replace] {
        let e = run(&t, &g, mode).unwrap_err();
        assert!(e.to_string().contains("session ra is running"), "{e}");
    }
    assert!(!t.root.join("a/work/draft.md").exists(), "nothing written");
}

#[test]
fn a_closed_compartment_opens_again_only_by_replace() {
    let t = T::new("", "");
    let g = t.pack().id;
    let (agents, config) = (t.base.join("state/agents"), t.base.join("config"));
    life::close(&t.root, &T::a(), &agents, &config, true, "person:me").unwrap();
    let e = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap_err();
    assert!(e.to_string().contains("only cpt restore") && e.to_string().contains("restore rule with what = [\"replace\"]"), "{e}");
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Replace, &day(0)).unwrap();
    assert!(p.reopens);
    let r = restore::restore(&t.root, t.folders(), &p, "person:me", Some(&t.accepted())).unwrap();
    assert!(r.reopened && r.before.is_some(), "{r:?}");
    assert_eq!(fs::read_to_string(t.root.join("a/work/draft.md")).unwrap(), "a draft");
    let l = Label::parse(&fs::read_to_string(t.root.join("a/.label.toml")).unwrap()).unwrap();
    assert_eq!(l.status, label::Status::Active);
}

#[test]
fn restoring_a_label_past_its_until_leaves_it_past_it() {
    let t = T::new("", "");
    let until = day(-3);
    t.w("a/.label.toml", &format!("compartment = \"company-a\"\nallow = [\"claude\"]\nuntil = \"{until}\"\n[backup.nas]\npath = '{}'\n", t.place().display()));
    let g = t.pack().id;
    let today = clock::today(&t.root).unwrap();
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::As(id("company-a2")), &day(0)).unwrap();
    assert_eq!(p.until.as_deref(), Some(until.as_str()));
    assert_ne!(p.phase, expiry::Phase::Open, "the clock does not go back");
    assert_eq!(serde_json::to_value(&p).unwrap()["phase"], "ended", "the plan names the phase in lowercase");
    let r = restore::restore(&t.root, t.folders(), &p, "person:me", Some(&t.accepted())).unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap()["phase"], "ended", "so does what it did");
    assert!(clock::today(&t.root).unwrap() >= today);
}

#[test]
fn a_move_to_a_new_tree_takes_the_audit_log_then_the_compartment_with_its_origins() {
    let t = T::new(CLAIM, "");
    t.answer_from_b();
    let g = t.pack().id;
    let copy = t.base.join("backup/log");
    backup::audit_copy(&t.root, "nas", &copy, "person:me").unwrap();

    // The new tree: its own folder, the same agreements.
    let new = t.base.join("work2");
    support::write(&new, ROOT_FILE, "");
    support::write(&new, AGREEMENTS_FILE, &fs::read_to_string(t.root.join(AGREEMENTS_FILE)).unwrap());
    support::write(&new, "b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n");
    let r = restore::audit_restore(&new, &copy, "person:me").unwrap();
    let v = audit::verify(&new).unwrap();
    assert_eq!(v.lines, r.lines + 1, "the copy, and the line that says where it stops");
    let last: Value = audit::read(&new, None, Some(1)).unwrap().pop().unwrap();
    assert_eq!(last["event"], "audit-restored");
    // One chain per tree.
    let e = restore::audit_restore(&new, &copy, "person:me").unwrap_err();
    assert!(e.to_string().contains("has an audit log"), "{e}");

    // Not there yet: --as its own name makes it, and its agreement's part goes back.
    let e = restore::plan(&new, t.folders(), &g, &Mode::Missing, &day(0)).unwrap_err();
    assert!(e.to_string().contains("--as company-a"), "{e}");
    let p = restore::plan(&new, t.folders(), &g, &Mode::As(T::a()), &day(0)).unwrap();
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    let r = restore::restore(&new, t.folders(), &p, "person:me", Some(&t.accepted())).unwrap();
    assert!(r.placed.contains(&"work/answer.md".to_owned()));
    let answer = new.join("company-a/work/answer.md");
    assert_eq!(fs::read_to_string(&answer).unwrap(), "built on B's price");
    let o = origin::of_path(&new, &answer).unwrap();
    assert!(o.iter().any(|s| s.agreement == NDA && s.owner.as_str() == "company-b"), "tagged again: {o:?}");
    assert!(origin::of_path(&new, &new.join("company-a/work/draft.md")).unwrap().is_empty(), "its own: no tag");
}

#[cfg(unix)]
#[test]
fn a_restore_never_writes_through_a_link_out_of_the_compartment() {
    let t = T::new("", "");
    t.w("a/work/sub/x.md", "x");
    let g = t.pack().id;
    fs::remove_dir_all(t.root.join("a/work/sub")).unwrap();
    let outside = t.base.join("outside");
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, t.root.join("a/work/sub")).unwrap();
    let e = run(&t, &g, Mode::Missing).unwrap_err();
    assert!(e.to_string().contains("leads out of the compartment"), "{e}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing written outside");
}

#[test]
fn the_agents_memory_goes_back_into_its_folder_and_is_never_overwritten() {
    let t = T::new("memory = true\n", "");
    support::write(&t.home(), "projects/-work-a/conv-own11111.jsonl", "our own conversation");
    support::write(&t.home(), "projects/-work-a/memory/notes.md", "what the agent remembers");
    let g = t.pack().id;
    fs::remove_file(t.home().join("projects/-work-a/conv-own11111.jsonl")).unwrap();
    support::write(&t.home(), "projects/-work-a/memory/notes.md", "remembered since");
    let r = run(&t, &g, Mode::Missing).unwrap();
    assert!(r.placed.contains(&"memory/claude/projects/-work-a/conv-own11111.jsonl".to_owned()), "{r:?}");
    assert_eq!(fs::read_to_string(t.home().join("projects/-work-a/conv-own11111.jsonl")).unwrap(), "our own conversation");
    assert_eq!(fs::read_to_string(t.home().join("projects/-work-a/memory/notes.md")).unwrap(), "remembered since", "never overwritten");
    assert!(r.kept.iter().any(|k| k.path == "memory/claude/projects/-work-a/memory/notes.md" && k.why.contains("never overwritten")), "{:?}", r.kept);
    assert!(!t.root.join("a/memory").exists(), "not into the compartment's folder");
    // Not even by --replace.
    let r = run(&t, &g, Mode::Replace).unwrap();
    assert_eq!(fs::read_to_string(t.home().join("projects/-work-a/memory/notes.md")).unwrap(), "remembered since");
    assert!(r.kept.iter().any(|k| k.path.ends_with("memory/notes.md")), "{:?}", r.kept);
    // As a new compartment: into that compartment's own agent folder.
    run(&t, &g, Mode::As(id("company-a2"))).unwrap();
    assert_eq!(fs::read_to_string(t.state.join("agents/company-a2/projects/-work-a/memory/notes.md")).unwrap(), "what the agent remembers");
    // Without the state folder there is nowhere to put it.
    let p = restore::plan(&t.root, backup::Folders::default(), &g, &Mode::As(id("company-a3")), &day(0)).unwrap();
    assert!(p.refused.iter().any(|r| r.path.contains("memory/claude/")), "{:?}", p.refused);
}

#[test]
fn a_conversation_under_an_agreement_goes_back_tagged_as_it_was() {
    let t = T::new(&format!("memory = true\n{CLAIM}"), "");
    t.session_reads_b("ra", "conv-1234abcd", "projects/-work-a/memory/prices.md");
    life::end(&t.root, "ra", "done").unwrap();
    let g = t.pack().id;
    let conv = t.home().join("projects/-work-a/conv-1234abcd.jsonl");
    fs::remove_file(&conv).unwrap();
    let p = restore::plan(&t.root, t.folders(), &g, &Mode::Missing, &day(0)).unwrap();
    let x = p.place.iter().find(|x| x.path == "projects/-work-a/conv-1234abcd.jsonl").expect("it goes back");
    assert_eq!((x.agreement.as_deref(), x.agent.as_deref(), x.how), (Some(NDA), Some("claude"), How::New));
    restore::restore(&t.root, t.folders(), &p, "person:me", Some(&t.accepted())).unwrap();
    assert!(conv.is_file());
    let tags = origin::of_path(&t.root, &conv).unwrap();
    assert!(tags.iter().any(|s| s.agreement == NDA), "{tags:?}");
}
