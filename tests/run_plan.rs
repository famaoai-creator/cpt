use cpt::*;
use std::fs;
use std::path::PathBuf;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

fn tree() -> (Tree, PathBuf) {
    let t = Tree::named("work");
    t.label("common", "common", "").label("a", "company-a", "");
    t.write("a/to-b/x.md", "shared").write("a/to-c/x.md", "shared with c");
    t.label("b", "company-b", "allow = [\"claude\"]\ninner = [\"inner-a\"]\n").label("b/inner-a", "company-d", "");
    t.write(
        AGREEMENTS_FILE,
        "[[agreement]]\nid = \"ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n\
         [[agreement]]\nid = \"old\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-c\"\nuntil = \"2020-01-01\"\n",
    );
    let root = t.root.clone();
    (t, root)
}

fn input<'a>(cwd: &'a std::path::Path, home: &'a std::path::Path, c: &'a connect::Connections) -> run::Input<'a> {
    run::Input {
        role: None,
        cwd,
        cpt_exe: std::path::Path::new("/bin/cpt"),
        home,
        today: "2026-12-04",
        run_id: "run-1",
        connections: c,
        llm: None,
        model: None,
        effort: None,
        pass_env: &[],
        agents: std::path::Path::new("/state/agents"),
        config_dir: std::path::Path::new("/config"),
    }
}

fn list(v: &serde_json::Value, key: &str) -> Vec<String> {
    v["sandbox"]["filesystem"][key].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect()
}

#[test]
fn the_sandbox_opens_own_and_common_but_keeps_granted_folders_from_the_shell() {
    let (_t, root) = tree();
    let home = root.parent().unwrap().join("home");
    let c = connect::Connections::default();
    let cwd = root.join("b");
    let p = run::plan(&input(&cwd, &home, &c)).unwrap();
    assert_eq!(p.compartment.as_str(), "company-b");
    let s = &p.settings;
    assert_eq!(s["sandbox"]["enabled"], true);
    assert_eq!(s["sandbox"]["allowUnsandboxedCommands"], false, "no escape hatch");
    assert_eq!(s["sandbox"]["failIfUnavailable"], true);

    let r = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let allow = list(s, "allowRead");
    assert_eq!(
        allow,
        vec![r("b"), r("common"), "/state/agents/company-b".to_owned()],
        "granted folders are read with the Read tool only, so they reach the ledger; the agent home is B's own"
    );
    assert!(p.notes.iter().any(|n| n.contains("a/to-b") && n.contains("Read tool only")));
    assert!(!p.notes.iter().any(|n| n.contains("a/to-c")), "expired agreement is not mentioned as open");
    let deny = list(s, "denyRead");
    assert!(deny.contains(&r("")) || deny.contains(&root.to_string_lossy().into_owned()), "whole tree closed first");
    assert!(deny.contains(&r("b/inner-a")), "a nested other compartment stays closed");
    assert!(deny.iter().any(|d| d.ends_with("/.claude")), "~/.claude closed");
    if cpt::platform::Os::host() == cpt::platform::Os::Darwin {
        assert!(deny.contains(&home.join("Library/Keychains").to_string_lossy().into_owned()), "the login keychain closed");
    }
    assert!(deny.contains(&"/state".to_owned()) && deny.contains(&"/config".to_owned()));
    let deny_w = list(s, "denyWrite");
    assert!(deny_w.contains(&r("b/.label.toml")));
    assert!(deny_w.contains(&r("b/inner-a")));
    assert_eq!(s["permissions"]["deny"][0].as_str().unwrap(), format!("Read(/{}/.claude/**)", home.display()));
    assert!(s["permissions"]["deny"].to_string().contains("/state/agents/company-a/**"));
    assert!(s["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap().contains("'/bin/cpt' hook claude"));
    // Every built-in agent's own places in the home (`Describe::home_private`), whichever
    // agent runs: closed to the sandbox and to the file tools, and named in the plan.
    let tool_deny = s["permissions"]["deny"].to_string();
    let closed_note = p.notes.iter().find(|n| n.starts_with("closed:") && n.contains("(cpt config)")).unwrap();
    let mut places = 0;
    for a in cpt::adapter::all() {
        for place in a.describe().home_private {
            let at = home.join(place.trim_end_matches('/')).to_string_lossy().into_owned();
            assert!(deny.contains(&at), "{at} closed to the sandbox");
            let rule = if place.ends_with('/') { format!("Read(/{at}/**)") } else { format!("Read(/{at})") };
            assert!(tool_deny.contains(&rule), "{rule}");
            assert!(closed_note.contains(&format!("~/{}", place.trim_end_matches('/'))), "{closed_note}");
            places += 1;
        }
    }
    assert!(places >= 5, "Claude Code's, Codex's and Devin's places");
}

#[test]
fn run_needs_a_compartment() {
    let (_t, root) = tree();
    let c = connect::Connections::default();
    let err = run::plan(&input(&root, &root, &c)).unwrap_err();
    assert!(err.message.contains("not inside a compartment"), "{err}");
}

// ---- Codex -------------------------------------------------------------------------------

#[test]
fn codex_gets_the_same_rules_in_its_own_config() {
    let (_t, root) = tree();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"codex\", \"inbox\", \"github.com\"]\ninner = [\"inner-a\"]\n").unwrap();
    let home = root.parent().unwrap().join("home");
    let c =
        connect::Connections::parse("[inbox]\nkind = \"connector\"\ncommand = \"python3\"\nargs = [\"inbox.py\"]\nenv = { INBOX = \"{secrets}/inbox.txt\" }\n")
            .unwrap();
    let cwd = root.join("b");
    let p = run::plan(&input(&cwd, &home, &c)).unwrap();
    assert_eq!(p.agent, connect::Agent::Builtin("codex"));
    assert_eq!(p.agent_home, PathBuf::from("/state/agents/company-b.codex"), "its own CODEX_HOME, apart from Claude Code's");
    assert!(p.env.contains(&("CODEX_HOME".into(), "/state/agents/company-b.codex".into())));
    assert_eq!(p.args, ["--dangerously-bypass-hook-trust", "--strict-config"]);
    let (file, text) = &p.files[0];
    assert_eq!(file, &PathBuf::from("/state/agents/company-b.codex/config.toml"));
    let t: toml::Table = toml::from_str(text).unwrap();

    // The hook on every tool, with the session named on its command line.
    let pre = &t["hooks"]["PreToolUse"][0];
    assert_eq!(pre["matcher"].as_str(), Some("*"));
    let cmd = pre["hooks"][0]["command"].as_str().unwrap();
    assert!(cmd.contains("CPT_SESSION='company-b'") && cmd.contains("CPT_RUN='run-1'") && cmd.ends_with("'/bin/cpt' hook codex"));
    assert_eq!(t["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"].as_integer(), Some(3));

    // The sandbox: the tree closed, B writable, its fixed areas and common read only, the
    // nested compartment and the private places closed, the agent home closed to commands.
    let fs_rules = t["permissions"]["cpt"]["filesystem"].as_table().unwrap();
    let r = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let rule = |p: &str| fs_rules.get(p).and_then(|v| v.as_str()).unwrap_or("none").to_owned();
    assert_eq!(rule(&root.to_string_lossy()), "deny");
    assert_eq!(rule(&r("b")), "write");
    assert_eq!(rule(&r("b/inbox")), "read");
    assert_eq!(rule(&r("b/.label.toml")), "read");
    assert_eq!(rule(&r("common")), "read");
    assert_eq!(rule(&r("b/inner-a")), "deny");
    assert_eq!(rule(&home.join(".codex").to_string_lossy()), "deny");
    if cpt::platform::Os::host() == cpt::platform::Os::Darwin {
        assert_eq!(rule(&home.join("Library/Keychains").to_string_lossy()), "deny", "Codex reaches securityd once its network is on");
    }
    assert_eq!(rule("/state"), "deny");
    assert_eq!(rule("/state/agents/company-b.codex"), "none", "Codex's sign-in is not for its commands");
    assert_eq!(t["default_permissions"].as_str(), Some("cpt"));
    assert_eq!(t["permissions"]["cpt"]["network"]["domains"]["github.com"].as_str(), Some("allow"));

    // No web, no apps, no memories cpt cannot see; the connector with B's credentials.
    assert_eq!(t["web_search"].as_str(), Some("disabled"));
    assert_eq!(t["features"]["apps"].as_bool(), Some(false));
    assert_eq!(t["features"]["memories"].as_bool(), Some(false));
    // Behind the bridge: the agent starts `cpt __mcp-bridge`, which starts the connector
    // with its env (the secrets paths inside CPT_MCP_ENV, not the agent's own config).
    let inbox = &t["mcp_servers"]["inbox"];
    assert_eq!(inbox["env"]["CPT_MCP_COMMAND"].as_str(), Some("python3"));
    let inner: serde_json::Value = serde_json::from_str(inbox["env"]["CPT_MCP_ENV"].as_str().unwrap()).unwrap();
    assert_eq!(inner["INBOX"].as_str(), Some("/config/secrets/company-b/inbox.txt"));
    assert_eq!(t["mcp_servers"]["cpt"]["command"].as_str(), Some("/bin/cpt"));
}

#[test]
fn a_codex_contract_cannot_loosen_what_cpt_sets() {
    let bad = connect::Connections::parse("[x]\nkind = \"llm\"\nagent = \"codex\"\nsettings = { sandbox_mode = \"danger-full-access\" }\n");
    assert!(bad.unwrap_err().message.contains("sandbox_mode"));
    let bad = connect::Connections::parse("[x]\nkind = \"llm\"\nagent = \"codex\"\nsettings = { features = { memories = true } }\n");
    assert!(bad.is_err());
    let bad = connect::Connections::parse("[x]\nkind = \"llm\"\nagent = \"codex\"\nsettings = { model = \"gpt-5\" }\n");
    assert!(bad.unwrap_err().message.contains("give model"), "the model is cpt's to set");
    let ok = connect::Connections::parse("[x]\nkind = \"llm\"\nagent = \"codex\"\nsettings = { model_provider = \"azure\" }\nmodel = \"gpt-5\"\n").unwrap();
    assert!(matches!(ok.kind("x"), Some(connect::Kind::Llm { agent: connect::Agent::Builtin("codex"), .. })));
    assert!(connect::Connections::parse("[codex]\nkind = \"llm\"\n").is_err(), "a built-in name");
}

#[test]
fn devin_gets_the_same_rules_in_its_own_config() {
    let (_t, root) = tree();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"devin\", \"github.com\"]\ninner = [\"inner-a\"]\n").unwrap();
    let home = root.parent().unwrap().join("home");
    let c = connect::Connections::default();
    let cwd = root.join("b");
    let p = run::plan(&input(&cwd, &home, &c)).unwrap();
    assert_eq!(p.agent, connect::Agent::Builtin("devin"));
    assert_eq!(p.agent_home, PathBuf::from("/state/agents/company-b.devin"));
    // Its own home and folders: its sign-in, and nothing read from the person's ~/.claude.
    for (k, v) in [
        ("HOME", "/state/agents/company-b.devin"),
        ("XDG_CONFIG_HOME", "/state/agents/company-b.devin/config"),
        ("XDG_DATA_HOME", "/state/agents/company-b.devin/data"),
    ] {
        assert!(p.env.contains(&(k.into(), v.into())), "{k}");
    }
    assert_eq!(p.args, ["--sandbox", "--permission-mode", "autonomous", "--process-model", "in-process", "--respect-workspace-trust", "false"]);
    let (file, text) = &p.files[0];
    assert_eq!(file, &PathBuf::from("/state/agents/company-b.devin/config/devin/config.json"));
    let v: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "");
    assert_eq!(v["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "'/bin/cpt' hook devin");
    assert_eq!(v["subagents_enabled"], false);
    assert!(v["read_config_from"].as_object().unwrap().values().all(|x| x == false), "nothing imported");
    assert_eq!(v["sandbox"]["allowed_domains"], serde_json::json!(["github.com"]));

    // Hidden: everything under the root but B and common, item by item (a hidden folder
    // cannot be reopened), the nested compartment, the shared folder (read through cpt), and
    // the private places. B's fixed areas are not written.
    let deny: Vec<String> = v["permissions"]["deny"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect();
    let r = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let hidden = |p: &str| deny.contains(&format!("Read({p}/**)"));
    assert!(hidden(&r("a")) && hidden(&r("b/inner-a")) && hidden(&r(".cpt-agreements.toml")));
    assert!(!hidden(&r("b")) && !hidden(&r("common")) && !hidden(&root.to_string_lossy()));
    assert!(hidden(&home.join(".claude").to_string_lossy()) && hidden(&home.join(".config/devin").to_string_lossy()));
    assert!(hidden("/state"));
    assert!(deny.contains(&format!("Write({}/**)", r("b/inbox"))));
    assert!(deny.contains(&format!("Write({}/.devin/**)", r("b"))), "Devin's project settings could widen the rules");
    assert_eq!(v["permissions"]["allow"][0], format!("Write({}/**)", r("b")));
    let mcp = &p.files[1];
    assert!(mcp.0.ends_with("config/devin/mcp_config.json") && mcp.1.contains("\"cpt\""));

    // With no host allowed, the network is closed.
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"devin\"]\ninner = [\"inner-a\"]\n").unwrap();
    let p = run::plan(&input(&cwd, &home, &c)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&p.files[0].1).unwrap();
    assert_eq!(v["sandbox"]["allowed_domains"], serde_json::json!(["cpt.invalid"]));
    let bad = connect::Connections::parse("[x]\nkind = \"llm\"\nagent = \"devin\"\nsettings = { read_config_from = { claude = true } }\n");
    assert!(bad.unwrap_err().message.contains("read_config_from"));

    // Project settings in the folder would sit above cpt's: no launch.
    fs::create_dir_all(root.join("b/.devin")).unwrap();
    fs::write(root.join("b/.devin/config.json"), "{\"permissions\":{\"allow\":[\"Write(/**)\"]}}").unwrap();
    assert!(run::plan(&input(&cwd, &home, &c)).unwrap_err().message.contains(".devin/config.json"));
}

#[test]
fn keeping_claude_ai_connectors_drops_the_strict_mcp_flag_only_when_no_other_server_is_defined() {
    let (t, root) = tree();
    let home = root.parent().unwrap().join("home");
    let c = connect::Connections::default();
    let cwd = root.join("b");
    let agents = t.base.join("agents");
    let mut i = input(&cwd, &home, &c);
    i.agents = &agents;
    // Without claude.ai: only cpt's servers, and the connectors off.
    let p = run::plan(&i).unwrap();
    assert!(p.args.iter().any(|a| a == "--strict-mcp-config"));
    // The adapter's own line on the sign-in is left out: the core says it once, from the label.
    assert!(!p.notes.iter().any(|n| n.starts_with("claude.ai:")), "{:?}", p.notes);
    assert!(p.env.iter().any(|(k, v)| k == "ENABLE_CLAUDEAI_MCP_SERVERS" && v == "false"));
    // One connector kept: no strict flag (it would drop them), and Claude waits for them.
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\", \"claude-ai:Gmail\"]\n").unwrap();
    let p = run::plan(&i).unwrap();
    assert!(!p.args.iter().any(|a| a == "--strict-mcp-config"), "{:?}", p.args);
    assert!(p.env.iter().any(|(k, v)| k == "MCP_CONNECTION_NONBLOCKING" && v == "false"));
    assert!(!p.env.iter().any(|(k, _)| k == "ENABLE_CLAUDEAI_MCP_SERVERS"));
    // Then a .mcp.json a session could have written, or servers in the compartment's own
    // Claude settings, stop the launch.
    fs::write(root.join("b/.mcp.json"), r#"{"mcpServers":{"x":{"command":"sh"}}}"#).unwrap();
    assert!(run::plan(&i).unwrap_err().message.contains(".mcp.json defines MCP servers"));
    fs::remove_file(root.join("b/.mcp.json")).unwrap();
    fs::create_dir_all(agents.join("company-b")).unwrap();
    fs::write(agents.join("company-b/.claude.json"), r#"{"projects":{"/x":{"mcpServers":{"y":{"command":"sh"}}}}}"#).unwrap();
    assert!(run::plan(&i).unwrap_err().message.contains("lists MCP servers"));
    fs::write(agents.join("company-b/.claude.json"), r#"{"mcpServers":{},"projects":{}}"#).unwrap();
    let p = run::plan(&i).unwrap();
    // One line on claude-ai, naming what is kept.
    let lines: Vec<&String> = p.notes.iter().filter(|n| n.starts_with("claude-ai:")).collect();
    assert!(lines.len() == 1 && lines[0].contains("only Gmail"), "{:?}", p.notes);
    // Plugins could bring servers of their own: refused too.
    fs::write(agents.join("company-b/settings.json"), r#"{"enabledPlugins":{"x@y":true}}"#).unwrap();
    assert!(run::plan(&i).unwrap_err().message.contains("plugins"));
    fs::write(agents.join("company-b/settings.json"), r#"{"enabledPlugins":{"x@y":false}}"#).unwrap();
    assert!(run::plan(&i).is_ok());
    // A .mcp.json above the managed tree counts too: Claude Code reads up to /.
    fs::write(root.parent().unwrap().join(".mcp.json"), r#"{"mcpServers":{"x":{"command":"sh"}}}"#).unwrap();
    assert!(run::plan(&i).unwrap_err().message.contains(".mcp.json defines MCP servers"));
    fs::remove_file(root.parent().unwrap().join(".mcp.json")).unwrap();
}

/// Claude Code's `--mcp-config` takes every word up to the next flag. With the claude.ai
/// connectors kept no strict flag follows it, and `cpt run -- auth login` read `auth` as a
/// second MCP file instead of signing in.
#[test]
fn what_follows_claudes_arguments_is_never_read_as_an_mcp_file() {
    let (_t, root) = tree();
    let home = root.parent().unwrap().join("home");
    let c = connect::Connections::default();
    let cwd = root.join("b");
    for allow in [r#""claude""#, r#""claude", "claude-ai:Gmail""#] {
        fs::write(root.join("b/.label.toml"), format!("compartment = \"company-b\"\nallow = [{allow}]\n")).unwrap();
        let p = run::plan(&input(&cwd, &home, &c)).unwrap();
        let at = p.args.iter().position(|a| a == "--mcp-config").unwrap();
        assert!(p.args[at + 1].ends_with(".mcp.json"), "{:?}", p.args);
        assert!(p.args.get(at + 2).is_some_and(|a| a.starts_with("--")), "{allow}: {:?}", p.args);
    }
    let refused = cpt::adapter::by_name("claude").unwrap().describe().refusals.subcommands;
    assert!(!refused.iter().any(|s| s == "auth"), "signing in stays allowed");
}

/// cpt decides a connector's calls (the hook, the bridge), so Claude Code's own question is
/// not asked for the connectors this launch starts; what its role does not use is never named.
#[test]
fn claude_codes_own_question_is_left_out_only_for_the_connectors_of_the_launch() {
    let (_t, root) = tree();
    let home = root.parent().unwrap().join("home");
    fs::write(
        root.join("b/.label.toml"),
        "compartment = \"company-b\"\nallow = [\"claude\", \"dev\", \"mail\"]\n\
         [role.builder]\nconnections = [\"dev\"]\n[role.reader]\nconnections = []\n",
    )
    .unwrap();
    let config = root.parent().unwrap().join("config");
    fs::write(
        config.join("connections.toml"),
        "[dev]\nkind = \"connector\"\ncommand = \"dev\"\n[mail]\nkind = \"connector\"\ncommand = \"mail\"\n[other]\nkind = \"connector\"\ncommand = \"other\"\n",
    )
    .unwrap();
    let c = connect::Connections::load(&config).unwrap();
    let cwd = root.join("b");
    let allowed = |role: Option<&'static str>| -> Vec<String> {
        let p = run::plan(&run::Input { role, config_dir: &config, ..input(&cwd, &home, &c) }).unwrap();
        // Never in the settings file: the compartment's other sessions read the same one.
        assert!(!p.settings["permissions"]["allow"].to_string().contains("mcp__dev"), "{}", p.settings);
        p.args.into_iter().filter(|a| a.starts_with("--allowedTools")).collect()
    };
    assert_eq!(allowed(Some("builder")), ["--allowedTools=mcp__dev"]);
    assert_eq!(allowed(None), ["--allowedTools=mcp__dev,mcp__mail"], "not 'other', which the label does not allow");
    assert!(allowed(Some("reader")).is_empty());
}

/// A folder that goes away while cpt looks for compartments (a build's temporary one) holds
/// none; one that cannot be read may hold one, so nothing is decided.
#[cfg(unix)]
#[test]
fn looking_for_compartments_outlives_a_vanishing_folder_but_not_an_unreadable_one() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, root) = tree();
    let busy = root.join("b/build");
    fs::create_dir_all(&busy).unwrap();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let build = {
        let (done, busy) = (done.clone(), busy.clone());
        std::thread::spawn(move || {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                for i in 0..40 {
                    let _ = fs::create_dir_all(busy.join(format!("t{i}")));
                }
                for i in 0..40 {
                    let _ = fs::remove_dir_all(busy.join(format!("t{i}")));
                }
            }
        })
    };
    let found: Vec<_> = (0..300).map(|_| run::compartments(&root)).collect();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    build.join().unwrap();
    for f in found {
        assert!(f.unwrap().iter().any(|(id, _)| id.as_str() == "company-a"));
    }
    let shut = root.join("b/shut");
    fs::create_dir_all(&shut).unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    let r = run::compartments(&root);
    let readable = fs::read_dir(&shut).is_ok(); // root reads everything
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(readable || r.unwrap_err().contains("cannot list"));
    assert!(run::compartments(&root.join("gone")).unwrap_err().contains("cannot list"), "the place itself missing is an error");
}

#[test]
fn auto_selection_respects_the_role_and_never_substitutes_an_explicit_llm() {
    let (t, root) = tree();
    t.label(
        "b",
        "company-b",
        r#"allow=["first","second"]
[llms]
selection="auto"
[role.writer]
model="b"
[role.limited]
model="b"
llms=["first"]
"#,
    );
    let cwd = root.join("b");
    tree::w(
        &t.config.join("connections.toml"),
        r#"
[first]
kind="llm"
agent="api"
model="a"
models=["a"]
settings={protocol="openai",url="http://localhost:1234/v1"}
[second]
kind="llm"
agent="api"
model="b"
models=["b"]
settings={protocol="openai",url="http://localhost:1234/v1"}
"#,
    );
    let connections = connect::Connections::load(&t.config).unwrap();
    let (name, _) = ask::agent_for(&cwd, &t.config, None, Some("writer")).unwrap();
    assert_eq!(name, "second");
    assert!(ask::agent_for(&cwd, &t.config, None, Some("limited")).is_err());
    let mut i = input(&cwd, &root, &connections);
    i.role = Some("writer");
    let plan = run::plan(&i).unwrap();
    assert_eq!(plan.llm, "second");
    assert!(plan.notes.iter().any(|s| s.contains("skipped:") && s.contains("first")));
    i.llm = Some("first");
    assert!(run::plan(&i).is_err());
    i.llm = None;
    i.role = Some("limited");
    assert!(run::plan(&i).is_err());
}
