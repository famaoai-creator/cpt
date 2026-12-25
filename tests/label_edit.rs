//! `cpt label edit`: a label changed by parts — a TOML fragment merged in (add-only,
//! idempotent, conflicts reported and never overwritten) and keys or array entries taken
//! away — through the same lock, sha256, widening check and audit as `cpt label set`.

#![cfg(unix)]

use serde_json::json;
use std::fs;
use std::io::Write;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn tree() -> T {
    let t = T::new();
    t.label("company-a", "company-a", "allow = [\"claude\"]\n");
    t
}

/// A grant for this process as `cpt console grant` keeps it (no terminal in tests).
fn plant(t: &T) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let g = json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(SECRET.as_bytes()), "pid": std::process::id(),
                    "pid_started": cpt::life::process_started(std::process::id()),
                    "root": t.root, "by": "person:t", "created": now, "expires": now + 3600 });
    fs::create_dir_all(t.state.join("console-grants")).unwrap();
    fs::write(t.state.join("console-grants/g-0a1b.json"), g.to_string()).unwrap();
    format!("g-0a1b.{SECRET}")
}

fn edit(t: &T, input: &serde_json::Value, grant: Option<&str>) -> std::process::Output {
    let mut c = tree::cpt();
    c.args(["label", "edit", "company-a"])
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", t.root.parent().unwrap())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(g) = grant {
        c.env("CPT_CONSOLE_GRANT", g);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    ch.wait_with_output().unwrap()
}

fn label(t: &T) -> String {
    fs::read_to_string(t.root.join("company-a/.label.toml")).unwrap()
}

fn out(o: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stdout)))
}

#[test]
fn a_fragment_is_merged_in_with_the_documents_and_fragments_comments_kept() {
    let t = tree();
    let token = plant(&t);
    // Not without the person (no terminal here).
    let o = edit(&t, &json!({ "merge": "[intake.mail]\nkind = \"drop\"\n" }), None);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("for a person"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!label(&t).contains("intake"), "nothing written");

    let o = edit(&t, &json!({ "merge": "# about mail\n[intake.mail]\nkind = \"drop\"\n" }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = out(&o);
    assert_eq!(v["schema"], "cpt.label-edit/1");
    assert_eq!(v["changed"], true);
    assert_eq!(v["conflicts"].as_array().unwrap().len(), 0, "{v}");
    assert!(v["added"].as_array().unwrap().iter().any(|p| p == "intake"), "{v}");
    let text = label(&t);
    assert!(text.contains("[intake.mail]") && text.contains("kind = \"drop\""), "{text}");
    assert!(text.contains("# about mail"), "the fragment's comment is kept: {text}");
    assert!(text.contains("allow = [\"claude\"]"), "the document stands: {text}");

    // Idempotent: the same edit again changes nothing.
    let o = edit(&t, &json!({ "merge": "# about mail\n[intake.mail]\nkind = \"drop\"\n" }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(out(&o)["changed"], false);
}

#[test]
fn what_the_label_already_says_differently_is_a_conflict_never_overwritten() {
    let t = tree();
    let token = plant(&t);
    // `allow` unites; a scalar the person set is not overwritten; the rest still merges.
    let o = edit(&t, &json!({ "merge": "compartment = \"company-z\"\nallow = [\"claude\", \"web\"]\n" }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = out(&o);
    let conflicts = v["conflicts"].as_array().unwrap();
    assert!(conflicts.iter().any(|c| c["path"] == "compartment"), "the different scalar is a conflict: {v}");
    let text = label(&t);
    assert!(text.contains("compartment = \"company-a\""), "never overwritten: {text}");
    assert!(text.contains("\"web\""), "the allow array united: {text}");
    // And the merged result still holds as a label (web is built in).
    let sha = v["sha256"].as_str().unwrap();
    assert_ne!(sha, cpt::audit::sha256_hex("".as_bytes()));
}

#[test]
fn removals_take_keys_and_array_entries_and_remove_then_merge_replaces() {
    let t = tree();
    t.write(
        "company-a/.label.toml",
        "compartment = \"company-a\"\nallow = [\"claude\", \"web\"]\n[role.writer]\nllms = [\"claude\"]\nwrite = [\"work\"]\nshell = false\n",
    );
    let token = plant(&t);
    let o = edit(&t, &json!({ "remove": [{"path": ["allow"], "entry": "web"}, {"path": ["role", "writer", "write"]}, {"path": ["no-such"]}] }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = out(&o);
    assert_eq!(v["removed"].as_array().unwrap().len(), 2, "nothing-to-take is not listed: {v}");
    let text = label(&t);
    assert!(text.contains("allow = [\"claude\"]"), "{text}");
    assert!(!text.contains("write ="), "the key is gone: {text}");
    // Remove a table and merge it back in one edit: a replacement, not a conflict.
    let o = edit(&t, &json!({ "merge": "[role.writer]\nllms = [\"claude\"]\nshell = true\n", "remove": [{"path": ["role", "writer"]}] }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = out(&o);
    assert_eq!(v["conflicts"].as_array().unwrap().len(), 0, "{v}");
    assert!(label(&t).contains("shell = true"), "{}", label(&t));
}

#[test]
fn what_does_not_hold_is_not_written_and_was_is_checked() {
    let t = tree();
    let token = plant(&t);
    // An allow the connections do not define: refused, the label unchanged.
    let before = label(&t);
    let o = edit(&t, &json!({ "merge": "allow = [\"nowhere\"]\n" }), Some(&token));
    assert!(!o.status.success(), "nowhere is not defined");
    assert!(String::from_utf8_lossy(&o.stderr).contains("not defined"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(label(&t), before);
    // A label that does not parse after the merge (here: an unknown key) is not written either.
    let o = edit(&t, &json!({ "merge": "allows = [\"claude\"]\n" }), Some(&token));
    assert!(!o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(label(&t), before);
    // was: a label changed meanwhile is not edited over.
    let o = edit(&t, &json!({ "merge": "[intake.m]\nkind = \"drop\"\n", "was": "00" }), Some(&token));
    assert!(String::from_utf8_lossy(&o.stderr).contains("changed since it was read"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(label(&t), before);
    // Neither merge nor remove: nothing to do.
    let o = edit(&t, &json!({}), Some(&token));
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("nothing to do"), "{}", String::from_utf8_lossy(&o.stderr));
    // The change is recorded, as `label set` records it.
    let o = edit(&t, &json!({ "merge": "[intake.m]\nkind = \"drop\"\n" }), Some(&token));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let log = fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert!(log.contains("label-changed"), "recorded");
}

/// A session proposes a label change by the edit form alone: cpt computes the whole text,
/// and the proposal waits in the queue as one written whole does (the person applies it
/// with one word; the apply is the same path either way).
#[test]
fn a_session_proposes_by_the_edit_form_and_the_apply_is_the_same_path() {
    let t = tree();
    let propose = |input: serde_json::Value| {
        let mut c = tree::cpt();
        c.args(["label", "propose", "company-a"])
            .current_dir(t.root.join("company-a"))
            .env("CPT_SESSION", "company-a")
            .env("CPT_CONFIG_DIR", &t.config)
            .env("CPT_STATE_DIR", &t.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut ch = c.spawn().unwrap();
        ch.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        ch.wait_with_output().unwrap()
    };
    // A conflict is not proposed: the person reviewing the diff could not tell what was
    // never merged.
    let o = propose(json!({ "merge": "compartment = \"other\"\n", "why": "w" }));
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("conflicts"), "{}", String::from_utf8_lossy(&o.stderr));
    // A clean merge is proposed; its text is the merged whole, not the fragment.
    let o = propose(json!({ "merge": "allow = [\"claude\"]\n\n[intake.m]\nkind = \"drop\"\n", "why": "need them" }));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let pid = v["id"].as_str().unwrap().to_owned();
    let waiting = cpt::proposal::waiting(&t.state).unwrap();
    let p = waiting.iter().find(|p| p.id == pid).expect("in the queue");
    assert!(
        p.text.contains("[intake.m]") && p.text.contains("allow = [\"claude\"]") && p.text.contains("compartment = \"company-a\""),
        "the whole text: {}",
        p.text
    );
    // The apply is the same path as a whole-text proposal's: the label becomes the text.
    cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    cpt::proposal::decide(&t.root, &t.state, &t.config, &pid, "apply", "person:me", &|n| n == "claude").unwrap();
    let text = label(&t);
    assert!(text.contains("[intake.m]") && text.contains("allow = [\"claude\"]"), "{text}");
}

/// `cpt label check` given the edit form answers of the text cpt would write: the person is
/// shown what cpt would make of the parts, read only, before anything is written.
#[test]
fn check_reads_the_edit_form_as_what_would_be_written() {
    let t = tree();
    let mut c = tree::cpt();
    c.args(["label", "check", "company-a"])
        .current_dir(&t.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", t.root.parent().unwrap())
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    let input = json!({ "merge": "compartment = \"company-z\"\n[intake.m]\nkind = \"drop\"\n", "remove": [] });
    ch.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.label-check/1");
    assert_eq!(v["ok"], true, "{v}");
    let text = v["text"].as_str().unwrap_or_default();
    assert!(text.contains("[intake.m]"), "the merged text is answered: {v}");
    assert!(text.contains("compartment = \"company-a\""), "the conflict is not overwritten: {v}");
    assert!(v["conflicts"].as_array().unwrap().iter().any(|c| c["path"] == "compartment"), "{v}");
    // Nothing was written: it is read only.
    assert!(!label(&t).contains("intake"), "{}", label(&t));
    // text and the edit form together are refused.
    let mut c = tree::cpt();
    c.args(["label", "check", "company-a"])
        .current_dir(&t.root)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    ch.stdin.take().unwrap().write_all(json!({ "text": "x", "merge": "y = 1\n" }).to_string().as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("not both"), "{}", String::from_utf8_lossy(&o.stderr));
}

/// Every kit's `request.label` fragment merges into a plain label with no conflict, the
/// result still parses as a label and says the fragment (as `cpt kit status` answers it),
/// and merging it again changes nothing. This is what makes `cpt kit adopt` a merge.
#[test]
fn every_kits_label_fragment_merges_cleanly() {
    let kits = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kits");
    let mut checked = 0;
    for e in fs::read_dir(&kits).unwrap().flatten() {
        let file = e.path().join("kit.toml");
        let Ok(text) = fs::read_to_string(&file) else { continue };
        let doc: toml::Value = toml::from_str(&text).unwrap();
        let Some(fragment) = doc.get("request").and_then(|r| r.get("label")).and_then(|l| l.as_str()) else { continue };
        checked += 1;
        let pin = "0".repeat(64);
        let fragment = fragment.replace("<compartment>", "company-a").replace("<config>", "/config").replace("filled-by-cpt-kit-status", &pin);
        let base = "compartment = \"company-a\"\nallow = []\n";
        let outcome = cpt::merge::edit(base, Some(&fragment), &[]).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert!(outcome.conflicts.is_empty(), "{}: {:?}", file.display(), outcome.conflicts);
        // The result parses as a label and says the fragment.
        let parsed = cpt::label::Label::parse(&outcome.text);
        assert!(parsed.is_ok(), "{}: merged label does not parse: {:?}", file.display(), parsed.err());
        let have: toml::Value = toml::from_str(&outcome.text).unwrap();
        let want: toml::Value = toml::from_str(&fragment).unwrap();
        assert!(cpt::merge::says(&have, &want), "{}: merged label does not say the fragment", file.display());
        // Idempotent.
        let again = cpt::merge::edit(&outcome.text, Some(&fragment), &[]).unwrap();
        assert!(!again.changed, "{}: merging again changes the text", file.display());
    }
    assert!(checked >= 10, "the kits of the repository are checked ({checked})");
}

#[test]
fn a_request_file_keeps_the_same_gate_and_size_limit() {
    let t = tree();
    let file = t.root.join("edit.json");
    let run = |grant: Option<String>| {
        let mut c = t.cpt("");
        c.args(["label", "edit", "company-a", "--in"]).arg(&file).stdin(Stdio::null());
        if let Some(token) = grant {
            c.env("CPT_CONSOLE_GRANT", token);
        }
        c.output().unwrap()
    };
    fs::write(&file, json!({"merge":"[intake.mail]\nkind = \"drop\"\n"}).to_string()).unwrap();
    let refused = run(None);
    assert!(!refused.status.success() && !label(&t).contains("intake"));
    let token = plant(&t);
    assert_eq!(out(&run(Some(token.clone())))["changed"], true);
    fs::write(&file, vec![b' '; (1 << 20) + 1]).unwrap();
    let oversized = run(Some(token));
    assert!(!oversized.status.success() && String::from_utf8_lossy(&oversized.stderr).contains("1 MiB"));
}
