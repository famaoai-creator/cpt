//! Site procedures: a fixed script bundled with the extension, run once in the bound tab of
//! one site. What a site looks like is in `extension/procedures/`; nothing here names one.
use crate::bridge::Mailbox;
use cpt_client::{now_unix as now, sha256_hex, uuid4 as uuid};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const OP: &str = "run_procedure";
/// How long after it is asked a procedure may still start.
const MAX_AHEAD: i64 = 120;
const MAX_INPUT: usize = 16 * 1024;
/// How long to wait for the page's answer. A step no browser took by then is taken back.
pub const WAIT: Duration = Duration::from_secs(50);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Procedure {
    pub origin: String,
    start: String,
    /// The bundled file with the function to run. Without one, the site is only opened.
    script: Option<String>,
    /// For the side panel: what it is, how it is said when done, and what to do then.
    #[serde(default)]
    label: String,
    #[serde(default)]
    done: String,
    #[serde(default)]
    hint: String,
}

static ALL: LazyLock<BTreeMap<String, Procedure>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../extension/procedures/manifest.json")).expect("bundled procedures"));

/// The hash of the function as the browser holds it (`String(fn)`): an extension that was not
/// reloaded since an update runs its old one, whatever is on the disk.
fn pin(p: &Procedure) -> Option<String> {
    let name = p.script.as_deref()?;
    let bytes = crate::setup::asset(name)?;
    let text = std::str::from_utf8(bytes).ok()?;
    let at = text.find("export async function ")?;
    Some(sha256_hex(text[at + "export ".len()..].trim_end()))
}

pub fn named(name: &str) -> Result<&'static Procedure, String> {
    ALL.get(name).ok_or_else(|| format!("no procedure {name}"))
}

/// What the side panel says of a procedure's step.
pub fn shown(name: &str) -> Option<Value> {
    ALL.get(name).map(|p| json!({ "label": p.label, "done": p.done, "hint": p.hint }))
}

/// Whether `step` is one [`call`] made, for the session on `origin`: checked again by the host
/// when it hands the step out.
pub fn admissible(step: &Value, origin: &str, session_ends: i64, at: i64) -> Result<(), String> {
    let p = named(step["procedure"].as_str().unwrap_or_default())?;
    let expires = step["input"]["expires"].as_i64().unwrap_or_default();
    if step.as_object().map(|m| m.len()) != Some(5) || !step["step_id"].is_string() || !step["input"].is_object() {
        return Err("invalid procedure step".into());
    }
    if p.origin != origin || pin(p).is_none_or(|sha| step["sha256"] != sha) {
        return Err("another site or version of the procedure".into());
    }
    if expires <= at || expires > at.saturating_add(MAX_AHEAD) || expires > session_ends {
        return Err("the procedure's time is over, or too far ahead".into());
    }
    Ok(())
}

/// The connector of one procedure: `prepare` opens its site, `execute` runs it.
pub fn tools(name: &str) -> Result<Vec<Value>, String> {
    let p = named(name)?;
    let any = json!({ "type": "object", "properties": { "reference": { "type": "string", "description": "bcs-... (bridge_open)" }, "expires": { "type": "integer" } }, "required": ["reference", "expires"] });
    let mut tools = vec![json!({ "name": "prepare", "description": format!("Open {} in the control session's browser.", p.start), "inputSchema": any })];
    if p.script.is_some() {
        tools.push(json!({ "name": "execute", "inputSchema": any,
            "description": format!("Irreversible. Run the bundled procedure {name} once in the session's tab on {}. An error means nothing was started; anything else may have been: never call again.", p.origin) }));
    }
    Ok(tools)
}

/// An error says that nothing was started and nothing will be. Whatever may have been
/// started is an answer, never an error.
pub fn call(mb: &Mailbox, name: &str, tool: &str, a: &Value, wait: Duration) -> Result<String, String> {
    let p = named(name)?;
    let at = now();
    let session = mb.control(a["reference"].as_str().unwrap_or_default(), at).map_err(|_| "no_control_session")?;
    if session["origin"] != p.origin.as_str() {
        return Err("another_site".into());
    }
    let expires = a["expires"].as_i64().unwrap_or_default().min(session["expires_unix"].as_i64().unwrap_or_default());
    if expires <= at {
        return Err("expired".into());
    }
    let (step, until) = match (tool, pin(p)) {
        ("prepare", _) => (json!({ "op": "open_tab", "step_id": uuid("s-")?, "url": p.start }), expires.min(at + MAX_AHEAD)),
        ("execute", Some(sha256)) => {
            if a.to_string().len() > MAX_INPUT {
                return Err("input_too_large".into());
            }
            let mut input = a.clone();
            input["expires"] = json!(expires);
            let step = json!({ "op": OP, "step_id": uuid("s-")?, "procedure": name, "sha256": sha256, "input": input });
            admissible(&step, &p.origin, expires, at).map_err(|_| "not_admissible")?;
            (step, expires)
        }
        _ => return Err("no_such_tool".into()),
    };
    let payload = json!({ "session_id": session["session_id"], "lease_id": session["lease_id"], "origin": p.origin,
                          "purpose": session["purpose"], "session_expires_unix": until, "step": step });
    let request = mb.enqueue("control_step", payload, until - at, "cpt:procedure", at)?;
    let id = request["request_id"].as_str().unwrap_or_default();
    if tool == "prepare" {
        return Ok(json!({ "state": "opening", "request": id }).to_string());
    }
    answer(mb, id, wait)
}

fn answer(mb: &Mailbox, id: &str, wait: Duration) -> Result<String, String> {
    let unknown = || Ok(json!({ "state": "unknown", "request": id }).to_string());
    let end = Instant::now() + wait;
    loop {
        // Once it is in the mailbox, not being able to read it says nothing of what ran.
        let Ok(Some(r)) = mb.load(id) else { return unknown() };
        match r["status"].as_str() {
            Some("pending") if Instant::now() >= end => {
                // Under the lock the browser's host takes steps with: one of the two has it.
                return match mb.take_back(id) {
                    Ok(true) => Err("no_browser_took_it".into()),
                    _ => unknown(),
                };
            }
            Some("delivered") if Instant::now() >= end => return unknown(),
            Some("pending" | "delivered") => std::thread::sleep(Duration::from_millis(250)),
            _ if !r["delivered_at"].is_string() => return Err("not_delivered".into()),
            Some("completed") if r["response"]["result"]["outcome"]["state"] == "not_started" => {
                let why = r["response"]["result"]["outcome"]["reason"].as_str().filter(|w| cpt_client::name::ok(w));
                return Err(why.unwrap_or("not_started").into());
            }
            _ => return unknown(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mailbox() -> (tempfile::TempDir, Mailbox, String) {
        let dir = tempfile::tempdir().unwrap();
        let mb = Mailbox::new(dir.path()).unwrap();
        let s = mb.control_open("https://eltax.f-regi.com", "test", 5, now()).unwrap()["session_id"].as_str().unwrap().to_owned();
        (dir, mb, s)
    }

    fn run(mb: &Mailbox, args: Value, wait: Duration) -> Result<String, String> {
        call(mb, "fregi-card", "execute", &args, wait)
    }

    #[test]
    fn a_step_no_browser_took_is_taken_back_and_never_runs() {
        let (_dir, mb, s) = mailbox();
        let args = json!({ "reference": s, "expires": now() + 60 });
        assert_eq!(run(&mb, args, Duration::ZERO), Err("no_browser_took_it".into()));
        assert_eq!(mb.poll(now()).unwrap()["requests"], json!([]));
    }

    /// A browser that takes the one step and answers with `reply`.
    fn answered(reply: Option<Value>) -> Result<String, String> {
        let (_dir, mb, s) = mailbox();
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| run(&mb, json!({ "reference": s, "expires": now() + 60 }), Duration::from_secs(2)));
            let item = loop {
                if let Some(item) = mb.poll(now()).unwrap()["requests"].as_array().and_then(|a| a.first().cloned()) {
                    break item;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            if let Some(mut m) = reply {
                m["request_id"] = item["request_id"].clone();
                mb.respond(&m, now()).unwrap();
            }
            asked.join().unwrap()
        })
    }

    #[test]
    fn only_the_pages_own_word_says_that_nothing_was_started() {
        let of = |outcome: Value| answered(Some(json!({ "status": "completed", "result": { "outcome": outcome } })));
        assert_eq!(of(json!({ "state": "not_started", "reason": "page_mismatch" })), Err("page_mismatch".into()));
        assert_eq!(of(json!({ "state": "not_started", "reason": "番号 1234" })), Err("not_started".into()));
        assert!(of(json!({ "state": "dispatched" })).unwrap().contains("unknown"));
        assert!(answered(Some(json!({ "status": "failed", "error": "the tab went away" }))).unwrap().contains("unknown"));
        assert!(answered(None).unwrap().contains("unknown"), "taken and not answered");
    }

    #[test]
    fn a_procedure_stays_on_its_site_within_its_time_and_version() {
        let (_dir, mb, s) = mailbox();
        let z = Duration::ZERO;
        let other = mb.control_open("https://example.org", "test", 5, now()).unwrap();
        assert_eq!(run(&mb, json!({ "reference": other["session_id"], "expires": now() + 60 }), z), Err("another_site".into()));
        assert_eq!(run(&mb, json!({ "reference": "bogus", "expires": now() + 60 }), z), Err("no_control_session".into()));
        assert_eq!(run(&mb, json!({ "reference": s, "expires": now() - 1 }), z), Err("expired".into()));
        assert_eq!(run(&mb, json!({ "reference": s, "expires": now() + 200 }), z), Err("not_admissible".into()));
        assert_eq!(call(&mb, "eltax-guide", "execute", &json!({}), z), Err("no_control_session".into()));
        assert_eq!(tools("eltax-guide").unwrap().len(), 1);
        assert!(tools("other").is_err());

        let p = named("fregi-card").unwrap();
        let step = json!({ "op": OP, "step_id": "s-1", "procedure": "fregi-card", "sha256": pin(p), "input": { "expires": 60 } });
        assert!(admissible(&step, &p.origin, 100, 0).is_ok());
        for (key, bad) in [("sha256", json!("0".repeat(64))), ("procedure", json!("eltax-guide")), ("input", json!({ "expires": 101 })), ("url", json!("x"))] {
            let mut changed = step.clone();
            changed[key] = bad;
            assert!(admissible(&changed, &p.origin, 100, 0).is_err(), "{key}");
        }
        assert!(admissible(&step, "https://example.org", 100, 0).is_err());
    }
}
