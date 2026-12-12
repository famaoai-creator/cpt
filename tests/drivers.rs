//! Engine drivers: built in or WebAssembly, they say how to call tools; cpt checks and runs.
use cpt::adapter::wasm::WasmDriver;
use cpt::perceive::{self, Engine, Verb};
use cpt::runtime::Registry;
use cpt::*;
use cpt_adapter::driver::{Driver, Host, Job, Plan, Step, ToolView};
use cpt_perception::builtin_driver::WhisperCpp;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/whisper-driver.wasm")
}

fn sha(p: &Path) -> String {
    audit::sha256_hex(&fs::read(p).unwrap())
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    platform::make_executable(path).unwrap();
}

fn job(os: &str, sep: &str, model: Option<&str>) -> Job {
    Job {
        verb: "listen".into(),
        input: format!("{sep}in{sep}talk.m4a"),
        out: None,
        scratch: format!("{sep}scratch{sep}job-1"),
        host: Host { os: os.into(), arch: "x64".into(), sep: sep.into(), lossless_audio: "wav".into() },
        tools: BTreeMap::from([("ffmpeg".into(), ToolView { stage: "trial".into(), env: "/e/ffmpeg".into(), python: None })]),
        options: model.map(|m| BTreeMap::from([("model".to_owned(), m.to_owned())])).unwrap_or_default(),
    }
}

#[test]
fn the_webassembly_driver_answers_as_the_built_in_one() {
    let w = WasmDriver::load(&fixture(), &sha(&fixture())).unwrap();
    assert_eq!(w.describe(), WhisperCpp.describe());
    for j in [job("darwin", "/", Some("/m/ggml.bin")), job("win32", "\\", Some("C:\\m\\ggml.bin")), job("linux", "/", None)] {
        match (w.plan(&j), WhisperCpp.plan(&j)) {
            (Ok(a), Ok(b)) => assert_eq!(a, b, "{}", j.host.os),
            // The module's error names the module first.
            (Err(a), Err(b)) => assert!(a.ends_with(&b), "{a} / {b}"),
            other => panic!("{}: {other:?}", j.host.os),
        }
        let raw = " Hello there.\n\n And more.\n";
        assert_eq!(w.read(&j, raw), WhisperCpp.read(&j, raw));
    }
    let p = WhisperCpp.plan(&job("win32", "\\", Some("m.bin"))).unwrap();
    assert!(p.steps[0].args.contains(&"\\scratch\\job-1\\audio.wav".to_owned()), "the job's separator: {:?}", p.steps[0].args);
    assert!(WhisperCpp.plan(&job("darwin", "/", None)).unwrap_err().contains("CPT_WHISPER_MODEL"));
}

#[test]
fn only_the_pinned_driver_bytes_load() {
    let e = WasmDriver::load(&fixture(), &"0".repeat(64)).err().unwrap();
    assert!(e.contains("sha256"), "{e}");
}

struct Machine {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    config: PathBuf,
    state: PathBuf,
    root: PathBuf,
}

impl Machine {
    /// Fake ffmpeg and whisper-cli in their managed folders; a tree with company-b, whose
    /// label allows the engine `local-stt`.
    fn new(engine_toml: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let m = Machine { config: base.join("config"), state: base.join("state"), root: base.join("tree"), base, _tmp: tmp };
        fs::create_dir_all(&m.config).unwrap();
        let reg = m.registry();
        script(&reg.env_dir(reg.get("ffmpeg").unwrap()).join("bin/ffmpeg"), "for a; do out=$a; done; cp \"$6\" \"$out\"");
        script(&reg.env_dir(reg.get("whisper_cpp").unwrap()).join("bin/whisper-cli"), "for a; do f=$a; done; echo \" heard:\"; tr a-z A-Z < \"$f\"");
        fs::write(m.config.join("connections.toml"), engine_toml).unwrap();
        fs::create_dir_all(m.root.join("b")).unwrap();
        fs::write(m.root.join(ROOT_FILE), "").unwrap();
        fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"local-stt\"]\n").unwrap();
        fs::write(m.root.join("b/call.m4a"), "quiet words").unwrap();
        m
    }
    fn registry(&self) -> Registry {
        Registry::load(Some(&self.config), &self.state).unwrap()
    }
    fn listen(&self) -> Result<perceive::Perceived, String> {
        let b = CompartmentId::new("company-b").unwrap();
        let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
        let env = perceive::Env { config_dir: Some(&self.config), state_dir: &self.state };
        perceive::perceive(Verb::Listen, &self.root.join("b/call.m4a"), None, &self.root.join("b"), &who, &env)
    }
}

const TOOLS: &str = "tools = [\"ffmpeg\", \"whisper_cpp\"]\n";

#[test]
fn a_webassembly_driver_runs_the_tools_and_the_log_names_every_program() {
    let m = Machine::new("");
    fs::create_dir_all(m.config.join("drivers")).unwrap();
    fs::copy(fixture(), m.config.join("drivers/whisper.wasm")).unwrap();
    let model = m.base.join("ggml.bin");
    fs::write(&model, "").unwrap();
    fs::write(
        m.config.join("connections.toml"),
        format!(
            "[local-stt]\nkind = \"engine\"\nverb = \"listen\"\nexts = [\"m4a\"]\n{TOOLS}driver = \"drivers/whisper.wasm\"\ndriver_sha256 = \"{}\"\noptions = {{ model = \"{}\" }}\n",
            sha(&fixture()),
            model.display()
        ),
    )
    .unwrap();
    let p = m.listen().unwrap();
    assert_eq!((p.engine.as_str(), p.text.as_str()), ("local-stt", "heard:\nQUIET WORDS"));
    let log = audit::read(&m.root, None, None).unwrap();
    let line = log.iter().find(|l| l["event"] == "engine").unwrap();
    assert!(line["driver"].as_str().unwrap().starts_with("drivers/whisper.wasm sha256:"));
    let steps = line["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps[0]["program"].as_str().unwrap().ends_with("tool-runtimes/ffmpeg/bin/ffmpeg"));
    assert_eq!(steps[1]["sha256"].as_str().unwrap().len(), 64);
    // The scratch folder is gone.
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0);
}

#[test]
fn the_built_in_driver_runs_without_a_shell() {
    let m = Machine::new("");
    let model = m.base.join("ggml.bin");
    fs::write(&model, "").unwrap();
    fs::write(
        m.config.join("connections.toml"),
        format!(
            "[local-stt]\nkind = \"engine\"\nverb = \"listen\"\nexts = [\"m4a\"]\n{TOOLS}driver = \"builtin:whisper.cpp\"\noptions = {{ model = \"{}\" }}\n",
            model.display()
        ),
    )
    .unwrap();
    assert_eq!(m.listen().unwrap().text, "heard:\nQUIET WORDS");
}

/// A driver that plans whatever it is given.
struct Planned(Plan);
impl Driver for Planned {
    fn describe(&self) -> cpt_adapter::driver::DriverDescribe {
        cpt_adapter::driver::DriverDescribe { name: "x".into(), verbs: vec!["listen".into()], exts: vec![], tools: vec!["ffmpeg".into()], platforms: vec![] }
    }
    fn plan(&self, _: &Job) -> Result<Plan, String> {
        Ok(self.0.clone())
    }
}

#[test]
fn cpt_checks_every_step_a_driver_plans() {
    let m = Machine::new("");
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let engine: Engine = toml::from_str(&format!("name = \"x\"\nverb = \"listen\"\nexts = [\"m4a\"]\n{TOOLS}driver = \"builtin:whisper.cpp\"\n")).unwrap();
    let input = m.root.join("b/call.m4a");
    let step = |tool: &str, program: &str, args: &[&str]| Step {
        tool: tool.into(),
        program: program.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        env: BTreeMap::new(),
    };
    let try_plan = |steps: Vec<Step>, result: &str| {
        perceive::prepare_with(Box::new(Planned(Plan { steps, result: result.into() })), "x".into(), &engine, &input, None, &env, &reg).err()
    };
    let cases: Vec<(Vec<Step>, &str, &str)> = vec![
        (vec![step("ffmpeg", "/bin/sh", &["-c", "id"])], "stdout", "cpt finds it"),
        (vec![step("ffmpeg", "sh", &["-c", "id"])], "stdout", "no program of tool 'ffmpeg'"),
        (vec![step("tesseract", "tesseract", &[])], "stdout", "does not declare"),
        (vec![step("ffmpeg", "ffmpeg", &["-i", "/Users/someone/.ssh/id_ed25519"])], "stdout", "outside the input"),
        (vec![step("ffmpeg", "ffmpeg", &["-o=/etc/passwd"])], "stdout", "outside the input"),
        (vec![step("ffmpeg", "ffmpeg", &["../../a/secret.md"])], "stdout", "'..'"),
        (vec![step("ffmpeg", "ffmpeg", &[])], "/etc/passwd", "the result must be"),
        (vec![], "stdout", "planned nothing"),
    ];
    for (steps, result, want) in cases {
        let e = try_plan(steps.clone(), result).unwrap_or_else(|| panic!("{steps:?} was let through"));
        assert!(e.message.contains(want), "{steps:?}: {e}");
    }
    let mut s = step("ffmpeg", "ffmpeg", &[]);
    s.env.insert("DYLD_INSERT_LIBRARIES".into(), "x".into());
    assert!(try_plan(vec![s], "stdout").unwrap().message.contains("may not set"));
    // The input and the scratch folder are fine.
    assert!(try_plan(vec![step("ffmpeg", "ffmpeg", &["-i", input.to_str().unwrap()])], "stdout").is_none());
}

#[test]
fn a_driver_engine_is_defined_with_a_pin() {
    let parse = |t: &str| cpt::connect::Connections::parse(t);
    let base = "[e]\nkind = \"engine\"\nverb = \"listen\"\nexts = [\"m4a\"]\n";
    assert!(parse(&format!("{base}driver = \"d.wasm\"\n")).unwrap_err().message.contains("driver_sha256"));
    assert!(parse(&format!("{base}driver = \"../d.wasm\"\ndriver_sha256 = \"{}\"\n", "a".repeat(64))).unwrap_err().message.contains("without .."));
    assert!(parse(&format!("{base}driver = \"builtin:nope\"\n")).unwrap_err().message.contains("no built-in driver"));
    assert!(parse(base).unwrap_err().message.contains("a command or a driver"));
    assert!(parse(&format!("{base}command = [\"x\"]\ndriver = \"builtin:whisper.cpp\"\n")).unwrap_err().message.contains("not both"));
    assert!(parse(&format!("{base}driver = \"builtin:whisper.cpp\"\n")).is_ok());
}

#[test]
fn a_tool_runs_in_a_box_that_shows_it_only_its_job() {
    let m = Machine::new("");
    fs::create_dir_all(m.root.join("a")).unwrap();
    fs::write(m.root.join("a/.label.toml"), "compartment = \"company-a\"\n").unwrap();
    fs::write(m.root.join("a/secret.md"), "A's plan").unwrap();
    let model = m.base.join("ggml.bin");
    fs::write(&model, "weights").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let home = std::env::var("HOME").unwrap();
    // cpt's state holds what the tool must not see (the job's own folders in it are
    // reopened, and on Linux their names show; nothing else does).
    fs::create_dir_all(&m.state).unwrap();
    fs::write(m.state.join("peek.txt"), "cpt's records").unwrap();
    // whisper-cli, as a tool that tries everything it should not. A closed folder may show
    // as empty (Linux) or not at all (macOS): either way nothing in it is seen.
    let reg = m.registry();
    script(
        &reg.env_dir(reg.get("whisper_cpp").unwrap()).join("bin/whisper-cli"),
        &format!(
            "cat {a}/secret.md >/dev/null 2>&1 && echo LEAK-other-compartment\n\
             echo x > {b}/planted 2>/dev/null && echo LEAK-write\n\
             [ -n \"$(ls -A {home} 2>/dev/null)\" ] && echo LEAK-home\n\
             (cat {state}/peek.txt || ls -A {state} | grep -q peek) >/dev/null 2>&1 && echo LEAK-state\n\
             /usr/bin/nc -z -w 2 127.0.0.1 {port} >/dev/null 2>&1 && echo LEAK-network\n\
             [ -n \"$CARGO_MANIFEST_DIR\" ] && echo LEAK-environment\n\
             [ -e \"$HOME/.left-by-last-job\" ] && echo LEAK-cache\n\
             : > \"$HOME/.left-by-last-job\"; : > \"$XDG_CACHE_HOME/model-cache\"\n\
             cat {model} >/dev/null && echo model-read\n\
             echo ran",
            a = m.root.display(),
            b = m.root.join("b").display(),
            state = m.state.display(),
            model = model.display()
        )
        .replace(&format!("{}/secret.md", m.root.display()), &format!("{}/secret.md", m.root.join("a").display())),
    );
    fs::write(
        m.config.join("connections.toml"),
        format!(
            "[local-stt]\nkind = \"engine\"\nverb = \"listen\"\nexts = [\"m4a\"]\n{TOOLS}driver = \"builtin:whisper.cpp\"\noptions = {{ model = \"{}\" }}\n",
            model.display()
        ),
    )
    .unwrap();
    for _ in 0..2 {
        let text = m.listen().unwrap().text;
        assert_eq!(text, "model-read\nran", "the tool saw more than its job");
    }
    assert!(!m.root.join("b/planted").exists());
    let log = audit::read(&m.root, None, None).unwrap();
    let line = log.iter().rev().find(|l| l["event"] == "engine").unwrap();
    assert_eq!((line["box"].as_str(), line["network"].as_bool()), (Some("native"), Some(false)));
    drop(listener);
}
