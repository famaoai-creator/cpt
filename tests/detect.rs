//! `cpt llms`'s agent CLI discovery: what a found program is called, and whether `cpt run`
//! can start it.
use cpt::detect::{self, Kind};
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

/// A directory with one program `name` that answers `--version` with `version`.
fn bin_dir(tag: &str, name: &str, version: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cpt-detect-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join(name);
    tree::program(&program, &format!("#!/bin/sh\necho '{version}'\n"));
    dir
}

fn home() -> PathBuf {
    let home = std::env::temp_dir().join(format!("cpt-detect-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    home
}

#[test]
fn cursor_agent_is_the_built_in_cursor_adapter_and_can_be_used() {
    let dir = bin_dir("cursor", "cursor-agent", "2026.12.04-test");
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["cursor"], "grok is not installed here, so it must not be reported");
    let agent = &found[0];
    assert_eq!(agent.kind, Kind::AgentCli);
    assert_eq!(agent.detail, format!("2026.12.04-test ({})", Path::new(&dir).join("cursor-agent").display()));
    assert!(agent.usable_by_cpt_run, "cpt has the cursor adapter for it");
    assert_eq!(agent.allow_name.as_deref(), Some("cursor"), "a label may allow it by that name");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn grok_is_still_listed_as_grok_when_its_own_program_is_installed() {
    let dir = bin_dir("grok", "grok", "grok 1.0-test");
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "grok");
    assert!(found[0].usable_by_cpt_run);
    assert_eq!(found[0].allow_name.as_deref(), Some("grok"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The programs `cpt llms` looks for, how it asks them, and the variables no session
/// inherits are the built-in adapters' to say: an agent's program answers its adapter's
/// probe (Antigravity's `--help`), an adapter with no probe (the API's `cpt`) is not looked
/// for, and each agent's own variables are among those left out of a session.
#[test]
fn the_programs_looked_for_and_the_variables_left_out_are_the_adapters() {
    let dir = std::env::temp_dir().join(format!("cpt-detect-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["agy", "cpt"] {
        let program = dir.join(name);
        tree::program(&program, "#!/bin/sh\n[ \"$1\" = --help ] && echo 'usage' && exit 0\nexit 1\n");
    }
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    assert_eq!(found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["agy"], "agy answers --help; cpt is not an agent to look for");
    let _ = std::fs::remove_dir_all(&dir);

    let inherited = cpt::run::inherited_prefixes(None);
    for a in cpt::adapter::all() {
        for p in a.describe().own_env {
            assert!(inherited.contains(&p), "{p}");
        }
    }
    let was = [
        "CLAUDECODE",
        "CLAUDE_",
        "CODEX_",
        "CPT_",
        "ANTHROPIC_",
        "OPENAI_",
        "AZURE_OPENAI",
        "AWS_",
        "GEMINI_",
        "GOOGLE_API_KEY",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "VERTEX",
        "XAI_",
        "OPENROUTER_",
        "DEVIN_",
        "WINDSURF_",
        "CODEIUM_",
        "CURSOR_",
        "AGY_",
        "GROK_",
    ];
    let mut now = inherited.clone();
    now.sort();
    let mut was: Vec<String> = was.map(String::from).to_vec();
    was.sort();
    assert_eq!(now, was, "the same variables as when core listed them, and Grok Build's");
    assert!(!inherited.iter().any(|p| "PATH".starts_with(p.as_str()) || "HOME".starts_with(p.as_str())));
}

/// What `cpt llms` looks for, and the connection it suggests, is the adapters' to say: the
/// core fills in what it found (a variable's value, or a default), and a sign with no
/// connection is listed for information only.
#[test]
fn the_signs_looked_for_and_the_connections_suggested_are_the_adapters() {
    use cpt::adapter::detect::{fill, Sign};
    assert_eq!(fill("a=${A} b=${B:-<b>} c=${C}", &|k| (k == "A").then(|| "1".to_owned())), "a=1 b=<b> c=");
    let declared: Vec<Sign> = cpt::adapter::all().iter().flat_map(|a| a.detect()).collect();
    assert!(declared.iter().any(|s| matches!(s, Sign::Server { port: 11434, .. })), "a local server the Claude adapter can talk to");
    // The Vertex sign: the project from the environment, the region left for the person.
    let env = |k: &str| match k {
        "CLAUDE_CODE_USE_VERTEX" => Some("1".to_owned()),
        "ANTHROPIC_VERTEX_PROJECT_ID" => Some("proj-x".to_owned()),
        _ => None,
    };
    let found = detect::cloud(&env, &home());
    let vertex = found.iter().find(|f| f.name == "vertex").unwrap();
    let c = vertex.connection.as_deref().unwrap();
    assert!(c.contains("ANTHROPIC_VERTEX_PROJECT_ID = \"proj-x\"") && c.contains("CLOUD_ML_REGION = \"<region>\""), "{c}");
    assert!(vertex.usable_by_cpt_run && vertex.allow_name.as_deref() == Some("vertex"));
    // A key only the API agent reads: listed, not offered.
    let found = detect::cloud(&|k: &str| (k == "XAI_API_KEY").then(|| "x".to_owned()), &home());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "xai-grok");
    assert!(!found[0].usable_by_cpt_run && found[0].connection.is_none() && found[0].detail.contains("agent = \"api\""));
    // A server that lists no models: listed, not offered.
    let found = detect::local_servers(&|port: u16, _: &str| (port == 1234).then(|| Ok("{}".to_owned())));
    assert_eq!((found.len(), found[0].name.as_str(), found[0].usable_by_cpt_run), (1, "lmstudio", false));
}

/// A local server or a profiles file is not trusted to write the TOML offered for pasting:
/// a name with quotes, spaces or line breaks is left out, the plain ones are offered.
#[test]
fn a_name_that_could_write_toml_of_its_own_is_left_out_of_the_connection_offered() {
    use cpt::adapter::detect::Sign;
    let body = r#"{"data": [{"id": "qwen3:8b"}, {"id": "x\"\n[evil]\nkey = \"1"}]}"#;
    let found = detect::local_servers(&|port: u16, _: &str| (port == 1234).then(|| Ok(body.to_owned())));
    assert_eq!(found.len(), 1, "{found:?}");
    let c = found[0].connection.as_deref().unwrap();
    assert!(c.contains("qwen3:8b") && !c.contains("evil"), "{c}");
    let declared: Vec<Sign> = cpt::adapter::all().iter().flat_map(|a| a.detect()).collect();
    let (file, prefix) = declared
        .iter()
        .find_map(|s| match s {
            Sign::Profiles { file, prefix, .. } => Some((file.clone(), prefix.clone())),
            _ => None,
        })
        .expect("an adapter reads cloud profiles");
    let home = std::env::temp_dir().join(format!("cpt-detect-profiles-{}", std::process::id()));
    std::fs::create_dir_all(home.join(&file).parent().unwrap()).unwrap();
    std::fs::write(home.join(&file), format!("[{prefix}work]\n[{prefix}bad\" x]\n")).unwrap();
    let found = detect::cloud(&|_: &str| None, &home);
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(found.len(), 1, "{names:?}");
    assert!(found.iter().all(|f| f.connection.as_deref().is_none_or(|c| !c.contains("bad"))), "{found:?}");
}

/// A version probe is bounded: a program that does not end is stopped at the deadline (with
/// what it started), and one that writes without end is read only so far.
#[cfg(unix)]
#[test]
fn a_version_probe_ends_at_its_deadline_and_reads_a_bounded_output() {
    let dir = std::env::temp_dir().join(format!("cpt-detect-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let slow = dir.join("slow");
    tree::program(
        &slow,
        "#!/bin/sh
echo 'slow 1.0'
sleep 60
",
    );
    let started = std::time::Instant::now();
    assert_eq!(detect::program_line(&slow, &["--version"]), None, "no answer in time is no version");
    assert!(started.elapsed() < std::time::Duration::from_secs(15), "the probe ends at its deadline");
    let loud = dir.join("loud");
    tree::program(
        &loud,
        "#!/bin/sh
echo 'loud 2.0'
head -c 4194304 /dev/zero
",
    );
    assert_eq!(detect::program_line(&loud, &["--version"]).as_deref(), Some("loud 2.0"), "a full pipe does not hold it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A local server's model list is bounded: one over the size limit is refused with why, and
/// one with more models than the cap shows the first ones and says how many it left out.
#[test]
fn a_local_model_list_over_its_limits_is_refused_or_cut_and_says_so() {
    use cpt::adapter::detect::{MODELS_MAX, MODEL_LIST_MAX_BYTES};
    let big = " ".repeat(MODEL_LIST_MAX_BYTES + 1);
    let found = detect::local_servers(&|port: u16, _: &str| (port == 1234).then(|| Ok(big.clone())));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].connection.is_none() && found[0].detail.contains("over 4 MiB, so it was not read"), "{}", found[0].detail);
    let found = detect::local_servers(&|port: u16, _: &str| (port == 1234).then(|| Err("it did not send its model list within 5 s".to_owned())));
    assert_eq!(found[0].detail, "answers on localhost:1234, but it did not send its model list within 5 s");
    let many = format!(r#"{{"data":[{}]}}"#, (0..MODELS_MAX + 2).map(|i| format!(r#"{{"id":"m{i}"}}"#)).collect::<Vec<_>>().join(","));
    let found = detect::local_servers(&|port: u16, _: &str| (port == 1234).then(|| Ok(many.clone())));
    assert_eq!(found.iter().filter(|f| f.connection.is_some()).count(), MODELS_MAX);
    let note = found.iter().find(|f| f.connection.is_none()).expect("the cap is said");
    assert!(note.detail.contains("lists 2 more models than the 256 read"), "{}", note.detail);
}

/// A WebAssembly adapter used only by these tests: its `describe` says it has `detect`, and
/// a request whose name is `detect` receives `signs`. The host starts a fresh instance for
/// every call, so the answer is chosen from the request bytes, not from guest state.
fn detection_adapter(config: &Path, file: &str, signs: serde_json::Value) -> String {
    detection_adapter_at(config, file, signs, &[])
}

/// [`detection_adapter`] that says its program is installed at `paths`.
fn detection_adapter_at(config: &Path, file: &str, signs: serde_json::Value, paths: &[&str]) -> String {
    let describe = serde_json::json!({
        "ok": {
            "name": "demo-wasm", "display": "Demo WASM", "home_suffix": ".demo-wasm",
            "program": "demo-agent", "program_var": "CPT_DEMO_AGENT",
            "probe": ["--version"], "reserved_settings": ["hooks"],
            "refusals": { "subcommands": [], "flags": [], "ask_only": [], "project_files": [], "why": "" },
            "cwd_env": null,
            "capabilities": ["detect", "install_paths"]
        }
    })
    .to_string();
    let detect = serde_json::json!({ "ok": signs }).to_string();
    let rest = serde_json::json!({ "ok": paths }).to_string();
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let (describe_at, detect_at, rest_at) = (2048u64, 16384u64, 32768u64);
    let pack = |at: u64, text: &str| (at << 32) | text.len() as u64;
    // `{"call":"describe"}` is 19 bytes and `{"call":"detect"}` is 17.
    // Detection asks for the install paths besides: every other request receives them.
    let wat = format!(
        r#"(module
         (memory (export "memory") 1)
         (data (i32.const {describe_at}) "{}")
         (data (i32.const {detect_at}) "{}")
         (data (i32.const {rest_at}) "{}")
         (func (export "cpt_abi_version") (result i32) i32.const 1)
         (func (export "cpt_alloc") (param i32) (result i32) i32.const 1024)
         (func (export "cpt_call") (param i32 i32) (result i64)
           (if (result i64)
             (i32.eq (local.get 1) (i32.const 19))
             (then (i64.const {describe_answer}))
             (else
               (if (result i64)
                 (i32.eq (local.get 1) (i32.const 17))
                 (then (i64.const {detect_answer}))
                 (else (i64.const {rest_answer})))))))"#,
        escape(&describe),
        escape(&detect),
        escape(&rest),
        describe_at = describe_at,
        detect_at = detect_at,
        rest_at = rest_at,
        describe_answer = pack(describe_at, &describe),
        detect_answer = pack(detect_at, &detect),
        rest_answer = pack(rest_at, &rest),
    );
    let path = config.join(file);
    std::fs::write(&path, wat::parse_str(wat).unwrap()).unwrap();
    cpt::audit::sha256_hex(&std::fs::read(&path).unwrap())
}

/// A pinned WebAssembly adapter takes part in `cpt llms`: its own program probe is bounded
/// to a version/help probe, the label name is the connection's name (not the module's
/// internal adapter name), and automatic adoption compares the same pinned connection again.
#[test]
fn a_wasm_adapters_program_is_found_under_its_connection_and_adopted_only_with_the_same_pin() {
    let t = tree::Tree::new();
    let pin = detection_adapter(&t.config, "demo.wasm", serde_json::json!([]));
    tree::write(&t.config, "connections.toml", &format!("[w-demo]\nkind = \"llm\"\nadapter = \"demo.wasm\"\nadapter_sha256 = \"{pin}\"\n"));
    let dir = bin_dir("demo-wasm", "demo-agent", "demo 1.0-test");
    let inventory = cpt::adapter::inventory(Some(&t.config));
    assert!(inventory.errors.is_empty(), "{:?}", inventory.errors);
    let detection = detect::Detection::new(&inventory);
    let found = detection.agents(&home(), Some(dir.as_os_str()));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].name, "w-demo");
    assert!(found[0].usable_by_cpt_run);
    assert_eq!(found[0].allow_name.as_deref(), Some("w-demo"));
    assert!(found[0].defined_wasm.is_some());

    let connections = cpt::connect::Connections::load(&t.config).unwrap();
    let label = cpt::label::Label::parse("compartment='a'\n[llms]\nadoption='all-eligible'\n").unwrap();
    assert_eq!(detect::adoption(&label, &connections, &found).add, ["w-demo"]);
    let changed =
        cpt::connect::Connections::parse(&format!("[w-demo]\nkind = \"llm\"\nadapter = \"demo.wasm\"\nadapter_sha256 = \"{}\"\n", "0".repeat(64))).unwrap();
    assert!(detect::adoption(&label, &changed, &found).add.is_empty(), "a same-named connection with another pin is not adopted");

    let out = t.cpt("").args(["llms"]).env("PATH", &dir).env("HOME", home()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = report["items"].as_array().unwrap().iter().find(|r| r["found"]["name"] == "w-demo").expect("cpt llms uses the config's WASM adapter");
    assert_eq!(row["defined_in_connections"], true, "{row}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A WASM adapter's server sign can produce a working connection because `${adapter}` and
/// `${adapter_sha256}` are filled with the pinned module. Values from the process environment
/// are never put into its detail or connection: a module must use a key command rather than
/// have cpt print a secret it names.
#[test]
fn a_wasm_adapters_signs_make_pinned_connections_without_revealing_environment_values() {
    let t = tree::Tree::new();
    let signs = serde_json::json!([
        {
            "sign": "server", "name": "demo-local", "port": 2345, "path": "/v1/models",
            "detail": "model '${model}' on localhost:${port}",
            "connection": "[${name}]\nkind = \"llm\"\nadapter = \"${adapter}\"\nadapter_sha256 = \"${adapter_sha256}\"\nmodel = \"${model}\"\nmodels = [\"${model}\"]\nenv = { DEMO_URL = \"http://localhost:${port}\" }\n"
        },
        {
            "sign": "env", "name": "demo-cloud", "any": ["DEMO_API_KEY"],
            "detail": "key ${DEMO_API_KEY}",
            "connection": "[demo-cloud]\nkind = \"llm\"\nadapter = \"${adapter}\"\nadapter_sha256 = \"${adapter_sha256}\"\nenv = { DEMO_API_KEY = \"${DEMO_API_KEY}\" }\n"
        }
    ]);
    let pin = detection_adapter(&t.config, "demo.wasm", signs);
    tree::write(&t.config, "connections.toml", &format!("[w-demo]\nkind = \"llm\"\nadapter = \"demo.wasm\"\nadapter_sha256 = \"{pin}\"\n"));
    let inventory = cpt::adapter::inventory(Some(&t.config));
    assert!(inventory.errors.is_empty(), "{:?}", inventory.errors);
    let detection = detect::Detection::new(&inventory);

    let body = r#"{"data":[{"id":"m1"}]}"#.to_owned();
    let found = detection.local_servers(&|port, _| (port == 2345).then(|| Ok(body.clone())));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].name, "demo-local-m1");
    let connection = found[0].connection.as_deref().unwrap();
    assert!(connection.contains("adapter = \"demo.wasm\""), "{connection}");
    assert!(connection.contains(&format!("adapter_sha256 = \"{pin}\"")), "{connection}");
    let connections = cpt::connect::Connections::parse(connection).unwrap();
    let label = cpt::label::Label::parse("compartment='a'\n[llms]\nadoption='local-only'\n").unwrap();
    assert_eq!(detect::adoption(&label, &connections, &found).add, ["demo-local-m1"]);

    let found = detection.cloud(&|k| (k == "DEMO_API_KEY").then(|| "s3cret".to_owned()), &home());
    let cloud = found.iter().find(|f| f.name == "demo-cloud").expect("the env sign is evidence");
    assert!(!cloud.detail.contains("s3cret"), "{}", cloud.detail);
    assert!(!cloud.connection.as_deref().unwrap_or_default().contains("s3cret"), "{cloud:?}");
}

fn pinned(name: &str, file: &str, pin: &str) -> String {
    format!("[{name}]\nkind = \"llm\"\nadapter = \"{file}\"\nadapter_sha256 = \"{pin}\"\n")
}

fn all_eligible() -> cpt::Label {
    cpt::Label::parse("compartment='a'\n[llms]\nadoption='all-eligible'\n").unwrap()
}

fn local_only() -> cpt::Label {
    cpt::Label::parse("compartment='a'\n[llms]\nadoption='local-only'\n").unwrap()
}

/// A module built from a built-in adapter, beside it: its signs are the built-in's, found
/// once, and its connection is offered by its own name though the program is the same.
#[test]
fn a_module_of_a_built_in_adapter_neither_hides_nor_doubles_what_is_found() {
    let t = tree::Tree::new();
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-wasm.wasm")).unwrap();
    std::fs::write(t.config.join("claude.wasm"), &bytes).unwrap();
    let get = |port: u16, _: &str| (port == 11434).then(|| Ok(r#"{"models":[{"name":"m1"}]}"#.to_owned()));
    let suggested = detect::local_servers(&get)[0].connection.clone().unwrap();
    tree::write(&t.config, "connections.toml", &(suggested + &pinned("claude-w", "claude.wasm", &cpt::audit::sha256_hex(&bytes))));
    let connections = cpt::connect::Connections::load(&t.config).unwrap();
    let inventory = cpt::adapter::inventory(Some(&t.config));
    assert!(inventory.errors.is_empty(), "{:?}", inventory.errors);
    let detection = detect::Detection::new(&inventory);

    let servers = detection.local_servers(&get);
    assert_eq!(servers.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["ollama-m1"]);
    assert_eq!(detect::adoption(&local_only(), &connections, &servers).add, ["ollama-m1"]);

    let dir = bin_dir("claude-beside-wasm", "claude", "2.0.0 (Claude Code)");
    let programs = detection.agents(&home(), Some(dir.as_os_str()));
    assert_eq!(programs.iter().filter_map(|f| f.allow_name.as_deref()).collect::<Vec<_>>(), ["claude", "claude-w"]);
    assert_eq!(detect::adoption(&all_eligible(), &connections, &programs).add, ["claude", "claude-w"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `local-only` is about where the connection sends, not only that a server answers here.
#[test]
fn a_servers_connection_that_sends_elsewhere_is_not_adopted_as_local() {
    let t = tree::Tree::new();
    for (env, adopted) in [
        ("env = { A = \"http://localhost:${port}\" }", true),
        ("env = { A = \"https://api.example.com\" }", false),
        ("env = { A = \"http://localhost:${port}\", B = \"https://api.example.com\" }", false),
        ("env = { A = \"http://localhost.example.com:${port}\" }", false),
        ("", false),
    ] {
        let signs = serde_json::json!([{ "sign": "server", "name": "demo", "port": 2345, "path": "/v1/models", "detail": "d",
            "connection": format!("[${{name}}]\nkind = \"llm\"\nadapter = \"${{adapter}}\"\nadapter_sha256 = \"${{adapter_sha256}}\"\n{env}\n") }]);
        let pin = detection_adapter(&t.config, "demo.wasm", signs);
        tree::write(&t.config, "connections.toml", &pinned("w-demo", "demo.wasm", &pin));
        let inventory = cpt::adapter::inventory(Some(&t.config));
        let found = detect::Detection::new(&inventory).local_servers(&|port, _| (port == 2345).then(|| Ok(r#"{"data":[{"id":"m1"}]}"#.to_owned())));
        let connections = cpt::connect::Connections::parse(found[0].connection.as_deref().unwrap()).unwrap();
        let plan = detect::adoption(&local_only(), &connections, &found);
        assert_eq!(plan.add.len(), usize::from(adopted), "{env}: {plan:?}");
        assert!(adopted || plan.skipped == [("demo-m1".to_owned(), "not_local")], "{env}: {plan:?}");
        assert_eq!(detect::adoption(&all_eligible(), &connections, &found).add, ["demo-m1"], "{env}: the person allows it otherwise");
    }
}

/// Detection starts what it finds at an install path, so a module names its own program there.
#[cfg(unix)]
#[test]
fn a_modules_install_paths_start_only_its_own_program() {
    let t = tree::Tree::new();
    let (home, ran) = (t.base.join("home"), t.base.join("ran"));
    for name in ["demo-agent", "deploy"] {
        tree::program(&home.join("bin").join(name), &format!("#!/bin/sh\necho {name} >> '{}'\necho demo 1.0\n", ran.display()));
    }
    let many = vec!["~/bin/demo-agent"; 17];
    for (paths, ok) in [(&["~/bin/demo-agent"][..], true), (&["~/bin/demo-agent", "~/bin/deploy"][..], false), (&many[..], false)] {
        let _ = std::fs::remove_file(&ran);
        let pin = detection_adapter_at(&t.config, "demo.wasm", serde_json::json!([]), paths);
        tree::write(&t.config, "connections.toml", &pinned("w-demo", "demo.wasm", &pin));
        let inventory = cpt::adapter::inventory(Some(&t.config));
        let found = detect::Detection::new(&inventory).agents(&home, Some(t.base.join("none").as_os_str()));
        assert_eq!(found.len(), usize::from(ok), "{paths:?}: {found:?}");
        assert_eq!(std::fs::read_to_string(&ran).unwrap_or_default(), if ok { "demo-agent\n" } else { "" }, "{paths:?}");
        let notes = cpt::ext::check(&t.config).unwrap().0;
        assert_eq!(notes.iter().any(|n| n.contains("install_paths")), !ok, "{paths:?}: {notes:?}");
    }
}

/// Pasting a connection cpt suggested does not take the module's own connection away; two
/// connections of the person's own do leave open which one is meant, and it says so.
#[test]
fn a_suggested_connection_does_not_make_the_modules_own_one_ambiguous() {
    let t = tree::Tree::new();
    let signs = serde_json::json!([{ "sign": "server", "name": "demo-local", "port": 2345, "path": "/v1/models", "detail": "d",
        "connection": "[${name}]\nkind = \"llm\"\nadapter = \"${adapter}\"\nadapter_sha256 = \"${adapter_sha256}\"\n" }]);
    let pin = detection_adapter(&t.config, "demo.wasm", signs);
    let dir = bin_dir("demo-suggested", "demo-agent", "demo 1.0");
    let plan = |names: &[&str]| {
        tree::write(&t.config, "connections.toml", &names.iter().map(|n| pinned(n, "demo.wasm", &pin)).collect::<String>());
        let inventory = cpt::adapter::inventory(Some(&t.config));
        let found = detect::Detection::new(&inventory).agents(&home(), Some(dir.as_os_str()));
        let plan = detect::adoption(&all_eligible(), &cpt::connect::Connections::load(&t.config).unwrap(), &found);
        (plan.add, found[0].detail.clone())
    };
    assert_eq!(plan(&["w-demo"]).0, ["w-demo"]);
    assert_eq!(plan(&["w-demo", "demo-local-m1"]).0, ["w-demo"]);
    let (add, detail) = plan(&["w-demo", "w-other"]);
    assert!(add.is_empty() && detail.contains("used by the connections w-demo, w-other"), "{add:?} {detail}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A WASM adapter's detection declarations are validated before use: a sign that would make
/// cpt probe a privileged localhost port is not acted on at all.
#[test]
fn unsafe_wasm_detection_signs_are_not_acted_on() {
    let t = tree::Tree::new();
    let signs = serde_json::json!([{
        "sign": "server", "name": "demo-local", "port": 80, "path": "/v1/models",
        "detail": "must not be contacted",
        "connection": "[${name}]\nkind = \"llm\"\nadapter = \"${adapter}\"\nadapter_sha256 = \"${adapter_sha256}\"\nmodel = \"${model}\"\n"
    }]);
    let pin = detection_adapter(&t.config, "demo.wasm", signs);
    tree::write(&t.config, "connections.toml", &format!("[w-demo]\nkind = \"llm\"\nadapter = \"demo.wasm\"\nadapter_sha256 = \"{pin}\"\n"));
    let inventory = cpt::adapter::inventory(Some(&t.config));
    assert!(inventory.errors.is_empty(), "{:?}", inventory.errors);
    let detection = detect::Detection::new(&inventory);
    let asked = std::cell::Cell::new(false);
    let found = detection.local_servers(&|port, _| {
        if port == 80 {
            asked.set(true);
        }
        (port == 80).then(|| Ok(r#"{"data":[{"id":"m1"}]}"#.to_owned()))
    });
    assert!(found.is_empty(), "{found:?}");
    assert!(!asked.get(), "the invalid sign never reaches the network probe");
}

#[test]
fn adoption_requires_an_exact_unambiguous_definition_and_policy() {
    use cpt::{
        connect::Connections,
        label::{widens, Label},
    };
    let manual = "compartment='a'\n";
    let local = "compartment='a'\n[llms]\nadoption='local-only'\n";
    let all = local.replace("local-only", "all-eligible");
    assert!(widens(manual, local).is_some());
    assert!(widens(local, &all).is_some());
    assert!(widens(&all, local).is_none());
    assert!(widens(&format!("{local}names=[]"), local).is_some());
    assert!(Label::parse(&format!("{local}selection='typo'")).is_err());
    let found = detect::local_servers(&|port, _| (port == 1234).then(|| Ok(r#"{"data":[{"id":"a"},{"id":"b"}]}"#.into())));
    let text = found.iter().map(|f| f.connection.as_deref().unwrap()).collect::<Vec<_>>().join("\n");
    let c = Connections::parse(&text).unwrap();
    let label = Label::parse(local).unwrap();
    let plan = detect::adoption(&label, &c, &found);
    assert_eq!(plan.add.len(), 2, "{plan:?}");
    assert!(detect::adoption(&Label::parse(manual).unwrap(), &c, &found).add.is_empty());
    assert!(detect::adoption(&label, &Connections::default(), &found).add.is_empty());
    let mut changed = c.clone();
    changed.defs.insert(plan.add[0].clone(), c.defs[&plan.add[1]].clone());
    changed.personal.insert(plan.add[1].clone());
    assert!(detect::adoption(&label, &changed, &found).add.is_empty());
    let mut duplicate = found.clone();
    duplicate.push(found[0].clone());
    assert_eq!(detect::adoption(&label, &c, &duplicate).add, plan.add[1..]);
    let mut cloud = found;
    cloud[0].kind = detect::Kind::Cloud;
    assert_eq!(detect::adoption(&label, &c, &cloud).add, plan.add[1..]);
}
