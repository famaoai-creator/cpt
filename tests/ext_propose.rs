//! An extension grant (`<config>/ext/<name>.toml`, e.g. a capture-audio grant) proposed by a
//! session for its own compartment (`cpt ext propose`, the cpt tool `propose_extension_grant`):
//! it waits in the person's queue, nothing is active until the person applies it at the
//! terminal, and applying it writes the file and accepts that one file as `cpt ext accept` does.
use cpt::proposal;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

const MARK: &str = "https://only-in-the-body.example";

fn grant(scopes: &str) -> String {
    format!("endpoint = \"{MARK}\"\n\n[[grants]]\nevent = \"weekly\"\nstart_unix = 100\nend_unix = 200\n\n[cpt]\nscopes = {scopes}\n")
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), _tmp: tmp };
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        for c in ["company-a", "company-b"] {
            t.w(&t.root.join(c).join(".label.toml"), &format!("compartment = \"{c}\"\nallow = []\n"));
        }
        fs::create_dir_all(&t.state).unwrap();
        fs::create_dir_all(&t.config).unwrap();
        t
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn a() -> cpt::CompartmentId {
        cpt::CompartmentId::new("company-a").unwrap()
    }
    fn propose(&self, text: &str, why: &str) -> Result<proposal::Proposal, String> {
        proposal::propose_ext(&self.root, &self.config, &self.state, &T::a(), "media", text, why, "agent:r1", 1).map_err(String::from)
    }
    fn decide(&self, id: &str, word: &str, by: &str) -> Result<Value, String> {
        proposal::decide(&self.root, &self.state, &self.config, id, word, by, &|_| true)
    }
    fn file(&self) -> PathBuf {
        self.config.join("ext/media.toml")
    }
    fn log(&self) -> String {
        serde_json::to_string(&cpt::audit::read(&self.root, None, None).unwrap()).unwrap()
    }
    fn cpt_in(&self, dir: &str, args: &[&str], session: Option<&str>) -> (bool, Value, String) {
        let mut cmd = tree::cpt();
        cmd.args(args)
            .current_dir(self.root.join(dir))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(s) = session {
            cmd.env("CPT_SESSION", s);
        }
        let out = cmd.output().unwrap();
        let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        (out.status.success(), v, String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn sha(t: &str) -> String {
    cpt::audit::sha256_hex(t.as_bytes())
}

#[test]
fn a_proposed_extension_grant_is_active_only_when_the_person_applies_it() {
    let t = T::new();
    // What the person accepted before: everything as it was.
    cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap();
    let text = grant("[\"company-a\"]");
    let p = t.propose(&text, "record the weekly meeting").unwrap();
    assert!(!t.file().exists(), "nothing is written by proposing");
    assert!(cpt::ext::require_accepted_file(&t.state, "ext/media.toml", &sha(&text)).is_err());
    // In the person's queue, for the terminal only, with what it adds.
    let qs = cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).expect("in the queue");
    assert_eq!((q.decision.as_str(), q.options.clone(), q.person_only), ("ext", vec!["apply".to_owned(), "reject".to_owned()], true));
    // An unrelated change the person has not looked at stays unaccepted.
    t.w(&t.config.join("gate.toml"), "command = []\n");
    let v = t.decide(&p.id, "apply", "person:me").unwrap();
    assert_eq!(v["accepted"], true, "{v}");
    assert_eq!(fs::read_to_string(t.file()).unwrap(), text);
    cpt::ext::require_accepted_file(&t.state, "ext/media.toml", &sha(&text)).unwrap();
    assert_eq!(cpt::store::registered(&t.config, "media").unwrap().scopes, vec!["company-a"]);
    let s = cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap();
    assert_eq!(s.added, vec!["gate.toml"], "{s:?}");
    assert!(proposal::waiting(&t.state).unwrap().is_empty());
}

#[test]
fn a_rejected_extension_grant_changes_nothing_and_is_discarded() {
    let t = T::new();
    let p = t.propose(&grant("[\"company-a\"]"), "record the weekly meeting").unwrap();
    t.decide(&p.id, "reject", "person:me").unwrap();
    assert!(!t.file().exists());
    assert!(proposal::waiting(&t.state).unwrap().is_empty());
    let kept = fs::read_to_string(t.state.join("proposals.json")).unwrap();
    assert!(!kept.contains(MARK), "the rejected text is discarded: {kept}");
    assert!(t.log().contains("ext-proposal-rejected"));
    // Rejected is done: it is not applied afterwards.
    assert!(t.decide(&p.id, "apply", "person:me").is_err());
}

#[test]
fn a_malformed_or_oversized_extension_grant_is_refused_when_proposed() {
    let t = T::new();
    for (text, why) in [
        ("endpoint = \n".to_owned(), "bad toml"),
        ("[cpt]\nscopes = [\"company-a\"]\nwidens = true\n".to_owned(), "unknown [cpt] key"),
        ("[cpt]\nscopes = [\"Not A Compartment\"]\n".to_owned(), "bad scope"),
        (format!("pad = \"{}\"\n{}", "x".repeat(proposal::MAX_EXT_BYTES), grant("[\"company-a\"]")), "too large"),
    ] {
        assert!(t.propose(&text, "why").is_err(), "{why}");
    }
    assert!(t.propose(&grant("[\"company-a\"]"), "").is_err(), "a proposal gives its reason");
    assert!(t.propose(&grant("[\"company-a\"]"), "two\nlines").is_err(), "in one line");
    assert!(proposal::propose_ext(&t.root, &t.config, &t.state, &T::a(), "Bad_Name", &grant("[\"company-a\"]"), "why", "agent:r1", 1).is_err());
    // A change larger than the person is shown is split.
    let many: String = (0..41).map(|i| format!("k{i} = {i}\n")).collect();
    assert!(t.propose(&format!("{many}{}", grant("[\"company-a\"]")), "many").is_err());
    assert!(proposal::waiting(&t.state).unwrap().is_empty());
    // The same grant, well formed, is taken.
    t.propose(&grant("[\"company-a\"]"), "why").unwrap();
}

#[test]
fn a_grant_for_another_compartment_or_every_one_is_not_proposed() {
    let t = T::new();
    for scopes in ["[\"company-b\"]", "[\"*\"]", "[\"operator\"]", "[\"company-a\", \"company-b\"]", "[]"] {
        let e = t.propose(&grant(scopes), "why").unwrap_err();
        assert!(e.contains("alone"), "{scopes}: {e}");
    }
    assert!(t.propose(&format!("{}surface = true\n", grant("[\"company-a\"]")), "why").is_err(), "a surface is the person's");
    // A registration the person wrote for other scopes is not replaced by company-a's proposal.
    t.w(&t.file(), &grant("[\"company-a\", \"company-b\"]"));
    let e = t.propose(&grant("[\"company-a\"]"), "why").unwrap_err();
    assert!(e.contains("not company-a's to replace"), "{e}");
    // One scoped to company-a alone may be: the person sees what changes.
    t.w(&t.file(), &grant("[\"company-a\"]"));
    let p = t.propose(&grant("[\"company-a\"]").replace("end_unix = 200", "end_unix = 300"), "longer meeting").unwrap();
    let title = proposal::title(&t.root, &t.config, &t.state, &p);
    assert!(title.contains("- [[grants]] end_unix = 200") && title.contains("+ [[grants]] end_unix = 300") && title.contains("replace"), "{title}");
    // A session of company-a, through its cpt tool, for company-b: refused.
    let server = cpt::mcp::Server {
        session: Some(T::a()),
        run: Some("r1".into()),
        cwd: t.root.join("company-a"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |text: &str| tree::mcp_call(&server, "propose_extension_grant", json!({ "name": "recorder", "text": text, "why": "meeting" })).1;
    assert!(call(&grant("[\"company-b\"]")).contains("alone"));
    assert!(call(&grant("[\"company-a\"]")).contains("waits in the person's queue"));
    // On the command line too: a session of company-a does not name company-b.
    let f = t.root.join("company-a/recorder.toml");
    t.w(&f, &grant("[\"company-a\"]").replace("weekly", "daily"));
    let (ok, _, err) = t.cpt_in("company-a", &["ext", "propose", "recorder.toml", "--compartment", "company-b", "--why", "x"], Some("company-a"));
    assert!(!ok && err.contains("company-a only"), "{err}");
    let (ok, v, err) = t.cpt_in("company-a", &["ext", "propose", "recorder.toml", "--why", "daily standup"], Some("company-a"));
    assert!(ok, "{err}");
    assert_eq!((v["what"].as_str(), v["ext"].as_str(), v["compartment"].as_str()), (Some("ext"), Some("recorder"), Some("company-a")), "{v}");
    // A session whose compartment cpt cannot tell (outside every compartment) names none.
    t.w(&t.root.join("recorder.toml"), &grant("[\"company-b\"]"));
    let out = tree::cpt()
        .args(["ext", "propose", "recorder.toml", "--compartment", "company-b", "--why", "x"])
        .current_dir(&t.root)
        .env("CPT_RUN", "r1")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("compartment is not known"), "{err}");
}

#[test]
fn a_pending_grant_changed_since_it_was_proposed_is_not_applied() {
    let t = T::new();
    let p = t.propose(&grant("[\"company-a\"]"), "why").unwrap();
    // Someone edits the stored proposal: its text no longer has the sha256 audited.
    let path = t.state.join("proposals.json");
    let stored = fs::read_to_string(&path).unwrap();
    fs::write(&path, stored.replace("start_unix = 100", "start_unix = 0")).unwrap();
    let e = t.decide(&p.id, "apply", "person:me").unwrap_err();
    assert!(e.contains("changed since it was proposed"), "{e}");
    assert!(!t.file().exists());
    // As stored, it applies; a registration written since the proposal is not overwritten.
    fs::write(&path, &stored).unwrap();
    t.w(&t.file(), &grant("[\"company-a\"]").replace("weekly", "other"));
    let e = t.decide(&p.id, "apply", "person:me").unwrap_err();
    assert!(e.contains("changed since"), "{e}");
    fs::remove_file(t.file()).unwrap();
    t.decide(&p.id, "apply", "person:me").unwrap();
    assert!(t.file().exists());
}

#[test]
fn a_rule_an_agent_or_a_channel_never_applies_an_extension_grant() {
    let t = T::new();
    assert!(!cpt::autonomy::DELEGABLE.contains(&"ext") && cpt::autonomy::NEVER.contains(&"ext"));
    t.w(&t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"ext\"\ncompartment = \"company-a\"\nmode = \"live\"\n");
    let e = cpt::autonomy::load(&t.config).unwrap_err();
    assert!(e.contains("never delegated"), "{e}");
    let p = t.propose(&grant("[\"company-a\"]"), "why").unwrap();
    for by in ["policy:r-1 (owner P)", "agent:r1", "program", "person:me@company-a/slack"] {
        assert!(t.decide(&p.id, "apply", by).is_err(), "{by}");
    }
    let qs = cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).unwrap();
    assert!(cpt::queue::answer(&t.root, &t.state, &t.config, &q.id, "apply", "", "person:me", "company-a/slack", 3).is_err(), "not on a channel");
    assert!(!t.file().exists());
    // The person at the terminal does.
    cpt::queue::answer(&t.root, &t.state, &t.config, &q.id, "apply", "", "person:me", "terminal", 4).unwrap();
    assert!(t.file().exists());
}

#[test]
fn the_audit_log_has_the_grant_s_sha256_not_its_text_and_waiting_grants_are_capped() {
    let t = T::new();
    let text = grant("[\"company-a\"]");
    let p = t.propose(&text, "a reason only the queue shows").unwrap();
    let log = t.log();
    assert!(log.contains("ext-proposed") && log.contains(&sha(&text)), "{log}");
    assert!(!log.contains(MARK) && !log.contains("a reason only the queue shows"), "{log}");
    t.decide(&p.id, "apply", "person:me").unwrap();
    let log = t.log();
    assert!(log.contains("extensions-accepted") && !log.contains(MARK), "{log}");
    // At most MAX_EXT_WAITING wait at once; the same one again is the one waiting.
    for i in 0..proposal::MAX_EXT_WAITING {
        let x = t.propose(&text.replace("weekly", &format!("w{i}")), "why").unwrap();
        assert_eq!(t.propose(&text.replace("weekly", &format!("w{i}")), "again").unwrap().id, x.id);
    }
    let e = t.propose(&text.replace("weekly", "one-more"), "why").unwrap_err();
    assert!(e.contains("at most"), "{e}");
}

#[test]
fn a_proposed_grant_never_names_a_program_in_the_tree_or_cpts_folders() {
    let t = T::new();
    cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap();
    let script = t.root.join("company-a/work/x.sh");
    t.w(&script, "#!/bin/sh\n");
    let with = |path: &Path| format!("keep_awake = \"{}\"\n{}", path.display(), grant("[\"company-a\"]"));
    for inside in [script.clone(), t.config.join("x"), t.state.join("x")] {
        let err = t.propose(&with(&inside), "keep awake").unwrap_err();
        assert!(err.contains("inside the managed tree"), "{err}");
    }
    // A program outside them is proposed, and the queue names it for the person.
    let p = t.propose(&with(Path::new("/usr/bin/caffeinate")), "keep awake").unwrap();
    let qs = cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).expect("in the queue");
    let title = q.title.own().expect("a proposal is the compartment's own");
    assert!(title.contains("NAMES PATHS") && title.contains("/usr/bin/caffeinate"), "{title}");
}

#[test]
fn a_proposed_grant_gives_programs_by_absolute_path_and_the_queue_flags_relative_paths() {
    let t = T::new();
    cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap();
    // Relative to a home or the current folder, or a program that is not absolute: refused.
    for (line, shown) in [
        ("keep_awake = \"~/bin/awake\"\n", "~/bin/awake"),
        ("keep_awake = \"./awake.sh\"\n", "./awake.sh"),
        ("ffmpeg = \"../bin/ffmpeg\"\n", "../bin/ffmpeg"),
        ("command = \"bin/worker\"\n", "bin/worker"),
    ] {
        let err = t.propose(&format!("{line}{}", grant("[\"company-a\"]")), "why").unwrap_err();
        assert!(err.contains(shown) && err.contains("give the absolute path"), "{err}");
    }
    // Absolute: proposed. A relative path is named in the queue for the person; an ordinary
    // word is not, even when a program of that name is on PATH.
    let text = format!("ffmpeg = \"/opt/homebrew/bin/ffmpeg\"\nstream_input = \"sh\"\nmode = \"sh\"\noutput = \"work/meetings\"\n{}", grant("[\"company-a\"]"));
    let p = t.propose(&text, "record").unwrap();
    let qs = cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).expect("in the queue");
    let title = q.title.own().expect("a proposal is the compartment's own");
    assert!(title.contains("NAMES PATHS") && title.contains("/opt/homebrew/bin/ffmpeg"), "{title}");
    assert!(title.contains("NOT ABSOLUTE") && title.contains("work/meetings") && !title.contains("sh (/"), "{title}");
    assert!(!title.contains("only-in-the-body.example (") && !title.contains("weekly ("), "{title}");
}

#[test]
fn a_proposed_grant_never_names_a_program_by_bare_name_and_the_error_gives_its_path() {
    let t = T::new();
    cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap();
    // The path the host finds for `sh` on PATH, as the error must name it.
    let sh = cpt::platform::Facts::host().find("sh").expect("sh is on PATH");
    for line in ["keep_awake = \"sh\"\n", "command = [\"sh\", \"-c\", \"true\"]\n", "[worker]\nprogram = \"sh\"\n", "ffmpeg = \"sh\"\n"] {
        let text = if line.starts_with('[') { format!("{}{line}", grant("[\"company-a\"]")) } else { format!("{line}{}", grant("[\"company-a\"]")) };
        let err = t.propose(&text, "why").unwrap_err();
        assert!(err.contains(&format!("sh names {}: write that path instead", sh.display())), "{line}: {err}");
    }
    // Not on PATH: the error says so.
    let err = t.propose(&format!("keep_awake = \"no-such-program-cpt-test\"\n{}", grant("[\"company-a\"]")), "why").unwrap_err();
    assert!(err.contains("no-such-program-cpt-test is not found on PATH"), "{err}");
    // The absolute path the error gave is proposed.
    t.propose(&format!("keep_awake = '{}'\n{}", sh.display(), grant("[\"company-a\"]")), "why").unwrap();
}

#[test]
fn ext_check_warns_of_an_accepted_grant_that_names_a_program_by_bare_name() {
    let t = T::new();
    // Written (and accepted) before proposals refused bare names.
    t.w(&t.file(), &format!("keep_awake = \"sh\"\nmode = \"sh\"\n{}", grant("[\"company-a\"]")));
    let sh = cpt::platform::Facts::host().find("sh").expect("sh is on PATH");
    let (ok, out, err) = t.cpt_in("", &["ext", "check"], None);
    assert!(ok, "a warning does not fail the check: {out} {err}");
    let warnings = out["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "only the program setting, not the ordinary word: {out}");
    let w = warnings[0].as_str().unwrap();
    assert!(w.contains("extension 'media'") && w.contains(&format!("sh names {}: write that path instead", sh.display())), "{w}");
    // Given by its absolute path: nothing to warn of.
    t.w(&t.file(), &format!("keep_awake = '{}'\n{}", sh.display(), grant("[\"company-a\"]")));
    let (ok, out, _) = t.cpt_in("", &["ext", "check"], None);
    assert!(ok && out["warnings"] == json!([]), "{out}");
}
