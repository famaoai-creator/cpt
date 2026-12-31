//! Backing a compartment up outside the tree (`cpt backup`): what a generation holds, the
//! basis for another compartment's information in it, its disposal reaching the backups,
//! the generations kept, and the audit log copied.

use cpt::*;
use serde_json::Value;
use std::fs;

#[path = "support/tree.rs"]
mod support;
use support::day;
#[path = "support/backup.rs"]
mod fixture;
use fixture::{NDA, T};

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
    let p = backup::plan(&t.root, t.folders(), &T::a(), "nas", &day(0), false).unwrap();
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
    let e = backup::pack(&t.root, &p, "person:me", &t.accepted()).unwrap_err();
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
    let d = dispose::dispose(&t.root, None, NDA, &day(0), "person:me").unwrap();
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
    let d = dispose::dispose(&t.root, None, NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.unreached.len(), 1, "{:?}", d.backups);
    assert_eq!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().backups.len(), 1, "still to dispose of");
    fs::rename(&away, t.base.join("backup")).unwrap();
    let d = dispose::dispose(&t.root, None, NDA, &day(0), "person:me").unwrap();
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

#[test]
fn a_log_rewritten_whole_no_longer_goes_on_from_its_copy() {
    let t = T::new("", "");
    t.pack();
    let dest = t.base.join("backup/log");
    let c = backup::audit_copy(&t.root, "nas", &dest, "person:me").unwrap();
    // The log goes on: it still holds the copy's head.
    t.pack();
    let a = backup::audit_against(&t.root, &dest).unwrap();
    assert_eq!(a.matches, Some(true), "{a:?}");
    assert_eq!((a.copy_lines, a.copy_head.as_str()), (c.lines, c.head.as_str()));
    // Rewritten from the start: it verifies on its own, and the copy finds it out.
    fs::remove_file(audit::log_path(&t.root)).unwrap();
    for i in 0..(c.lines + 3) {
        audit::append(&t.root, &serde_json::json!({ "tool": "test", "access": "note", "note": i })).unwrap();
    }
    audit::verify(&t.root).unwrap();
    let a = backup::audit_against(&t.root, &dest).unwrap();
    assert_eq!(a.matches, Some(false), "{a:?}");
    assert!(a.problems.iter().any(|p| p.contains("rewritten")), "{:?}", a.problems);
    // The copy is evidence: the next copy does not replace it.
    let before = fs::read(dest.join("head.json")).unwrap();
    let e = backup::audit_copy(&t.root, "nas", &dest, "person:me").unwrap_err();
    assert!(e.to_string().contains("does not go on from the copy"), "{e}");
    assert_eq!(fs::read(dest.join("head.json")).unwrap(), before);
    // Cut back below the copy: lines were removed.
    fs::remove_file(audit::log_path(&t.root)).unwrap();
    let a = backup::audit_against(&t.root, &dest).unwrap();
    assert!(a.matches == Some(false) && a.problems.iter().any(|p| p.contains("fewer")), "{a:?}");
}

#[test]
fn audit_verify_against_says_so_by_its_exit_code() {
    let t = T::new("", "");
    t.pack();
    let dest = t.base.join("backup/log");
    backup::audit_copy(&t.root, "nas", &dest, "person:me").unwrap();
    let run = || {
        support::cpt()
            .args(["audit", "verify", "--against", dest.to_str().unwrap()])
            .current_dir(&t.root)
            .env("CPT_CONFIG_DIR", t.base.join("config"))
            .env("CPT_STATE_DIR", t.base.join("state"))
            .output()
            .unwrap()
    };
    let o = run();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((v["schema"].as_str(), v["matches"].as_bool()), (Some("cpt.audit-against/1"), Some(true)));
    fs::remove_file(audit::log_path(&t.root)).unwrap();
    for i in 0..5 {
        audit::append(&t.root, &serde_json::json!({ "tool": "test", "access": "note", "note": i })).unwrap();
    }
    assert_eq!(run().status.code(), Some(1), "a rewritten log");
}

#[test]
fn memory_goes_in_only_where_the_adapter_names_it_and_never_the_sign_in() {
    let t = T::new("memory = true\n", "");
    support::write(&t.home(), "projects/-work-a/conv-own11111.jsonl", "our own conversation");
    support::write(&t.home(), ".credentials.json", "{\"token\":\"secret\"}");
    support::write(&t.home(), "settings.json", "{}");
    support::write(&t.state, "agents/company-a.codex/history.jsonl", "codex history");
    support::write(&t.state, "agents/company-a.codex/auth.json", "{}");
    let p = t.pack();
    let dir = t.place().join(&p.id);
    assert_eq!(fs::read_to_string(dir.join("own/memory/claude/projects/-work-a/conv-own11111.jsonl")).unwrap(), "our own conversation");
    assert_eq!(fs::read_to_string(dir.join("own/memory/codex/history.jsonl")).unwrap(), "codex history");
    for never in ["own/memory/claude/.credentials.json", "own/memory/claude/settings.json", "own/memory/codex/auth.json"] {
        assert!(!dir.join(never).exists(), "{never}");
    }
    let v = backup::verify(&dir, Some(&t.root)).unwrap();
    assert!(v.ok, "{v:?}");
    // Without memory = true, nothing of it goes.
    let t = T::new("", "");
    support::write(&t.home(), "projects/-work-a/conv-own11111.jsonl", "our own conversation");
    assert!(!t.plan().unwrap().files.iter().any(|f| f.path.contains("memory/")));
}

#[test]
fn a_conversation_that_took_in_an_agreements_information_goes_into_its_part() {
    let claim = "memory = true\n[backup.nas.claims]\nnda-ba = \"NDA 5\"\n";
    let t = T::new(claim, "");
    t.session_reads_b("ra", "conv-1234abcd", "projects/-work-a/memory/prices.md");
    let p = t.plan().unwrap();
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    let paths: Vec<&str> = p.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"agreements/nda-ba/memory/claude/projects/-work-a/conv-1234abcd.jsonl"), "{paths:?}");
    // A file the session wrote into the agent's own memory is tagged where it lies.
    assert!(paths.contains(&"agreements/nda-ba/memory/claude/projects/-work-a/memory/prices.md"), "{paths:?}");
    assert!(!paths.iter().any(|p| p.starts_with("own/memory/")), "{paths:?}");
}

#[test]
fn memory_no_disposal_could_find_stays_out() {
    let t = T::new("memory = true\n[backup.nas.claims]\nnda-ba = \"NDA 5\"\n", "");
    t.session_reads_b("ra", "conv-1234abcd", "projects/-work-a/memory/prices.md");
    // Written outside any session cpt saw: once a session here took another's information
    // in, it may carry it, and no disposal would find it.
    support::write(&t.home(), "projects/-work-a/unseen.md", "who knows");
    let p = t.plan().unwrap();
    let r = p.refused.iter().find(|r| r.path.ends_with("projects/-work-a/unseen.md")).expect("it stays out");
    assert!(r.why.contains("no disposal could find"), "{}", r.why);
    assert!(p.covers.is_some(), "the areas are whole: a backup of them still counts");
}

const PUT: &str = "put = \"second\"\n[backup.nas.claims]\nnda-ba = \"NDA 5\"\n";

#[test]
fn a_worker_carries_each_generation_on_and_a_disposal_removes_the_part_there_too() {
    let t = T::new(PUT, "");
    let second = t.second("");
    t.answer_from_b();
    let p = t.plan().unwrap();
    assert_eq!(p.put.as_deref(), Some("second"));
    let g = backup::pack(&t.root, &p, "person:me", &t.accepted()).unwrap();
    assert_eq!((g.put.as_deref(), g.reference.as_deref()), (Some("second"), Some(g.id.as_str())));
    assert_eq!(fs::read_to_string(second.join(&g.id).join("agreements/nda-ba/work/answer.md")).unwrap(), "built on B's price");
    assert!(second.join(&g.id).join("manifest.json").is_file(), "the generation as it is");
    let put: Vec<Value> = t.log().into_iter().filter(|l| l["event"].as_str().is_some_and(|e| e.starts_with("backup-put"))).collect();
    assert_eq!(put.iter().map(|l| l["event"].as_str().unwrap()).collect::<Vec<_>>(), ["backup-put", "backup-put-done"]);
    assert_eq!(put[1]["ok"], true);
    assert!(backup::backed_up(&t.root, &T::a()).unwrap());
    // Even once the generation's folder is gone (keep), what the worker holds is disposed of.
    fs::remove_dir_all(t.place().join(&g.id)).unwrap();
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    let h = dispose::holdings(&t.root, NDA, &day(0)).unwrap();
    assert_eq!(h.put_backups.len(), 1, "{:?}", h.put_backups);
    let d = dispose::dispose(&t.root, Some((&t.config, &t.accepted())), NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.put_removed, vec![(g.id.clone(), "second".to_owned())], "{:?}", d.backups);
    assert!(!second.join(&g.id).join("agreements/nda-ba").exists());
    assert!(second.join(&g.id).join("own/work/draft.md").is_file(), "only the part");
    assert!(t.log().iter().any(|l| l["event"] == "backup-put-part-removed" && l["id"] == g.id.as_str()));
    assert!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().is_empty(), "nothing left");
}

#[test]
fn a_worker_that_fails_leaves_it_unbacked_and_its_removal_is_asked_again() {
    let t = T::new(PUT, "");
    let second = t.second("");
    t.answer_from_b();
    // The worker cannot put now (its folder is a file).
    fs::write(&second, "not a folder").unwrap();
    let e = backup::pack(&t.root, &t.plan().unwrap(), "person:me", &t.accepted()).unwrap_err();
    assert!(e.to_string().contains("did not reach 'second'"), "{e}");
    assert!(!backup::backed_up(&t.root, &T::a()).unwrap(), "made, not carried on");
    let g = backup::generations(&t.root, &T::a()).unwrap();
    assert_eq!(g[0].put, Some(false));
    // Handed over all the same: its disposal asks the worker, until it confirms.
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    let d = dispose::dispose(&t.root, Some((&t.config, &t.accepted())), NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.unreached.len(), 1, "{:?}", d.backups);
    assert_eq!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().put_backups.len(), 1, "still to dispose of");
    // Without the operator's folder it cannot be found either.
    let d = dispose::dispose(&t.root, None, NDA, &day(0), "person:me").unwrap();
    assert!(d.backups.unreached[0].1.contains("operator's folder"), "{:?}", d.backups);
    fs::remove_file(&second).unwrap();
    let d = dispose::dispose(&t.root, Some((&t.config, &t.accepted())), NDA, &day(0), "person:me").unwrap();
    assert_eq!(d.backups.put_removed.len(), 1, "{:?}", d.backups);
    assert!(dispose::holdings(&t.root, NDA, &day(0)).unwrap().is_empty());
}

#[test]
fn a_worker_runs_only_pinned_and_as_the_operator_declares_it() {
    let t = T::new(PUT, "");
    // Named by the label, not declared by the operator.
    let e = t.plan().unwrap_err();
    assert!(e.to_string().contains("declares no [put.second]"), "{e}");
    t.second("");
    assert!(ext::installed(&t.config).unwrap().iter().any(|x| x["kind"] == "bundle-put" && x["id"] == "second" && x["pinned"] == true));
    // A pin that does not hold: not run.
    let text = fs::read_to_string(t.config.join(backup::CONFIG_FILE)).unwrap();
    let sha = text.split('"').nth(3).unwrap().to_owned();
    fs::write(t.config.join(backup::CONFIG_FILE), text.replace(&sha, &"0".repeat(64))).unwrap();
    let e = backup::pack(&t.root, &t.plan().unwrap(), "person:me", &t.accepted()).unwrap_err();
    assert!(e.to_string().contains("pinned"), "{e}");
    let (wrong, _) = ext::check(&t.config).unwrap();
    assert!(wrong.iter().any(|w| w.contains("bundle-put 'second'")), "{wrong:?}");
    // What the operator may write.
    let prog = format!("{:?}", std::env::temp_dir().join("worker").display().to_string());
    let pin = format!("sha256 = \"{}\"\n", "0".repeat(64));
    for (bad, why) in [
        (format!("[put.x]\ncommand = [\"relative\"]\n{pin}"), "absolute"),
        (format!("[put.x]\ncommand = [{prog}]\n"), "sha256"),
        (format!("[put.x]\ncommand = [{prog}]\n{pin}env = {{ PATH = \"/tmp\" }}\n"), "CPT_PUT_"),
        (format!("[put.x]\ncommand = [{prog}]\n{pin}timeout_secs = 0\n"), "timeout_secs"),
    ] {
        let e = backup::check_config(&bad).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
}
