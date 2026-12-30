//! The GUI's server: who it answers, what it serves, and that settings it writes hold.

use cpt_console::config::{self, Config};
use cpt_console::extension::Extensions;
use cpt_console::server::{handle, Request, Response};
use cpt_console::source::Source;
use cpt_console::Console;
use serde_json::{json, Value};
use std::sync::RwLock;

const KEY: &str = "00112233445566778899aabbccddeeff";
const PORT: u16 = 4567;

fn console(dir: &std::path::Path) -> RwLock<Console> {
    let path = dir.join("console.toml");
    std::fs::write(&path, format!("# the person's own note\n{}", config::DEFAULT)).unwrap();
    RwLock::new(Console {
        config: Config::load(&path).unwrap(),
        path,
        source: Source {
            exe: "/nonexistent/cpt".into(),
            root: dir.to_path_buf(),
            compartments: vec![("company-a".into(), dir.join("a"))],
            person: None,
            person_until: None,
            refresh: None,
        },
        ext: Extensions::default(),
        blocked: vec![],
        refreshes: Default::default(),
    })
}

fn req(method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> Request {
    let (path, q) = path.split_once('?').unwrap_or((path, ""));
    Request {
        method: method.into(),
        path: path.into(),
        query: q.split('&').filter(|x| !x.is_empty()).map(|kv| kv.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).unwrap()).collect(),
        headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
    }
}

fn host() -> (&'static str, String) {
    ("Host", format!("127.0.0.1:{PORT}"))
}

#[cfg(unix)]
fn write_executable(path: &std::path::Path, body: String) {
    cpt_client::pinned::write_program(path, &mut body.as_bytes()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn call(c: &RwLock<Console>, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let h = host();
    let r: Response = handle(c, KEY, PORT, &req(method, path, &[(h.0, &h.1), ("X-Cpt-Console", KEY)], body));
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

#[test]
fn only_this_page_on_this_machine() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let h = host();
    // The page itself needs no key, but the right host.
    let r = handle(&c, KEY, PORT, &req("GET", "/", &[(h.0, &h.1)], None));
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains("/app.js"));
    // The kit, as copied (SOURCE.json), and nothing beside it.
    let r = handle(&c, KEY, PORT, &req("GET", "/ui/kyberion-ui.js", &[(h.0, &h.1)], None));
    assert_eq!((r.status, r.kind), (200, "text/javascript; charset=utf-8"));
    let source: serde_json::Value = serde_json::from_str(include_str!("../assets/kyberion-ui/SOURCE.json")).unwrap();
    for (f, sha) in source["files"].as_object().unwrap() {
        if let Some((_, _, body)) = cpt_console::ui_assets::FILES.iter().find(|(n, _, _)| n == f) {
            assert_eq!(sha.as_str().unwrap(), sha256(body), "{f} is as synced: run tools/sync-kyberion-ui.py, do not edit it");
        }
    }
    for p in ["/ui/../src/lib.rs", "/ui/SOURCE.json.bak", "/ui/LICENSE/x"] {
        assert_eq!(handle(&c, KEY, PORT, &req("GET", p, &[(h.0, &h.1)], None)).status, 404, "{p}");
    }
    let r = handle(&c, KEY, PORT, &req("GET", "/", &[("Host", "evil.example:4567")], None));
    assert_eq!(r.status, 403, "another host name (DNS rebinding) is refused");
    // The API needs the key.
    assert_eq!(handle(&c, KEY, PORT, &req("GET", "/api/console", &[(h.0, &h.1)], None)).status, 403);
    assert_eq!(handle(&c, KEY, PORT, &req("GET", "/api/console", &[(h.0, &h.1), ("X-Cpt-Console", "00112233445566778899aabbccddeef0")], None)).status, 403);
    // Another site, even with the key, is refused.
    assert_eq!(
        handle(&c, KEY, PORT, &req("POST", "/api/act", &[(h.0, &h.1), ("X-Cpt-Console", KEY), ("Origin", "https://evil.example")], Some(json!({})))).status,
        403
    );
    let (s, v) = call(&c, "GET", "/api/console", None);
    assert_eq!(s, 200);
    assert_eq!(v["schema"], "cpt.console/1");
    assert_eq!(v["compartments"], json!(["company-a"]));
    assert!(v["panels"].as_array().unwrap().iter().any(|p| p["name"] == "decisions"));
    // A view script that is not declared is not served.
    let r = handle(&c, KEY, PORT, &req("GET", "/views/gantt.js", &[(h.0, &h.1)], None));
    assert_eq!(r.status, 404);
}

#[test]
fn actions_are_checked_again_here() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let act = |a: Value, input: Value| call(&c, "POST", "/api/act", Some(json!({ "action": a, "input": input })));
    // Not a kind of action there is.
    assert_eq!(act(json!({ "kind": "shell", "label": "x", "argv": ["rm", "-rf", "/"] }), json!({})).0, 400);
    // A terminal for a command that is not a person's view.
    let (s, v) = act(json!({ "kind": "terminal", "label": "x", "argv": ["release", "w1"] }), json!({}));
    assert_eq!(s, 409, "{v}");
    // cpt's own decisions are not answered from the console.
    let (s, v) = act(json!({ "kind": "cpt", "label": "x", "argv": ["queue", "answer", "q1", "yes"] }), json!({ "reason": "r" }));
    assert_eq!(s, 409, "{v}");
    // Stopping needs a reason.
    let (s, v) = act(json!({ "kind": "cpt", "label": "x", "argv": ["stop", "run-1", "--reason"] }), json!({ "reason": "  " }));
    assert_eq!(s, 409);
    assert!(v["error"].as_str().unwrap().contains("reason"), "{v}");
    // Answering needs a registered surface.
    let (s, v) = act(json!({ "kind": "answer", "label": "x", "id": "q1", "options": ["yes"] }), json!({ "word": "yes" }));
    assert_eq!(s, 409);
    assert!(v["error"].as_str().unwrap().contains("surface"), "{v}");
}

#[test]
fn a_view_only_console_opens_no_secret_window() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let (s, v) = call(&c, "POST", "/api/secret-setup", Some(json!({ "compartment": "company-a" })));
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("acts for no one"), "{v}");
}

/// The person may take minutes at the window: the console answers and changes meanwhile.
#[cfg(unix)]
#[test]
fn an_open_secret_window_does_not_hold_the_console() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let (exe, open, go) = (d.path().join("cpt"), d.path().join("open"), d.path().join("go"));
    let answer = json!({ "schema": "cpt.secret-setup/1", "compartment": "company-a", "stored": [], "missing": [], "cancelled": true });
    write_executable(
        &exe,
        format!(
            "#!/bin/sh\n: > '{}'\nn=0\nwhile [ ! -e '{}' ] && [ $n -lt 200 ]; do sleep 0.1; n=$((n+1)); done\necho '{answer}'\n",
            open.display(),
            go.display()
        ),
    );
    {
        let mut g = c.write().unwrap();
        g.source.exe = exe;
        g.source.person = Some("test-grant".into());
    }
    std::thread::scope(|t| {
        let asked = t.spawn(|| call(&c, "POST", "/api/secret-setup", Some(json!({ "compartment": "company-a" }))));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !open.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (opened, free) = (open.exists(), c.try_write().is_ok());
        std::fs::write(&go, "").unwrap();
        assert_eq!(asked.join().unwrap(), (200, answer.clone()));
        assert!(opened && free, "opened {opened}, free {free}");
    });
}

#[test]
fn settings_written_from_the_page_hold_and_keep_comments() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let file = d.path().join("console.toml");
    let (s, v) = call(&c, "POST", "/api/settings/value", Some(json!({ "key": "look.theme", "value": "dark" })));
    assert_eq!((s, v["saved"].clone()), (200, json!(true)), "{v}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("# the person's own note") && text.contains("theme = \"dark\""), "{text}");
    assert_eq!(c.read().unwrap().config.look.theme, "dark", "read again after writing");
    // What does not hold is not written.
    let (_, v) = call(&c, "POST", "/api/settings/value", Some(json!({ "key": "look.theme", "value": "neon" })));
    assert_eq!(v["saved"], false);
    assert!(std::fs::read_to_string(&file).unwrap().contains("theme = \"dark\""));
    // Style setting from the page is accepted when valid, refused when unknown.
    let (s, v) = call(&c, "POST", "/api/settings/value", Some(json!({ "key": "look.style", "value": "editorial" })));
    assert_eq!((s, v["saved"].clone()), (200, json!(true)), "{v}");
    assert_eq!(c.read().unwrap().config.look.style, "editorial");
    let (_, v) = call(&c, "POST", "/api/settings/value", Some(json!({ "key": "look.style", "value": "bogus" })));
    assert_eq!(v["saved"], false, "{v}");
    // Only some keys from the page; the rest in the file.
    assert_eq!(call(&c, "POST", "/api/settings/value", Some(json!({ "key": "cpt", "value": "/bin/sh" }))).0, 400);
    // A layout made on the page.
    let l = json!({ "title": "Mine", "columns": 6, "panel": [{ "use": "works", "span": 6, "rows": 2 }, { "use": "decisions", "span": 3 }] });
    let (s, v) = call(&c, "PUT", "/api/layouts/mine", Some(json!({ "layout": l })));
    assert_eq!((s, v["saved"].clone()), (200, json!(true)), "{v}");
    assert_eq!(c.read().unwrap().config.layout["mine"].panel.len(), 2);
    let (_, v) = call(&c, "PUT", "/api/layouts/bad", Some(json!({ "layout": { "columns": 4, "panel": [{ "use": "nope", "span": 9 }] } })));
    assert_eq!(v["saved"], false, "{v}");
    assert!(!c.read().unwrap().config.layout.contains_key("bad"));
    let (_, v) = call(&c, "DELETE", "/api/layouts/mine", None);
    assert_eq!(v["saved"], true);
    assert!(!c.read().unwrap().config.layout.contains_key("mine"));
    // The whole file, as text.
    let (_, v) = call(&c, "PUT", "/api/settings", Some(json!({ "text": "start = \"nowhere\"\n" })));
    assert_eq!(v["saved"], false);
    let (_, v) = call(&c, "GET", "/api/settings", None);
    assert!(v["text"].as_str().unwrap().contains("# the person's own note"));
}

fn sha256(b: &[u8]) -> String {
    cpt_client::sha256_hex(b)
}

#[test]
fn kits_forms_and_voice_ask_cpt_and_act_only_for_the_person() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    // Nothing is adopted or dropped by a console that acts for no one.
    for p in ["/api/kits/adopt", "/api/kits/drop"] {
        let (s, v) =
            call(&c, "POST", p, Some(json!({ "kit": "k", "request": "label", "compartment": "company-a", "intake": "x", "name": "a.txt", "text": "t" })));
        assert_eq!(s, 200);
        assert_eq!(v["saved"], false, "{p}: {v}");
        assert!(v["problems"][0].as_str().unwrap().contains("acts for no one"), "{p}: {v}");
    }
    let (s, v) = call(&c, "PUT", "/api/forms/project-voice", Some(json!({ "values": {} })));
    assert_eq!((s, v["saved"].as_bool()), (200, Some(false)));
    // No form registered: none shown.
    let (s, v) = call(&c, "GET", "/api/forms", None);
    assert_eq!((s, v["items"].as_array().map(Vec::len)), (200, Some(0)));
    // The kits come from cpt; without it, a conflict that says so.
    let (s, _) = call(&c, "GET", "/api/kits?compartment=company-a", None);
    assert_eq!(s, 409);
    // Push-to-talk takes a WAV, and needs the program registered in ext/console.toml.
    let h = host();
    let wav = |kind: &str| {
        let mut r = req("POST", "/api/voice", &[(h.0, &h.1), ("X-Cpt-Console", KEY), ("Content-Type", kind)], None);
        r.body = b"RIFF....WAVE".to_vec();
        handle(&c, KEY, PORT, &r)
    };
    assert_eq!(wav("text/plain").status, 400);
    let r = wav("audio/wav");
    assert_eq!(r.status, 409);
    assert!(String::from_utf8_lossy(&r.body).contains("no voice program"));
}

#[cfg(unix)]
#[test]
fn a_compartment_is_made_through_cpt_new_as_the_person() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let body = json!({ "name": "company-b", "until": "2027-01-01", "grace": "3d", "end": "close" });
    let (_, v) = call(&c, "POST", "/api/compartments", Some(body.clone()));
    assert_eq!(v["saved"], false, "a view-only console cannot make one: {v}");
    assert!(v["problems"][0].as_str().unwrap().contains("acts for no one"), "{v}");

    let log = d.path().join("args");
    let exe = d.path().join("cpt");
    write_executable(&exe, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\nprintf '%s\\n' {}\n", log.display(), d.path().join("company-b").display()));
    {
        let mut g = c.write().unwrap();
        g.source.exe = exe;
        g.source.person = Some("test-grant".into());
    }
    let (s, v) = call(&c, "POST", "/api/compartments", Some(body));
    assert_eq!((s, v["saved"].clone()), (200, json!(true)), "{v}");
    let args = std::fs::read_to_string(&log).unwrap();
    assert_eq!(args.lines().take(8).collect::<Vec<_>>(), ["new", "company-b", "--until", "2027-01-01", "--grace", "3d", "--end", "close"], "{args}");
    assert!(args.lines().skip(8).any(|l| l == "show" || l == "console"), "the console reads its state again: {args}");
    let (_, v) = call(&c, "POST", "/api/compartments", Some(json!({"name":"self","personal":true})));
    assert_eq!(v["saved"], true);
    assert!(std::fs::read_to_string(&log).unwrap().contains("new\nself\n--personal\n"));
}

#[test]
fn a_grant_that_ended_is_said_and_nothing_is_offered_on_it() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let now = cpt_client::now_unix() as u64;
    let who = |until: Option<u64>| {
        {
            let mut g = c.write().unwrap();
            g.source.person = Some("test-grant".into());
            g.source.person_until = until;
        }
        let (_, v) = call(&c, "GET", "/api/console", None);
        (v["person"].clone(), v["person_ended"].clone(), v["person_until"].clone())
    };
    assert_eq!(who(Some(now + 600)), (json!(true), json!(false), json!(now + 600)));
    assert_eq!(who(Some(now - 1)), (json!(false), json!(true), json!(now - 1)));
    let (_, v) = call(&c, "PUT", "/api/operator/file", Some(json!({ "file": "models.toml", "text": "" })));
    assert_eq!(v["saved"], false, "{v}");
    // A cpt that did not say when it ends: cpt itself refuses once it has.
    assert_eq!(who(None), (json!(true), json!(false), Value::Null));
}

#[cfg(unix)]
#[test]
fn accepting_extensions_reads_cpts_state_again() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let log = d.path().join("args");
    let exe = d.path().join("cpt");
    write_executable(&exe, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\nprintf '%s\\n' '{{}}'\n", log.display()));
    {
        let mut g = c.write().unwrap();
        g.source.exe = exe;
        g.source.person = Some("test-grant".into());
    }
    let (s, v) = call(&c, "POST", "/api/act", Some(json!({ "action": { "kind": "person", "label": "承認", "argv": ["ext", "accept"] }, "input": {} })));
    assert_eq!(s, 200, "{v}");
    let args = std::fs::read_to_string(&log).unwrap();
    assert_eq!(args.lines().take(2).collect::<Vec<_>>(), ["ext", "accept"], "{args}");
    assert!(args.lines().skip(2).any(|l| l == "show" || l == "console"), "the running console does not keep the state from before the accept: {args}");
}

#[test]
fn the_settings_kits_and_voice_modules_are_the_pages_own_and_it_asks_only_for_the_microphone() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let h = host();
    for m in ["/accept.js", "/settings.js", "/kits.js", "/voice.js", "/explore.js", "/grade.js", "/triage.js", "/review.js", "/request.js", "/gadget.js"] {
        let r = handle(&c, KEY, PORT, &req("GET", m, &[(h.0, &h.1)], None));
        assert_eq!((r.status, r.kind), (200, "text/javascript; charset=utf-8"), "{m}");
        let body = String::from_utf8_lossy(&r.body);
        assert!(body.contains("export function") || body.contains("export async function"), "{m}");
        // No agent, model or effort is named by the page: they come from cpt.
        assert!(!body.contains("\"claude\"") && !body.contains("\"xhigh\""), "{m}");
        if m == "/settings.js" {
            assert!(body.contains("/api/compartments"), "compartment creation is wired through cpt: {m}");
            assert!(body.contains("/api/guide") && body.contains("guide.manual"));
            assert!(body.contains("start-step"), "the first-run order is on the home page: {m}");
        }
    }
    // Pulse and triage require the key and return their schemas.
    assert_eq!(handle(&c, KEY, PORT, &req("GET", "/api/pulse", &[(h.0, &h.1)], None)).status, 403);
    assert_eq!(handle(&c, KEY, PORT, &req("GET", "/api/triage", &[(h.0, &h.1)], None)).status, 403);
    let (s, v) = call(&c, "GET", "/api/pulse", None);
    assert_eq!((s, v["schema"].as_str()), (200, Some("cpt.console-pulse/1")), "{v}");
    let (s, v) = call(&c, "GET", "/api/triage", None);
    assert_eq!((s, v["schema"].as_str()), (200, Some("cpt.console-triage/1")), "{v}");
    // No browser speech service: the audio goes to this console only.
    let voice = handle(&c, KEY, PORT, &req("GET", "/voice.js", &[(h.0, &h.1)], None));
    assert!(!String::from_utf8_lossy(&voice.body).contains("SpeechRecognition"));
    assert!(cpt_console::server::PERMISSIONS.starts_with("microphone=(self)"));
    assert!(cpt_console::server::PERMISSIONS.contains("camera=()"));
}

#[test]
fn what_a_person_wants_done_is_asked_of_cpt_and_started_only_for_them() {
    use cpt_console::ask;
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    // The first line is the request, the rest the file's bytes as they are.
    let (a, file) = ask::request(b"{\"what\":\"minutes\",\"file\":\"a.txt\"}\none\ntwo\xff").unwrap();
    assert_eq!((a.what.as_str(), a.file.as_deref(), file), ("minutes", Some("a.txt"), &b"one\ntwo\xff"[..]));
    assert_eq!(ask::request(b"{\"what\":\"minutes\"}").unwrap().1, b"");
    assert!(ask::request(b"{\"what\":\"x\",\"shell\":true}\n").is_err());
    assert!(ask::request(format!("{{\"what\":\"{}\"}}", "a".repeat(20_000)).as_bytes()).is_err());
    // A name that is a path is refused before cpt is asked; without cpt, a plan is a conflict.
    let (s, v) = call(&c, "POST", "/api/do", Some(json!({ "what": "minutes", "file": "../a.txt" })));
    assert!(s == 409 && v["error"].as_str().unwrap().contains("plain file name"), "{v}");
    assert_eq!(call(&c, "POST", "/api/do", Some(json!({ "what": "minutes" }))).0, 409);
    // A console that acts for no one starts nothing.
    let (s, v) = call(&c, "POST", "/api/do", Some(json!({ "what": "minutes", "apply": "0" })));
    assert_eq!((s, v["saved"].as_bool()), (200, Some(false)));
    assert!(v["problems"][0].as_str().unwrap().contains("acts for no one"), "{v}");
}

#[test]
fn an_older_settings_file_is_offered_the_tabs_by_purpose_and_keeps_the_persons_own() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let old = include_str!("../src/layouts-before.toml").replace("title = \"決定\"", "title = \"うちの決定\"");
    let (s, v) = call(&c, "PUT", "/api/settings", Some(json!({ "text": old })));
    assert!(s == 200 && v["saved"] == true, "{v}");
    let (_, v) = call(&c, "GET", "/api/console", None);
    assert_eq!(v["layouts_behind"], json!(["delegate", "grow", "watch"]));
    let (s, v) = call(&c, "POST", "/api/layouts/standard", Some(json!({})));
    assert!(s == 200 && v["saved"] == true, "{v}");
    let (_, v) = call(&c, "GET", "/api/console", None);
    assert_eq!(v["layouts_behind"], json!([]));
    assert_eq!(v["config"]["tabs"], json!(["today", "desk", "work", "agenda", "delegate", "grow", "watch", "decisions"]));
    assert_eq!(v["config"]["layout"]["decisions"]["title"], "うちの決定");
}

#[test]
fn health_says_only_whether_the_console_answers_and_needs_the_key() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let h = host();
    assert_eq!(call(&c, "GET", "/api/health", None), (200, json!({ "ok": true })));
    assert_eq!(handle(&c, KEY, PORT, &req("GET", "/api/health", &[(h.0, &h.1)], None)).status, 403, "as every /api/ path, not without the key");
}

#[test]
fn a_console_left_closed_by_a_failed_request_says_to_restart_it() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let _ = std::thread::scope(|s| {
        s.spawn(|| {
            let _held = c.write().unwrap();
            panic!("a request fails while it holds the console");
        })
        .join()
    });
    let (status, v) = call(&c, "GET", "/api/health", None);
    assert_eq!(status, 503);
    assert!(v["error"].as_str().unwrap().contains("restart cpt-console"), "{v}");
    let (status, v) = call(&c, "GET", "/api/console", None);
    assert_eq!(status, 500);
    assert!(v["error"].as_str().unwrap().contains("restart cpt-console"), "{v}");
}

#[test]
fn a_connection_over_the_limit_is_answered_503_instead_of_dropped() {
    use std::io::Read;
    let d = tempfile::tempdir().unwrap();
    let server = cpt_console::server::Server::bind(console(d.path()).into_inner().unwrap(), 0).unwrap();
    let port = server.port();
    std::thread::spawn(move || server.serve());
    // Connections that say nothing hold their places (until the read timeout).
    let held: Vec<std::net::TcpStream> = (0..64).map(|_| std::net::TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    // Each is counted once it is accepted: wait until the next one is over the limit.
    let mut answer = String::new();
    for _ in 0..50 {
        let mut over = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        over.set_read_timeout(Some(std::time::Duration::from_millis(200))).unwrap();
        answer.clear();
        let _ = over.read_to_string(&mut answer);
        if !answer.is_empty() {
            break;
        }
    }
    assert!(answer.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "{answer:?}");
    assert!(answer.ends_with("{\"error\":\"too many connections at once: try again\"}"), "{answer:?}");
    drop(held);
}

#[test]
fn connector_discovery_and_edits_require_the_operator_console() {
    let dir = tempfile::tempdir().unwrap();
    let c = console(dir.path());
    for action in ["doctor", "setup", "remove"] {
        let (status, _) = call(&c, "POST", "/api/connector-setup", Some(json!({"action":action,"compartment":"company-a","names":["notes"]})));
        assert_eq!(status, 409);
    }
}

#[cfg(unix)]
#[test]
fn an_applied_connector_change_reads_cpts_state_again_and_a_preview_does_not() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let log = d.path().join("args");
    let exe = d.path().join("cpt");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\ncase \"$*\" in *--apply*) a=true;; *) a=false;; esac\nprintf '{{\"schema\":\"cpt.connector-setup/1\",\"applied\":%s}}\\n' $a\n",
        log.display()
    );
    write_executable(&exe, script);
    {
        let mut g = c.write().unwrap();
        g.source.exe = exe;
        g.source.person = Some("test-grant".into());
    }
    let mut body = json!({ "action": "setup", "compartment": "company-a", "names": ["notes"] });
    let (s, v) = call(&c, "POST", "/api/connector-setup", Some(body.clone()));
    assert_eq!((s, v["applied"].clone()), (200, json!(false)), "{v}");
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().collect::<Vec<_>>(), ["connectors", "setup", "company-a", "notes"]);
    body["plan"] = json!("a".repeat(64));
    let (s, v) = call(&c, "POST", "/api/connector-setup", Some(body));
    assert_eq!((s, v["applied"].clone()), (200, json!(true)), "{v}");
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.lines().skip(10).any(|l| l == "show" || l == "console"), "connections.toml may now wait for accept: {args}");
}

#[test]
fn a_tree_that_does_not_match_the_configuration_is_said_with_where_the_configuration_is() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    assert!(c.read().unwrap().problems().is_empty(), "{:?}", c.read().unwrap().problems());
    let mut g = c.write().unwrap();
    g.blocked = vec!["compartment 'a' allows 'x', which connections.toml does not define".into()];
    let p = g.problems();
    assert_eq!(p.len(), 2, "{p:?}");
    assert!(p[0].contains(cpt_client::env::CONFIG_DIR) && p[0].contains(&g.path.display().to_string()), "{p:?}");
    assert_eq!(p[1], g.blocked[0]);
}
