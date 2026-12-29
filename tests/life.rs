//! Lifecycles: compartments (new, close), sessions (start, end, aborted), and results
//! (inbox, work, out, share).

use cpt::life::{self, RunStatus};
use cpt::work::{self, Criterion, Verdict};
use cpt::*;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

impl T {
    /// a and b made with `cpt new`; a shows `share/company-b/` to b.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), _tmp: tmp };
        fs::create_dir_all(&t.root).unwrap();
        fs::write(t.root.join(ROOT_FILE), "").unwrap();
        for c in ["company-a", "company-b", "company-c"] {
            let dir = life::new_compartment(&t.root, &CompartmentId::new(c).unwrap(), "person:me").unwrap();
            fs::write(dir.join(LABEL_FILE), format!("compartment = \"{c}\"\nallow = [\"claude\", \"local\"]\n")).unwrap();
        }
        fs::write(t.root.join(AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"share/company-b\"\n")
            .unwrap();
        t
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.p(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    /// A tool call by a session of `who`; `Some(reason)` when denied.
    fn tool(&self, who: &str, run: &str, tool: &str, rel: &str) -> Option<String> {
        let input = if tool == "Read" { json!({ "file_path": self.p(rel) }) } else { json!({ "file_path": self.p(rel), "content": "x" }) };
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s", "cwd": self.p(who),
                              "tool_name": tool, "tool_input": input });
        let env = hook::HookEnv { session: Some(who), run: Some(run), ..Default::default() };
        test_hook::pre_tool_use(&payload.to_string(), &env).map(|o| {
            let v: serde_json::Value = serde_json::from_str(&o).unwrap();
            v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_owned()
        })
    }
    fn id(s: &str) -> CompartmentId {
        CompartmentId::new(s).unwrap()
    }
}

// ---- compartment ------------------------------------------------------------------------

#[test]
fn new_makes_the_label_and_the_four_areas_and_can_be_repeated() {
    let t = T::new();
    for area in ["inbox", "work", "out", "share"] {
        assert!(t.p("company-a").join(area).is_dir(), "{area}");
    }
    // Again: nothing changes, the label is kept.
    life::new_compartment(&t.root, &T::id("company-a"), "person:me").unwrap();
    assert!(fs::read_to_string(t.p("company-a/.label.toml")).unwrap().contains("claude"));
    // The same name in another place, or a compartment inside a compartment: refused.
    fs::create_dir_all(t.p("elsewhere")).unwrap();
    assert!(life::new_compartment(&t.p("elsewhere"), &T::id("company-a"), "me").unwrap_err().contains("already exists"));
    assert!(life::new_compartment(&t.p("company-a"), &T::id("company-x"), "me").is_err());
    let log = audit::read(&t.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|l| l["event"] == "new").count(), 3);
}

#[test]
fn close_removes_memory_and_credentials_keeps_the_label_and_stops_all_use() {
    let t = T::new();
    let agents = t.state.join("agents");
    let config = t.state.join("config");
    fs::create_dir_all(agents.join("company-a")).unwrap();
    // Every other agent's folder of the compartment goes too (sign-ins, transcripts); another
    // compartment's whose name starts the same stays.
    for d in ["company-a.codex", "company-a.grok-wasm", "company-ab.codex"] {
        fs::create_dir_all(agents.join(d)).unwrap();
    }
    fs::create_dir_all(config.join("secrets/company-a")).unwrap();
    t.w("company-a/share/company-b/price.md", "A price");
    assert_eq!(t.tool("company-b", "rb", "Read", "company-a/share/company-b/price.md"), None, "open while active");

    let r = life::close(&t.root, &T::id("company-a"), &agents, &config, false, "person:me").unwrap();
    assert!(r.data_kept && r.removed.len() == 4, "{:?}", r.removed);
    assert!(!agents.join("company-a").exists() && !config.join("secrets/company-a").exists());
    assert!(!agents.join("company-a.codex").exists() && !agents.join("company-a.grok-wasm").exists() && agents.join("company-ab.codex").exists());
    assert!(t.p("company-a/share/company-b/price.md").exists(), "data kept unless asked");
    assert!(fs::read_to_string(t.p("company-a/.label.toml")).unwrap().contains("status = \"closed\""));

    // Nothing reads it any more, not even under the agreement; no session starts there.
    let why = t.tool("company-b", "rb", "Read", "company-a/share/company-b/price.md").expect("denied");
    assert!(why.contains("'company-a' is closed"), "{why}");
    assert!(life::close(&t.root, &T::id("company-a"), &agents, &config, false, "me").unwrap_err().contains("already closed"));
}

#[test]
fn an_interrupted_close_resumes() {
    let t = T::new();
    let label = t.p("company-c/.label.toml");
    let text = fs::read_to_string(&label).unwrap().replace("allow", "status = \"closing\"\nallow");
    fs::write(&label, text).unwrap();
    let why = t.tool("company-c", "rc", "Write", "company-c/work/x.md").expect("nothing runs while closing");
    assert!(why.contains("is closing"), "{why}");
    t.w("company-c/work/draft.md", "draft");
    let r = life::close(&t.root, &T::id("company-c"), &t.state.join("agents"), &t.state.join("config"), true, "me").unwrap();
    assert!(!r.data_kept);
    assert!(!t.p("company-c/work").exists() && t.p("company-c/.label.toml").exists());
    assert!(fs::read_to_string(&label).unwrap().contains("status = \"closed\""));
}

#[test]
fn close_waits_for_a_running_session_and_reports_information_left_elsewhere() {
    let t = T::new();
    let me = std::process::id(); // a live process stands in for Claude Code
    life::start(&t.root, &T::id("company-a"), "ra", "claude", me).unwrap();
    let (agents, config) = (t.state.join("agents"), t.state.join("config"));
    assert!(life::close(&t.root, &T::id("company-a"), &agents, &config, false, "me").unwrap_err().contains("session ra is running"));
    life::end(&t.root, "ra", "prompt_input_exit").unwrap();

    // B wrote a file from what A showed it: closing A reports it.
    t.w("company-a/share/company-b/price.md", "A price");
    t.tool("company-b", "rb", "Read", "company-a/share/company-b/price.md");
    assert_eq!(t.tool("company-b", "rb", "Write", "company-b/work/plan.md"), None);
    t.w("company-b/work/plan.md", "x");
    let r = life::close(&t.root, &T::id("company-a"), &agents, &config, false, "me").unwrap();
    assert_eq!(r.tagged_elsewhere, vec![t.p("company-b/work/plan.md")]);
}

// ---- sessions ----------------------------------------------------------------------------

#[test]
fn a_session_ends_by_its_hook_or_is_found_aborted() {
    let t = T::new();
    let a = T::id("company-a");
    life::start(&t.root, &a, "r1", "claude", std::process::id()).unwrap();
    life::start(&t.root, &a, "r2", "local", 999_999).unwrap(); // a process that is gone

    life::record_active_launch(&t.state, &t.root, "r1", std::process::id(), None).unwrap();
    // SessionEnd: /clear is not an end; an exit is, once.
    let end = |reason: &str| {
        let payload = json!({ "hook_event_name": "SessionEnd", "session_id": "s", "cwd": t.p("company-a"), "reason": reason });
        let env = hook::HookEnv { session: Some("company-a"), run: Some("r1"), state_dir: Some(&t.state), ..Default::default() };
        assert_eq!(test_hook::pre_tool_use(&payload.to_string(), &env), None);
    };
    end("clear");
    assert_eq!(life::runs(&t.root).unwrap()[0].status, RunStatus::Running);
    end("prompt_input_exit");
    end("other");
    assert_eq!(life::active_launch_pids(&t.state).unwrap(), [std::process::id()], "the process still runs after its hook");
    let runs = life::runs(&t.root).unwrap();
    assert_eq!((runs[0].status, runs[0].reason.as_deref()), (RunStatus::Ended, Some("prompt_input_exit")));

    assert_eq!(life::sweep(&t.root, &a, None).unwrap(), vec!["r2".to_owned()]);
    let runs = life::runs(&t.root).unwrap();
    assert_eq!((runs[1].status, runs[1].llm.as_str()), (RunStatus::Aborted, "local"));
    assert!(life::sweep(&t.root, &a, None).unwrap().is_empty(), "recorded once");
    assert!(audit::verify(&t.root).is_ok());
}

#[test]
fn a_session_picks_one_llm_its_label_allows() {
    let t = T::new();
    let c = connect::Connections::parse("[local]\nkind = \"llm\"\nsettings = { language = \"ja\" }\nmodel = \"q\"\n").unwrap();
    let cwd = t.p("company-a");
    let input = |llm| run::Input {
        role: None,
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &t.state,
        today: "2026-12-05",
        run_id: "r",
        connections: &c,
        llm,
        model: None,
        effort: None,
        pass_env: &[],
        agents: &t.state,
        config_dir: &t.state,
    };
    assert_eq!(run::plan(&input(None)).unwrap().llm, "claude", "the first by default");
    let p = run::plan(&input(Some("local"))).unwrap();
    assert_eq!((p.llm.as_str(), &p.settings["language"], p.model.as_deref()), ("local", &json!("ja"), Some("q")));
    assert_eq!(p.args[p.args.len() - 2..], ["--model".to_owned(), "q".to_owned()], "the contract's model, on the command line");
    assert!(run::plan(&input(Some("gpt"))).unwrap_err().message.contains("does not allow the LLM 'gpt'"));
    let deny_w = p.settings["sandbox"]["filesystem"]["denyWrite"].to_string();
    assert!(deny_w.contains("company-a/inbox") && deny_w.contains("company-a/out") && deny_w.contains("company-a/share"));
    assert!(p.settings["hooks"]["SessionEnd"].is_array());
}

// ---- results -----------------------------------------------------------------------------

#[test]
fn sessions_read_inbox_and_write_only_in_work() {
    let t = T::new();
    t.w("company-a/inbox/order.pdf", "original");
    assert_eq!(t.tool("company-a", "r", "Read", "company-a/inbox/order.pdf"), None);
    for area in ["inbox/order.pdf", "out/report.md", "share/company-b/x.md"] {
        let why = t.tool("company-a", "r", "Write", &format!("company-a/{area}")).expect("denied");
        assert!(why.contains("sessions do not write there"), "{area}: {why}");
    }
    assert_eq!(t.tool("company-a", "r", "Write", "company-a/work/report.md"), None);
}

fn accept(t: &T, who: &str, rel: &str) -> Vec<PathBuf> {
    let place = work::place(Some(&T::id(who)), &t.p(who)).unwrap();
    let id = work::open(&place, "report", vec![Criterion::Artifact(t.p(rel))], "agent").unwrap();
    work::evidence(&place, &id, 0, "", "agent").unwrap();
    work::deliver(&place, &id, "", "agent").unwrap();
    work::verdict(&place, &id, Verdict::Accept, "", "person:me").unwrap()
}

#[test]
fn accepted_results_land_in_out_as_versions_with_their_tags() {
    let t = T::new();
    t.w("company-a/work/q4/report.md", "first");
    assert_eq!(accept(&t, "company-a", "company-a/work/q4/report.md"), vec![t.p("company-a/out/q4/report.md")]);
    // Accepting the same content again adds nothing; a changed result is a new version.
    assert_eq!(accept(&t, "company-a", "company-a/work/q4/report.md"), vec![t.p("company-a/out/q4/report.md")]);
    t.w("company-a/work/q4/report.md", "second");
    assert_eq!(accept(&t, "company-a", "company-a/work/q4/report.md"), vec![t.p("company-a/out/q4/report.v2.md")]);
    assert_eq!(fs::read_to_string(t.p("company-a/out/q4/report.md")).unwrap(), "first", "never overwritten");

    // B's result built on A's shared data keeps A's tag in out/.
    t.w("company-a/share/company-b/price.md", "A price");
    t.tool("company-b", "rb", "Read", "company-a/share/company-b/price.md");
    t.tool("company-b", "rb", "Write", "company-b/work/offer.md");
    t.w("company-b/work/offer.md", "offer with A price");
    let out = accept(&t, "company-b", "company-b/work/offer.md");
    let tags = origin::of_path(&t.root, &out[0]).unwrap();
    assert_eq!(tags.iter().map(|s| s.owner.as_str()).collect::<Vec<_>>(), ["company-a"]);
}

#[test]
fn share_takes_results_from_out_and_holds_back_third_compartment_information() {
    let t = T::new();
    // An untagged result goes to share/<to>/.
    t.w("company-a/work/plan.md", "A plan");
    let out = accept(&t, "company-a", "company-a/work/plan.md");
    let shared = life::share(&out[0], &T::id("company-b"), &t.root, "person:me", None).unwrap();
    assert_eq!(shared, t.p("company-a/share/company-b/plan.md"));
    assert_eq!(t.tool("company-b", "rb", "Read", "company-a/share/company-b/plan.md"), None, "the agreement covers it");
    // Only from out/.
    assert!(life::share(&t.p("company-a/work/plan.md"), &T::id("company-b"), &t.root, "me", None).unwrap_err().message.contains("out/"));

    // B's result carries A's information: not to C, but back to A it may go.
    t.tool("company-b", "rb", "Read", "company-a/share/company-b/plan.md");
    t.tool("company-b", "rb", "Write", "company-b/work/answer.md");
    t.w("company-b/work/answer.md", "answer");
    let out = accept(&t, "company-b", "company-b/work/answer.md");
    let why = life::share(&out[0], &T::id("company-c"), &t.root, "me", None).unwrap_err();
    assert!(why.message.contains("company-a (nda-ab)") && why.message.contains("cpt release"), "{why}");
    assert!(life::share(&out[0], &T::id("company-a"), &t.root, "me", None).is_ok());
}

// ---- memory carries provenance across sessions -------------------------------------------

#[test]
fn memory_passes_tags_on_to_the_next_session() {
    let t = T::new();
    let home = t.state.join("agents/company-b");
    fs::create_dir_all(&home).unwrap();
    let private = vec![t.state.join("agents")];
    let call = |run: &str, event: &str, tool: &str, path: &Path| {
        let env = hook::HookEnv { session: Some("company-b"), run: Some(run), agent_home: Some(&home), private: &private, ..Default::default() };
        let payload = json!({ "hook_event_name": event, "session_id": run, "cwd": t.p("company-b"),
                              "tool_name": tool, "tool_input": { "file_path": path, "content": "x" } });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    let tags_of = |rel: &str| -> Vec<String> { origin::of_path(&t.root, &t.p(rel)).unwrap().iter().map(|s| s.owner.to_string()).collect() };
    t.w("company-a/share/company-b/price.md", "A price");
    let memo = home.join("projects/m/memory/MEMORY.md");

    // Session 1 reads A's data and notes it in memory.
    assert_eq!(call("r1", "PreToolUse", "Read", &t.p("company-a/share/company-b/price.md")), None);
    assert_eq!(call("r1", "PreToolUse", "Write", &memo), None);

    // Session 2 reads nothing from A, but memory is loaded at its start.
    assert_eq!(call("r2", "SessionStart", "", Path::new("")), None);
    assert_eq!(call("r2", "PreToolUse", "Write", &t.p("company-b/work/plan.md")), None);
    assert_eq!(tags_of("company-b/work/plan.md"), ["company-a"], "carried in through memory");

    // Session 3 reads the memory file itself (no SessionStart): the same.
    assert_eq!(call("r3", "PreToolUse", "Read", &memo), None);
    assert_eq!(call("r3", "PreToolUse", "Write", &t.p("company-b/work/note.md")), None);
    assert_eq!(tags_of("company-b/work/note.md"), ["company-a"]);

    // A compartment whose memory holds nothing foreign starts clean.
    let c_home = t.state.join("agents/company-c");
    fs::create_dir_all(&c_home).unwrap();
    let env = hook::HookEnv { session: Some("company-c"), run: Some("rc"), agent_home: Some(&c_home), private: &private, ..Default::default() };
    let start = json!({ "hook_event_name": "SessionStart", "session_id": "rc", "cwd": t.p("company-c") });
    assert_eq!(test_hook::pre_tool_use(&start.to_string(), &env), None);
    assert!(origin::of_session(&t.root, "rc").unwrap().is_empty());
}

// ---- writes by shell commands ------------------------------------------------------------

#[test]
fn files_a_shell_command_writes_take_the_sessions_tags() {
    let t = T::new();
    let b = T::id("company-b");
    let state = t.state.clone();
    let hook_call = |run: &str, event: &str, tool: &str, input: serde_json::Value| {
        let env = hook::HookEnv { session: Some("company-b"), run: Some(run), state_dir: Some(&state), ..Default::default() };
        let payload = json!({ "hook_event_name": event, "session_id": run, "cwd": t.p("company-b"),
                              "tool_name": tool, "tool_input": input, "reason": "prompt_input_exit" });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    let tags = |rel: &str| -> Vec<String> { origin::of_path(&t.root, &t.p(rel)).unwrap().iter().map(|s| s.owner.to_string()).collect() };
    t.w("company-a/share/company-b/price.md", "A price 42");
    t.w("company-b/work/old.md", "B's own, before the session");

    // As in the trial: cpt run takes the snapshot; the session reads A's data; a shell
    // heredoc writes the summary, which no file tool sees.
    diff::baseline(&t.root, &state, "r1", &t.p("company-b")).unwrap();
    assert_eq!(hook_call("r1", "PreToolUse", "Read", json!({ "file_path": t.p("company-a/share/company-b/price.md") })), None);
    t.w("company-b/work/offer.md", "summary: A price 42");
    assert_eq!(hook_call("r1", "PostToolUse", "Bash", json!({ "command": "cat > work/offer.md" })), None);
    assert_eq!(tags("company-b/work/offer.md"), ["company-a"], "the shell write is tagged");
    assert!(tags("company-b/work/old.md").is_empty(), "files the session did not touch stay clean");

    // A background job writes after the command; the end of the session catches it.
    t.w("company-b/work/late.md", "written later");
    assert_eq!(hook_call("r1", "SessionEnd", "", json!({})), None);
    assert_eq!(tags("company-b/work/late.md"), ["company-a"]);

    // A session that read nothing foreign leaves its writes untagged, and logs nothing for them.
    diff::baseline(&t.root, &state, "r2", &t.p("company-b")).unwrap();
    let before = audit::read(&t.root, None, None).unwrap().len();
    t.w("company-b/work/clean.md", "B only");
    hook_call("r2", "PostToolUse", "Bash", json!({}));
    assert!(tags("company-b/work/clean.md").is_empty());
    assert_eq!(audit::read(&t.root, None, None).unwrap().len(), before);

    // A session that crashed: its last writes are tagged when it is found aborted.
    life::start(&t.root, &b, "r3", "claude", 999_999).unwrap();
    diff::baseline(&t.root, &state, "r3", &t.p("company-b")).unwrap();
    hook_call("r3", "PreToolUse", "Read", json!({ "file_path": t.p("company-a/share/company-b/price.md") }));
    t.w("company-b/work/crash.md", "half written with A price");
    assert_eq!(life::sweep(&t.root, &b, Some(&state)).unwrap(), ["r3"]);
    assert_eq!(tags("company-b/work/crash.md"), ["company-a"]);
    assert!(audit::verify(&t.root).is_ok());
}

// ---- conversations continued in a later launch --------------------------------------------

#[test]
fn a_continued_conversation_keeps_what_it_read_before() {
    let t = T::new();
    let state = t.state.clone();
    let call = |run: &str, conv: &str, event: &str, tool: &str, input: serde_json::Value| {
        let env = hook::HookEnv { session: Some("company-b"), run: Some(run), state_dir: Some(&state), ..Default::default() };
        let payload = json!({ "hook_event_name": event, "session_id": conv, "cwd": t.p("company-b"),
                              "tool_name": tool, "tool_input": input, "source": "startup" });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    let tags = |rel: &str| -> Vec<String> { origin::of_path(&t.root, &t.p(rel)).unwrap().iter().map(|s| s.owner.to_string()).collect() };
    t.w("company-a/share/company-b/price.md", "A price 42");
    t.w("company-b/work/.keep", "");

    // Launch 1 reads A's shared file in conversation c1.
    assert_eq!(call("r1", "c1", "SessionStart", "", json!({})), None);
    assert_eq!(call("r1", "c1", "PreToolUse", "Read", json!({ "file_path": t.p("company-a/share/company-b/price.md") })), None);
    // Launch 2 resumes c1 and writes from what the conversation holds.
    assert_eq!(call("r2", "c1", "SessionStart", "", json!({})), None);
    assert_eq!(call("r2", "c1", "PreToolUse", "Write", json!({ "file_path": t.p("company-b/work/offer.md") })), None);
    t.w("company-b/work/offer.md", "A price 42");
    assert_eq!(tags("company-b/work/offer.md"), ["company-a"], "the resumed launch carries what launch 1 read");

    // A new conversation in a new launch starts clean.
    assert_eq!(call("r3", "c2", "SessionStart", "", json!({})), None);
    assert_eq!(call("r3", "c2", "PreToolUse", "Write", json!({ "file_path": t.p("company-b/work/new.md") })), None);
    t.w("company-b/work/new.md", "B only");
    assert!(tags("company-b/work/new.md").is_empty());
    // Starting again in the same launch does not log the link twice.
    let links = || audit::read(&t.root, None, None).unwrap().iter().filter(|e| e["event"] == "conversation").count();
    let before = links();
    call("r2", "c1", "SessionStart", "", json!({}));
    assert_eq!(links(), before);
}

#[test]
fn a_launch_is_confirmed_only_while_its_compartment_is_active_and_is_ended_otherwise() {
    let t = T::new();
    let a = T::id("company-a");
    life::start(&t.root, &a, "r1", "claude", std::process::id()).unwrap();
    life::confirm_start(&t.root, &a, "r1").unwrap();
    assert_eq!(life::run_info(&t.root, "r1").unwrap().unwrap().status, RunStatus::Running);
    life::end(&t.root, "r1", "prompt_input_exit").unwrap();

    // A cpt close marked the label closing after the launch read it: the launch, which
    // recorded its start, does not start, and its run is recorded as ended.
    let label = t.p("company-a/.label.toml");
    let text = fs::read_to_string(&label).unwrap().replace("allow", "status = \"closing\"\nallow");
    fs::write(&label, text).unwrap();
    life::start(&t.root, &a, "r2", "claude", std::process::id()).unwrap();
    let why = life::confirm_start(&t.root, &a, "r2").unwrap_err();
    assert!(why.contains("is closing") && why.contains("does not start"), "{why}");
    let r = life::run_info(&t.root, "r2").unwrap().unwrap();
    assert_eq!((r.status, r.reason.as_deref()), (RunStatus::Ended, Some("the compartment was being closed")));
}

#[test]
fn a_delivery_waits_while_a_verdict_holds_the_work_and_an_accepted_work_is_not_delivered_again() {
    let t = T::new();
    t.w("company-a/work/r.md", "x");
    let place = work::place(Some(&T::id("company-a")), &t.p("company-a")).unwrap();
    let id = work::open(&place, "report", vec![Criterion::Artifact(t.p("company-a/work/r.md"))], "agent").unwrap();
    work::evidence(&place, &id, 0, "", "agent").unwrap();
    // A verdict under way holds the work's lock: the delivery waits for it.
    let dir = t.root.join(cpt::audit::AUDIT_DIR).join("acceptance");
    fs::create_dir_all(&dir).unwrap();
    let held = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("company-a-{id}.lock"))).unwrap();
    held.lock().unwrap();
    let (p2, id2) = (place.clone(), id.clone());
    let d = std::thread::spawn(move || work::deliver(&p2, &id2, "", "agent"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!d.is_finished(), "the delivery did not wait for the verdict under way");
    drop(held);
    d.join().unwrap().unwrap();
    work::verdict(&place, &id, Verdict::Accept, "", "person:me").unwrap();
    let again = work::deliver(&place, &id, "", "agent").unwrap_err();
    assert!(again.contains("not open"), "{again}");
    assert_eq!(work::show(&place, &id).unwrap().status, work::Status::Accepted);
}

#[path = "support/hook.rs"]
mod test_hook;

#[cfg(unix)]
#[test]
fn a_link_cannot_stand_in_for_a_launch_marker() {
    let t = T::new();
    let pid = std::process::id();
    life::record_active_launch(&t.state, &t.root, "r1", pid, None).unwrap();
    let marker = t.state.join("active-launches/r1.json");
    let saved = t.state.join("saved");
    fs::rename(&marker, &saved).unwrap();
    std::os::unix::fs::symlink(saved, &marker).unwrap();
    assert!(life::active_launch_pids(&t.state).is_err());
    assert!(marker.is_symlink());
}

#[test]
fn a_damaged_launch_is_not_mistaken_for_a_finished_session() {
    let t = T::new();
    let pid = std::process::id();
    life::record_active_launch(&t.state, &t.root, "r1", pid, None).unwrap();
    let marker = t.state.join("active-launches/r1.json");
    let valid: serde_json::Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    for (name, value) in [
        ("pid", json!(0)),
        ("run", json!("r2")),
        ("pid_started", json!(42)),
        ("pid_started", json!("")),
        #[cfg(unix)]
        ("pid", json!(u32::MAX)),
    ] {
        let mut bad = valid.clone();
        bad[name] = value;
        fs::write(&marker, bad.to_string()).unwrap();
        assert!(life::active_launch_pids(&t.state).is_err(), "{name}");
        assert!(marker.is_file(), "damaged evidence must survive cleanup");
    }
    fs::write(&marker, valid.to_string()).unwrap();
    assert_eq!(life::active_launch_pids(&t.state).unwrap(), [pid]);
    life::clear_active_launch(&t.state, "r1");
    life::record_active_launch(&t.state, &t.root, "MixedCase", pid, None).unwrap();
    assert_eq!(life::active_launch_pids(&t.state).unwrap(), [pid]);
}

#[cfg(unix)]
#[test]
fn an_empty_linked_launch_directory_is_not_proof_of_no_sessions() {
    let t = T::new();
    fs::create_dir_all(&t.state).unwrap();
    let elsewhere = t.state.join("empty");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, t.state.join("active-launches")).unwrap();
    assert!(life::active_launch_pids(&t.state).is_err());
    assert!(life::record_active_launch(&t.state, &t.root, "r1", std::process::id(), None).is_err());
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
}

#[test]
fn a_repeated_delivery_restores_the_source_restriction_after_release() {
    let t = T::new();
    let source = "company-b/work/retry.md";
    t.w("company-a/share/company-b/source.md", "source");
    assert!(t.tool("company-b", "read-a", "Read", "company-a/share/company-b/source.md").is_none());
    assert!(t.tool("company-b", "read-a", "Write", source).is_none());
    t.w(source, "reviewed text");
    let dest = accept(&t, "company-b", source).pop().unwrap();
    let a = T::id("company-a");
    let b = T::id("company-b");
    let c = T::id("company-c");
    let tags = origin::of_path(&t.root, &dest).unwrap();
    assert_eq!(tags.len(), 1);
    origin::release(&t.root, &dest, &b, "person:t", "reviewed").unwrap();
    assert!(origin::of_path(&t.root, &dest).unwrap().is_empty());
    assert_eq!(accept(&t, "company-b", source), std::slice::from_ref(&dest));
    assert_eq!(origin::of_path(&t.root, &dest).unwrap(), tags);
    assert!(life::share(&dest, &c, &t.root, "person:t", None).is_err());
    let returned = life::share(&dest, &a, &t.root, "person:t", None).unwrap();
    assert_eq!(origin::of_path(&t.root, &returned).unwrap(), tags);
}
