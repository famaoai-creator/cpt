//! Finding the MCP servers the LLMs here use: by name, never by value.
use cpt::mcp_find;
use std::fs;

const SECRETS: &[&str] = &["xoxb-111-SECRETSLACK", "ghp_SECRETGITHUB0123456789", "Bearer SECRETHEADER", "SECRETQUERY", "s3cr3tPASS", "AbCdEf0123456789XyZaBcD"];

fn home() -> tempfile::TempDir {
    let h = tempfile::tempdir().unwrap();
    let w = |p: &str, t: &str| {
        let p = h.path().join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    };
    w(
        ".claude.json",
        r#"{ "mcpServers": {
          "slack": { "command": "npx", "args": ["-y", "slack-mcp", "--token", "xoxb-111-SECRETSLACK"], "env": { "SLACK_TEAM": "T01", "LOG_LEVEL": "info" } },
          "remote": { "type": "http", "url": "https://user:s3cr3tPASS@mcp.example.com/v1?key=SECRETQUERY", "headers": { "Authorization": "Bearer SECRETHEADER" } } },
        "projects": { "/w/p": { "mcpServers": { "GitHub Tools": { "command": "gh-mcp", "env": { "GITHUB_TOKEN": "ghp_SECRETGITHUB0123456789", "OPAQUE": "AbCdEf0123456789XyZaBcD" } } } } } }"#,
    );
    w(".codex/config.toml", "[mcp_servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--root\", \"/srv/docs\"]\n");
    w(
        ".cursor/mcp.json",
        r#"{ "mcpServers": { "linear": { "url": "https://mcp.linear.app/sse", "type": "sse" },
          "query": { "url": "https://mcp.q.example/v1?key=SECRETQUERY&region=us" },
          "hook": { "url": "https://hooks.example.com/services/T0AB12/B0CD34/AbCdEfGhIjKlMnOpQrStUvWx" },
          "curl": { "command": "remote-mcp", "args": ["https://mcp.example.com", "--header", "X-Key:plainword"] },
          "claude": { "command": "x-mcp" } } }"#,
    );
    h
}

#[test]
fn servers_are_found_with_their_names_and_secrets_become_references() {
    let h = home();
    let found = mcp_find::local(h.path(), None);
    let names: Vec<(&str, &str)> = found.iter().map(|f| (f.source.as_str(), f.name.as_str())).collect();
    for want in [("claude-code", "slack"), ("claude-code", "remote"), ("claude-code", "GitHub Tools"), ("codex", "docs"), ("cursor", "linear")] {
        assert!(names.contains(&want), "{want:?} in {names:?}");
    }
    let all = serde_json::to_string(&found).unwrap();
    for s in SECRETS {
        assert!(!all.contains(s), "{s} leaked: {all}");
    }
    let by = |n: &str| found.iter().find(|f| f.name == n).unwrap();
    let gh = by("GitHub Tools");
    assert!(gh.connection.starts_with("# from claude-code's \"GitHub Tools\"\n[github-tools]\n"), "{}", gh.connection);
    assert!(gh.connection.contains("GITHUB_TOKEN = \"{secret:github-tools-github-token}\""), "{}", gh.connection);
    assert!(gh.connection.contains("OPAQUE = \"{secret:github-tools-opaque}\""), "a random-looking value is a secret too");
    assert_eq!(gh.project.as_deref(), Some("/w/p"));
    let slack = by("slack");
    assert!(slack.connection.contains("LOG_LEVEL = \"info\""), "plain settings are carried over");
    assert!(slack.connection.contains("args = [\"-y\", \"slack-mcp\"]") && slack.connection.contains("# review: left out: --token"), "{}", slack.connection);
    assert!(slack.connection.contains("SLACK_TEAM = \"T01\""), "a short word is not a secret");
    let remote = by("remote");
    assert_eq!(remote.target, "https://mcp.example.com/v1");
    assert_eq!(remote.header_names, ["Authorization"]);
    // A user and password in the URL: the whole URL is the secret.
    assert!(remote.connection.contains("url = \"{secret:remote-url}\""), "{}", remote.connection);
    assert!(remote.connection.contains("Authorization = \"Bearer {secret:remote-authorization}\""), "{}", remote.connection);
    assert_eq!(remote.secrets, ["remote-url", "remote-authorization"]);
    assert!(by("linear").connection.contains("type = \"sse\""));
    let q = by("query").connection.clone();
    assert!(q.contains("url = \"https://mcp.q.example/v1?key={secret:query-key}&region=us\"") && q.contains("type = \"http\""), "{q}");
    assert!(by("hook").connection.contains("url = \"{secret:hook-url}\""), "a token in the path: {}", by("hook").connection);
    let curl = by("curl").connection.clone();
    assert!(!curl.contains("X-Key") && curl.contains("# review: left out: --header"), "{curl}");
    assert!(by("claude").connection.contains("[claude-mcp]"), "never under a built-in name");
    // Each suggestion is a connector cpt accepts.
    let toml: String = found.iter().map(|f| f.connection.clone() + "\n").collect();
    let c = cpt::connect::Connections::parse(&toml).unwrap();
    assert!(matches!(c.kind("github-tools"), Some(cpt::connect::Kind::Connector(_))));
}

#[test]
fn claude_ais_connectors_are_read_from_claude_mcp_list() {
    let answer = "Checking MCP server health…\n\nclaude.ai Claude Docs: https://api.anthropic.com/x - ✔ Connected\nclaude.ai Google Drive: https://drive.example/x - ✘ Failed to connect\nplugin:foo:bar: npx foo - ✔ Connected\n";
    let k = cpt::adapter::builtin::claude_ai::connectors(answer);
    assert_eq!(k.len(), 2);
    assert_eq!((k[0].allow.as_str(), k[0].connected), ("claude-ai:Claude_Docs", true));
    assert_eq!((k[1].allow.as_str(), k[1].connected), ("claude-ai:Google_Drive", false));
    assert!(cpt::label::covers("claude-ai:google-drive", &k[1].allow));
}

#[test]
fn the_command_prints_entries_and_secrets_to_set_but_no_value() {
    let h = home();
    let cfg = tempfile::tempdir().unwrap();
    let run = |session: Option<&str>| {
        let mut c = tree::cpt();
        c.args(["connectors"]).current_dir(h.path()).env("HOME", h.path()).env("CPT_CONFIG_DIR", cfg.path());
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        c.output().unwrap()
    };
    let o = run(None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    for s in SECRETS {
        assert!(!out.contains(s) && !err.contains(s), "{s} leaked");
    }
    assert!(err.contains("cpt secret set <compartment> github-tools-github-token"), "{err}");
    assert!(out.contains("\"defined_in_connections\": false"));
    // Inside a session: the person's own settings are not its business.
    assert!(!run(Some("company-b")).status.success());
}

// ---- The bridge to a remote connector whose URL or headers carry a secret ----

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
#[path = "support/tree.rs"]
mod tree;

/// What the fake server saw: (method, path, authorization, session id, body).
type Seen = Arc<Mutex<Vec<(String, String, String, String, String)>>>;

/// A remote MCP server: streamable HTTP at /mcp, the old SSE transport at /sse.
fn remote() -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let s2 = seen.clone();
    let sse_out: Arc<Mutex<Option<std::net::TcpStream>>> = Arc::default();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            let (seen, sse_out) = (s2.clone(), sse_out.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut parts = first.split_whitespace();
                let (method, path) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
                let (mut len, mut auth, mut sid) = (0usize, String::new(), String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    let h = h.trim_end();
                    if h.is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "authorization" => auth = v.trim().to_owned(),
                        "mcp-session-id" => sid = v.trim().to_owned(),
                        _ => {}
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                seen.lock().unwrap().push((method.clone(), path.clone(), auth.clone(), sid, body.clone()));
                let reply = |c: &mut std::net::TcpStream, status: &str, ctype: &str, extra: &str, b: &str| {
                    let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{b}", b.len());
                };
                if auth != "Bearer tok-B" {
                    return reply(&mut c, "401 Unauthorized", "text/plain", "", "no");
                }
                let msg: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                let answer = |result: serde_json::Value| serde_json::json!({ "jsonrpc": "2.0", "id": msg["id"], "result": result }).to_string();
                match (method.as_str(), path.split('?').next().unwrap(), msg["method"].as_str().unwrap_or("")) {
                    ("POST", "/mcp", "initialize") => {
                        reply(&mut c, "200 OK", "application/json", "Mcp-Session-Id: S1\r\n", &answer(serde_json::json!({ "protocolVersion": "2025-06-18" })))
                    }
                    ("POST", "/mcp", "tools/list") => {
                        let b = format!("event: message\ndata: {}\n\n", answer(serde_json::json!({ "tools": [{ "name": "search" }] })));
                        reply(&mut c, "200 OK", "text/event-stream", "", &b)
                    }
                    ("POST", "/mcp", _) => reply(&mut c, "202 Accepted", "text/plain", "", ""),
                    ("DELETE", "/mcp", _) => reply(&mut c, "200 OK", "text/plain", "", ""),
                    ("GET", "/sse", _) => {
                        let _ = write!(
                            c,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\nevent: endpoint\ndata: /messages?sid=7\n\n"
                        );
                        let _ = c.flush();
                        *sse_out.lock().unwrap() = Some(c);
                    }
                    ("POST", "/messages", _) => {
                        if msg.get("id").is_some() {
                            if let Some(s) = sse_out.lock().unwrap().as_mut() {
                                let _ = write!(s, "event: message\ndata: {}\n\n", answer(serde_json::json!({ "ok": msg["method"] })));
                                let _ = s.flush();
                            }
                        }
                        reply(&mut c, "202 Accepted", "text/plain", "", "")
                    }
                    _ => reply(&mut c, "404 Not Found", "text/plain", "", ""),
                }
            });
        }
    });
    (port, seen)
}

fn bridge(cfg: &std::path::Path, session: &str, v: &serde_json::Value, input: &str) -> (std::process::Output, String) {
    let env = v["env"].as_object().unwrap();
    let mut c = tree::cpt();
    c.args(v["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()));
    c.env_clear().env("HOME", cfg).env("PATH", "/usr/bin:/bin");
    for (k, x) in env {
        c.env(k, x.as_str().unwrap());
    }
    c.env("CPT_SESSION", session).env("CPT_CONFIG_DIR", cfg).env("CPT_SECRET_BACKEND", "file");
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in input.lines() {
        let _ = writeln!(stdin, "{line}");
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    drop(stdin);
    let o = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o, out)
}

#[test]
fn a_remote_connectors_secrets_are_filled_by_the_bridge_and_written_nowhere() {
    let (port, seen) = remote();
    let cfg = tempfile::tempdir().unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let store = cpt::secrets::Store::new(cfg.path(), cpt::secrets::Backend::File);
    store.set(&b, "remote-token", "tok-B").unwrap();
    store.set(&b, "remote-key", "QK-123").unwrap();
    let def = serde_json::json!({ "url": format!("http://127.0.0.1:{port}/mcp?key={{secret:remote-key}}"),
                                  "headers": { "Authorization": "Bearer {secret:remote-token}" } });
    let def = def.as_object().unwrap();
    assert_eq!(cpt::connect::secret_names(def), ["remote-token", "remote-key"]);
    // The bridge is started by a launch of the compartment, which shows the launch's key.
    let t = tree::Tree::named("work");
    t.label("b", "company-b", "");
    let keyed: serde_json::Map<String, serde_json::Value> = [("key_sha256".to_owned(), serde_json::json!(cpt::life::key_sha256("k1")))].into_iter().collect();
    cpt::life::start_with(&t.root, &b, "r1", "claude", 99999990, keyed).unwrap();
    let pass = [("CPT_CONFIG_DIR".to_owned(), cfg.path().to_string_lossy().into_owned()), (cpt::life::KEY_ENV.to_owned(), "k1".to_owned())];
    let v = cpt::connect::for_session("remote", def, std::path::Path::new("/s"), &b, std::path::Path::new(env!("CARGO_BIN_EXE_cpt")), &pass, "r1", &t.root)
        .unwrap();
    assert_eq!(v["args"], serde_json::json!(["__mcp-bridge", "company-b"]));
    assert!(v.get("url").is_none() && !v.to_string().contains("tok-B") && !v.to_string().contains("QK-123"), "only references: {v}");

    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    ]
    .join("\n");
    let (o, out) = bridge(cfg.path(), "company-b", &v, &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("\"protocolVersion\"") && out.contains("\"search\""), "{out}");
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|s| s.2 == "Bearer tok-B" && s.1.contains("key=QK-123")), "{seen:?}");
    assert!(seen.iter().filter(|s| s.4.contains("tools/list") || s.0 == "DELETE").all(|s| s.3 == "S1"), "the session id is kept");
    drop(seen);

    // Another compartment's session gets nothing.
    let (o, out) = bridge(cfg.path(), "company-a", &v, &input);
    assert!(!o.status.success() && !out.contains("search"));

    // The older SSE transport.
    let def =
        serde_json::json!({ "url": format!("http://127.0.0.1:{port}/sse"), "type": "sse", "headers": { "Authorization": "Bearer {secret:remote-token}" } });
    let v = cpt::connect::for_session(
        "remote",
        def.as_object().unwrap(),
        std::path::Path::new("/s"),
        &b,
        std::path::Path::new(env!("CARGO_BIN_EXE_cpt")),
        &pass,
        "r1",
        &t.root,
    )
    .unwrap();
    let (o, out) = bridge(cfg.path(), "company-b", &v, &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains(r#""ok":"initialize""#) && out.contains(r#""ok":"tools/list""#), "{out}");

    // A secret elsewhere than url, headers or env is refused; a remote one without secrets stays as it is.
    let bad = serde_json::json!({ "url": "http://x/mcp", "headers": { "A": "{secret:k}" }, "note": "{secret:k}" });
    assert!(cpt::connect::for_session(
        "r",
        bad.as_object().unwrap(),
        std::path::Path::new("/s"),
        &b,
        std::path::Path::new("/bin/cpt"),
        &pass,
        "r1",
        std::path::Path::new("/t")
    )
    .is_err());
    let plain = serde_json::json!({ "url": "http://x/mcp", "headers": { "X-Team": "t1" } });
    let v = cpt::connect::for_session(
        "r",
        plain.as_object().unwrap(),
        std::path::Path::new("/s"),
        &b,
        std::path::Path::new("/bin/cpt"),
        &pass,
        "r1",
        std::path::Path::new("/t"),
    )
    .unwrap();
    assert_eq!(v["args"], serde_json::json!(["__mcp-bridge", "company-b"]), "secrets or not, a connector runs behind the bridge: {v}");
    assert_eq!(v["env"]["CPT_MCP_URL"], "http://x/mcp");
}

#[test]
fn the_bridge_sends_secrets_only_to_the_connectors_own_origin() {
    use cpt::mcp_bridge::{may_carry_secret, origin};
    use cpt::secrets::redact;
    assert_eq!(origin("https://Mcp.Example.com/v1?x"), Some(("https".into(), "mcp.example.com".into(), 443)));
    assert_eq!(origin("http://127.0.0.1:8080/sse"), Some(("http".into(), "127.0.0.1".into(), 8080)));
    assert_eq!(origin("https://u:p@h.example:444/"), Some(("https".into(), "h.example".into(), 444)));
    assert_ne!(origin("https://evil.example/messages"), origin("https://mcp.example.com/sse"));
    assert!(origin("ftp://x/").is_none() && origin("/messages").is_none());
    assert!(may_carry_secret("https://mcp.example.com/x") && may_carry_secret("http://localhost:3000/x") && may_carry_secret("http://127.0.0.1/x"));
    assert!(!may_carry_secret("http://mcp.example.com/x") && !may_carry_secret("http://localhost.evil.example/x"));
    assert_eq!(
        redact("401 for https://h/?key=SECRETQUERY: bad Bearer SECRETHEADER", &["SECRETQUERY", "SECRETHEADER"]),
        "401 for https://h/?key=***: bad Bearer ***"
    );
}

#[test]
fn no_part_of_a_secret_is_left_when_secrets_overlap_or_one_holds_another() {
    use cpt::secrets::redact;
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    // The shorter first: the rest of the longer one is taken out too.
    assert_eq!(redact("got abcd1234efgh5678 back", &s(&["abcd1234", "abcd1234efgh5678"])), "got *** back");
    // Two that overlap, and one that overlaps itself.
    assert_eq!(redact("x wxyzabcdef y", &s(&["wxyzab", "abcdef"])), "x *** y");
    assert_eq!(redact("aaaaa", &s(&["aaaa"])), "***");
    // What is no secret stays; a secret under 4 bytes is looked for too, an empty one is not.
    assert_eq!(redact("key abc is fine", &s(&["zzzz", ""])), "key abc is fine");
    assert_eq!(redact("key abc is out", &s(&["abc"])), "key *** is out");
}

#[test]
fn hints_name_what_was_meant_and_what_each_secret_is_for() {
    use cpt::connect::{near_miss, Connections};
    assert_eq!(near_miss("claude_ai:Gmail").as_deref(), Some("claude-ai:Gmail"));
    assert_eq!(near_miss("Claude").as_deref(), Some("claude"));
    assert_eq!(near_miss("chat-gpt").as_deref(), Some("chatgpt"));
    assert_eq!(near_miss("gmail"), None);
    let label = cpt::label::Label::parse("compartment = \"company-b\"\nallow = [\"claude_ai:Gmail\"]\n").unwrap();
    let e = Connections::default().resolve(&label).unwrap_err();
    assert!(e.contains("did you mean the built-in 'claude-ai:Gmail'") && e.contains("cpt connectors"), "{e}");

    let raw = "[linear]\nkind = \"connector\"\nurl = \"https://mcp.linear.app/mcp\"\nheaders = { Authorization = \"Bearer {secret:linear-token}\" }\n\
               [api-b]\nkind = \"llm\"\nagent = \"api\"\nkey_secret = \"b-key\"\n";
    let uses = Connections::secret_uses(raw);
    assert_eq!(uses["linear-token"], ["linear"]);
    assert_eq!(uses["b-key"], ["api-b"]);
    let c = Connections::parse("[linear]\nkind = \"connector\"\nurl = \"https://mcp.linear.app/mcp\"\n").unwrap();
    assert!(c.defines("linear") && !c.defines("claude") && c.kind("claude").is_some());
}

#[test]
fn no_connection_or_suggested_server_takes_a_name_cpt_gives_a_meaning() {
    // Every sign-in's connectors (`chatgpt` included) and cpt's own names: refused in
    // `connections.toml`, and a found server named so is suggested under another name.
    let mut taken: Vec<String> = cpt::hosted::kinds();
    assert!(taken.iter().any(|k| k == "chatgpt"), "{taken:?}");
    taken.extend(cpt::connect::built_in_names().into_iter().map(str::to_owned));
    for name in taken {
        assert!(cpt::connect::reserved(&name), "{name}");
        let e = cpt::connect::Connections::parse(&format!("[{name}]\nkind = \"connector\"\nurl = \"https://mcp.example.com/mcp\"\n")).unwrap_err();
        assert!(e.to_string().contains("cannot be defined"), "{name}: {e}");
        assert_eq!(mcp_find::conn_name(&name), format!("{name}-mcp"));
    }
    assert!(cpt::connect::reserved("chatgpt:Gmail") && !cpt::connect::reserved("chatgpt-mcp") && !cpt::connect::reserved("chatgptx"));
}

#[test]
fn a_remote_connector_without_a_type_is_streamable_http_and_codex_gets_http_headers() {
    use cpt::adapter::{builtin::codex::Codex, Adapter, Rules};
    let def = serde_json::json!({ "url": "https://mcp.example.com/mcp", "type": "http", "headers": { "X-Team": "t1" } });
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let _ = b;
    let v = def.clone();
    let mut servers = serde_json::Map::new();
    servers.insert("r".into(), v);
    let r =
        Rules { compartment: "company-b".into(), agent_home: "/s/b.codex".into(), dir: "/t/b".into(), hook_command: "x".into(), servers, ..Rules::default() };
    let launch = Codex.launch(&r).unwrap();
    let config: toml::Table = toml::from_str(&launch.files.iter().find(|f| f.0.ends_with("config.toml")).unwrap().1).unwrap();
    let s = &config["mcp_servers"]["r"];
    assert_eq!(s["http_headers"]["X-Team"].as_str(), Some("t1"));
    assert!(s.get("headers").is_none() && s.get("type").is_none());
}

#[test]
fn long_names_never_share_one_secret() {
    let h = tempfile::tempdir().unwrap();
    fs::write(
        h.path().join(".claude.json"),
        r#"{ "mcpServers": { "node-repl": { "command": "n", "env": {
        "NODE_REPL_INSTRUCTIONS_USE_CASE_BROWSER": "Use it for the browser, as described at length in the guide",
        "NODE_REPL_INSTRUCTIONS_USE_CASE_CHROME": "Use it for Chrome, as described at length in the guide" } } } }"#,
    )
    .unwrap();
    let f = &mcp_find::local(h.path(), None)[0];
    assert_eq!(f.secrets.len(), 2);
    assert_ne!(f.secrets[0], f.secrets[1]);
    assert!(f.secrets.iter().all(|s| s.len() <= 64 && cpt::secrets::valid_name(s).is_ok()), "{:?}", f.secrets);
    assert!(f.connection.contains("# review: taken as secrets because their values are not plainly safe"), "{}", f.connection);
}

/// Each program's way of writing a server (Codex's `http_headers`, `serverUrl`, a project's
/// own `.mcp.json`) is read, and its secrets become references as with any other.
#[test]
fn each_programs_own_keys_and_a_projects_file_are_read_and_their_secrets_kept_out() {
    let h = tempfile::tempdir().unwrap();
    let w = |p: &std::path::Path, t: &str| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    };
    w(
        &h.path().join(".codex/config.toml"),
        "[mcp_servers.api]\nurl = \"https://api.example.com/mcp\"\n[mcp_servers.api.http_headers]\nAuthorization = \"Bearer SECRETHEADER\"\nX-Team = \"t1\"\n",
    );
    w(&h.path().join(".gemini/settings.json"), r#"{"mcpServers": {"wind": {"serverUrl": "https://w.example/mcp?token=SECRETQUERY"}}}"#);
    let work = tempfile::tempdir().unwrap();
    let inner = work.path().join("sub");
    w(&work.path().join(".mcp.json"), r#"{"mcpServers": {"proj": {"url": "https://p.example/mcp", "headers": {"X-Api-Key": "s3cr3tPASS"}}}}"#);
    fs::create_dir_all(&inner).unwrap();
    let found = mcp_find::local(h.path(), Some(&inner));
    let all = serde_json::to_string(&found).unwrap();
    for s in SECRETS {
        assert!(!all.contains(s), "{s} leaked: {all}");
    }
    let by = |n: &str| found.iter().find(|f| f.name == n).unwrap_or_else(|| panic!("{n} in {all}"));
    let api = by("api");
    assert_eq!((api.source.as_str(), api.transport.as_str(), api.project.as_deref()), ("codex", "http", None));
    assert!(api.connection.contains("Authorization = \"Bearer {secret:api-authorization}\""), "{}", api.connection);
    assert!(api.connection.contains("X-Team = \"t1\""), "{}", api.connection);
    let wind = by("wind");
    assert_eq!((wind.transport.as_str(), wind.target.as_str()), ("http", "https://w.example/mcp"), "serverUrl is HTTP, not Gemini's sse");
    assert!(wind.connection.contains("token={secret:wind-token}"), "{}", wind.connection);
    let proj = by("proj");
    assert_eq!(proj.source, "claude-code");
    assert_eq!(proj.project.as_deref(), Some(work.path().to_string_lossy().as_ref()), "a project's file belongs to its folder");
    assert_eq!(proj.file, work.path().join(".mcp.json"));
    assert!(proj.connection.contains("X-Api-Key = \"{secret:proj-x-api-key}\""), "{}", proj.connection);
}

#[test]
fn a_connectors_hosts_are_checked_and_reach_its_bridge() {
    use cpt::connect::{Connections, Kind};
    let ok = Connections::parse("[browser]\nkind = \"connector\"\ncommand = \"npx\"\nargs = [\"@playwright/mcp\", \"--proxy-server\", \"{proxy}\", \"--output-dir\", \"{work}\", \"--user-data-dir\", \"{secrets}/browser-profile\"]\nhosts = [\"example.co.jp\"]\nreads = [\"browser_snapshot\"]\n").unwrap();
    let Some(Kind::Connector(def)) = ok.kind("browser") else { panic!() };
    let me = cpt::CompartmentId::new("company-b").unwrap();
    let spec = cpt::connect::for_session(
        "browser",
        &def,
        std::path::Path::new("/cfg/secrets/company-b"),
        &me,
        std::path::Path::new("/bin/cpt"),
        &[],
        "r1",
        std::path::Path::new("/tree"),
    )
    .unwrap();
    assert_eq!(spec["env"]["CPT_MCP_HOSTS"], "[\"example.co.jp\"]");
    let args = spec["env"]["CPT_MCP_ARGS"].as_str().unwrap();
    assert!(args.contains("{proxy}") && args.contains("{work}") && args.contains("/cfg/secrets/company-b/browser-profile"), "{args}");

    for (bad, why) in [
        ("command = \"x\"\nhosts = [\"https://example.co.jp\"]", "no host name"),
        ("command = \"x\"\nhosts = []", "at least one"),
        ("url = \"https://mcp.example\"\nhosts = [\"example.co.jp\"]", "cpt starts"),
        ("command = \"x\"\nargs = [\"--proxy-server\", \"{proxy}\"]", "give hosts"),
    ] {
        let e = Connections::parse(&format!("[browser]\nkind = \"connector\"\n{bad}\n")).unwrap_err();
        assert!(e.message.contains(why), "{bad}: {e}");
    }
}

#[test]
fn a_persons_own_connector_is_allowed_by_the_personal_compartment_only() {
    use cpt::connect::Connections;
    let c = Connections::parse("[browser]\nkind = \"connector\"\ncommand = \"cpt-browser\"\npersonal = true\n").unwrap();
    assert!(c.personal.contains("browser"));
    let label = |t: &str| cpt::label::Label::parse(t).unwrap();
    let e = c.resolve(&label("compartment = \"company-b\"\nallow = [\"browser\"]\n")).unwrap_err();
    assert!(e.contains("person's own") && e.contains("self"), "{e}");
    assert!(c.resolve(&label("compartment = \"self\"\npersonal = true\nallow = [\"browser\"]\n")).is_ok());
    assert!(Connections::parse("[browser]\nkind = \"connector\"\ncommand = \"x\"\npersonal = \"yes\"\n").unwrap_err().message.contains("true or false"));
}

/// One wildcard for every tool pattern (`cpt_core::pattern`): a name, `*`, `<start>*` or
/// `*<end>`. What once matched by a literal `*`, or nothing but itself, is refused with the
/// fix, wherever connections.toml writes a pattern.
#[test]
fn a_tool_pattern_means_the_same_everywhere_and_one_that_changed_is_refused() {
    let c = cpt::connect::Connections::parse(
        "[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"*_thread\"]\n[confirm]\n\"claude-ai\" = [\"*\"]\n\
         [gh]\nkind = \"connector\"\ncommand = \"x\"\nreads = [\"get_*\", \"*_list\", \"search\"]\neffects = { \"create_*\" = \"reversible\", \"*_merge\" = \"irreversible\" }\n",
    )
    .unwrap();
    let reads = &c.reads["gh"];
    for (tool, read) in [("get_issue", true), ("repos_list", true), ("search", true), ("searches", false), ("Get_issue", false), ("create_x", false)] {
        assert_eq!(cpt::connect::reads_tool(reads, tool), read, "{tool}");
    }
    assert_eq!(cpt::act::effect_of(&c.effects["gh"], "pr_merge"), Some(cpt::act::Effect::Irreversible));
    assert_eq!(cpt::act::effect_of(&c.effects["gh"], "create_pr"), Some(cpt::act::Effect::Reversible));
    for (bad, at) in [
        ("[gh]\nkind = \"connector\"\ncommand = \"x\"\nreads = [\"**\"]\n", "'gh': reads has \"**\""),
        ("[gh]\nkind = \"connector\"\ncommand = \"x\"\nreads = [\"get*thing\"]\n", "'gh': reads has \"get*thing\""),
        ("[gh]\nkind = \"connector\"\ncommand = \"x\"\nreads = [\"\"]\n", "'gh': reads has \"\""),
        ("[gh]\nkind = \"connector\"\ncommand = \"x\"\neffects = { \"*merge*\" = \"irreversible\" }\n", "'gh': effects has \"*merge*\""),
        ("[gh]\nkind = \"connector\"\ncommand = \"x\"\neffects = { \"\" = \"irreversible\" }\n", "'gh': effects has \"\""),
        ("[reads]\n\"claude-ai:Gmail\" = [\"get_**\"]\n", "reads.claude-ai:Gmail has \"get_**\""),
        ("[confirm]\n\"claude-ai\" = [\"send*mail\"]\n", "confirm.claude-ai has \"send*mail\""),
    ] {
        let e = cpt::connect::Connections::parse(bad).unwrap_err().to_string();
        assert!(e.contains(at) && (e.contains("\"get_*\", \"*_list\"") || e.contains("empty pattern")), "{bad}: {e}");
    }
}
