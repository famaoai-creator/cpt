//! The parts ported from Kyberion: LLM routing, network, perception, the work loop, MCP.
use cpt::perceive::{self, Engine, Verb};
use cpt::work::{self, Criterion, Status, Verdict};
use cpt::*;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

impl Tree {
    /// a: company-a (local only, OCR local only), shares a/to-b with b.
    /// b: company-b (contract b-api, OCR may go to zero-retention engines, network github.com).
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = Tree { root: base.join("work"), state: base.join("state"), _tmp: tmp };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\nallow = [\"a-llm\"]\n");
        t.w("a/to-b/price.md", "A price 42");
        t.w("a/secret.md", "A secret");
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"b-api\", \"cloud-md\", \"gmail\", \"github.com\"]\n");
        t.w("b/notes.txt", "B notes");
        t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
        t
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn b() -> CompartmentId {
        CompartmentId::new("company-b").unwrap()
    }
    fn place(&self) -> work::Place {
        work::place(Some(&Self::b()), &self.p("b")).unwrap()
    }
    fn mcp(&self, session: Option<&str>, run: &str) -> mcp::Server {
        mcp::Server {
            session: session.map(|s| CompartmentId::new(s).unwrap()),
            run: Some(run.into()),
            cwd: self.p("b"),
            config_dir: None,
            state_dir: self.state.clone(),
            peer_of: None,
            role: None,
            talks: Default::default(),
            terminals: Default::default(),
        }
    }
}

// ---- connections ---------------------------------------------------------------------

fn connections() -> String {
    let cat = if cfg!(windows) { r#""cmd.exe", "/c", "type", "{in}""# } else { r#""cat", "{in}""# };
    format!(
        "[b-api]\nkind = \"llm\"\nenv = {{ AWS_PROFILE = \"b\" }}\nmodel = \"m\"\n\
[gmail]\nkind = \"connector\"\ncommand = \"gm\"\nenv = {{ CRED = \"{{secrets}}/g.json\" }}\n\
[slack]\nkind = \"connector\"\ncommand = \"sl\"\n\
[cloud-md]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"md\"]\ncommand = [{cat}]\n"
    )
}

#[test]
fn connections_are_defined_once_and_checked() {
    let c = connect::Connections::parse(&connections()).unwrap();
    assert!(matches!(c.kind("b-api"), Some(connect::Kind::Llm { .. })));
    assert!(matches!(c.kind("gmail"), Some(connect::Kind::Connector(_))));
    assert_eq!(c.engines().len(), 1);
    assert_eq!(
        c.kind("claude"),
        Some(connect::Kind::Llm {
            agent: connect::Agent::Builtin("claude"),
            wasm: None,
            env: Default::default(),
            settings: Default::default(),
            choice: Default::default(),
            contract: Default::default()
        })
    );
    assert_eq!(c.kind("web"), Some(connect::Kind::Web));
    assert_eq!(c.kind("*.example.co.jp"), Some(connect::Kind::Host));
    assert_eq!(c.kind("nobody"), None);

    let label = Label::parse("compartment = \"company-b\"\nallow = [\"claude\", \"gmial\"]\n").unwrap();
    assert!(c.resolve(&label).unwrap_err().contains("'gmial'"), "a typo opens nothing");

    let bad = |s: &str| connect::Connections::parse(s).unwrap_err();
    assert!(bad("[x]\nkind = \"llm\"\nsettings = { sandbox = { enabled = false } }\n").message.contains("sandbox"));
    assert!(bad("[web]\nkind = \"llm\"\n").message.contains("built-in"));
    assert!(bad("[cpt]\nkind = \"connector\"\ncommand = \"x\"\n").message.contains("built-in"));
    assert!(bad("[mail]\nkind = \"connector\"\nargs = []\n").message.contains("command or a url"));
    assert!(bad("[x]\nkind = \"engine\"\nverb = \"read\"\nexts = []\ncommand = []\nsends = \"any\"\n").message.contains("sends"));
    for command in ["[\"internal:text\"]", "[\"cat\", \"internal:text\"]", "[\"cat\", \"internal:future\"]"] {
        let err = bad(&format!("[x]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"md\"]\ncommand = {command}\n"));
        assert!(err.message.contains("reserved internal: namespace"), "{err}");
    }
    assert!(bad("[x]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"md\"]\ncommand = [\"cat\", \"{in}\"]\nplatforms = [\"plan9\"]\n")
        .message
        .contains("unknown platform"));
    assert!(bad("[x]\nkind = \"magic\"\n").message.contains("magic"));
}

#[test]
fn run_passes_route_network_run_id_and_the_mcp_server() {
    let t = Tree::new();
    let dir = tempfile::tempdir().unwrap();
    let c = connect::Connections::parse(&connections()).unwrap();
    // ~/.claude is a symlink, as it often is.
    fs::create_dir_all(t.state.join("real-claude")).unwrap();
    std::os::unix::fs::symlink(t.state.join("real-claude"), t.state.join(".claude")).unwrap();
    let cwd = t.p("b");
    let pass = vec![("CPT_STATE_DIR".to_string(), t.state.display().to_string())];
    let input = run::Input {
        role: None,
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &t.state,
        today: "2026-12-05",
        run_id: "run-7",
        connections: &c,
        llm: None,
        model: None,
        effort: None,
        pass_env: &pass,
        agents: &t.state.join("agents"),
        config_dir: dir.path(),
    };
    let p = run::plan(&input).unwrap();
    assert_eq!(p.settings["sandbox"]["network"]["allowedDomains"], json!(["github.com"]));
    assert_eq!(p.model.as_deref(), Some("m"));
    assert!(p.args.windows(2).any(|w| w == ["--model", "m"]), "{:?}", p.args);
    assert!(p.env.contains(&("AWS_PROFILE".into(), "b".into())));
    assert!(p.env.contains(&("CPT_RUN".into(), "run-7".into())));
    assert_eq!(p.mcp["mcpServers"]["cpt"]["env"]["CPT_SESSION"], "company-b");
    assert_eq!(p.mcp["mcpServers"]["cpt"]["env"]["CPT_RUN"], "run-7");

    // B's memory is B's own; A's is closed; B's connectors only, with B's credentials.
    let agents = t.state.join("agents");
    let b_home = agents.join("company-b").display().to_string();
    assert!(p.env.contains(&("CLAUDE_CONFIG_DIR".into(), b_home.clone())));
    assert!(p.env.contains(&("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into())));
    let deny = p.settings["permissions"]["deny"].to_string();
    assert!(deny.contains(&format!("{}/company-a/**", agents.display())), "{deny}");
    assert!(!deny.contains("company-b/**"), "{deny}");
    assert!(p.settings["sandbox"]["filesystem"]["allowRead"].to_string().contains(&b_home));
    let fsdeny = p.settings["sandbox"]["filesystem"]["denyRead"].to_string();
    assert!(fsdeny.contains(&dir.path().display().to_string()) && fsdeny.contains(".claude.json"), "{fsdeny}");
    assert!(fsdeny.contains("real-claude") && deny.contains("real-claude/**"), "the resolved ~/.claude is closed too: {fsdeny}");
    let servers = p.mcp["mcpServers"].as_object().unwrap();
    let mut names: Vec<&String> = servers.keys().collect();
    names.sort();
    assert_eq!(names, ["cpt", "gmail"]);
    // The connector sits behind cpt's bridge: the agent starts the bridge, the bridge
    // starts the connector, and the env (with {secrets} filled as paths) travels inside
    // the bridge's own configuration, not the agent's.
    let cred = format!("{}/secrets/company-b/g.json", dir.path().display());
    let gmail = &p.mcp["mcpServers"]["gmail"];
    assert_eq!(gmail["args"], json!(["__mcp-bridge", "company-b"]));
    assert_eq!(gmail["env"]["CPT_MCP_COMMAND"], "gm");
    let inner: serde_json::Value = serde_json::from_str(gmail["env"]["CPT_MCP_ENV"].as_str().unwrap()).unwrap();
    assert_eq!(inner["CRED"], cred.as_str());
    // What the bridge is told to run is kept for the launch's record, by its hash: the
    // bridge compares its own environment with it (cpt's own MCP server is no connector).
    let told = cpt::connect::bridged_sha256(&|k| gmail["env"][k].as_str().map(str::to_owned));
    assert_eq!(serde_json::Value::Object(p.bridged.clone()), json!({ "gmail": told }));
    assert!(deny.contains("\"WebFetch\"") && deny.contains("\"WebSearch\""), "B does not allow web: {deny}");
    assert_eq!(p.settings["hooks"]["PreToolUse"][0]["matcher"], "*", "the hook sees every tool");

    // company-a's label allows a connection nobody defines.
    let cwd = t.p("a");
    let err = run::plan(&run::Input { cwd: &cwd, ..input }).unwrap_err();
    assert!(err.message.contains("'a-llm'"), "{err}");
}

// ---- perception ----------------------------------------------------------------------

fn fake(name: &str, builtin: bool) -> Engine {
    Engine {
        name: name.into(),
        verb: Verb::Read,
        exts: vec!["png".into()],
        command: vec!["cat".into(), "{in}".into()],
        needs: vec![],
        tools: vec![],
        optional_tools: vec![],
        platforms: vec![],
        driver: None,
        driver_sha256: None,
        options: Default::default(),
        network: false,
        hosts: Vec::new(),
        builtin,
        roles: Vec::new(),
        model_ref: None,
        estimate_microusd: None,
        quality_rank: None,
        generation_model: None,
        generation_registration: None,
    }
}

#[test]
fn an_added_engine_needs_the_datas_permission() {
    let t = Tree::new();
    let all = vec![fake("cloud", false), fake("local", true)];
    let rule = |rel: &str| merge(&[locate(&t.p(rel), &t.root).unwrap()]).unwrap();
    t.w("b/x.png", "");
    t.w("a/x.png", "");
    // B allows cloud-md, not "cloud": the built-in engine is used.
    assert_eq!(perceive::choose(&all, Verb::Read, "png", &rule("b/x.png")).unwrap().name, "local");
    let only_cloud = vec![fake("cloud", false)];
    let err = perceive::choose(&only_cloud, Verb::Read, "png", &rule("a/x.png")).unwrap_err();
    assert!(err.contains("cloud (not in the data's allow list)"), "{err}");
    assert!(perceive::choose(&all, Verb::Read, "xyz", &rule("b/x.png")).is_err());
}

#[test]
fn the_permission_includes_where_the_data_came_from() {
    let t = Tree::new();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("connections.toml"), connections()).unwrap();
    let env = perceive::Env { config_dir: Some(dir.path()), state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    // B's own file: B allows cloud-md, and the operator's engine comes first.
    t.w("b/own.md", "B own");
    let p = perceive::perceive(Verb::Read, &t.p("b/own.md"), None, &t.p("b"), &who, &env).unwrap();
    assert_eq!((p.engine.as_str(), p.builtin), ("cloud-md", false));
    // A's shared file: A does not allow cloud-md, so the built-in reader is used.
    let p = perceive::perceive(Verb::Read, &t.p("a/to-b/price.md"), None, &t.p("b"), &who, &env).unwrap();
    assert_eq!((p.engine.as_str(), p.builtin), ("document", true));
    assert_eq!(p.text, "A price 42");
}

#[test]
fn perception_obeys_the_compartments_and_is_logged() {
    let t = Tree::new();
    let env = perceive::Env { config_dir: None, state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let err = perceive::perceive(Verb::Read, &t.p("a/secret.md"), None, &t.p("b"), &who, &env).unwrap_err();
    assert!(err.contains("may not read"), "{err}");
    perceive::perceive(Verb::Read, &t.p("a/to-b/price.md"), None, &t.p("b"), &who, &env).unwrap();
    let log = audit::read(&t.root, None, None).unwrap();
    assert_eq!(log[0]["tool"], "cpt read");
    assert_eq!(log[0]["allowed"], false);
    assert_eq!((log[1]["agreement"].as_str(), log[1]["run"].as_str()), (Some("nda-ab"), Some("r1")));
}

#[test]
fn office_files_are_read_without_extra_tools() {
    let t = Tree::new();
    if !Path::new("/usr/bin/zip").exists() {
        return;
    }
    let src = t.state.join("pptx");
    fs::create_dir_all(src.join("ppt/slides")).unwrap();
    fs::write(src.join("ppt/slides/slide2.xml"), "<p:sld><a:p><a:r><a:t>第二</a:t></a:r></a:p></p:sld>").unwrap();
    fs::write(
        src.join("ppt/slides/slide1.xml"),
        "<p:sld><a:p><a:r><a:t>売上 &amp; 利益</a:t></a:r><a:r><a:t> 計画</a:t></a:r></a:p><a:p><a:r><a:t>次</a:t></a:r></a:p></p:sld>",
    )
    .unwrap();
    let out = t.p("b/deck.pptx");
    let ok = std::process::Command::new("zip").arg("-qr").arg(&out).arg("ppt").current_dir(&src).status().unwrap();
    assert!(ok.success());
    let env = perceive::Env { config_dir: None, state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: None, session: Some(&b) };
    let p = perceive::perceive(Verb::Read, &out, None, &t.p("b"), &who, &env).unwrap();
    assert_eq!(p.text, "## slide 1\n売上 & 利益 計画\n次\n## slide 2\n第二\n");
    let legacy = perceive::act(Verb::Read, &out, None, &t.p("b"), &who, &env, &perceive::Pick::parse(Some("ooxml"), None).unwrap()).unwrap();
    assert_eq!(legacy.results[0].text, p.text);
    let document = p.document.expect("document metadata");
    assert_eq!(document.schema, "cpt.document-read/1");
    assert_eq!(document.format, "pptx");
    assert_eq!(document.sections.len(), 2);
    assert!(document.warnings.iter().any(|w| w.contains("incomplete")));
}

#[test]
fn pdfs_are_read_by_the_builtin_document_engine() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf");
    let out = t.p("b/probe.pdf");
    fs::copy(fixture, &out).unwrap();
    let env = perceive::Env { config_dir: None, state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: None, session: Some(&b) };
    let p = perceive::perceive(Verb::Read, &out, None, &t.p("b"), &who, &env).unwrap();
    assert_eq!((p.engine.as_str(), p.builtin), ("document", true));
    assert!(p.text.contains("これは PDF の本文です。"));
    assert!(p.text.contains("| 売上 | 120 |"));
    let document = p.document.expect("pdf document metadata");
    assert_eq!(document.format, "pdf");
    assert_eq!(document.title.as_deref(), Some("PDF題名"));
    assert_eq!(document.sections.len(), 1);
}

#[test]
fn embedded_image_extraction_is_a_judged_and_audited_write() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/deck-image.pptx");
    let deck = t.p("b/deck-image.pptx");
    fs::copy(fixture, &deck).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };

    let written = perceive::write_extracted_images(&deck, Path::new("extracted"), &t.p("b"), &who).unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].format, "png");
    assert!(written[0].path.ends_with("extracted/office-image-001.png"), "{}", written[0].path.display());
    assert!(written[0].path.starts_with(t.p("b")), "the write stays in the session's compartment");
    assert!(fs::metadata(&written[0].path).is_ok());
    assert!(written[0].bytes > 1000);

    // A second run does not overwrite what is already there.
    let err = perceive::write_extracted_images(&deck, Path::new("extracted"), &t.p("b"), &who).unwrap_err();
    assert!(err.message.contains("already exists"), "{err}");

    // Another compartment's compartment is not this session's to write.
    let err = perceive::write_extracted_images(&deck, Path::new("../a/extracted"), &t.p("b"), &who).unwrap_err();
    assert!(err.message.contains("may not write") || err.message.contains("denied") || !err.message.is_empty(), "{err}");

    let log = audit::read(&t.root, None, None).unwrap();
    let image_events: Vec<_> = log.iter().filter(|e| e["event"] == "document-image").collect();
    assert!(!image_events.is_empty(), "every extracted image is audited");
    assert!(image_events[0]["content_sha256"].as_str().is_some());
    assert_eq!(image_events[0]["format"].as_str(), Some("png"));
}

#[test]
fn url_read_is_refused_without_the_web_connection_before_any_network() {
    let t = Tree::new();
    let env = perceive::Env { config_dir: None, state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    // company-b's label does not allow 'web': the fetch must be refused before connecting.
    let err = perceive::read_url("https://example.com/document.pdf", &t.p("b"), &who, &env).unwrap_err();
    assert!(err.message.contains("'web'"), "{err}");
    let log = audit::read(&t.root, None, None).unwrap();
    let connect: Vec<_> = log.iter().filter(|e| e["access"] == "connect" && e["connection"] == "web").collect();
    assert!(!connect.is_empty(), "the refusal itself is audited");
    assert_eq!(connect[0]["allowed"], false);
}

#[test]
fn document_operations_are_judged_atomic_and_audited() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf");
    let input = t.p("b/report.pdf");
    fs::copy(fixture, &input).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let output = t.p("b/work/renamed.pdf");
    fs::create_dir_all(t.p("b/work")).unwrap();

    let inputs: [&Path; 1] = [input.as_path()];
    let request = cpt::document::OpRequest { op: "metadata", inputs: &inputs, output: &output, force: false };
    let receipt = cpt::document::run_op(&request, &t.p("b"), &who, |bytes| {
        let (out, report) = cpt_document::ops::pdf_metadata(bytes[0], &[("title".into(), "差し替え題名".into())])?;
        Ok(cpt::document::OpResult { bytes: out, detail: report.changed })
    })
    .unwrap();
    assert_eq!(receipt["op"], "metadata");
    assert!(receipt["artifact"]["sha256"].as_str().unwrap().len() == 64);
    assert!(output.is_file(), "the artifact exists");
    // No temporary sibling left behind.
    assert!(!t.p("b/work").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("cpt-tmp")));
    // The output is a real PDF whose metadata changed.
    let read = cpt_document::read_path(&output).unwrap();
    assert_eq!(read.document.title.as_deref(), Some("差し替え題名"));

    // Overwrite needs --force.
    let request = cpt::document::OpRequest { op: "metadata", inputs: &inputs, output: &output, force: false };
    let err = cpt::document::run_op(&request, &t.p("b"), &who, |bytes| {
        let (out, report) = cpt_document::ops::pdf_metadata(bytes[0], &[("title".into(), "x".into())])?;
        Ok(cpt::document::OpResult { bytes: out, detail: report.changed })
    })
    .unwrap_err();
    assert!(err.message.contains("--force"), "{err}");

    // Another compartment is not writable.
    let wrong = t.p("a/out.pdf");
    let request = cpt::document::OpRequest { op: "metadata", inputs: &inputs, output: &wrong, force: false };
    let err = cpt::document::run_op(&request, &t.p("b"), &who, |bytes| {
        let (out, report) = cpt_document::ops::pdf_metadata(bytes[0], &[("title".into(), "x".into())])?;
        Ok(cpt::document::OpResult { bytes: out, detail: report.changed })
    })
    .unwrap_err();
    assert!(!wrong.exists(), "nothing written in another compartment: {err}");

    // Audit: the write was judged and the document-op event carries both hashes.
    let log = audit::read(&t.root, None, None).unwrap();
    let ops: Vec<_> = log.iter().filter(|e| e["event"] == "document-op").collect();
    assert!(!ops.is_empty(), "document-op audited");
    assert_eq!(ops[0]["op"], "metadata");
    assert!(ops[0]["inputs"][0]["sha256"].as_str().is_some());
    assert!(ops[0]["output_sha256"].as_str().is_some());
    let writes: Vec<_> = log.iter().filter(|e| e["access"] == "write" && e["tool"] == "cpt document metadata").collect();
    assert!(!writes.is_empty(), "the write itself is judged before bytes move");
}

#[test]
fn document_reports_reject_extra_inputs_and_options_before_reading() {
    let t = Tree::new();
    for op in ["digest", "check"] {
        for extra in ["extra.txt", "--force"] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_cpt"))
                .env_clear()
                .env("CPT_STATE_DIR", &t.state)
                .current_dir(t.p("b"))
                .args(["document", op, "missing.txt", extra])
                .output()
                .unwrap();
            assert!(!output.status.success());
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(message.contains(&format!("cpt document {op} <file>")), "{message}");
        }
    }
}

#[test]
fn document_digest_reports_structure_and_is_audited() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf");
    let input = t.p("b/report.pdf");
    fs::copy(fixture, &input).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let digest = cpt::document::digest(&input, &t.p("b"), &who).unwrap();
    assert_eq!(digest["schema"], "cpt.document-digest/1");
    assert_eq!(digest["format"], "pdf");
    assert_eq!(digest["title"], "PDF題名");
    assert_eq!(digest["tables"], 1);
    let check = cpt::document::check(&input, &t.p("b"), &who).unwrap();
    assert_eq!(check["schema"], "cpt.document-check/1");
    assert_eq!(check["input"]["sha256"], digest["input"]["sha256"]);
    assert_eq!(check["truncated"], digest["truncated"]);
    assert!(digest["input"]["sha256"].as_str().unwrap().len() == 64);
    let log = audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|e| e["tool"] == "cpt document check" && e["access"] == "read"));
    assert!(log.iter().any(|e| e["tool"] == "cpt document digest" && e["access"] == "read"));
}

#[test]
fn document_check_inspects_the_bytes_it_hashed_for_a_pptx() {
    let t = Tree::new();
    let (deck, _) = cpt_document::render_markdown("# 報告書\n\n本文です。\n", cpt_document::RenderTarget::Pptx, &[]).unwrap();
    let input = t.p("b/deck.pptx");
    fs::write(&input, &deck).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let check = cpt::document::check(&input, &t.p("b"), &who).unwrap();
    assert_eq!(check["input"]["sha256"], audit::sha256_hex(&deck));
    // The rendered theme names no East Asian font: only the file's bytes show that.
    let finding = check["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "ja-font-unset").expect("a font finding");
    assert_eq!(finding["part"], "ppt/slides/slide1.xml");
    assert_eq!(check["ok"], false);
}

#[test]
fn document_diff_rejects_extra_arguments_before_reading() {
    let t = Tree::new();
    for extra in ["third.txt", "--force"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_cpt"))
            .env_clear()
            .env("CPT_STATE_DIR", &t.state)
            .current_dir(t.p("b"))
            .args(["document", "diff", "before.txt", "after.txt", extra])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains("exactly two files"), "{message}");
    }
}

#[test]
fn document_diff_rejects_oversize_input_before_parsing() {
    let t = Tree::new();
    let input = t.p("b/large.txt");
    fs::File::create(&input).unwrap().set_len(cpt_document::ops::MAX_OP_INPUT_BYTES as u64 + 1).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let err = cpt::document::diff(&input, &input, &t.p("b"), &who).unwrap_err();
    assert!(err.contains("exceeds 256 MiB"), "{err}");
}

#[test]
fn document_diff_compares_as_cpt_reads_and_is_audited() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf");
    let before = t.p("b/before.pdf");
    fs::copy(&fixture, &before).unwrap();
    let after = t.p("b/after.pdf");
    fs::copy(&fixture, &after).unwrap();
    let bytes = fs::read(&after).unwrap();
    let (changed, _) = cpt_document::ops::pdf_metadata(&bytes, &[("title".into(), "変わった題名".into())]).unwrap();
    fs::write(&after, changed).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };

    let diff = cpt::document::diff(&before, &after, &t.p("b"), &who).unwrap();
    assert_eq!(diff["schema"], "cpt.document-diff/1");
    assert_eq!(diff["format"]["same"], true);
    assert_eq!(diff["title"]["same"], false);
    assert_eq!(diff["identical"], false);
    assert!(diff["text"]["added"].as_u64().unwrap_or(0) + diff["text"]["removed"].as_u64().unwrap_or(0) > 0);

    let same = cpt::document::diff(&before, &before, &t.p("b"), &who).unwrap();
    assert_eq!(same["identical"], true);
    assert_eq!(same["text"]["hunks"].as_array().unwrap().len(), 0);

    let log = audit::read(&t.root, None, None).unwrap();
    let reads: Vec<_> = log.iter().filter(|e| e["tool"] == "cpt document diff" && e["access"] == "read").collect();
    assert!(reads.len() >= 2, "both inputs are judged reads");
}

#[test]
fn pdf_stamp_runs_as_a_governed_operation() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf");
    let input = t.p("b/report.pdf");
    fs::copy(fixture, &input).unwrap();
    let png = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/pixel.png");
    let stamp = t.p("b/stamp.png");
    fs::copy(png, &stamp).unwrap();
    fs::create_dir_all(t.p("b/work")).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };

    let output = t.p("b/work/stamped.pdf");
    let inputs: [&Path; 2] = [input.as_path(), stamp.as_path()];
    let request = cpt::document::OpRequest { op: "stamp", inputs: &inputs, output: &output, force: false };
    let receipt = cpt::document::run_op(&request, &t.p("b"), &who, |bytes| {
        let (out, report) = cpt_document::ops::pdf_stamp_png(bytes[0], bytes[1], 36.0, 36.0, 100.0, 100.0, None)?;
        Ok(cpt::document::OpResult { bytes: out, detail: report.changed })
    })
    .unwrap();
    assert_eq!(receipt["op"], "stamp");
    assert_eq!(receipt["inputs"].as_array().unwrap().len(), 2, "the stamp image is an audited input");
    let read = cpt_document::read_path(&output).unwrap();
    assert_eq!(read.document.images.len(), 1);
}

#[test]
fn pptx_filter_removes_slides_as_a_governed_operation() {
    let t = Tree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/deck-image.pptx");
    let input = t.p("b/deck.pptx");
    fs::copy(fixture, &input).unwrap();
    fs::create_dir_all(t.p("b/work")).unwrap();
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };

    let output = t.p("b/work/filtered.pptx");
    let inputs: [&Path; 1] = [input.as_path()];
    let request = cpt::document::OpRequest { op: "pptx-filter", inputs: &inputs, output: &output, force: false };
    cpt::document::run_op(&request, &t.p("b"), &who, |bytes| {
        let count = cpt_document::ops::pptx_slide_count(bytes[0])?;
        assert_eq!(count, 1, "the fixture is a one-slide deck");
        let (out, report) = cpt_document::ops::pptx_remove_slides(bytes[0], &[1])?;
        Ok(cpt::document::OpResult { bytes: out, detail: report.changed })
    })
    .unwrap_err();
    // A one-slide deck cannot lose its only slide: the operation refuses before writing.
    assert!(!output.exists());
}

#[test]
fn pptx_filter_remove_names_the_slides_that_go() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    fs::write(base.join("d.md"), "# One\n\nfirst\n\n---\n\n# Two\n\nsecond\n").unwrap();
    let cpt = |args: &[&str]| {
        let out = tree::cpt()
            .args(args)
            .current_dir(&base)
            .env("CPT_STATE_DIR", base.join("state"))
            .env("CPT_CONFIG_DIR", base.join("config"))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (ok, err) = cpt(&["document", "render", "d.md", "--to", "pptx", "-o", "d.pptx"]);
    assert!(ok, "{err}");
    let read = |p: &str| cpt_document::read_path(&base.join(p)).unwrap().markdown;

    // --remove 1 drops slide 1 and keeps slide 2; --slides is the same flag.
    for (flag, out) in [("--remove", "a.pptx"), ("--slides", "b.pptx")] {
        let (ok, err) = cpt(&["document", "pptx", "filter", "d.pptx", flag, "1", "-o", out]);
        assert!(ok, "{err}");
        let text = read(out);
        assert!(!text.contains("first") && text.contains("second"), "{flag}: {text}");
    }
    // Without the slides to remove the command says which flag names them.
    let (ok, err) = cpt(&["document", "pptx", "filter", "d.pptx", "-o", "c.pptx"]);
    assert!(!ok && err.contains("--remove 2,4 names the slides to remove"), "{err}");
    assert!(!base.join("c.pptx").exists());
}

// The engine (macOS `say`) is found before the write is checked: elsewhere there is none.
#[cfg(target_os = "macos")]
#[test]
fn speak_writes_only_into_the_own_compartment() {
    let t = Tree::new();
    let env = perceive::Env { config_dir: None, state_dir: &t.state };
    let b = Tree::b();
    let who = hook::Who { agent_session: None, run: None, session: Some(&b) };
    let err = perceive::perceive(Verb::Speak, &t.p("b/notes.txt"), Some(&t.p("a/out.aiff")), &t.p("b"), &who, &env).unwrap_err();
    assert!(err.contains("may not write"), "{err}");
}

// ---- the work loop -----------------------------------------------------------------

#[test]
fn work_needs_evidence_to_be_delivered_and_a_person_to_be_done() {
    let t = Tree::new();
    let p = t.place();
    let id = work::open(&p, "cost proposal", vec![Criterion::Artifact("proposal.md".into()), Criterion::Ask("tone ok?".into())], "agent:r1").unwrap();
    assert_eq!(id, "w1");
    assert!(work::deliver(&p, &id, "", "agent:r1").unwrap_err().contains("no evidence"));

    assert!(!work::evidence(&p, &id, 0, "", "agent:r1").unwrap().ok, "the file does not exist yet");
    t.w("b/proposal.md", "v1");
    assert!(work::evidence(&p, &id, 0, "first draft", "agent:r1").unwrap().ok);
    assert!(work::evidence(&p, &id, 1, "", "agent:r1").is_err(), "questions are for the reviewer");

    t.w("b/proposal.md", "v2 changed after the evidence");
    assert!(work::deliver(&p, &id, "", "agent:r1").unwrap_err().contains("changed"));
    work::evidence(&p, &id, 0, "", "agent:r1").unwrap();
    work::deliver(&p, &id, "ready", "agent:r1").unwrap();

    // Not accepted while the question is unanswered.
    assert!(work::verdict(&p, &id, Verdict::Accept, "", "person:x").unwrap_err().contains("criterion 1"));
    work::check_result(&p, &id, 1, true, "answer: y", "person:x").unwrap();
    work::verdict(&p, &id, Verdict::Accept, "good", "person:x").unwrap();
    let w = work::show(&p, &id).unwrap();
    assert_eq!(w.status, Status::Accepted);
    assert!(w.notes.iter().any(|n| n.contains("first draft")));
    assert!(audit::verify(&t.root).is_ok());
}

#[test]
fn rework_reopens_and_works_stay_in_their_compartment() {
    let t = Tree::new();
    let p = t.place();
    t.w("b/x.md", "x");
    let id = work::open(&p, "x", vec![Criterion::Artifact("x.md".into())], "person:x").unwrap();
    work::evidence(&p, &id, 0, "", "a").unwrap();
    work::deliver(&p, &id, "", "a").unwrap();
    work::verdict(&p, &id, Verdict::Rework, "shorter", "person:x").unwrap();
    assert_eq!(work::show(&p, &id).unwrap().status, Status::Open);

    assert!(work::open(&p, "y", vec![Criterion::Artifact(t.p("a/out.md"))], "a").unwrap_err().contains("outside"));
    let a = CompartmentId::new("company-a").unwrap();
    assert!(work::load(&t.root, &a).unwrap().is_empty(), "company-a sees none of company-b's works");
    assert!(work::place(Some(&a), &t.p("b")).is_err());
}

#[test]
fn the_cli_keeps_review_for_people() {
    let t = Tree::new();
    let out =
        tree::cpt().args(["work", "review", "w1"]).current_dir(t.p("b")).env("CPT_SESSION", "company-b").stdin(std::process::Stdio::null()).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("for a person"));
}

// ---- MCP -------------------------------------------------------------------------------

#[test]
fn mcp_speaks_the_protocol() {
    let t = Tree::new();
    let s = t.mcp(Some("company-b"), "r1");
    let init = s.handle(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "cpt");
    assert!(s.handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    let list = s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"read") && names.contains(&"work_deliver") && !names.iter().any(|n| n.contains("verdict")));
    let bad = s.handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" })).unwrap();
    assert_eq!(bad["error"]["code"], -32601);
}

#[test]
fn mcp_needs_a_compartment_and_checks_it() {
    let t = Tree::new();
    let (ok, text) = tree::mcp_call(&t.mcp(None, "r1"), "read", json!({ "path": "notes.txt" }));
    assert!(!ok && text.contains("CPT_SESSION"));
    let s = t.mcp(Some("company-b"), "r1");
    let (ok, text) = tree::mcp_call(&s, "read", json!({ "path": "notes.txt" }));
    assert!(ok && text.contains("B notes"), "{text}");
    let (ok, text) = tree::mcp_call(&s, "read", json!({ "path": "../a/secret.md" }));
    assert!(!ok && text.contains("may not read"), "{text}");
}

#[test]
fn what_mcp_reads_tags_what_the_same_run_writes() {
    let t = Tree::new();
    let s = t.mcp(Some("company-b"), "run-9");
    assert!(tree::mcp_call(&s, "read", json!({ "path": "../a/to-b/price.md" })).0);
    // The same launch writes through Claude Code's Write tool.
    let payload = json!({
        "cwd": t.p("b"), "session_id": "claude-1", "hook_event_name": "PreToolUse",
        "tool_name": "Write", "tool_input": { "file_path": t.p("b/summary.md") },
    });
    let env = hook::HookEnv { session: Some("company-b"), state_dir: None, run: Some("run-9"), ..Default::default() };
    assert_eq!(test_hook::pre_tool_use(&payload.to_string(), &env), None);
    let last = audit::read(&t.root, None, Some(1)).unwrap().remove(0);
    assert_eq!(last["derived_from"][0]["owner"], "company-a");
}

#[test]
fn mcp_runs_the_work_loop_up_to_delivery() {
    let t = Tree::new();
    let s = t.mcp(Some("company-b"), "r1");
    let (ok, text) = tree::mcp_call(&s, "work_open", json!({ "goal": "summary", "artifacts": ["summary.md"], "asks": ["clear?"] }));
    assert!(ok && text == "opened w1", "{text}");
    let args = json!({"id":"w1","checkpoint":{"reason":"pause","tried":"draft","next":"proofread"}});
    assert!(tree::mcp_call(&s, "work_checkpoint", args.clone()).0);
    assert!(tree::mcp_call(&s, "work_show", json!({"id":"w1"})).1.contains("proofread"));
    let other = t.mcp(Some("company-b"), "r2");
    assert!(tree::mcp_call(&other, "read", json!({"path":"../a/to-b/price.md"})).0);
    assert!(!tree::mcp_call(&other, "work_checkpoint", args.clone()).0);
    t.w("b/summary.md", "s");
    assert!(tree::mcp_call(&s, "work_evidence", json!({ "id": "w1", "criterion": 0 })).0);
    let (ok, text) = tree::mcp_call(&s, "work_deliver", json!({ "id": "w1" }));
    assert!(ok && text.contains("cpt work review w1"), "{text}");
    assert!(!tree::mcp_call(&s, "work_checkpoint", args).0);
    let (_, shown) = tree::mcp_call(&s, "work_show", json!({ "id": "w1" }));
    assert!(shown.contains("\"delivered\"") && shown.contains("agent:r1"), "{shown}");
}

#[test]
fn a_work_takes_no_text_that_steers_a_terminal() {
    let t = Tree::new();
    let p = t.place();
    // A person reads these at a terminal and runs the checks: no escape, no lone carriage return.
    let hidden = "true\u{1b}[2K\rrm -rf .";
    for criteria in [vec![Criterion::Check(hidden.into())], vec![Criterion::Ask(hidden.into())]] {
        let e = work::open(&p, "x", criteria, "agent:r1").unwrap_err();
        assert!(e.contains("control character (U+001B)"), "{e}");
    }
    assert!(work::open(&p, hidden, vec![Criterion::Ask("ok?".into())], "agent:r1").unwrap_err().contains("the work's goal"));
    let long = "x".repeat(work::MAX_CRITERION_BYTES + 1);
    assert!(work::open(&p, "x", vec![Criterion::Check(long)], "agent:r1").unwrap_err().contains("at most"));
    // Several lines and tabs are text.
    work::open(&p, "one\ntwo", vec![Criterion::Check("make\n\tmake test".into())], "agent:r1").unwrap();
}

/// The session's tools and the operator's command, each with a work of two artifacts sent back.
#[test]
fn a_work_sent_back_is_delivered_again_only_changed_or_with_the_reason_it_is_not() {
    let t = Tree::new();
    let p = t.place();
    let s = t.mcp(Some("company-b"), "r1");
    let tool = |note: Option<&str>, unchanged: Option<&str>| {
        let mut a = json!({ "id": "w1", "note": note.unwrap_or_default() });
        if let Some(why) = unchanged {
            a["unchanged"] = json!(why);
        }
        tree::mcp_call(&s, "work_deliver", a)
    };
    let command = |note: Option<&str>, unchanged: Option<&str>| {
        let mut c = tree::cpt();
        c.args(["work", "deliver", "w1"]).current_dir(t.p("b"));
        for (flag, v) in [("--note", note), ("--unchanged", unchanged)] {
            if let Some(v) = v {
                c.args([flag, v]);
            }
        }
        let out = c.stdin(std::process::Stdio::null()).output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    t.w("b/a.md", "a1");
    t.w("b/c.md", "c1");
    let id = work::open(&p, "x", vec![Criterion::Artifact("a.md".into()), Criterion::Artifact("c.md".into())], "a").unwrap();
    for i in 0..2 {
        work::evidence(&p, &id, i, "", "a").unwrap();
    }
    type Deliver<'a> = &'a dyn Fn(Option<&str>, Option<&str>) -> (bool, String);
    for (round, deliver) in [&tool as Deliver, &command as Deliver].into_iter().enumerate() {
        // Before any rework there is nothing to answer.
        if round == 0 {
            assert!(!deliver(None, Some("as asked")).0);
            assert!(deliver(None, None).0);
        }
        work::verdict(&p, &id, Verdict::Rework, "cite source B", "person:x").unwrap();
        // The same files, recorded again or not, and whatever the note says.
        for again in [false, true] {
            if again {
                work::evidence(&p, &id, 0, "", "a").unwrap();
            }
            let (ok, text) = deliver(Some("fixed"), None);
            assert!(!ok && text.contains("no artifact changed since") && text.contains("cite source B"), "{text}");
        }
        for bad in ["", " ", "two\nlines"] {
            assert!(!deliver(None, Some(bad)).0, "{bad:?}");
        }
        assert_eq!(work::show(&p, &id).unwrap().status, Status::Open);
        // Nothing has to change, and the reviewer is told why.
        let (ok, text) = deliver(None, Some("B is cited on page 2"));
        assert!(ok, "{text}");
        let w = work::show(&p, &id).unwrap();
        assert!(w.notes.last().unwrap().ends_with("B is cited on page 2"), "{:?}", w.notes);
        // One artifact of the two changed: a new delivery, with nothing to excuse.
        work::verdict(&p, &id, Verdict::Rework, "", "person:x").unwrap();
        t.w("b/c.md", &format!("c{}", round + 2));
        assert!(deliver(None, None).1.contains("changed since its evidence"));
        work::evidence(&p, &id, 1, "", "a").unwrap();
        assert!(!deliver(None, Some("nothing to do")).0);
        let (ok, text) = deliver(None, None);
        assert!(ok, "{text}");
    }
    assert!(audit::verify(&t.root).is_ok());
}

#[test]
fn a_work_of_questions_alone_is_delivered_again_as_before() {
    let t = Tree::new();
    let p = t.place();
    let id = work::open(&p, "x", vec![Criterion::Ask("ok?".into())], "a").unwrap();
    work::deliver(&p, &id, "", "a").unwrap();
    work::verdict(&p, &id, Verdict::Rework, "look again", "person:x").unwrap();
    work::deliver(&p, &id, "", "a").unwrap();
}

#[test]
fn a_rework_clears_the_reviewers_answers() {
    let t = Tree::new();
    let p = t.place();
    t.w("b/x.md", "x");
    let id = work::open(&p, "x", vec![Criterion::Artifact("x.md".into()), Criterion::Ask("ok?".into())], "a").unwrap();
    work::evidence(&p, &id, 0, "", "a").unwrap();
    work::deliver(&p, &id, "", "a").unwrap();
    work::check_result(&p, &id, 1, true, "answer: y", "person:x").unwrap();
    work::verdict(&p, &id, Verdict::Rework, "", "person:x").unwrap();
    let w = work::show(&p, &id).unwrap();
    assert!(w.evidence.contains_key(&0) && !w.evidence.contains_key(&1));
    t.w("b/x.md", "x, shorter");
    work::evidence(&p, &id, 0, "", "a").unwrap();
    work::deliver(&p, &id, "", "a").unwrap();
    assert!(work::verdict(&p, &id, Verdict::Accept, "", "person:x").unwrap_err().contains("criterion 1"));
}

#[test]
fn every_tool_is_judged_by_what_it_reaches() {
    let t = Tree::new();
    let reads = json!({ "gmail": ["search*"], "claude-ai": ["search*"] });
    let env = hook::HookEnv { session: Some("company-b"), reads: Some(&reads), ..Default::default() };
    let call = |tool: &str| {
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.p("b"),
                              "tool_name": tool, "tool_input": { "x": 1 } });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    for inside in ["Bash", "Task", "TodoWrite", "mcp__cpt__read"] {
        assert_eq!(call(inside), None, "{inside}");
    }
    assert_eq!(call("mcp__gmail__search"), None, "B allows gmail");
    let why = call("mcp__gmail__send_email").expect("a tool not among the reads changes something outside");
    assert!(why.contains("'send_email' is not among the tools of 'gmail'") && why.contains("`send`") && why.contains("next cpt run"), "{why}");
    let why = call("mcp__slack__post").expect("slack is defined but B does not allow it");
    assert!(why.contains("compartment 'company-b' does not allow the connection 'slack'"), "{why}");
    assert!(call("WebFetch").expect("B does not allow web").contains("'web'"));
    assert!(call("mcp__claude_ai_Gmail__search").expect("claude.ai connectors are off").contains("'claude-ai:Gmail'"));
    let why = call("SomeNewTool").expect("unknown tools are refused");
    assert!(why.contains("does not know where the tool 'SomeNewTool' reaches"), "{why}");

    // Every connection call is recorded, allowed or not.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let names: Vec<_> = log.iter().filter(|l| l["access"] == "connect").map(|l| (l["connection"].clone(), l["allowed"].clone())).collect();
    assert_eq!(names.len(), 5);
    assert!(names.contains(&(json!("gmail"), json!(true))) && names.contains(&(json!("web"), json!(false))));

    // A session with no compartment keeps Claude Code's own behavior.
    let free = hook::HookEnv::default();
    let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s2", "cwd": "/tmp",
                          "tool_name": "SomeNewTool", "tool_input": {} });
    assert_eq!(test_hook::pre_tool_use(&payload.to_string(), &free), None);
}

#[test]
fn a_session_keeps_its_own_memory_and_cannot_see_others() {
    let t = Tree::new();
    let agents = t.state.join("agents");
    let own = agents.join("company-b");
    let other = agents.join("company-a");
    let dot_claude = t.state.join("home/.claude");
    for d in [&own, &other, &dot_claude] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(other.join("memory.md"), "A's secrets").unwrap();
    fs::write(dot_claude.join("CLAUDE.md"), "everything").unwrap();
    let private = vec![dot_claude.clone(), agents.clone()];
    let reads = json!({ "gmail": ["search*"] });
    let env = hook::HookEnv { session: Some("company-b"), agent_home: Some(&own), private: &private, reads: Some(&reads), ..Default::default() };
    let call = |tool: &str, input: serde_json::Value| {
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.p("b"),
                              "tool_name": tool, "tool_input": input });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    let denied = |o: Option<String>| o.is_some_and(|s| s.contains("\"deny\""));
    assert!(!denied(call("Write", json!({ "file_path": own.join("memory.md") }))));
    assert!(!denied(call("Read", json!({ "file_path": own.join("memory.md") }))));
    assert!(denied(call("Read", json!({ "file_path": other.join("memory.md") }))));
    assert!(denied(call("Read", json!({ "file_path": dot_claude.join("CLAUDE.md") }))));
    assert!(denied(call("Write", json!({ "file_path": other.join("x.md") }))));

    // Connector calls are recorded, by hash; cpt's own calls are left to cpt.
    assert!(!denied(call("mcp__gmail__search", json!({ "q": "invoice" }))));
    assert!(!denied(call("mcp__cpt__read", json!({ "path": "x" }))));
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let conn: Vec<_> = log.iter().filter(|l| l["access"] == "connect").collect();
    assert_eq!(conn.len(), 1);
    assert_eq!(conn[0]["tool"], "mcp__gmail__search");
    assert_eq!(conn[0]["compartment"], "company-b");
    assert!(!conn[0].to_string().contains("invoice"));
}

// ---- LLM detection -----------------------------------------------------------------------

#[test]
fn detection_suggests_connections_without_revealing_secrets() {
    use cpt::detect;
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".aws")).unwrap();
    fs::write(home.path().join(".aws/config"), "[default]\nregion = x\n[profile Company A]\nregion = ap-northeast-1\n[sso-session s]\n").unwrap();
    assert_eq!(cpt::adapter::detect::profiles(&fs::read_to_string(home.path().join(".aws/config")).unwrap(), "profile "), ["default", "Company A"]);

    let env = |k: &str| match k {
        "ANTHROPIC_API_KEY" => Some("sk-secret-value".to_owned()),
        "OPENAI_API_KEY" => Some("sk-other".to_owned()),
        _ => None,
    };
    let found = detect::cloud(&env, home.path());
    let all = serde_json::to_string(&found).unwrap();
    assert!(!all.contains("sk-secret-value") && !all.contains("sk-other"), "no key values: {all}");
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["anthropic-api", "bedrock-default", "bedrock-company-a", "openai"]);
    let bedrock = found.iter().find(|f| f.name == "bedrock-company-a").unwrap();
    let c = connect::Connections::parse(bedrock.connection.as_ref().unwrap()).unwrap();
    assert!(matches!(c.kind("bedrock-company-a"), Some(connect::Kind::Llm { .. })), "the suggestion is a valid connection");
    assert!(!found.iter().find(|f| f.name == "openai").unwrap().usable_by_cpt_run);

    // Local servers: Ollama's model list becomes one connection per model.
    let get = |port: u16, _: &str| (port == 11434).then(|| Ok(r#"{"models":[{"name":"qwen3-coder:30b"},{"name":"gpt-oss:20b"}]}"#.to_owned()));
    let local = detect::local_servers(&get);
    assert_eq!(local.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["ollama-qwen3-coder-30b", "ollama-gpt-oss-20b"]);
    let c = connect::Connections::parse(local[0].connection.as_ref().unwrap()).unwrap();
    assert!(matches!(c.kind("ollama-qwen3-coder-30b"), Some(connect::Kind::Llm { .. })));
    assert_eq!(cpt::adapter::detect::model_names(r#"{"data":[{"id":"m1"}]}"#), ["m1"]);

    // Agent CLIs by --version, with Claude Code's own install place as a fallback.
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("claude");
    tree::program(&fake, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n");
    let found = detect::agents(home.path(), Some(std::ffi::OsStr::new("/nonexistent")));
    assert_eq!(found.len(), 1);
    assert!(found[0].detail.starts_with("9.9.9 (Claude Code)") && found[0].usable_by_cpt_run);
    assert_eq!(found[0].allow_name.as_deref(), Some("claude"));
}

#[test]
fn claude_ai_connectors_are_allowed_one_by_one_or_all_at_once() {
    let t = Tree::new();
    let reads = json!({ "claude-ai": ["search*"] });
    let env = hook::HookEnv { session: Some("company-b"), reads: Some(&reads), ..Default::default() };
    let call = |tool: &str| {
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.p("b"),
                              "tool_name": tool, "tool_input": { "q": 1 } });
        test_hook::pre_tool_use(&payload.to_string(), &env)
    };
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude-ai:Gmail\", \"claude-ai:google-drive\"]\n");
    assert_eq!(call("mcp__claude_ai_Gmail__search_threads"), None);
    assert_eq!(call("mcp__claude_ai_Google_Drive__search"), None, "names compare without case, spaces, - and _");
    let why = call("mcp__claude_ai_Slack__post").expect("Slack is not named");
    assert!(why.contains("'claude-ai:Slack'"), "{why}");
    // Recorded connector by connector.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let seen: Vec<_> = log.iter().filter(|l| l["access"] == "connect").map(|l| (l["connection"].as_str().unwrap().to_owned(), l["allowed"] == true)).collect();
    assert!(seen.contains(&("claude-ai:Gmail".into(), true)) && seen.contains(&("claude-ai:Slack".into(), false)), "{seen:?}");
    // `claude-ai` is every connector.
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude-ai\"]\n");
    assert_eq!(call("mcp__claude_ai_Slack__search_messages"), None);
    // A role narrows to one connector, never widens.
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude-ai\"]\n[role.mail]\nconnections = [\"claude-ai:Gmail\"]\n");
    let role_env = hook::HookEnv { session: Some("company-b"), role: Some("mail"), reads: Some(&reads), ..Default::default() };
    let as_role = |tool: &str| {
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s2", "cwd": t.p("b"), "tool_name": tool, "tool_input": {} });
        test_hook::pre_tool_use(&payload.to_string(), &role_env)
    };
    assert_eq!(as_role("mcp__claude_ai_Gmail__search"), None);
    assert!(as_role("mcp__claude_ai_Slack__post").is_some());
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude-ai:Gmail\"]\n[role.wide]\nconnections = [\"claude-ai\"]\n");
    assert!(cpt::label::Label::parse(&std::fs::read_to_string(t.root.join("b/.label.toml")).unwrap()).is_err(), "a role cannot widen one connector to all");
    // The role keeps the label's `claude-ai` for the launch (connectors on); the hook narrows.
    let l = cpt::label::Label::parse(
        "compartment = \"company-b\"\nallow = [\"claude-ai\", \"chatgpt\"]\n[role.mail]\nconnections = [\"claude-ai:Gmail\", \"chatgpt:gmail\"]\n",
    )
    .unwrap();
    let r = l.role("mail").unwrap();
    assert!(r.allows("claude-ai", false) && r.allows("chatgpt", false) && r.allows("claude-ai:Gmail", false));
    assert!(!r.allows("claude-ai:Slack", false) && !r.allows("chatgpt:google_drive", false));
    // Names with dots or other signs are connectors, not hosts; compared by letters and digits.
    let c = cpt::connect::Connections::parse("").unwrap();
    assert!(matches!(c.kind("claude-ai:Monday.com"), Some(cpt::connect::Kind::Hosted(k)) if k == "claude-ai"));
    assert!(cpt::label::covers("claude-ai:Monday.com", "claude-ai:Monday_com") && !cpt::label::covers("claude-ai:Gmail", "claude-ai:Gmail2"));
    use cpt::label::covers;
    assert!(covers("claude-ai", "claude-ai:X") && covers("claude-ai:x", "claude-ai:X") && !covers("claude-ai:X", "claude-ai"));
    assert!(!covers("claude-ai:", "claude-ai:X") && !covers("gmail", "claude-ai:gmail"));
}

/// The built-in engines that run tools are the perception extension's table, in its order, with
/// what else cpt may use them for (`ocr`, `fallback`); the source of cpt's own helper
/// programs, and how they are compiled, are the perception extension's too.
#[test]
fn the_built_in_tool_engines_are_the_perception_extensions_table() {
    use cpt_perception::engines::{self, Entry};
    let all = perceive::builtin();
    let names: Vec<&str> = all.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(&names[..3], ["document", "text", "ooxml"], "cpt's own readers first");
    let mut table = Vec::new();
    for entry in engines::table() {
        match entry {
            Entry::Tool(t) => table.push(t.name),
            Entry::Drivers => table.extend(cpt_perception::builtin_driver::NAMES.iter().map(|n| (*n).to_owned())),
        }
    }
    assert_eq!(names[3..].to_vec(), table.iter().map(String::as_str).collect::<Vec<_>>());
    let role = |r: &str| all.iter().filter(|e| e.roles.iter().any(|x| x == r)).map(|e| e.name.as_str()).collect::<Vec<_>>();
    assert_eq!(role("ocr"), ["apple-vision", "tesseract"]);
    assert_eq!(role("fallback"), ["pdftotext"]);
    let h = engines::helper("ocr").unwrap();
    assert!(h.source.contains("VNRecognizeTextRequest") && h.compile.contains(&"{src}".to_owned()));
    assert!(engines::helper("nope").is_none());
}

#[test]
fn pdf_overlays_reject_ignored_flags_and_extra_inputs_before_reading() {
    let t = Tree::new();
    for (args, message) in [
        (vec!["stamp", "missing.pdf", "--opacity", "0.1"], "does not support --opacity"),
        (vec!["watermark", "missing.pdf", "--x", "10"], "does not support --x"),
        (vec!["stamp", "missing.pdf", "-o", "out.pdf", "--out", "other.pdf"], "specify --out only once"),
        (vec!["watermark", "missing.pdf", "extra.pdf"], "exactly one input PDF"),
        (vec!["stamp", "missing.pdf", "--image", "missing.png", "--height", "NaN", "-o", "out.pdf"], "--height needs a finite number"),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_cpt"))
            .env_clear()
            .env("CPT_STATE_DIR", &t.state)
            .current_dir(t.p("b"))
            .args(["document", "pdf"])
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && stderr.contains(message), "{stderr}");
        assert!(!t.p("b/out.pdf").exists() && !t.p("b/other.pdf").exists());
    }
}

#[path = "support/hook.rs"]
mod test_hook;

#[test]
fn interrupted_publication_retries_without_losing_origins_or_duplicating_outputs() {
    let t = Tree::new();
    let p = t.place();
    let by = "person:t";
    let criteria = ["one", "second/two"].map(|name| work::Criterion::Artifact(name.into()));
    let id = work::open(&p, "two files", criteria.to_vec(), by).unwrap();
    for (i, path) in ["b/one", "b/second/two"].iter().enumerate() {
        t.w(path, "same bytes");
        work::evidence(&p, &id, i, "", by).unwrap();
    }
    work::deliver(&p, &id, "", by).unwrap();
    t.w("b/out/second", "blocked");
    assert!(work::verdict(&p, &id, Verdict::Accept, "", by).is_err());
    let w = work::show(&p, &id).unwrap();
    assert_eq!(w.status, Status::Delivered);
    assert!(w.out.is_empty());
    assert!(!t.p("b/out/one").exists());
    assert!(work::accepted_artifact_proof(&p, &id, 0).is_err());
    // The failed batch left no output. Another publication can occupy the
    // same name with identical bytes before retry, without the new source tags.
    t.w("b/out/one", "same bytes");
    assert!(origin::of_path(&t.root, &t.p("b/out/one")).unwrap().is_empty());
    let from = t.p("b/one");
    audit::append(
        &t.root,
        &json!({"tool":"write","allowed":true,"access":"write","path":from,"compartment":"company-b",
        "derived_from":[{"owner":"company-a","agreement":"nda-ab"}]}),
    )
    .unwrap();
    let tags = origin::of_path(&t.root, &from).unwrap();
    assert_eq!(tags.len(), 1);
    fs::remove_file(t.p("b/out/second")).unwrap();
    let out = work::verdict(&p, &id, Verdict::Accept, "", by).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(origin::of_path(&t.root, &out[0]).unwrap(), tags);
    assert!(!t.p("b/out/one.v2").exists());
    assert_eq!(work::show(&p, &id).unwrap().status, Status::Accepted);
    // Reuse a matching archive too. Withdrawal must propagate the tags
    // even when it can skip copying the bytes.
    let archived = format!("b/work/retracted/{id}/out/one");
    t.w(&archived, "same bytes");
    assert!(origin::of_path(&t.root, &t.p(&archived)).unwrap().is_empty());
    t.w(&format!("b/work/retracted/{id}/out/second"), "blocked");
    assert!(work::retract(&p, &id, "retry", by).is_err());
    assert_eq!(work::show(&p, &id).unwrap().status, Status::Accepted);
    assert_eq!(origin::of_path(&t.root, &t.p(&archived)).unwrap(), tags);
    assert!(out[1].exists());
    assert!(work::accepted_artifact_proof(&p, &id, 1).unwrap_err().contains("pending"));
    let to = CompartmentId::new("company-a").unwrap();
    assert!(life::share(&out[1], &to, &p.dir, by, None).unwrap_err().to_string().contains("pending"));
    assert!(!access::judge(Some(&Tree::b()), access::Access::Read, &out[1], &p.dir).unwrap().1.allowed);
    fs::remove_file(t.p(&format!("b/work/retracted/{id}/out/second"))).unwrap();
    work::retract(&p, &id, "retry", by).unwrap();
    assert_eq!(work::show(&p, &id).unwrap().status, Status::Delivered);
    assert!(out.iter().all(|path| !path.exists()));
    assert_eq!(origin::of_path(&t.root, &t.p(&archived)).unwrap(), tags);
    audit::verify(&t.root).unwrap();
}

#[test]
fn publication_restart_preserves_reused_and_committed_outputs() {
    let t = Tree::new();
    let p = t.place();
    let by = "person:t";
    let marker = t.root.join(audit::AUDIT_DIR).join("acceptance/company-b.pending");
    let to = CompartmentId::new("company-a").unwrap();
    t.w("b/out/existing", "shared");
    for commit in [false, true] {
        let criteria = ["existing", "first", "last"].map(|n| work::Criterion::Artifact(n.into()));
        let id = work::open(&p, "batch", criteria.to_vec(), by).unwrap();
        for (i, (name, body)) in [("existing", "shared"), ("first", "new"), ("last", "last")].iter().enumerate() {
            t.w(&format!("b/{name}"), body);
            work::evidence(&p, &id, i, "", by).unwrap();
        }
        work::deliver(&p, &id, "", by).unwrap();
        let first = t.p("b/out/first");
        let last = t.p("b/out/last");
        let opening = work::show(&p, &id).unwrap().opened_sha256;
        // Durable state after a crash before or just after the verdict.
        let tx = json!({"work":id,"opening":opening,"retract":false,"files":{
            (first.to_str().unwrap()):audit::sha256_hex(b"new"),
            (last.to_str().unwrap()):audit::sha256_hex(b"last")}});
        if commit {
            work::verdict(&p, &id, Verdict::Accept, "", by).unwrap();
        } else {
            t.w("b/out/first", "new");
        }
        fs::write(&marker, tx.to_string()).unwrap();
        if commit {
            work::accepted_artifact_proof(&p, &id, 1).unwrap();
            life::share(&first, &to, &p.dir, by, None).unwrap();
            work::retract(&p, &id, "done", by).unwrap();
        } else {
            assert!(life::share(&first, &to, &p.dir, by, None).unwrap_err().to_string().contains("pending"));
            assert!(!t.p("b/share/company-a/first").exists());
            assert!(!access::judge(Some(&Tree::b()), access::Access::Read, &first, &p.dir).unwrap().1.allowed);
            t.w("b/out/first", "externally replaced");
            assert!(work::verdict(&p, &id, Verdict::Reject, "stop", by).is_err());
            assert_eq!(fs::read(&first).unwrap(), b"externally replaced");
            t.w("b/out/first", "new");
            work::verdict(&p, &id, Verdict::Reject, "stop", by).unwrap();
            assert_eq!(fs::read(t.p("b/out/existing")).unwrap(), b"shared");
        }
        assert!(!first.exists() && !last.exists() && !marker.exists());
    }
    audit::verify(&t.root).unwrap();
}

#[cfg(unix)]
#[test]
fn late_publication_failure_rolls_back_only_the_new_version() {
    let t = Tree::new();
    let p = t.place();
    let by = "person:t";
    t.w("b/out/one", "old");
    t.w("b/out/same", "same");
    // A parent that exists but cannot be traversed for publication.
    std::os::unix::fs::symlink(t.p("a"), t.p("b/out/second")).unwrap();
    let names = ["same", "one", "second/two"];
    let id = work::open(&p, "batch", names.map(|n| Criterion::Artifact(n.into())).to_vec(), by).unwrap();
    for (i, n) in names.iter().enumerate() {
        t.w(&format!("b/{n}"), n);
        work::evidence(&p, &id, i, "", by).unwrap();
    }
    work::deliver(&p, &id, "", by).unwrap();
    let err = work::verdict(&p, &id, Verdict::Accept, "", by).unwrap_err();
    assert!(err.contains("publish"), "{err}");
    assert!(!t.p("a/two").exists());
    assert!(!t.p("b/out/one.v2").exists());
    assert_eq!(fs::read(t.p("b/out/one")).unwrap(), b"old");
    assert_eq!(fs::read(t.p("b/out/same")).unwrap(), b"same");
    work::verdict(&p, &id, Verdict::Reject, "stop", by).unwrap();
}

#[test]
fn concurrent_publications_choose_distinct_versions_under_one_label() {
    let t = Tree::new();
    let p = t.place();
    let by = "person:t";
    let ids = ["one", "work/one"].map(|name| {
        t.w(&format!("b/{name}"), name);
        let id = work::open(&p, "publish", vec![Criterion::Artifact(name.into())], by).unwrap();
        work::evidence(&p, &id, 0, "", by).unwrap();
        work::deliver(&p, &id, "", by).unwrap();
        id
    });
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let jobs = ids.each_ref().map(|id| {
            scope.spawn(|| {
                start.wait();
                work::verdict(&p, id, Verdict::Accept, "", by).unwrap()
            })
        });
        let [first, second] = jobs.map(|j| j.join().unwrap());
        assert_ne!(first, second);
        assert_eq!(fs::read(&first[0]).unwrap(), b"one");
        assert_eq!(fs::read(&second[0]).unwrap(), b"work/one");
    });
    for id in ids {
        work::accepted_artifact_proof(&p, &id, 0).unwrap();
    }
}
