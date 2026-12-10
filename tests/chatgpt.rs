//! A compartment's ChatGPT apps (Codex's connectors): on in Codex sessions only when the label
//! allows them, judged app by app; used from any session through cpt, read-only tools only,
//! with the compartment's own Codex sign-in and no model.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct T {
    _t: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    bin: PathBuf,
}

/// A fake `codex app-server`: answers by method, records what it got.
const FAKE: &str = r#"#!/bin/sh
env > "$(dirname "$0")/env"
printf '%s\n' "$@" > "$(dirname "$0")/args"
pwd > "$(dirname "$0")/cwd"
while IFS= read -r line; do
  echo "$line" >> "$(dirname "$0")/got"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*) r='{}' ;;
    *'"method":"app/installed"'*) r='{"apps":[{"id":"connector_gm","runtimeName":"Gmail","enabled":true,"callable":true},{"id":"connector_openai_plugin_management","runtimeName":"Plugin Management","enabled":true,"callable":true}]}' ;;
    *'"includeTools":true'*) r='{"apps":[{"id":"connector_gm","name":"Gmail","toolSummaries":[{"name":"search_emails","description":"Search","isReadOnly":true},{"name":"send_email","description":"Send","isReadOnly":false}]}]}' ;;
    *'"method":"app/read"'*) r='{"apps":[{"id":"connector_gm","name":"Gmail"},{"id":"connector_openai_plugin_management","name":"Plugin Management"}]}' ;;
    *'"method":"thread/start"'*) r='{"thread":{"id":"th1"}}' ;;
    *'"method":"mcpServer/tool/call"'*) r='{"content":[{"type":"text","text":"2 emails from ACME"}],"structuredContent":{"ids":["m1","m2"]},"isError":false}' ;;
    *) r='{}' ;;
  esac
  printf '{"id":%s,"result":%s}\n' "$id" "$r"
done
"#;

fn tree(allow: &str) -> T {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("tree");
    for c in ["company-a", "company-b"] {
        fs::create_dir_all(root.join(c)).unwrap();
        fs::write(root.join(c).join(".label.toml"), format!("compartment = \"{c}\"\n")).unwrap();
    }
    fs::write(root.join("company-b/.label.toml"), format!("compartment = \"company-b\"\nallow = [{allow}]\n")).unwrap();
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    let state = base.join("state");
    fs::create_dir_all(state.join("agents/company-b.codex")).unwrap();
    fs::write(state.join("agents/company-b.codex/auth.json"), "{}").unwrap();
    let bin = base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("codex"), FAKE).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    T { root, state, bin, _t: t }
}

impl T {
    fn mcp(&self, calls: &[Value]) -> Vec<Value> {
        let _ = fs::remove_file(self.bin.join("got"));
        let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
        c.arg("mcp").current_dir(self.root.join("company-b")).env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()));
        c.env("CPT_SESSION", "company-b").env("CPT_RUN", "r1").env("CPT_STATE_DIR", &self.state).env("CPT_CONFIG_DIR", self.state.join("cfg"));
        c.env("OPENAI_API_KEY", "sk-from-the-shell").env("HOME", &self.state).env_remove("CPT_ROLE");
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for (i, call) in calls.iter().enumerate() {
            let msg = if call["method"].is_string() { call.clone() } else { json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": call }) };
            writeln!(stdin, "{msg}").unwrap();
        }
        drop(stdin);
        let o = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn got(&self) -> String {
        fs::read_to_string(self.bin.join("got")).unwrap_or_default()
    }
}

fn text(r: &Value) -> (bool, String) {
    (r["result"]["isError"] != true, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

fn call(tool: &str, args: Value) -> Value {
    json!({ "name": tool, "arguments": args })
}

#[test]
fn another_llm_reads_an_allowed_chatgpt_app_without_a_model() {
    let t = tree("\"claude\", \"codex\", \"chatgpt:gmail\"");
    let list = t.mcp(&[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })]);
    assert!(list[0].to_string().contains("chatgpt_call") && !list[0].to_string().contains("claude_ai_call"));

    let (ok, out) = text(&t.mcp(&[call("chatgpt_tools", json!({ "connector": "Gmail" }))])[0]);
    assert!(ok, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["tools"][0], json!({ "tool": "search_emails", "read_only": true, "description": "Search" }));
    assert_eq!(v["tools"][1]["read_only"], false);
    // The compartment's sign-in, an empty folder, apps on, nothing of the config's servers or hooks, nothing of the shell's.
    let env = fs::read_to_string(t.bin.join("env")).unwrap();
    assert!(env.contains(&format!("CODEX_HOME={}", t.state.join("agents/company-b.codex").display())));
    assert!(!env.contains("sk-from-the-shell") && !env.contains("CPT_SESSION"), "{env}");
    let args = fs::read_to_string(t.bin.join("args")).unwrap();
    for want in ["app-server", "features.apps=true", "features.hooks=false", "mcp_servers={}"] {
        assert!(args.contains(want), "{want} in {args}");
    }
    assert!(!fs::read_to_string(t.bin.join("cwd")).unwrap().contains("company-b"));

    // A read-only tool: called directly, its answer returned; any name form the session sees.
    for name in ["search_emails", "mcp__codex_apps__gmail_search_emails", "gmail.search_emails"] {
        let (ok, out) = text(&t.mcp(&[call("chatgpt_call", json!({ "connector": "Gmail", "tool": name, "arguments": { "query": "from:acme" } }))])[0]);
        assert!(ok && out.starts_with("2 emails from ACME") && out.contains("\"m2\""), "{name}: {out}");
    }
    let got = t.got();
    assert!(got.contains(r#""server":"codex_apps""#) && got.contains(r#""tool":"gmail.search_emails""#) && got.contains(r#""query":"from:acme""#), "{got}");
    assert!(got.contains(r#""ephemeral":true"#) && !got.contains("turn/start"), "no turn, so no model");

    // A tool that changes something, one that does not exist, another app: refused before any call.
    let (ok, out) = text(&t.mcp(&[call("chatgpt_call", json!({ "connector": "Gmail", "tool": "send_email", "arguments": {} }))])[0]);
    assert!(!ok && out.contains("only reads") && out.contains("OpenAI marks it read-only") && !t.got().contains("tool/call"), "{out}");
    let (ok, out) = text(&t.mcp(&[call("chatgpt_call", json!({ "connector": "Gmail", "tool": "nope" }))])[0]);
    assert!(!ok && out.contains("not a tool of Gmail"), "{out}");
    let (ok, out) = text(&t.mcp(&[call("chatgpt_tools", json!({ "connector": "Plugin Management" }))])[0]);
    assert!(!ok && out.contains("'chatgpt:plugin_management'") && t.got().is_empty(), "refused before Codex starts: {out}");

    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let rows: Vec<_> = log.iter().filter(|l| l["via"] == "chatgpt_call").collect();
    assert!(rows.iter().any(|l| l["connection"] == "chatgpt:gmail" && l["tool"] == "gmail.search_emails" && l["allowed"] == true));
    assert!(rows.iter().any(|l| l["tool"] == "gmail.send_email" && l["allowed"] == false));
    assert!(!serde_json::to_string(&rows).unwrap().contains("from:acme"));
}

#[test]
fn the_label_must_allow_codex_too() {
    let t = tree("\"claude\", \"chatgpt\"");
    let (ok, out) = text(&t.mcp(&[call("chatgpt_tools", json!({ "connector": "Gmail" }))])[0]);
    assert!(!ok && out.contains("chatgpt:<name> and codex"), "{out}");
    let list = t.mcp(&[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })]);
    assert!(!list[0].to_string().contains("chatgpt_call"), "not offered where no call can be allowed");
    assert!(t.got().is_empty());
}

#[test]
fn codex_sessions_get_apps_only_when_allowed_and_each_app_is_judged() {
    use cpt::adapter::{builtin::codex::Codex, Adapter, Reach, Rules};
    let r = Rules {
        compartment: "company-b".into(),
        agent_home: "/s/b.codex".into(),
        dir: "/t/b".into(),
        hook_command: "'/bin/cpt' hook codex".into(),
        ..Rules::default()
    };
    let config =
        |r: &Rules| -> toml::Table { toml::from_str(&Codex.launch(r).unwrap().files.iter().find(|f| f.0.ends_with("config.toml")).unwrap().1).unwrap() };
    assert_eq!(config(&r)["features"]["apps"].as_bool(), Some(false));
    let on = Rules { chatgpt: true, ..r.clone() };
    assert_eq!(config(&on)["features"]["apps"].as_bool(), Some(true));
    assert!(Codex.launch(&on).unwrap().notes.iter().any(|n| n.contains("chatgpt:<app>")));
    let reach = |t: &str| Codex.classify(t, &json!({}), std::path::Path::new("/t/b")).unwrap();
    assert!(matches!(reach("mcp__codex_apps__gmail__list_labels"), Reach::Connection(c) if c == "chatgpt:gmail"), "as the hook sees it (verified live)");
    // Without the separator the app cannot be told apart: a name no label allows by accident.
    assert!(matches!(reach("mcp__codex_apps__gmail_search_emails"), Reach::Connection(c) if c == "chatgpt:gmail_search_emails"));
    assert!(matches!(reach("tool_search"), Reach::Inside));
    use cpt::label::covers;
    // One app is matched exactly (letters and digits, without case), never by its start.
    assert!(!covers("chatgpt:gmail", "chatgpt:gmail_search_emails") && covers("chatgpt:google-drive", "chatgpt:google_drive"));
    assert!(!covers("chatgpt:google", "chatgpt:google_drive") && covers("chatgpt:Gmail", "chatgpt:gmail"));
    assert!(covers("chatgpt", "chatgpt:plugin_management_install") && covers("chatgpt:gmail", "chatgpt:gmail"));
    assert!(!covers("chatgpt:gmail", "chatgpt:gmailx_read") && !covers("chatgpt:google_drive", "chatgpt:google_calendar_list"));
    assert!(!covers("chatgpt:", "chatgpt:gmail") && !covers("gmail", "chatgpt:gmail") && !covers("claude-ai", "chatgpt:gmail"));
}
