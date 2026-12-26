//! Connector setup never launches a local MCP server or copies credentials.
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use serde_json::Value;
use std::{fs, process::Command};
use tree::Tree;

fn example() -> Tree {
    let t = Tree::new();
    t.labels(&[("team", "# keep\nallow = [\"claude\"]\n"), ("other", "")]);
    fs::write(
        t.base.join(".claude.json"),
        r#"{"mcpServers":{
        "notes":{"command":"cpt-absent-test","args":["-y","notes-server"],"env":{"API_KEY":"private-example-key"}},
        "review":{"command":"not-invoked","args":["--token","private-example-key"]},
        "docs":{"url":"https://example.org/mcp","type":"http"}
    }}"#,
    )
    .unwrap();
    t
}

fn cmd(t: &Tree, action: &str) -> Command {
    let mut c = t.cpt("");
    c.env("HOME", &t.base).args(["connectors", action, "team"]);
    c
}

fn ok(c: &mut Command) -> Value {
    let o = c.output().unwrap();
    assert!(!String::from_utf8_lossy(&o.stdout).contains("private-example-key"));
    assert!(!String::from_utf8_lossy(&o.stderr).contains("private-example-key"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    schema::validate(std::path::Path::new("schemas/cpt.connector-setup-1.schema.json"), &v);
    v
}

#[test]
fn preview_and_apply_are_scoped_replay_safe_and_reversible() {
    let t = example();
    let config = t.config.join("connections.toml");
    let label = t.root.join("team/.label.toml");
    let original = fs::read(&label).unwrap();
    let person = tree::console_grant(&t.state, &t.root);
    let preview = ok(cmd(&t, "setup").args(["notes", "docs"]));
    let pin = preview["plan"].as_str().unwrap();
    assert_eq!(preview["register"], serde_json::json!(["notes", "docs"]));
    // A person reviews what would run: the arguments and the names it is given, never a value.
    let notes = &preview["items"][0];
    assert_eq!(
        (&notes["target"], &notes["args"], &notes["env"]),
        (&serde_json::json!("cpt-absent-test"), &serde_json::json!(["-y", "notes-server"]), &serde_json::json!(["API_KEY"]))
    );
    assert!(!cmd(&t, "setup").args(["notes", "docs", "--apply", pin]).output().unwrap().status.success());
    assert!(!config.exists());
    assert_eq!(fs::read(&label).unwrap(), original);
    let applied = ok(cmd(&t, "setup").args(["notes", "docs", "--apply", pin]).env("CPT_CONSOLE_GRANT", &person));
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["items"][0]["allowed"], true);
    assert_eq!(applied["items"][0]["args"], notes["args"], "the applied state reads as its preview did");
    assert_eq!(applied["items"][0]["missing_secrets"].as_array().unwrap().len(), 1);
    let cfg = fs::read_to_string(&config).unwrap();
    assert!(!cfg.contains("private-example-key") && cfg.contains("{secret:"));
    assert!(fs::read_to_string(&label).unwrap().contains("# keep"));
    assert!(!fs::read_to_string(t.root.join("other/.label.toml")).unwrap().contains("notes"));
    assert!(!cmd(&t, "setup").args(["notes", "docs", "--apply", pin]).env("CPT_CONSOLE_GRANT", &person).output().unwrap().status.success());
    // The same selection again has nothing left to do.
    let again = ok(cmd(&t, "setup").arg("notes"));
    assert_eq!(again["register"], serde_json::json!([]));
    assert_eq!(again["allow"], serde_json::json!([]));
    let check = ok(&mut cmd(&t, "doctor"));
    assert!(check["items"].as_array().unwrap().iter().any(|r| r["name"] == "notes" && r["issues"].to_string().contains("missing_program")));
    let revoke = ok(cmd(&t, "remove").arg("notes"));
    ok(cmd(&t, "remove").args(["notes", "--apply", revoke["plan"].as_str().unwrap()]).env("CPT_CONSOLE_GRANT", &person));
    let now = fs::read_to_string(label).unwrap();
    assert!(now.contains("docs") && now.contains("claude") && !now.contains("notes"));
    assert_eq!(fs::read_to_string(config).unwrap(), cfg);
}

#[test]
fn manual_review_project_definitions_and_changed_inputs_never_apply() {
    let t = example();
    t.write(".mcp.json", r#"{"mcpServers":{"project":{"command":"untrusted"}}}"#);
    for name in ["project", "review", "missing", "claude", "web", "chatgpt", "bad\nname"] {
        assert!(!cmd(&t, "setup").arg(name).output().unwrap().status.success(), "{name:?}");
    }
    assert!(!cmd(&t, "doctor").env("CPT_SESSION", "team").output().unwrap().status.success());
    let preview = ok(cmd(&t, "setup").arg("notes"));
    t.label("team", "team", "# concurrent change\n");
    assert!(!cmd(&t, "setup")
        .args(["notes", "--apply", preview["plan"].as_str().unwrap()])
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .output()
        .unwrap()
        .status
        .success());
    assert!(!t.config.join("connections.toml").exists());
}

#[test]
fn hosted_access_does_not_implicitly_add_an_agent_or_grant_a_whole_provider() {
    let t = example();
    let plan = ok(cmd(&t, "setup").arg("chatgpt:calendar"));
    assert_eq!(plan["allow"], serde_json::json!(["chatgpt:calendar"]));
    assert_eq!(plan["items"][0]["missing_agent"], "codex");
    assert!(plan["items"][0]["connected"].is_null());
    t.label("team", "team", "allow = [\"chatgpt\"]\n");
    assert!(!cmd(&t, "remove").arg("chatgpt:calendar").output().unwrap().status.success());
}

#[test]
fn a_registered_definition_stands_and_a_differing_source_is_reported() {
    let t = example();
    let path = t.config.join("connections.toml");
    let definition = "[notes]\nkind = \"connector\"\ncommand = \"original\"\nreads = [\"list\"]\n";
    fs::write(&path, definition).unwrap();
    let report = ok(&mut cmd(&t, "doctor"));
    let row = report["items"].as_array().unwrap().iter().find(|r| r["name"] == "notes").unwrap();
    assert_eq!(row["target"], "original");
    assert!(row["issues"].to_string().contains("source_differs"));
    let plan = ok(cmd(&t, "setup").arg("notes"));
    assert_eq!(plan["register"], serde_json::json!([]));
    assert_eq!(plan["items"][0]["target"], "original");
    assert!(plan["items"][0]["issues"].to_string().contains("source_differs"));
    // A registered argument that looks like a secret is not shown.
    fs::write(&path, "[notes]\nkind = \"connector\"\ncommand = \"original\"\nargs = [\"--token\", \"private-example-key\", \"serve\"]\n").unwrap();
    assert_eq!(ok(&mut cmd(&t, "status"))["items"][0]["args"], serde_json::json!(["serve", "…"]));
    fs::write(&path, definition).unwrap();
    for gone in ["add", "repair", "sync", "discover"] {
        assert!(!cmd(&t, gone).arg("notes").output().unwrap().status.success(), "{gone}");
    }
    let hash = plan["plan"].as_str().unwrap();
    fs::write(&path, format!("{definition}# updated\n")).unwrap();
    assert!(!cmd(&t, "setup")
        .args(["notes", "--apply", hash])
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .output()
        .unwrap()
        .status
        .success());
    assert!(!fs::read_to_string(t.root.join("team/.label.toml")).unwrap().contains("notes"));
}

#[test]
fn two_operators_cannot_both_apply_the_same_plan() {
    let t = example();
    let grant = tree::console_grant(&t.state, &t.root);
    let preview = ok(cmd(&t, "setup").arg("docs"));
    let pin = preview["plan"].as_str().unwrap();
    let start = || {
        cmd(&t, "setup")
            .args(["docs", "--apply", pin])
            .env("CPT_CONSOLE_GRANT", &grant)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let (mut a, mut b) = (start(), start());
    assert_ne!(a.wait().unwrap().success(), b.wait().unwrap().success());
    assert_eq!(fs::read_to_string(t.config.join("connections.toml")).unwrap().matches("[docs]").count(), 1);
    assert_eq!(fs::read_to_string(t.root.join("team/.label.toml")).unwrap().matches("docs").count(), 1);
}

#[test]
fn selection_is_bounded_and_personal_connectors_remain_personal() {
    let t = example();
    fs::write(t.config.join("connections.toml"), "[private]\nkind=\"connector\"\npersonal=true\ncommand=\"private-mcp\"\n").unwrap();
    for args in [vec!["private"], vec!["notes", "notes"], vec!["--interactive"], vec!["notes", "--apply", "bad"]] {
        assert!(!cmd(&t, "setup").args(args).stdin(std::process::Stdio::null()).output().unwrap().status.success());
    }
    let file = t.base.join(".claude.json");
    fs::File::options().write(true).open(&file).unwrap().set_len((16 << 20) + 1).unwrap();
    assert!(!cmd(&t, "setup").arg("notes").output().unwrap().status.success());
}

#[cfg(unix)]
#[test]
fn only_requested_sign_in_checks_contact_the_adapter_and_a_disconnected_app_is_not_usable() {
    let t = example();
    t.label("team", "team", "allow = [\"claude\", \"claude-ai:Google_Drive\"]\n");
    let (adapter, h) = cpt::hosted::of_allow("claude-ai").unwrap();
    let home = cpt::hosted::home(adapter, &t.state, &cpt::CompartmentId::new("team").unwrap());
    fs::create_dir_all(&home).unwrap();
    if !h.signed_in.is_empty() {
        tree::w(&home.join(h.signed_in), "{}");
    }
    let bin = t.base.join("bin");
    tree::program(
        &bin.join(adapter.describe().program),
        "#!/bin/sh\n[ \"$1 $2\" = 'mcp list' ] || exit 1\necho 'claude.ai Google Drive: https://drive.example/x - ✘ Failed to connect'\n",
    );
    let passive = ok(cmd(&t, "doctor").env("PATH", &bin));
    assert_eq!(passive["providers"], serde_json::json!({}));
    let active = ok(cmd(&t, "doctor").env("PATH", &bin).arg("--hosted"));
    assert_eq!(active["providers"]["claude-ai"], "listed");
    let item = active["items"].as_array().unwrap().iter().find(|r| r["name"] == "claude-ai:Google_Drive").unwrap();
    assert_eq!(item["connected"], false);
    assert_eq!(item["allowed"], true);
    // The label compares letters and digits only: another spelling is the same app, in one row.
    t.label("team", "team", "allow = [\"claude\", \"claude-ai\", \"claude-ai:google-drive\"]\n");
    let respelled = ok(cmd(&t, "doctor").env("PATH", &bin).arg("--hosted"));
    let rows: Vec<_> = respelled["items"].as_array().unwrap().iter().filter(|r| r["name"].as_str().unwrap().starts_with("claude-ai")).collect();
    assert_eq!(rows.iter().map(|r| &r["name"]).collect::<Vec<_>>(), ["claude-ai", "claude-ai:google-drive"]);
    assert_eq!(rows[0]["issues"], serde_json::json!([]), "a whole kind names no one app to check");
    assert_eq!((&rows[1]["connected"], &rows[1]["issues"]), (&serde_json::json!(false), &serde_json::json!(["disconnected"])));
    let old = cmd(&t, "claude-ai").env("PATH", &bin).output().unwrap();
    assert!(old.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&old.stdout).unwrap()["items"][0]["usable_here"], false);
}
