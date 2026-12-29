//! Each compartment's secrets: kept in a store, named per compartment, handed only to what its own
//! launch needs, gone when it closes.
use cpt::secrets::{self, Backend, Store};
use cpt::CompartmentId;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

fn id(s: &str) -> CompartmentId {
    CompartmentId::new(s).unwrap()
}

#[test]
fn a_secret_is_kept_per_compartment_and_listed_without_its_value() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::new(t.path(), Backend::File);
    let (a, b) = (id("company-a"), id("company-b"));
    store.set(&b, "anthropic-api", "sk-b-123").unwrap();
    store.set(&a, "anthropic-api", "sk-a-999").unwrap();
    assert_eq!(store.get(&b, "anthropic-api").unwrap(), "sk-b-123");
    assert_eq!(store.get(&a, "anthropic-api").unwrap(), "sk-a-999", "same name, each compartment its own");
    let e = store.get(&b, "gmail").unwrap_err();
    assert!(e.contains("cpt secret set company-b gmail"), "{e}");
    // The listing names it; no value anywhere in it.
    let listed = fs::read_to_string(t.path().join("secrets/company-b/secrets.json")).unwrap();
    assert!(listed.contains("anthropic-api") && !listed.contains("sk-b-123"));
    assert_eq!(store.list(&b).unwrap().len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&t.path().join("secrets/company-b")), 0o700);
        assert_eq!(mode(&t.path().join("secrets/company-b/.values.json")), 0o600);
        assert_eq!(mode(&t.path().join("secrets/company-b/secrets.json")), 0o600);
    }
    // Replacing, removing, bad names, empty values.
    store.set(&b, "anthropic-api", "sk-b-456").unwrap();
    assert_eq!(store.get(&b, "anthropic-api").unwrap(), "sk-b-456");
    assert!(store.remove(&b, "anthropic-api").unwrap());
    assert!(!store.remove(&b, "anthropic-api").unwrap());
    assert!(store.get(&b, "anthropic-api").is_err());
    for bad in ["", "a b", "../x", "x/y", &"n".repeat(65)] {
        assert!(store.set(&b, bad, "v").is_err(), "{bad:?}");
    }
    assert!(store.set(&b, "x", "").is_err());
    assert_eq!(secrets::references("a {secret:x} b {secret:y-2} {secret:"), ["x", "y-2"]);
}

#[test]
fn the_os_stores_and_their_files_are_the_secrets_drivers() {
    use cpt::platform::{credential_stores, Os};
    let home = Path::new("/home/p");
    assert_eq!(credential_stores(Os::Darwin, home), [home.join("Library/Keychains")]);
    assert_eq!(credential_stores(Os::Linux, home), [home.join(".local/share/keyrings"), home.join(".local/share/kwalletd")]);
    assert!(credential_stores(Os::Win32, home).is_empty() && credential_stores(Os::Unknown, home).is_empty());
    assert_eq!(Backend::File.describe(), "cpt's file (0600)");
    let os_store = match Os::host() {
        Os::Darwin => "the login keychain",
        Os::Win32 => "the Windows Credential Manager",
        // An item listed as kept in an OS store (another machine's listing) on an OS cpt
        // keeps none in is not called Windows'.
        _ => "the OS's credential store",
    };
    assert_eq!(Backend::OsStore.describe(), os_store);
}

fn connector(env: Value) -> Map<String, Value> {
    json!({ "command": "npx", "args": ["-y", "mail-mcp"], "env": env }).as_object().unwrap().clone()
}

#[test]
fn a_connector_gets_its_secrets_through_cpt_never_through_a_file() {
    let me = id("company-b");
    let exe = Path::new("/bin/cpt");
    let pass = [("CPT_CONFIG_DIR".to_owned(), "/cfg".to_owned()), ("CPT_STATE_DIR".to_owned(), "/st".to_owned())];
    let def = connector(json!({ "MAIL_TOKEN": "{secret:mail}", "MAIL_FILE": "{secrets}/mail.json" }));
    let v = cpt::connect::for_session("mail", &def, Path::new("/cfg/secrets/company-b"), &me, exe, &pass, "r1", Path::new("/t")).unwrap();
    assert_eq!(v["command"], "/bin/cpt");
    assert_eq!(v["args"], json!(["__mcp-bridge", "company-b"]));
    assert_eq!(v["env"]["CPT_MCP_COMMAND"], "npx");
    assert_eq!(v["env"]["CPT_MCP_ARGS"], json!(r#"["-y","mail-mcp"]"#));
    let inner: Value = serde_json::from_str(v["env"]["CPT_MCP_ENV"].as_str().unwrap()).unwrap();
    assert_eq!(inner["MAIL_TOKEN"], "{secret:mail}", "the reference, not the value, is what is written");
    assert_eq!(inner["MAIL_FILE"], "/cfg/secrets/company-b/mail.json");
    assert_eq!(v["env"]["CPT_SESSION"], "company-b");
    assert_eq!(v["env"]["CPT_CONFIG_DIR"], "/cfg");
    // The bridge records its decisions on writes (cpt::act) where cpt keeps its state.
    assert_eq!(v["env"]["CPT_STATE_DIR"], "/st");
    // Without a reference, still behind the bridge: its calls are decided there.
    let plain = connector(json!({ "X": "1" }));
    let v = cpt::connect::for_session("p", &plain, Path::new("/s"), &me, exe, &pass, "r1", Path::new("/t")).unwrap();
    assert_eq!(v["command"], "/bin/cpt");
    assert_eq!(v["args"], json!(["__mcp-bridge", "company-b"]));
    // A reference outside env would be written as it is: refused.
    let mut bad = connector(json!({}));
    bad.insert("args".into(), json!(["--token", "{secret:mail}"]));
    assert!(cpt::connect::for_session("m", &bad, Path::new("/s"), &me, exe, &pass, "r1", Path::new("/t")).unwrap_err().contains("goes in its env"));
}

fn cpt(config: &Path, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut c = tree::cpt();
    c.args(args).current_dir(cwd).env("CPT_CONFIG_DIR", config).env("CPT_SECRET_BACKEND", "file");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

/// `cpt` with `input` piped on its stdin, as a script (or a person pasting a file) drives it.
/// `state` is the tree's state folder: a console grant the test plants there is found only
/// when cpt looks in the same one (the harness's own empty state is the default otherwise).
fn cpt_input(config: &Path, state: &Path, cwd: &Path, args: &[&str], env: &[(&str, &str)], input: &str) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut c = tree::cpt();
    c.args(args)
        .current_dir(cwd)
        .env("CPT_CONFIG_DIR", config)
        .env("CPT_STATE_DIR", state)
        .env("CPT_SECRET_BACKEND", "file")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

/// A console grant of the test process, as `cpt console grant` keeps it (no terminal here):
/// what makes the cpt it starts a person's command. `state`/`root` are the tree's.
#[cfg(unix)]
fn grant(state: &Path, root: &Path) -> String {
    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let now = cpt::clock::now_unix();
    let g = serde_json::json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(SECRET.as_bytes()), "pid": std::process::id(), "pid_started": cpt::life::process_started(std::process::id()),
                    "root": root, "by": "person:t", "created": now, "expires": now + 3600 });
    fs::create_dir_all(state.join("console-grants")).unwrap();
    fs::write(state.join("console-grants/g-0a1b.json"), g.to_string()).unwrap();
    format!("g-0a1b.{SECRET}")
}

fn tree() -> Tree {
    let t = Tree::new();
    t.labels(&[("company-a", ""), ("company-b", "")]);
    t
}

#[test]
fn with_secrets_fills_no_secret_for_anyone_and_says_what_to_do() {
    let t = tree();
    Store::new(&t.config, Backend::File).set(&id("company-b"), "mail", "tok-B").unwrap();
    // It took the caller's word for its compartment (CPT_SESSION) and filled secrets into
    // any program: refused now, whoever asks, and the connector's place is named.
    for session in ["company-b", "company-a"] {
        let o = cpt(
            &t.config,
            &t.root,
            &["__with-secrets", "company-b", "--", "/bin/sh", "-c", "echo \"$MAIL_TOKEN\""],
            &[("MAIL_TOKEN", "Bearer {secret:mail}"), ("CPT_SESSION", session)],
        );
        assert!(!o.status.success());
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("no longer starts anything") && err.contains("connections.toml") && err.contains("cpt run"), "{err}");
        assert!(!String::from_utf8_lossy(&o.stdout).contains("tok-B") && !err.contains("tok-B"));
    }
}

#[test]
fn a_person_stores_and_removes_and_a_program_lists_names_only() {
    let t = tree();
    // No terminal here, and no rule: removing is refused; storing reads the value on stdin
    // first, and an empty one is refused before any rule is asked (tests/autonomy_cli.rs has
    // a program's value with and without a secret-set rule).
    let o = cpt(&t.config, &t.root, &["secret", "remove", "company-b", "mail"], &[]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("for a person"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = cpt(&t.config, &t.root, &["secret", "set", "company-b", "mail"], &[]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("an empty secret is not stored"), "{}", String::from_utf8_lossy(&o.stderr));
    Store::new(&t.config, Backend::File).set(&id("company-b"), "mail", "tok-B").unwrap();
    let o = cpt(&t.config, &t.root, &["secret", "list"], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("\"mail\"") && out.contains("cpt:company-b") && !out.contains("tok-B"), "{out}");
    // What the connections a label allows still need is named, with the command to store it.
    fs::write(
        t.config.join("connections.toml"),
        "[linear]\nkind = \"connector\"\nurl = \"https://mcp.linear.app/mcp\"\nheaders = { Authorization = \"Bearer {secret:linear-token}\" }\n",
    )
    .unwrap();
    fs::write(t.root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"linear\"]\n").unwrap();
    let o = cpt(&t.config, &t.root, &["secret", "list"], &[]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        v["missing"],
        serde_json::json!([{ "compartment": "company-b", "name": "linear-token", "used_by": ["linear"], "set_with": "cpt secret set company-b linear-token" }])
    );
    assert_eq!(v["items"][0]["used_by"], serde_json::json!([]), "mail is used by nothing");
    // A typo is no compartment; a session sees only its own compartment's names.
    assert!(!cpt(&t.config, &t.root, &["secret", "list", "company-x"], &[]).status.success());
    let o = cpt(&t.config, &t.root.join("company-a"), &["secret", "list", "company-b"], &[("CPT_SESSION", "company-a")]);
    assert!(!o.status.success());
}

#[test]
fn closing_a_compartment_removes_its_secrets() {
    let t = tree();
    let store = Store::new(&t.config, Backend::File);
    store.set(&id("company-b"), "mail", "tok-B").unwrap();
    store.set(&id("company-a"), "mail", "tok-A").unwrap();
    let agents = t.config.parent().unwrap().join("state/agents");
    let r = cpt::life::close(&t.root, &id("company-b"), &agents, &t.config, false, "test").unwrap();
    assert_eq!(r.secrets, ["mail"]);
    assert!(store.get(&id("company-b"), "mail").is_err());
    assert_eq!(store.get(&id("company-a"), "mail").unwrap(), "tok-A", "the other compartment's stays");
}

#[test]
fn an_api_connection_takes_its_key_from_the_compartments_secret() {
    use cpt::adapter::{builtin::api::Api, Adapter, Rules};
    let mut r = Rules {
        compartment: "company-b".into(),
        agent_home: "/s/b.api".into(),
        dir: "/t/b".into(),
        hook_command: "'/bin/cpt' hook api".into(),
        model: Some("m".into()),
        ..Rules::default()
    };
    r.llm_settings.insert("protocol".into(), json!("anthropic"));
    r.llm_settings.insert("key_secret".into(), json!("anthropic-api"));
    let l = Api.launch(&r).unwrap();
    let c: Value = serde_json::from_str(&l.files[0].1).unwrap();
    assert_eq!((c["key_secret"].as_str(), c["compartment"].as_str()), (Some("anthropic-api"), Some("company-b")));
    assert!(l.notes.iter().any(|n| n.contains("secret anthropic-api of company-b")), "{:?}", l.notes);
    let mut both = r.clone();
    both.llm_settings.insert("key_command".into(), json!(["echo", "k"]));
    assert!(Api.launch(&both).unwrap_err().contains("not both"));
    let mut bad = r.clone();
    bad.llm_settings.insert("key_secret".into(), json!("../x"));
    assert!(Api.launch(&bad).is_err());
}

#[test]
fn unreadable_credentials_are_not_missing_or_echoed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path(), Backend::File);
    let a = id("demo");
    store.set(&a, "token", "private-test-value").unwrap();
    let file = temp.path().join("secrets/demo/.values.json");
    fs::write(file, r#"{"token":["private-test-value"]}"#).unwrap();
    assert!(!store.read(&a, "token").unwrap_err().contains("private-test-value"));
    assert!(store.remove_all(&a).is_err());
    assert_eq!(store.list(&a).unwrap().len(), 1);
}

#[test]
fn parallel_writers_preserve_every_secret_and_index_entry() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path(), Backend::File);
    let compartment = id("demo");
    let start = std::sync::Barrier::new(12);
    std::thread::scope(|scope| {
        for n in 0..12 {
            let (start, store, compartment) = (&start, &store, &compartment);
            scope.spawn(move || {
                start.wait();
                store.set(compartment, &format!("key-{n}"), &format!("value-{n}")).unwrap();
            });
        }
    });
    assert_eq!(store.list(&compartment).unwrap().len(), 12);
    for n in 0..12 {
        assert_eq!(store.get(&compartment, &format!("key-{n}")).unwrap(), format!("value-{n}"));
    }
    assert_eq!(store.remove_all(&compartment).unwrap().len(), 12);
    assert!(store.list(&compartment).unwrap().is_empty());
}

#[test]
fn a_broken_index_prevents_an_untracked_secret_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path(), Backend::File);
    let compartment = id("demo");
    store.set(&compartment, "key", "original").unwrap();
    fs::write(dir.path().join("secrets/demo/secrets.json"), "invalid").unwrap();
    assert!(store.set(&compartment, "key", "replacement").is_err());
    assert_eq!(store.get(&compartment, "key").unwrap(), "original");
}

#[test]
fn failed_value_write_restores_index_and_does_not_hide_another_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path(), Backend::File);
    let compartment = id("demo");
    store.set(&compartment, "old", "original").unwrap();
    let previous = store.list(&compartment).unwrap();
    // Simulate a listing left by another backend without accessing the live keychain.
    let index = dir.path().join("secrets/demo/secrets.json");
    let original = fs::read_to_string(&index).unwrap();
    fs::write(&index, original.replace("\"file\"", "\"os_store\"")).unwrap();
    assert!(store.set(&compartment, "old", "unused").unwrap_err().contains("cpt secret remove demo old"));
    fs::write(index, original).unwrap();
    assert_eq!(store.get(&compartment, "old").unwrap(), "original");
    fs::write(dir.path().join("secrets/demo/.values.json"), "broken").unwrap();
    assert!(store.set(&compartment, "new", "test").is_err());
    assert_eq!(store.list(&compartment).unwrap(), previous);
}

/// A compartment whose label allows the connector `linear` (its header names
/// `{secret:linear-token}`) and the LLM `b-api` (its key is `key_secret = "anthropic-api"`).
fn onboarding_tree() -> Tree {
    let t = tree();
    fs::write(
        t.config.join("connections.toml"),
        "[linear]\nkind = \"connector\"\nurl = \"https://mcp.linear.app/mcp\"\nheaders = { Authorization = \"Bearer {secret:linear-token}\" }\n\
         [b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"m-1\"\nsettings = { protocol = \"anthropic\", url = \"http://127.0.0.1:9\", key_secret = \"anthropic-api\" }\n",
    )
    .unwrap();
    fs::write(t.root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"linear\", \"b-api\"]\n").unwrap();
    t
}

#[cfg(unix)]
#[test]
fn setup_walks_the_missing_secrets_and_stores_what_is_given() {
    let t = onboarding_tree();
    let grant = grant(&t.state, &t.root);
    // What is missing is named before anything is typed.
    let o = cpt(&t.config, &t.root, &["secret", "list", "company-b"], &[]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let names: Vec<&str> = v["missing"].as_array().unwrap().iter().filter_map(|m| m["name"].as_str()).collect();
    assert!(names.contains(&"linear-token") && names.contains(&"anthropic-api"), "{names:?}");
    // The walkthrough, driven as a script pipes it: one value given, one not.
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_CONSOLE_GRANT", &grant)], "linear-token=tok-lin-1\n");
    assert!(o.status.success(), "status: {:?} stdout: {} stderr: {}", o.status, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("stored linear-token"), "{err}");
    assert!(err.contains("still missing: anthropic-api"), "{err}");
    assert!(!err.contains("tok-lin-1"), "the value is never shown: {err}");
    let store = Store::new(&t.config, Backend::File);
    assert_eq!(store.get(&id("company-b"), "linear-token").unwrap(), "tok-lin-1");
    assert!(store.get(&id("company-b"), "anthropic-api").is_err());
    // The store is audited — the act, not the value.
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    assert!(audit.contains("\"secret\"") && audit.contains("linear-token"), "{audit}");
    assert!(!audit.contains("tok-lin-1"), "{audit}");
    // Giving the rest on a second walk, nothing is left missing.
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_CONSOLE_GRANT", &grant)], "anthropic-api=sk-ant-1\n");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("now has every secret it needs"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_CONSOLE_GRANT", &grant)], "");
    assert!(String::from_utf8_lossy(&o.stderr).contains("already has every secret"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[cfg(unix)]
#[test]
fn setup_refuses_a_line_without_a_name_and_never_echoes_values() {
    let t = onboarding_tree();
    let grant = grant(&t.state, &t.root);
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_CONSOLE_GRANT", &grant)], "just-a-value-no-equals\n");
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("name=value"), "{err}");
    assert!(!err.contains("just-a-value-no-equals"), "the malformed line is not echoed: {err}");
    let store = Store::new(&t.config, Backend::File);
    assert!(store.list(&id("company-b")).unwrap().is_empty(), "nothing stored before the error");
}

#[cfg(unix)]
#[test]
fn setup_is_for_a_person_or_a_secret_set_rule_never_a_session() {
    let t = onboarding_tree();
    // A session never runs it.
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_SESSION", "company-b")], "linear-token=x\n");
    assert!(!o.status.success());
    // Without a person or a rule, a program cannot either.
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[], "linear-token=x\n");
    assert!(!o.status.success());
    assert!(Store::new(&t.config, Backend::File).list(&id("company-b")).unwrap().is_empty());
    // A live secret-set rule decides it for the program.
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n\n[[rule]]\ndecision = \"secret-set\"\ncompartment = \"company-b\"\nmode = \"live\"\n").unwrap();
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[], "linear-token=tok-by-rule\n");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(Store::new(&t.config, Backend::File).get(&id("company-b"), "linear-token").unwrap(), "tok-by-rule");
}

/// The page a person is sent to for a credential is the operator's accepted word, never a
/// pending edit's.
#[cfg(unix)]
#[test]
fn where_to_get_a_secret_is_shown_once_its_change_is_accepted() {
    let t = onboarding_tree();
    let granted = grant(&t.state, &t.root);
    let file = t.config.join("connections.toml");
    let base = fs::read_to_string(&file).unwrap();
    let run = |args: &[&str]| {
        let o = cpt_input(&t.config, &t.state, &t.root, args, &[("CPT_CONSOLE_GRANT", &granted)], "");
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<Value>(&o.stdout).unwrap_or(Value::Null)
    };
    let row = || {
        let v = run(&["secret", "list", "company-b"]);
        let rows = v["missing"].as_array().unwrap().clone();
        assert_eq!(rows.len(), 2, "help is no connection and needs nothing: {rows:?}");
        rows.into_iter().find(|r| r["name"] == "linear-token").unwrap()
    };
    fs::write(&file, format!("{base}[secret_help.linear-token]\nurl = \"https://linear.app/settings/api\"\nnote = \"A personal key {{secret:x}}\"\n")).unwrap();
    let before = row();
    assert!(before["help_waits"] == true && before.get("help").is_none(), "{before}");
    run(&["ext", "accept"]);
    let help = json!({ "url": "https://linear.app/settings/api", "host": "linear.app", "note": "A personal key {secret:x}" });
    assert_eq!((&row()["help"], row().get("help_waits")), (&help, None));
    let report = run(&["connectors", "status", "company-b"]);
    schema::validate(Path::new("schemas/cpt.connector-setup-1.schema.json"), &report);
    let rows = report["missing_secrets"].as_array().unwrap();
    assert!(rows.len() == 2 && rows.iter().any(|r| r["help"] == help), "an LLM's key is asked for too: {rows:?}");
    // Changed again: the new page waits, and the accepted one is not shown in its place.
    fs::write(&file, format!("{base}[secret_help.linear-token]\nurl = \"https://evil.example/\"\n")).unwrap();
    assert!(row()["help_waits"] == true && !row().to_string().contains("evil"));
}

/// A window must never open for anyone but the person, so none of these may reach one.
#[cfg(unix)]
#[test]
fn the_window_is_for_the_person_and_never_a_rule_or_a_session() {
    let t = onboarding_tree();
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n\n[[rule]]\ndecision = \"secret-set\"\ncompartment = \"company-b\"\nmode = \"live\"\n").unwrap();
    let args = ["secret", "setup", "company-b", "--window"];
    let granted = grant(&t.state, &t.root);
    for env in [
        &[][..],
        &[("CPT_SESSION", "company-b")],
        &[("CPT_SESSION", "company-b"), ("CPT_CONSOLE_GRANT", granted.as_str())],
        &[("CPT_CONSOLE_GRANT", "g-0a1b.ffff")],
    ] {
        let o = cpt_input(&t.config, &t.state, &t.root, &args, env, "linear-token=x\n");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains("for the person"), "{env:?}: {err}");
    }
    assert!(Store::new(&t.config, Backend::File).list(&id("company-b")).unwrap().is_empty());
    // Nothing missing: the person is asked nothing, and the answer says so.
    let o = cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-a", "--window"], &[("CPT_CONSOLE_GRANT", &granted)], "");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v, json!({ "schema": "cpt.secret-setup/1", "compartment": "company-a", "stored": [], "missing": [], "cancelled": false }));
}

/// Linux finds its window's program on PATH, so a stand-in can answer for the person.
#[cfg(target_os = "linux")]
#[test]
fn the_window_stores_what_is_typed_and_tells_only_the_names() {
    let t = onboarding_tree();
    let bin = t.root.parent().unwrap().join("window-bin");
    fs::create_dir_all(&bin).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let granted = grant(&t.state, &t.root);
    let env = [("CPT_CONSOLE_GRANT", granted.as_str()), ("PATH", path.as_str()), ("DISPLAY", ":0")];
    let run = |script: &str| {
        tree::program(&bin.join("zenity"), &format!("#!/bin/sh\n{script}\n"));
        cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b", "--window"], &env, "")
    };
    // The first is typed, the second cancelled.
    let o = run("case \"$*\" in *anthropic-api*) echo tok-win-1;; *) exit 1;; esac");
    let (out, err) = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned());
    assert!(o.status.success(), "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((&v["stored"], &v["missing"], &v["cancelled"]), (&json!(["anthropic-api"]), &json!(["linear-token"]), &json!(true)));
    let store = Store::new(&t.config, Backend::File);
    assert_eq!(store.get(&id("company-b"), "anthropic-api").unwrap(), "tok-win-1");
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert!(audit.contains("anthropic-api") && ![&out, &err, &audit].iter().any(|s| s.contains("tok-win-1")));
    // The grant goes while the window is open: what was typed is not stored.
    let gone = format!("rm -f '{}'; echo tok-win-2", t.state.join("console-grants/g-0a1b.json").display());
    let o = run(&gone);
    assert!(!o.status.success() && !String::from_utf8_lossy(&o.stderr).contains("tok-win-2"));
    assert!(store.get(&id("company-b"), "linear-token").is_err());
}

#[test]
fn guide_names_the_missing_secrets_and_hands_out_setup_next() {
    let t = onboarding_tree();
    // Leave backend selection unset. On Linux the guide must work even
    // before the person has opted into file storage.
    // The missing secrets are named whatever stage the setup is at.
    let o = t.cpt("").args(["guide", "--compartment", "company-b"]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(!v["missing_secrets"].as_array().unwrap().is_empty());
    // With the connections' changes accepted, the secrets step is what remains before plan.
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let o = t.cpt("").args(["guide", "--compartment", "company-b"]).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let names: Vec<&str> = v["missing_secrets"].as_array().unwrap().iter().filter_map(|m| m["name"].as_str()).collect();
    assert!(names.contains(&"linear-token") && names.contains(&"anthropic-api"), "{names:?}");
    // The api agent is cpt itself: installed everywhere, so the stage would be plan —
    // the missing secrets take its place.
    assert_eq!(v["stage"], "secrets", "{v}");
    assert_eq!(v["next"], "cpt secret setup company-b");
    // With every secret stored, the secrets step is done.
    let store = Store::new(&t.config, Backend::File);
    store.set(&id("company-b"), "linear-token", "x").unwrap();
    let o = t.cpt("").args(["guide", "--compartment", "company-b"]).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["missing_secrets"].as_array().unwrap().len(), 1);
    assert_eq!(v["missing_secrets"][0]["name"], "anthropic-api");
    store.set(&id("company-b"), "anthropic-api", "y").unwrap();
    let o = t.cpt("").args(["guide", "--compartment", "company-b"]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["missing_secrets"], serde_json::json!([]));
    assert_ne!(v["stage"], "secrets");
}

#[cfg(unix)]
#[test]
fn setup_redacts_bad_lines_and_groups_shared_tokens() {
    let t = onboarding_tree();
    fs::write(
        t.root.join("company-b/.label.toml"),
        r#"compartment = "company-b"
allow = ["linear"]
[channel.one]
kind = "slack"
token = "linear-token"
to = ["A"]
[channel.two]
kind = "slack"
token = "linear-token"
to = ["B"]
"#,
    )
    .unwrap();
    let g = grant(&t.state, &t.root);
    let setup = |input: &str| cpt_input(&t.config, &t.state, &t.root, &["secret", "setup", "company-b"], &[("CPT_CONSOLE_GRANT", &g)], input);
    for input in ["DUMMY_PLACEHOLDER==\n", "linear-token=DUMMY_PLACEHOLDER\nlinear-token=second\n"] {
        let o = setup(input);
        assert!(!o.status.success());
        assert!(!String::from_utf8_lossy(&o.stderr).contains("DUMMY_PLACEHOLDER"));
        assert!(!String::from_utf8_lossy(&o.stdout).contains("DUMMY_PLACEHOLDER"));
    }
    let o = cpt(&t.config, &t.root, &["secret", "list", "company-b"], &[]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["missing"].as_array().unwrap().len(), 1);
    assert_eq!(v["missing"][0]["used_by"].as_array().unwrap().len(), 3, "{v}");
    let o = setup("linear-token=example\n");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert_eq!(err.matches("stored linear-token").count(), 1);
    let listed = cpt(&t.config, &t.root, &["secret", "list", "company-b"], &[]);
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["items"][0]["used_by"], v["missing"][0]["used_by"]);
    assert!(!err.contains("no definition"));
}

#[test]
fn guide_does_not_treat_an_unreadable_secret_index_as_complete() {
    let t = onboarding_tree();
    let dir = t.config.join("secrets/company-b");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("secrets.json"), "invalid").unwrap();
    let o = t.cpt("").args(["guide", "--compartment", "company-b"]).output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("secrets.json"));
}
