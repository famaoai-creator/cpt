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
        source: Source { exe: "/nonexistent/cpt".into(), root: dir.to_path_buf(), compartments: vec![("company-a".into(), dir.join("a"))], person: None },
        ext: Extensions::default(),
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
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

// Unix: Windows may refuse a rename over a file another rename is replacing at that moment.
#[cfg(unix)]
#[test]
fn two_writes_of_one_file_at_once_leave_one_whole_text_never_a_mix() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("console.toml");
    let texts: Vec<String> = ["a", "b"].iter().map(|c| format!("x = \"{}\"\n", c.repeat(200_000))).collect();
    cpt_console::server::replace_file(&p, &texts[0]).unwrap();
    std::thread::scope(|s| {
        for t in &texts {
            let p = &p;
            s.spawn(move || {
                for _ in 0..20 {
                    cpt_console::server::replace_file(p, t).unwrap();
                }
            });
        }
        // Whoever reads meanwhile reads one whole text.
        for _ in 0..200 {
            let now = std::fs::read_to_string(&p).unwrap();
            assert!(texts.contains(&now), "a half-written or mixed file ({} bytes)", now.len());
        }
    });
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 1, "no temporary file stays: {left:?}");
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

#[test]
fn the_settings_kits_and_voice_modules_are_the_pages_own_and_it_asks_only_for_the_microphone() {
    let d = tempfile::tempdir().unwrap();
    let c = console(d.path());
    let h = host();
    for m in ["/settings.js", "/kits.js", "/voice.js"] {
        let r = handle(&c, KEY, PORT, &req("GET", m, &[(h.0, &h.1)], None));
        assert_eq!((r.status, r.kind), (200, "text/javascript; charset=utf-8"), "{m}");
        let body = String::from_utf8_lossy(&r.body);
        assert!(body.contains("export function"), "{m}");
        // No agent, model or effort is named by the page: they come from cpt.
        assert!(!body.contains("\"claude\"") && !body.contains("\"xhigh\""), "{m}");
    }
    // No browser speech service: the audio goes to this console only.
    let voice = handle(&c, KEY, PORT, &req("GET", "/voice.js", &[(h.0, &h.1)], None));
    assert!(!String::from_utf8_lossy(&voice.body).contains("SpeechRecognition"));
    assert!(cpt_console::server::PERMISSIONS.starts_with("microphone=(self)"));
    assert!(cpt_console::server::PERMISSIONS.contains("camera=()"));
}
