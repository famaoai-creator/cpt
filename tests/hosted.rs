//! Connectors an agent's own sign-in reaches are its adapter's to describe: the core knows no
//! vendor, and asks the adapter how, step by step.
use cpt::adapter::builtin::{chatgpt, claude_ai};
use cpt::adapter::{self, Adapter};
use cpt::hosted::{Answer, Op, Step};
use serde_json::{json, Value};
use std::fs;

#[test]
fn a_hosted_connector_is_reached_only_through_an_adapter_that_says_how() {
    let kinds: Vec<String> = cpt::hosted::all().into_iter().map(|(_, h)| h.kind).collect();
    assert_eq!(kinds, ["claude-ai", "chatgpt"]);
    let (a, _) = cpt::hosted::of_allow("claude-ai:Gmail").unwrap();
    assert_eq!(a.describe().name, "claude");
    let (a, h) = cpt::hosted::of_allow("chatgpt").unwrap();
    assert_eq!((a.describe().name.as_str(), h.provider.as_str()), ("codex", "OpenAI"));
    for not in ["web", "claude-aix:Gmail", "github", "claude"] {
        assert!(cpt::hosted::of_allow(not).is_none(), "{not}");
    }
    // An adapter without hosted connectors refuses every step.
    let devin = adapter::by_name("devin").unwrap();
    assert!(devin.hosted().is_none() && devin.hosted_step(&Op::List, &[], "/tmp").is_err());
}

#[test]
fn a_chatgpt_tool_is_found_by_its_listed_name_and_called_once_in_a_thread() {
    let codex = adapter::by_name("codex").unwrap();
    let installed = json!({ "apps": [{ "id": "a1", "callable": true }, { "id": "connector_openai_x", "callable": true }] });
    let read = json!({ "apps": [{ "id": "a1", "name": "Google Drive" }, { "id": "connector_openai_x", "name": "Settings" }] });
    let tools = json!({ "apps": [{ "toolSummaries": [
        { "name": "search", "isReadOnly": true }, { "name": "delete_file", "isReadOnly": false } ] }] });
    let find = |tool: &str| Op::Find { connector: "google-drive".into(), tool: tool.into() };
    // The steps: what is installed, their names, then the app's tools.
    let Step::Request { method, .. } = codex.hosted_step(&find("x"), &[], "/r").unwrap() else { panic!() };
    assert_eq!(method, "app/installed");
    let so_far = [installed.clone(), read.clone(), tools.clone()];
    let Step::Done { answer: Answer::Found { connector, tool } } = codex.hosted_step(&find("mcp__codex_apps__google_drive__search"), &so_far, "/r").unwrap()
    else {
        panic!("found")
    };
    assert_eq!(
        (connector.allow.as_str(), tool.name.as_str(), tool.shown.as_str(), tool.read_only),
        ("chatgpt:google_drive", "search", "google_drive.search", true)
    );
    let Step::Done { answer: Answer::Found { tool, .. } } = codex.hosted_step(&find("delete_file"), &so_far, "/r").unwrap() else { panic!() };
    assert!(!tool.read_only, "OpenAI does not mark it read-only: the caller refuses it");
    assert!(codex.hosted_step(&find("nope"), &so_far, "/r").unwrap_err().contains("not a tool of Google Drive"));
    // OpenAI's own apps are marked as such.
    let Step::Done { answer: Answer::Connectors { connectors } } = codex.hosted_step(&Op::List, &so_far[..2], "/r").unwrap() else { panic!() };
    assert_eq!(connectors.iter().map(|c| c.vendor_own).collect::<Vec<_>>(), [false, true]);

    // A call: an ephemeral thread in the run's empty folder, then the one tool call.
    let call = Op::Call { connector, tool: "search".into(), args: json!({ "q": "x" }) };
    let Step::Request { method, params } = codex.hosted_step(&call, &[], "/run").unwrap() else { panic!() };
    assert_eq!((method.as_str(), &params["cwd"], &params["ephemeral"]), ("thread/start", &json!("/run"), &json!(true)));
    let thread = json!({ "thread": { "id": "th" } });
    let Step::Request { method, params } = codex.hosted_step(&call, std::slice::from_ref(&thread), "/run").unwrap() else { panic!() };
    assert_eq!((method.as_str(), params["tool"].as_str()), ("mcpServer/tool/call", Some("google_drive.search")));
    let answer = json!({ "content": [{ "type": "text", "text": "done" }], "structuredContent": { "n": 1 } });
    let Step::Done { answer: Answer::Called { called } } = codex.hosted_step(&call, &[thread.clone(), answer.clone()], "/run").unwrap() else { panic!() };
    assert!(!called.is_error && called.text().contains("done") && called.text().contains("\"n\": 1"));
    // An adapter cannot keep cpt asking.
    assert!(codex.hosted_step(&call, &[thread, answer.clone(), answer], "/run").is_err());
}

#[test]
fn the_allow_name_asked_for_is_the_adapters_and_crosses_the_wasm_wire() {
    let claude = adapter::by_name("claude").unwrap();
    let codex = adapter::by_name("codex").unwrap();
    assert_eq!(claude.hosted_allow("Gmail").as_deref(), Some("claude-ai:Gmail"));
    assert_eq!(codex.hosted_allow("chatgpt:Google Drive").as_deref(), Some("chatgpt:google_drive"));
    let ask = |a: &dyn Adapter, req: Value| adapter::wire::answer(&adapter::wire::serve(a, req.to_string().as_bytes()));
    assert_eq!(ask(codex, json!({ "call": "hosted_allow", "wanted": "Google Drive" })).unwrap(), json!("chatgpt:google_drive"));
    assert_eq!(ask(claude, json!({ "call": "hosted" })).unwrap()["kind"], "claude-ai");
    assert!(ask(claude, json!({ "call": "install_paths" })).unwrap().to_string().contains("~/.local/bin/claude"));
}

#[test]
fn a_claude_sign_in_with_its_own_mcp_servers_is_refused_and_a_clean_one_is_not() {
    let claude = adapter::by_name("claude").unwrap();
    let h = claude.hosted().unwrap();
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(".claude.json"), r#"{"mcpServers":{}, "projects": {"/p": {"mcpServers": {}}}}"#).unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).is_ok());
    fs::write(home.path().join(".claude.json"), r#"{"projects": {"/p": {"mcpServers": {"x": {"command": "x"}}}}}"#).unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).unwrap_err().contains("claude mcp remove"));
    fs::write(home.path().join(".claude.json"), "{}").unwrap();
    fs::write(home.path().join("settings.json"), r#"{"enabledPlugins": {"p@m": true}}"#).unwrap();
    assert!(cpt::run::own_mcp_servers(claude, home.path()).unwrap_err().contains("plugins"), "the launch asks the same adapter");
    // The listing step is `claude mcp list`, no model.
    let Step::Run { argv } = claude.hosted_step(&Op::List, &[], "/r").unwrap() else { panic!() };
    assert_eq!(argv, ["mcp", "list"]);
    assert!(claude_ai::reads("search_threads") && !claude_ai::reads("send_message"));
    assert_eq!(chatgpt::slug("Google  Drive!"), "google_drive");
}

#[test]
fn where_an_agent_installs_itself_is_its_adapters_to_say() {
    let d = adapter::by_name("claude").unwrap();
    let home = tempfile::tempdir().unwrap();
    assert!(adapter::program_path_on(d, Some(std::ffi::OsStr::new("")), Some(home.path())).is_none());
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("claude"), "").unwrap();
    // Only a file the OS may run (on Unix, with an execute bit) is the program.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(adapter::program_path_on(d, Some(std::ffi::OsStr::new("")), Some(home.path())).is_none());
        fs::set_permissions(bin.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(adapter::program_path_on(d, Some(std::ffi::OsStr::new("")), Some(home.path())), Some(bin.join("claude")));
    // An agent whose adapter names no place is looked for on PATH only.
    assert!(adapter::by_name("codex").unwrap().install_paths().is_empty());
}

#[test]
fn an_mcp_server_given_by_url_takes_its_programs_own_default_transport() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".gemini")).unwrap();
    fs::write(
        home.path().join(".gemini/settings.json"),
        r#"{"mcpServers": {"g": {"url": "https://g.example/sse"}, "h": {"httpUrl": "https://h.example/mcp"}}}"#,
    )
    .unwrap();
    fs::write(home.path().join(".claude.json"), r#"{"mcpServers": {"c": {"url": "https://c.example/mcp"}}}"#).unwrap();
    let found = cpt::mcp_find::local(home.path(), None);
    let transport = |n: &str| found.iter().find(|f| f.name == n).map(|f| (f.source.clone(), f.transport.clone())).unwrap();
    assert_eq!(transport("g"), ("gemini".to_owned(), "sse".to_owned()));
    assert_eq!(transport("h"), ("gemini".to_owned(), "http".to_owned()));
    assert_eq!(transport("c"), ("claude-code".to_owned(), "http".to_owned()));
}

#[test]
fn a_labels_hosted_names_come_from_the_adapters_and_nothing_else_is_one() {
    use cpt::connect::{near_miss, Connections, Kind};
    let c = Connections::default();
    assert_eq!(c.kind("claude-ai:Monday.com"), Some(Kind::Hosted("claude-ai".into())));
    assert_eq!(c.kind("chatgpt"), Some(Kind::Hosted("chatgpt".into())));
    assert_eq!(c.kind("chatgpt:"), None, "a connector needs a name");
    assert_eq!(c.kind("devin:gmail"), None, "devin's sign-in reaches no connectors");
    assert!(cpt::label::covers("chatgpt", "chatgpt:gmail") && !cpt::label::covers("chatgpt", "claude-ai:gmail"));
    assert!(cpt::label::narrows_to("claude-ai:Gmail", "claude-ai") && !cpt::label::narrows_to("chatgpt:gmail", "claude-ai"));
    // A sign-in's kind cannot be taken by a connection of the operator's.
    assert!(Connections::parse("[chatgpt]\nkind = \"connector\"\ncommand = \"x\"\n").is_err());
    // The vendor's name: its connectors with a name after it, its LLM alone.
    assert_eq!(near_miss("openai:gmail").as_deref(), Some("chatgpt:gmail"));
    assert_eq!(near_miss("anthropic").as_deref(), Some("claude"));
    assert_eq!(near_miss("devin:gmail"), None);
}

/// Codex's app-server merges `-c mcp_servers={}` into its config's servers, so a config that
/// defines servers of its own stops a ChatGPT use (as does one cpt cannot read); cpt's own
/// server, one turned off, and none at all let it go on.
#[test]
fn a_codex_config_with_its_own_mcp_servers_stops_a_chatgpt_use_and_a_clean_one_does_not() {
    let codex = adapter::by_name("codex").unwrap();
    let h = codex.hosted().unwrap();
    assert_eq!(h.guard, ["config.toml"]);
    let home = tempfile::tempdir().unwrap();
    assert!(cpt::hosted::guard(codex, &h, home.path()).is_ok(), "no config at all");
    let cfg = home.path().join("config.toml");
    let ok = [
        "model = \"m\"\n",
        "[mcp_servers.cpt]\ncommand = \"/bin/cpt\"\nargs = [\"mcp\"]\n",
        "[mcp_servers.x]\ncommand = \"x\"\nenabled = false\n",
        "mcp_servers = {}\n",
    ];
    for text in ok {
        fs::write(&cfg, text).unwrap();
        assert!(cpt::hosted::guard(codex, &h, home.path()).is_ok(), "{text}");
    }
    let refused = [
        ("[mcp_servers.cpt]\ncommand = \"/bin/cpt\"\n[mcp_servers.gmail]\nurl = \"https://g.example/mcp\"\n", "gmail"),
        ("[profiles.p.mcp_servers.x]\ncommand = \"x\"\n", "(x)"),
        ("mcp_servers = 1\n", "mcp_servers"),
        ("[mcp_servers\n", "config.toml"),
    ];
    for (text, says) in refused {
        fs::write(&cfg, text).unwrap();
        let err = cpt::hosted::guard(codex, &h, home.path()).unwrap_err();
        assert!(err.contains(says), "{text}: {err}");
    }
}

/// A guard file cpt cannot read as text, or whose settings cannot be parsed, is not taken as
/// safe; a missing one has nothing to check.
#[test]
fn a_guard_file_that_cannot_be_read_or_parsed_stops_the_use() {
    use std::os::unix::fs::PermissionsExt;
    let claude = adapter::by_name("claude").unwrap();
    let h = claude.hosted().unwrap();
    let home = tempfile::tempdir().unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).is_ok(), "neither file is there");
    let settings = home.path().join("settings.json");
    fs::write(&settings, r#"{"enabledPlugins": {"p@m": false}}"#).unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).is_ok());
    fs::write(&settings, "{ not json").unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).unwrap_err().contains("settings.json"), "unparseable settings");
    fs::write(&settings, [0xffu8, 0xfe, b'{', b'}']).unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).unwrap_err().contains("UTF-8"));
    fs::write(&settings, "{}").unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway; everyone else is refused.
    if fs::read(&settings).is_err() {
        assert!(cpt::hosted::guard(claude, &h, home.path()).unwrap_err().contains("settings.json"), "unreadable settings");
    }
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(cpt::hosted::guard(claude, &h, home.path()).is_ok());
}

/// A claude.ai call runs only a tool of the connector it names, whatever asked for it: a
/// tool of another connector is refused before the run is planned.
#[test]
fn a_claude_ai_call_runs_only_a_tool_of_its_own_connector() {
    let claude = adapter::by_name("claude").unwrap();
    let gmail = cpt::hosted::Connector { id: "Gmail".into(), name: "Gmail".into(), allow: "claude-ai:Gmail".into(), connected: true, vendor_own: false };
    let call = |tool: &str| claude.hosted_step(&Op::Call { connector: gmail.clone(), tool: tool.into(), args: json!({}) }, &[], "/r");
    let Step::Run { argv } = call("mcp__claude_ai_Gmail__search_threads").unwrap() else { panic!() };
    assert!(argv.iter().any(|a| a == "mcp__claude_ai_Gmail__search_threads"));
    let Step::Run { argv } = call("search_threads").unwrap() else { panic!() };
    assert!(argv.iter().any(|a| a == "mcp__claude_ai_Gmail__search_threads"), "a short name is the connector's tool");
    assert!(call("mcp__claude_ai_Drive__delete_file").unwrap_err().contains("not a tool of"));
    assert!(call("mcp__claude_ai_Gmail__x y").is_err());
    // The answer is read for the same tool.
    let done = json!({ "stdout": "", "stderr": "", "code": 0 });
    assert!(claude
        .hosted_step(&Op::Call { connector: gmail, tool: "mcp__other__t".into(), args: json!({}) }, &[done], "/r")
        .unwrap_err()
        .contains("not a tool of"));
}

#[derive(Debug)]
struct Installs(Vec<String>);

impl Adapter for Installs {
    fn describe(&self) -> adapter::Describe {
        adapter::Describe { name: "installs".into(), program: "nowhere-xyz".into(), ..Default::default() }
    }
    fn launch(&self, _: &adapter::Rules) -> Result<adapter::Launch, String> {
        Err("no".into())
    }
    fn classify(&self, _: &str, _: &Value, _: &std::path::Path) -> Result<adapter::Reach, String> {
        Ok(adapter::Reach::Unknown)
    }
    fn render(&self, _: Option<&str>) -> adapter::HookOut {
        adapter::HookOut::default()
    }
    fn install_paths(&self) -> Vec<String> {
        self.0.clone()
    }
}

/// An install place that is not absolute (nor `~/`) would be found from whatever folder cpt
/// runs in: it is left out; absolute and `~/` places are kept.
#[test]
fn an_install_place_that_is_not_absolute_is_ignored() {
    let home = tempfile::tempdir().unwrap();
    let a = Installs(["~/.local/bin/x", "/opt/x/bin/x", "bin/x", "./x", "x", "/opt/../tmp/x", "~/../x"].map(String::from).to_vec());
    assert_eq!(adapter::install_paths(&a, Some(home.path())), [home.path().join(".local/bin/x"), std::path::PathBuf::from("/opt/x/bin/x")]);
    // Without a home, `~/` places are left out too.
    assert_eq!(adapter::install_paths(&a, None), [std::path::PathBuf::from("/opt/x/bin/x")]);
}
