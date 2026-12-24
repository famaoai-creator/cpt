//! Each compartment's secrets: kept in a store, named per compartment, handed only to what its own
//! launch needs, gone when it closes.
use cpt::secrets::{self, Backend, Store};
use cpt::CompartmentId;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;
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
