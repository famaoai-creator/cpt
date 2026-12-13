//! Engine drivers: built in or WebAssembly, they say how to call tools; cpt checks and runs.
#[path = "support/runtime_record.rs"]
mod runtime_record;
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

fn rounds_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rounds-driver.wasm")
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

#[test]
fn a_driver_of_the_old_abi_is_refused_when_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("driver-v1.wasm");
    fs::write(&old, wat::parse_str(r#"(module (func (export "cpt_abi_version") (result i32) i32.const 1))"#).unwrap()).unwrap();
    let e = WasmDriver::load(&old, &sha(&old)).err().unwrap();
    assert!(e.contains("speaks ABI 1; cpt speaks 2"), "{e}");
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
        self.perceive(Verb::Listen, "b/call.m4a")
    }
    fn perceive(&self, verb: Verb, file: &str) -> Result<perceive::Perceived, String> {
        let b = CompartmentId::new("company-b").unwrap();
        let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
        let env = perceive::Env { config_dir: Some(&self.config), state_dir: &self.state };
        perceive::perceive(verb, &self.root.join(file), None, &self.root.join("b"), &who, &env)
    }
}

const TOOLS: &str = "tools = [\"ffmpeg\", \"whisper_cpp\"]\n";

/// Register ffprobe as an operator tool record and put a fake binary in its managed folder.
fn add_ffprobe(m: &Machine, body: &str) {
    fs::create_dir_all(m.config.join("tool-runtimes")).unwrap();
    fs::write(m.config.join("tool-runtimes/ffprobe.json"), runtime_record::record("ffprobe", "system", "ffprobe", &["-version"], &["any"])).unwrap();
    let reg = m.registry();
    script(&reg.env_dir(reg.get("ffprobe").unwrap()).join("bin/ffprobe"), body);
}

/// A tree running the multi-round test driver. `tesseract` says whether that optional
/// tool is present; ffmpeg and ffprobe are the video tools the driver can rely on.
fn rounds_machine(tesseract: Option<&str>, ffmpeg: &str) -> Machine {
    rounds_machine_mode(tesseract, ffmpeg, None)
}

fn rounds_machine_mode(tesseract: Option<&str>, ffmpeg: &str, mode: Option<&str>) -> Machine {
    let m = Machine::new("");
    let reg = m.registry();
    script(&reg.env_dir(reg.get("ffmpeg").unwrap()).join("bin/ffmpeg"), ffmpeg);
    add_ffprobe(&m, "for a; do out=$a; done; printf round-two > \"$out\"");
    if let Some(body) = tesseract {
        script(&reg.env_dir(reg.get("tesseract").unwrap()).join("bin/tesseract"), body);
    } else {
        // The operator's PATH may have a real tesseract. Never run it on the test input.
        let missing = runtime_record::record("tesseract", "system", "cpt-test-missing-ocr", &["--version"], &["any"]);
        fs::write(m.config.join("tool-runtimes/tesseract.json"), missing).unwrap();
    }
    fs::create_dir_all(m.config.join("drivers")).unwrap();
    fs::copy(rounds_fixture(), m.config.join("drivers/rounds.wasm")).unwrap();
    fs::write(
        m.config.join("connections.toml"),
        format!(
            "[local-rounds]\nkind = \"engine\"\nverb = \"listen\"\nexts = [\"mp4\"]\ntools = [\"ffmpeg\"]\noptional_tools = [\"ffprobe\", \"tesseract\"]\ndriver = \"drivers/rounds.wasm\"\ndriver_sha256 = \"{}\"\n{}",
            sha(&rounds_fixture()),
            mode.map(|mode| format!("options = {{ mode = \"{mode}\" }}\n")).unwrap_or_default()
        ),
    )
    .unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"local-rounds\"]\n").unwrap();
    fs::write(m.root.join("b/video.mp4"), "frames").unwrap();
    m
}

fn rounds_payload(perceived: &perceive::Perceived) -> &serde_json::Value {
    perceived.payload.as_ref().expect("the driver returns its structured payload")
}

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

#[test]
fn a_multi_round_driver_gets_round_results_and_returns_a_payload() {
    let m = rounds_machine(Some("echo no-ocr >&2\nexit 7"), "for a; do out=$a; done; printf round-one > \"$out\"");
    let p = m.perceive(Verb::Listen, "b/video.mp4").unwrap();
    assert_eq!(p.text, "rounds=round-one,round-two;warnings=1");
    let payload = rounds_payload(&p);
    assert_eq!(payload["schema"], "cpt.test-rounds/1");
    assert_eq!(payload["rounds"], serde_json::json!(["round-one", "round-two"]));
    let warning = payload["warnings"][0].as_str().unwrap();
    assert!(warning.contains("tesseract") && warning.contains("no-ocr"), "{warning}");
    assert_eq!(payload["tools"], serde_json::json!(["ffmpeg", "ffprobe", "tesseract"]), "the host presented every ready declared tool");
    let tools: Vec<&str> = p.tools.iter().map(|tool| tool.tool_id.as_str()).collect();
    assert_eq!(tools, ["ffmpeg", "ffprobe", "tesseract"]);

    let log = audit::read(&m.root, None, None).unwrap();
    let first = log.iter().find(|line| line["event"] == "engine").unwrap();
    assert_eq!(first["steps"].as_array().unwrap().len(), 2, "the first round is declared before anything runs");
    let first_tools: Vec<&str> = first["tools"].as_array().unwrap().iter().filter_map(|tool| tool["tool_id"].as_str()).collect();
    assert_eq!(first_tools, ["ffmpeg", "tesseract"], "ffprobe is recorded with its own later round, not before it ran");
    let round_two = log.iter().find(|line| line["event"] == "engine-round").expect("later rounds are declared");
    assert_eq!(round_two["round"], 2);
    assert!(round_two["driver"].as_str().unwrap().starts_with("drivers/rounds.wasm sha256:"), "later rounds name the same pinned driver");
    let steps = round_two["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["tool"], "ffprobe");
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0, "the scratch folder is gone");
}

#[test]
fn a_video_style_driver_succeeds_with_only_ffmpeg_and_ffprobe() {
    // tesseract is not ready, so the host does not present it; the driver plans without it.
    let m = rounds_machine(None, "for a; do out=$a; done; printf round-one > \"$out\"");
    let p = m.perceive(Verb::Listen, "b/video.mp4").unwrap();
    assert_eq!(p.text, "rounds=round-one,round-two;warnings=0");
    assert_eq!(rounds_payload(&p)["warnings"], serde_json::json!([]));
    assert_eq!(rounds_payload(&p)["tools"], serde_json::json!(["ffmpeg", "ffprobe"]), "the absent optional tool was not presented");
    let tools: Vec<&str> = p.tools.iter().map(|tool| tool.tool_id.as_str()).collect();
    assert_eq!(tools, ["ffmpeg", "ffprobe"]);
}

#[test]
fn a_required_step_failure_fails_a_driver_job() {
    let m = rounds_machine(None, "echo ffmpeg-broken >&2\nexit 3");
    let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
    assert!(e.contains("ffmpeg") && e.contains("ffmpeg-broken"), "{e}");
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0, "the scratch folder is gone after failure");
}

#[test]
fn a_round_result_link_is_not_followed_outside_scratch() {
    let m = rounds_machine(None, "for a; do out=$a; done; ln -s /etc/passwd \"$out\"");
    let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
    assert!(e.contains("not a regular result file"), "{e}");
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0);
}

#[test]
fn a_round_result_hard_link_is_not_read() {
    let m = rounds_machine(None, "for a; do out=$a; done; printf round-one > \"$out.first\"; ln \"$out.first\" \"$out\"");
    let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
    assert!(e.contains("hard-linked result file"), "{e}");
}

#[test]
fn a_result_parent_link_is_not_used_to_remove_or_read_outside_scratch() {
    let m = rounds_machine_mode(None, "exit 0", Some("parent-link"));
    let outside = m.base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("round2.txt"), "sentinel").unwrap();
    let reg = m.registry();
    let target = platform::sh_quote(&outside.display().to_string());
    script(
        &reg.env_dir(reg.get("ffmpeg").unwrap()).join("bin/ffmpeg"),
        &format!("for a; do out=$a; done\nprintf round-one > \"$out\"\ndir=${{out%/round1.txt}}\nln -s {target} \"${{dir}}/link\""),
    );
    let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
    assert!(e.contains("leaves the scratch folder through a link"), "{e}");
    assert_eq!(fs::read_to_string(outside.join("round2.txt")).unwrap(), "sentinel");
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0);
}

#[test]
fn an_optional_missing_result_is_a_warning_but_a_required_one_fails() {
    let m = rounds_machine_mode(Some("echo no-ocr >&2\nexit 7"), "printf round", Some("optional-missing"));
    let p = m.perceive(Verb::Listen, "b/video.mp4").unwrap();
    let payload = rounds_payload(&p);
    assert_eq!(payload["rounds"], serde_json::json!([""]));
    let warnings = payload["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].as_str().unwrap().contains("tesseract"));
    assert!(warnings[1].as_str().unwrap().contains("was not written"), "{warnings:?}");

    let m = rounds_machine_mode(None, "exit 0", Some("required-missing"));
    let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
    assert!(e.contains("round1.txt"), "{e}");
}

#[test]
fn exactly_eight_rounds_are_inside_the_bound() {
    let m = rounds_machine_mode(None, "printf round", Some("eight-rounds"));
    let p = m.perceive(Verb::Listen, "b/video.mp4").unwrap();
    assert_eq!(rounds_payload(&p)["rounds"].as_array().unwrap().len(), 8);
    let log = audit::read(&m.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|line| line["event"] == "engine-round").count(), 7, "rounds after the first have their own rows");
}

#[test]
fn driver_rounds_and_steps_have_job_wide_bounds() {
    for (mode, want) in [("many-rounds", "more than 8 rounds"), ("many-steps", "at most 32 steps")] {
        let m = rounds_machine_mode(None, "printf round", Some(mode));
        let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
        assert!(e.contains(want), "{mode}: {e}");
        assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0);
    }
}

#[test]
fn a_driver_payload_outside_its_envelope_is_refused() {
    for (mode, want) in [("bad-payload", "JSON object"), ("huge-payload", "over the")] {
        let m = rounds_machine_mode(None, "for a; do out=$a; done; printf round-one > \"$out\"", Some(mode));
        let e = m.perceive(Verb::Listen, "b/video.mp4").unwrap_err();
        assert!(e.contains(want), "{mode}: {e}");
    }
}

/// A driver that plans whatever it is given.
struct Planned {
    plan: Plan,
    tools: Vec<String>,
    optional_tools: Vec<String>,
}

impl Planned {
    fn simple(plan: Plan) -> Self {
        Self { plan, tools: vec!["ffmpeg".into()], optional_tools: Vec::new() }
    }
}

impl Driver for Planned {
    fn describe(&self) -> cpt_adapter::driver::DriverDescribe {
        cpt_adapter::driver::DriverDescribe {
            name: "x".into(),
            verbs: vec!["listen".into()],
            exts: vec![],
            tools: self.tools.clone(),
            optional_tools: self.optional_tools.clone(),
            platforms: vec![],
        }
    }
    fn plan(&self, _: &Job) -> Result<Plan, String> {
        Ok(self.plan.clone())
    }
}

#[test]
fn cpt_checks_every_step_a_driver_plans() {
    let m = Machine::new("");
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let engine: Engine = toml::from_str("name = \"x\"\nverb = \"listen\"\nexts = [\"m4a\"]\ntools = [\"ffmpeg\"]\ndriver = \"builtin:whisper.cpp\"\n").unwrap();
    let input = m.root.join("b/call.m4a");
    let step = |tool: &str, program: &str, args: &[&str]| Step {
        tool: tool.into(),
        program: program.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        env: BTreeMap::new(),
        optional: false,
    };
    let try_plan = |steps: Vec<Step>, result: &str| {
        perceive::prepare_with(Box::new(Planned::simple(Plan { steps, result: result.into() })), "x".into(), &engine, &input, None, &env, &reg).err()
    };
    let cases: Vec<(Vec<Step>, &str, &str)> = vec![
        (vec![step("ffmpeg", "/bin/sh", &["-c", "id"])], "stdout", "cpt finds it"),
        (vec![step("ffmpeg", "sh", &["-c", "id"])], "stdout", "no program of tool 'ffmpeg'"),
        (vec![step("tesseract", "tesseract", &[])], "stdout", "host did not present"),
        (vec![step("ffmpeg", "ffmpeg", &["-i", "/Users/someone/.ssh/id_ed25519"])], "stdout", "outside the input"),
        (vec![step("ffmpeg", "ffmpeg", &["-o=/etc/passwd"])], "stdout", "outside the input"),
        (vec![step("ffmpeg", "ffmpeg", &["../../a/secret.md"])], "stdout", "'..'"),
        (vec![step("ffmpeg", "ffmpeg", &[])], "/etc/passwd", "the result must be"),
        (vec![], "stdout", "planned an empty round"),
    ];
    for (steps, result, want) in cases {
        let e = try_plan(steps.clone(), result).unwrap_or_else(|| panic!("{steps:?} was let through"));
        assert!(e.message.contains(want), "{steps:?}: {e}");
    }
    let many = (0..9).map(|_| step("ffmpeg", "ffmpeg", &[])).collect();
    assert!(try_plan(many, "stdout").unwrap().message.contains("at most 8 steps"));
    let mut s = step("ffmpeg", "ffmpeg", &[]);
    s.env.insert("DYLD_INSERT_LIBRARIES".into(), "x".into());
    assert!(try_plan(vec![s], "stdout").unwrap().message.contains("may not set"));
    // `optional` degrades only process failures; it never degrades a contract violation.
    let mut s = step("ffmpeg", "ffmpeg", &["../../a/secret.md"]);
    s.optional = true;
    assert!(try_plan(vec![s], "stdout").unwrap().message.contains("'..'"));
    // The input and the scratch folder are fine.
    assert!(try_plan(vec![step("ffmpeg", "ffmpeg", &["-i", input.to_str().unwrap()])], "stdout").is_none());

    struct EscapingResult;
    impl Driver for EscapingResult {
        fn describe(&self) -> cpt_adapter::driver::DriverDescribe {
            cpt_adapter::driver::DriverDescribe {
                name: "escape".into(),
                verbs: vec!["listen".into()],
                exts: vec![],
                tools: vec!["ffmpeg".into()],
                optional_tools: vec![],
                platforms: vec![],
            }
        }
        fn plan(&self, job: &Job) -> Result<Plan, String> {
            Ok(Plan {
                steps: vec![Step { tool: "ffmpeg".into(), program: "ffmpeg".into(), args: vec![], env: BTreeMap::new(), optional: false }],
                result: format!("{}{}..{}escape", job.scratch, job.host.sep, job.host.sep),
            })
        }
    }
    let e = perceive::prepare_with(Box::new(EscapingResult), "x".into(), &engine, &input, None, &env, &reg).err().expect("a result cannot climb out");
    assert!(e.message.contains("result must be"), "{e}");
}

#[test]
fn a_step_for_an_unavailable_optional_tool_is_refused() {
    let m = Machine::new("");
    fs::create_dir_all(m.config.join("tool-runtimes")).unwrap();
    fs::write(m.config.join("tool-runtimes/ghost_tool.json"), runtime_record::record("ghost_tool", "system", "cpt-test-ghost-tool", &["--version"], &["any"]))
        .unwrap();
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let engine: Engine = toml::from_str(
        "name = \"x\"\nverb = \"listen\"\nexts = [\"m4a\"]\ntools = [\"ffmpeg\"]\noptional_tools = [\"ghost_tool\"]\ndriver = \"builtin:whisper.cpp\"\n",
    )
    .unwrap();
    let input = m.root.join("b/call.m4a");
    let step = Step { tool: "ghost_tool".into(), program: "cpt-test-ghost-tool".into(), args: vec![], env: BTreeMap::new(), optional: true };
    let driver = Planned { plan: Plan { steps: vec![step], result: "stdout".into() }, tools: vec!["ffmpeg".into()], optional_tools: vec!["ghost_tool".into()] };
    let e = perceive::prepare_with(Box::new(driver), "x".into(), &engine, &input, None, &env, &reg).err().expect("an absent optional tool is not planned");
    assert!(e.message.contains("host did not present"), "{e}");
}

#[test]
fn an_engine_may_make_a_driver_optional_tool_required_but_not_the_reverse() {
    let m = Machine::new("");
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let input = m.root.join("b/call.m4a");
    let plan = Plan {
        steps: vec![Step { tool: "ffmpeg".into(), program: "ffmpeg".into(), args: vec![], env: BTreeMap::new(), optional: false }],
        result: "stdout".into(),
    };

    let required: Engine = toml::from_str(
        r#"name = "x"
verb = "listen"
exts = ["m4a"]
tools = ["ffmpeg"]
driver = "builtin:whisper.cpp"
"#,
    )
    .unwrap();
    let driver = Planned { plan: plan.clone(), tools: vec![], optional_tools: vec!["ffmpeg".into()] };
    perceive::prepare_with(Box::new(driver), "x".into(), &required, &input, None, &env, &reg).expect("an operator may strengthen an optional tool to required");

    let weakened: Engine = toml::from_str(
        r#"name = "x"
verb = "listen"
exts = ["m4a"]
optional_tools = ["ffmpeg"]
driver = "builtin:whisper.cpp"
"#,
    )
    .unwrap();
    let driver = Planned { plan, tools: vec!["ffmpeg".into()], optional_tools: vec![] };
    let e = perceive::prepare_with(Box::new(driver), "x".into(), &weakened, &input, None, &env, &reg).err().expect("a required driver tool cannot be optional");
    assert!(e.message.contains("requires tool 'ffmpeg'"), "{e}");
}

#[test]
fn an_engine_may_not_expose_a_tool_its_driver_does_not_declare() {
    let m = Machine::new("");
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let engine: Engine =
        toml::from_str("name = \"x\"\nverb = \"listen\"\nexts = [\"m4a\"]\ntools = [\"ffmpeg\", \"whisper_cpp\"]\ndriver = \"builtin:whisper.cpp\"\n").unwrap();
    let input = m.root.join("b/call.m4a");
    let driver = Planned { plan: Plan { steps: vec![], result: "stdout".into() }, tools: vec!["ffmpeg".into()], optional_tools: vec![] };
    let e = perceive::prepare_with(Box::new(driver), "x".into(), &engine, &input, None, &env, &reg).err().unwrap();
    assert!(e.message.contains("whisper_cpp") && e.message.contains("does not use"), "{e}");
}

#[test]
fn scratch_is_owned_before_a_required_tool_lookup_can_fail() {
    let m = Machine::new("");
    fs::create_dir_all(m.config.join("tool-runtimes")).unwrap();
    fs::write(m.config.join("tool-runtimes/ghost_tool.json"), runtime_record::record("ghost_tool", "system", "cpt-test-ghost-tool", &["--version"], &["any"]))
        .unwrap();
    let reg = m.registry();
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let engine: Engine =
        toml::from_str("name = \"x\"\nverb = \"listen\"\nexts = [\"m4a\"]\ntools = [\"ghost_tool\"]\ndriver = \"builtin:whisper.cpp\"\n").unwrap();
    let input = m.root.join("b/call.m4a");
    let driver = Planned { plan: Plan { steps: vec![], result: "stdout".into() }, tools: vec!["ghost_tool".into()], optional_tools: vec![] };
    let e = perceive::prepare_with(Box::new(driver), "x".into(), &engine, &input, None, &env, &reg).err().expect("the missing tool fails preparation");
    assert!(e.message.contains("ghost_tool"), "{e}");
    assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0, "the half-prepared job left no scratch folder");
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
    assert!(parse(&format!("{base}command = [\"x\"]\noptional_tools = [\"ffmpeg\"]\n")).unwrap_err().message.contains("optional_tools needs a driver"));
    assert!(parse(&format!("{base}driver = \"builtin:whisper.cpp\"\ntools = [\"ffmpeg\"]\noptional_tools = [\"ffmpeg\"]\n"))
        .unwrap_err()
        .message
        .contains("either required or optional"));
    assert!(parse(&format!("{base}driver = \"builtin:whisper.cpp\"\noptional_tools = [\"ffmpeg\", \"ffmpeg\"]\n"))
        .unwrap_err()
        .message
        .contains("tools are named once"));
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
