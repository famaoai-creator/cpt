//! Running in the person's own browser, the two ways the extension knows:
//!
//! * **A recording the person made and reviewed** (side panel → run): the person's
//!   step-by-step approval in the panel is the consent. The host checks the recording,
//!   gives a short lease naming the risky steps it covers (by hash), may extend it once
//!   for an MFA prompt, and keeps the receipt. Saved recordings are listed to self's
//!   sessions.
//! * **A self session's steps** (`control_step`): the session opens a control session
//!   for one site, then each step is a tool call: looking is a read; ordinary steps and
//!   risky ones are declared effects, so cpt's write decision (a rule or the person)
//!   comes before any step reaches the mailbox. The extension runs a step on arrival.
use crate::bridge::{origin_of, prefix, Mailbox};
use cpt_client::{hex, random_bytes as random, rfc3339_unix as iso, uuid4 as uuid};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// What a recording may hold (the extension's operation policy, and its navigation marks).
pub const SAFE_OPS: [&str; 14] = [
    "snapshot",
    "screenshot",
    "extract_text_ref",
    "list_tabs",
    "open_tab",
    "select_tab",
    "click_ref",
    "click_if_present",
    "fill_ref",
    "select_ref",
    "press_ref",
    "wait_for_ref",
    "submit_form",
    "sensitive_input_omitted",
];
pub const HIGH_RISK_OPS: [&str; 7] = ["submit_form", "upload_file", "download_file", "delete", "purchase", "credential_submit", "settings_change"];
const LEASE_SECS: i64 = 10 * 60;
const MAX_ACTIONS: usize = 500;
const MAX_ARTIFACT: usize = 8 * 1024 * 1024;

/// What a session may ask for, by tool.
pub const LOOK_OPS: [&str; 3] = ["snapshot", "screenshot", "list_tabs"];
pub const STEP_OPS: [&str; 10] =
    ["open_tab", "navigate", "select_tab", "click_ref", "click_if_present", "fill_ref", "select_ref", "press_ref", "wait_for_ref", "extract_text_ref"];
/// Risky steps a session may ask for (no file uploads and no credentials from a session).
pub const COMMIT_OPS: [&str; 5] = ["submit_form", "delete", "purchase", "settings_change", "download_file"];

/// The hash the extension checks before a risky step (`actionHash` in background.js).
pub fn action_hash(a: &Value) -> String {
    let mut o = serde_json::Map::new();
    for k in ["action_id", "op", "target", "variable", "selection"] {
        if let Some(v) = a.get(k) {
            o.insert(k.into(), v.clone());
        }
    }
    cpt_client::sha256_hex(cpt_client::canonical_json(&Value::Object(o)))
}

fn plain_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(|r| !r.is_empty() && r.len() <= 80 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// The actions the person approved in the review (never an omitted sensitive input).
fn approved(rec: &Value) -> Vec<&Value> {
    // The last decision on each step counts (as in the extension).
    let mut last: std::collections::BTreeMap<&str, &Value> = std::collections::BTreeMap::new();
    for d in rec["review"]["decisions"].as_array().into_iter().flatten() {
        if let Some(id) = d["action_id"].as_str() {
            last.insert(id, &d["status"]);
        }
    }
    let ok: Vec<&str> = last.into_iter().filter(|(_, s)| *s == "approved").map(|(id, _)| id).collect();
    rec["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["op"] != "sensitive_input_omitted" && a["action_id"].as_str().is_some_and(|id| ok.contains(&id)))
        .collect()
}

/// A reviewed recording and the session asking for it, checked. Answers the origin.
pub fn check(rec: &Value, session: Option<&Value>) -> Result<String, Vec<String>> {
    let mut e = Vec::new();
    let id = rec["recording_id"].as_str().unwrap_or_default();
    if !plain_id(id, "REC-") {
        e.push("recording_id: REC-<id>".to_owned());
    }
    let origin = rec["tab"]["origin"].as_str().and_then(origin_of);
    if origin.is_none() || origin.as_deref() != rec["tab"]["origin"].as_str() {
        e.push("the recording's tab origin: http(s)://host".to_owned());
    }
    if rec["review"]["status"] != "approved" {
        e.push("the recording is not approved in review".to_owned());
    }
    let actions = rec["actions"].as_array().map(Vec::as_slice).unwrap_or_default();
    if actions.is_empty() || actions.len() > MAX_ACTIONS {
        e.push(format!("actions: 1 to {MAX_ACTIONS}"));
    }
    for a in actions {
        let op = a["op"].as_str().unwrap_or_default();
        if !a["action_id"].as_str().is_some_and(|i| plain_id(i, "step-")) {
            e.push("an action without its step-<id>".to_owned());
        } else if !(SAFE_OPS.contains(&op) || HIGH_RISK_OPS.contains(&op) || op == "navigate") {
            e.push(format!("operation {op:?} is not one the bridge runs"));
        } else if op == "navigate" && !a["navigation"]["to_origin"].as_str().is_some_and(|o| origin_of(o).as_deref() == Some(o)) {
            e.push("a navigation names its http(s) origin".to_owned());
        }
    }
    if approved(rec).is_empty() {
        e.push("no step is approved".to_owned());
    }
    if let Some(s) = session {
        if s["kind"] != "browser-extension-session.v1" || s["recording_id"].as_str() != Some(id) {
            e.push("the session is not for this recording".to_owned());
        }
        if s["origin"].as_str() != origin.as_deref() {
            e.push("the session's origin is not the recording's".to_owned());
        }
        let ops: Vec<&str> = approved(rec).iter().filter_map(|a| a["op"].as_str()).collect();
        for o in s["requested_operations"].as_array().into_iter().flatten() {
            if !o.as_str().is_some_and(|o| ops.contains(&o)) {
                e.push(format!("the session asks for {o}, which no approved step does"));
            }
        }
    }
    match (e.is_empty(), origin) {
        (true, Some(o)) => Ok(o),
        _ => Err(e),
    }
}

impl Mailbox {
    fn sub(&self, d: &str) -> Result<PathBuf, (&'static str, String)> {
        let p = self.dir.join(d);
        crate::bridge::private_dir(&p).map_err(|e| ("internal", e))?;
        Ok(p)
    }

    /// Whether a control step in the mailbox is one a session's tool made: its control
    /// session is open, the lease is that session's, the operation is one the tools offer,
    /// and it stays on the session's site.
    pub fn admissible(&self, p: &Value, at: i64) -> Result<(), String> {
        let s = self.control(p["session_id"].as_str().unwrap_or_default(), at)?;
        if p["lease_id"] != s["lease_id"] || p["origin"] != s["origin"] {
            return Err("not its control session's lease or site".into());
        }
        let step = &p["step"];
        let op = step["op"].as_str().unwrap_or_default();
        if op == "tax_payment" {
            let deadline = validate_payment(s["origin"].as_str().unwrap_or_default(), &step["payment"], at)?;
            if step.as_object().map(|m| m.len()) != Some(3)
                || !step["step_id"].is_string()
                || step["payment"].as_object().map(|m| m.len()) != Some(5)
                || deadline > s["expires_unix"].as_i64().unwrap_or_default()
            {
                return Err("invalid payment step".into());
            }
        } else if !(LOOK_OPS.contains(&op) || STEP_OPS.contains(&op) || COMMIT_OPS.contains(&op)) {
            return Err(format!("{op:?} is not a step a session may ask for"));
        }
        if !step["file"].is_null() || !step["secret_name"].is_null() {
            return Err("no files and no secrets in a session's step".into());
        }
        if let Some(u) = step["url"].as_str() {
            if origin_of(u).as_deref() != s["origin"].as_str() {
                return Err(format!("{u} is not on the session's site"));
            }
        }
        Ok(())
    }

    /// Clear what has had its time: files of control steps after a week, leases after a
    /// week, receipts after 90 days, ended control sessions, unused pairing tickets.
    /// Reuse the control directory scan for the panel, keeping leases inside the host.
    pub fn prune_and_list(&self, at: i64) -> (Vec<Value>, bool) {
        let mut sessions = Vec::new();
        let mut incomplete = false;
        let old =
            |p: &Path, days: u64| p.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|e| e.as_secs() > days * 86_400);
        for (d, days) in [("artifacts", 7), ("runs", 7), ("receipts", 90)] {
            for e in std::fs::read_dir(self.dir.join(d)).into_iter().flatten().flatten() {
                if old(&e.path(), days) {
                    let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
                }
            }
        }
        for d in ["control", "inspections"] {
            for e in std::fs::read_dir(self.dir.join(d)).into_iter().flatten().flatten() {
                let Ok(text) = cpt_client::files::read_text_at_most(&e.path(), 4 * 1024 * 1024) else {
                    incomplete |= d == "control";
                    continue;
                };
                let v = serde_json::from_str::<Value>(&text).unwrap_or_default();
                let end = v["expires_unix"].as_i64().unwrap_or(0);
                if end.saturating_add(600) < at {
                    let _ = std::fs::remove_file(e.path());
                } else if d == "control" && end > at {
                    let id = v["session_id"].as_str().unwrap_or_default();
                    let origin = v["origin"].as_str().unwrap_or_default();
                    if sessions.len() >= 20
                        || self.control_path(id).ok().as_ref() != Some(&e.path())
                        || origin.len() > 512
                        || origin_of(origin).as_deref() != Some(origin)
                        || end > at + 3600
                    {
                        incomplete = true;
                        continue;
                    }
                    sessions.push(json!({"session_id": id, "origin": origin, "expires_at": iso(end),
                        "purpose": prefix(v["purpose"].as_str().unwrap_or_default(), 500)}));
                }
            }
        }
        sessions.sort_by(|a, b| a["session_id"].as_str().cmp(&b["session_id"].as_str()));
        (sessions, incomplete)
    }

    /// The person runs their reviewed recording: a lease for ten minutes.
    pub fn lease(&self, m: &Value, at: i64) -> Result<Value, (&'static str, String)> {
        let rec = &m["recording"];
        let origin = check(rec, Some(&m["session"])).map_err(|e| ("blocked", e.join("; ")))?;
        if m["session"]["mode"] != "execute" {
            return Err(("invalid_input", "a lease is for mode execute".into()));
        }
        let hashes: Vec<String> = approved(rec).into_iter().filter(|a| a["op"].as_str().is_some_and(|o| HIGH_RISK_OPS.contains(&o))).map(action_hash).collect();
        let id = uuid("lease-").map_err(|e| ("internal", e))?;
        let lease = json!({ "lease_id": id, "issued_at": iso(at), "expires_at": iso(at + LEASE_SECS), "origin": origin, "approved_step_hashes": hashes });
        let run = json!({ "lease": lease, "recording_id": rec["recording_id"], "origin": origin, "steps": approved(rec).len(), "expires_unix": at + LEASE_SECS, "extended": false });
        Mailbox::write(&self.sub("runs")?.join(format!("{id}.json")), &run).map_err(|e| ("internal", e))?;
        Ok(json!({ "ok": true, "status": "authorized", "lease": lease }))
    }

    fn run(&self, lease_id: &str) -> Result<(PathBuf, Value), (&'static str, String)> {
        if !plain_id(lease_id, "lease-") {
            return Err(("invalid_input", "no lease id".into()));
        }
        let p = self.sub("runs")?.join(format!("{lease_id}.json"));
        let v = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or(("not_found", format!("no lease {lease_id}")))?;
        Ok((p, v))
    }

    /// An MFA prompt mid-run: ten more minutes, once, for a lease still valid.
    pub fn extend(&self, m: &Value, at: i64) -> Result<Value, (&'static str, String)> {
        let (p, mut run) = self.run(m["lease"]["lease_id"].as_str().unwrap_or_default())?;
        if run["recording_id"] != m["recording"]["recording_id"] {
            return Err(("invalid_input", "the lease is for another recording".into()));
        }
        if run["expires_unix"].as_i64().unwrap_or(0) <= at {
            return Err(("expired", "the lease has expired: run again".into()));
        }
        if run["extended"] == true {
            return Err(("terminal", "a lease is extended once".into()));
        }
        run["expires_unix"] = json!(at + LEASE_SECS);
        run["lease"]["expires_at"] = json!(iso(at + LEASE_SECS));
        run["extended"] = json!(true);
        Mailbox::write(&p, &run).map_err(|e| ("internal", e))?;
        Ok(json!({ "ok": true, "status": "extended", "lease": run["lease"] }))
    }

    /// What a run did, kept with its lease.
    pub fn receipt(&self, m: &Value, at: i64) -> Result<Value, (&'static str, String)> {
        let r = &m["receipt"];
        let id = r["receipt_id"].as_str().unwrap_or_default();
        if r["kind"] != "browser-extension-receipt.v1" || !plain_id(id, "RCP-") {
            return Err(("invalid_input", "a browser-extension-receipt.v1 with its RCP- id".into()));
        }
        let (p, mut run) = self.run(r["lease_id"].as_str().unwrap_or_default())?;
        if run["recording_id"] != r["recording_id"] || run["receipt"].is_string() {
            return Err(("invalid_input", "the receipt is not this lease's, or the lease has one".into()));
        }
        if r.to_string().len() > 256 * 1024 {
            return Err(("too_large", "a receipt is at most 256 KiB".into()));
        }
        let mut kept = r.clone();
        kept["received_at"] = json!(iso(at));
        Mailbox::write(&self.sub("receipts")?.join(format!("{id}.json")), &kept).map_err(|e| ("internal", e))?;
        run["receipt"] = json!(id);
        Mailbox::write(&p, &run).map_err(|e| ("internal", e))?;
        Ok(json!({ "ok": true, "status": "recorded", "receipt_id": id }))
    }

    /// A reviewed recording kept for the person's sessions to see.
    pub fn save_recording(&self, m: &Value, at: i64) -> Result<Value, (&'static str, String)> {
        let rec = &m["recording"];
        check(rec, None).map_err(|e| ("invalid_input", e.join("; ")))?;
        if rec.to_string().len() > 1024 * 1024 {
            return Err(("too_large", "a recording is at most 1 MiB".into()));
        }
        let id = rec["recording_id"].as_str().unwrap_or_default();
        let mut kept = rec.clone();
        kept["saved_at"] = json!(iso(at));
        Mailbox::write(&self.sub("recordings")?.join(format!("{id}.json")), &kept).map_err(|e| ("internal", e))?;
        Ok(json!({ "ok": true, "status": "saved", "recording_ref": format!("recordings/{id}.json") }))
    }

    /// A file a control step made (a screenshot, a download), beside the mailbox.
    pub fn artifact(&self, m: &Value) -> Result<Value, (&'static str, String)> {
        let id = m["request_id"].as_str().unwrap_or_default();
        let r = self.load(id).map_err(|e| ("invalid_input", e))?.ok_or(("not_found", format!("no request {id}")))?;
        if r["request_kind"] != "control_step" || !matches!(r["status"].as_str(), Some("pending" | "delivered")) {
            return Err(("invalid_input", "files are for an open control step".into()));
        }
        let ext = match m["mime"].as_str().unwrap_or_default() {
            "image/jpeg" => "jpg",
            "image/png" => "png",
            "application/pdf" => "pdf",
            "text/plain" => "txt",
            "text/csv" => "csv",
            _ => "bin",
        };
        let name: String = m["name"].as_str().unwrap_or("artifact").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(48).collect();
        let name = if name.is_empty() { "artifact".to_owned() } else { name };
        let data = crate::cdp::base64(m["data_b64"].as_str().unwrap_or_default()).map_err(|_| ("invalid_input", "data_b64 is not base64".to_owned()))?;
        if data.is_empty() || data.len() > MAX_ARTIFACT {
            return Err(("too_large", format!("a file is 1 byte to {} MiB", MAX_ARTIFACT / 1024 / 1024)));
        }
        let dir = self.sub("artifacts")?.join(id);
        std::fs::create_dir_all(&dir).map_err(|e| ("internal", e.to_string()))?;
        let file = dir.join(format!("{name}-{}.{ext}", hex(&random(8).map_err(|e| ("internal", e))?)));
        // Random only chooses the final name; creation still refuses to clobber, and the
        // file appears whole (no partial artifact is left to copy).
        cpt_client::files::create_new(&file, &data).map_err(|e| ("internal", e.to_string()))?;
        Ok(json!({ "ok": true, "name": name, "path": file, "mime": m["mime"], "bytes": data.len() }))
    }

    // --- control sessions ---

    fn control_path(&self, id: &str) -> Result<PathBuf, String> {
        let ok = id.strip_prefix("bcs-").is_some_and(|u| u.len() == 36 && u.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        if !ok {
            return Err(format!("{id:?} is no control session (bcs-...)"));
        }
        let d = self.dir.join("control");
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(d.join(format!("{id}.json")))
    }

    pub fn control_open(&self, origin: &str, purpose: &str, minutes: i64, at: i64) -> Result<Value, String> {
        let s = json!({ "session_id": uuid("bcs-")?, "lease_id": uuid("lcs-")?, "origin": origin, "purpose": prefix(purpose, 500),
                        "opened_at": iso(at), "expires_unix": at + minutes.clamp(1, 60) * 60 });
        Mailbox::write(&self.control_path(s["session_id"].as_str().unwrap_or_default())?, &s)?;
        Ok(s)
    }

    pub fn control(&self, id: &str, at: i64) -> Result<Value, String> {
        let p = self.control_path(id)?;
        let s: Value =
            std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| format!("no control session {id} (closed?)"))?;
        if s["expires_unix"].as_i64().unwrap_or(0) <= at {
            let _ = std::fs::remove_file(&p);
            return Err(format!("control session {id} has ended: open another"));
        }
        Ok(s)
    }

    pub fn control_close(&self, id: &str) -> Result<(), String> {
        std::fs::remove_file(self.control_path(id)?).map_err(|_| format!("no control session {id}"))
    }
}

pub fn validate_payment(origin: &str, a: &Value, at: i64) -> Result<i64, String> {
    let expires = a["expires"].as_i64().unwrap_or_default();
    let tax = a["tax_yen"].as_u64().ok_or("tax_yen")?;
    let fee = a["fee_yen"].as_u64().ok_or("fee_yen")?;
    if origin != "https://eltax.f-regi.com"
        || !a["bill_sha256"].as_str().is_some_and(cpt_client::is_sha256)
        || !(1..10_000_000).contains(&tax)
        || fee > 1_000_000
        || a["total_yen"] != tax + fee
        || expires <= at
        || expires > at.saturating_add(120)
    {
        return Err("invalid payment target, quote or expiry".into());
    }
    Ok(expires)
}

/// A session's step, checked against its tool's operations and its session's site.
pub fn step(ops: &[&str], origin: &str, a: &Value) -> Result<Value, String> {
    let op = a["op"].as_str().unwrap_or_default();
    if !ops.contains(&op) {
        let hint = if COMMIT_OPS.contains(&op) {
            " (steps hard to take back go through bridge_commit)"
        } else if LOOK_OPS.contains(&op) {
            " (looking goes through bridge_look)"
        } else {
            ""
        };
        return Err(format!("op {op:?}: one of {}{hint}", ops.join(", ")));
    }
    let mut s = json!({ "step_id": format!("s-{}", hex(&random(6)?)), "op": op });
    if let Some(url) = a["url"].as_str().filter(|u| !u.is_empty()) {
        if origin_of(url).as_deref() != Some(origin) {
            return Err(format!("{url}: the session stays on {origin}"));
        }
        s["url"] = json!(url);
    } else if op == "navigate" {
        return Err("navigate needs a url on the session's site".into());
    }
    if let Some(r) = a["ref"].as_str() {
        if r.is_empty() || r.len() > 40 || !r.chars().all(|c| c.is_ascii_alphanumeric() || "_:-".contains(c)) {
            return Err(format!("ref {r:?}: one from bridge_look snapshot"));
        }
        s["ref"] = json!(r);
    } else if op.ends_with("_ref") || matches!(op, "click_if_present" | "submit_form" | "delete" | "purchase" | "settings_change" | "download_file") {
        return Err(format!("{op} needs a ref from bridge_look snapshot"));
    }
    if op == "select_tab" {
        s["tab_id"] = json!(a["tab_id"].as_i64().ok_or("select_tab needs tab_id (bridge_look list_tabs)")?);
    }
    for (k, n) in [("value", 2000), ("key", 30), ("text", 200), ("role", 40), ("name", 200)] {
        if let Some(v) = a[k].as_str() {
            if v.chars().count() > n {
                return Err(format!("{k}: {n} characters at most"));
            }
            s[k] = json!(v);
        }
    }
    if op == "fill_ref" && s["value"].is_null() {
        return Err("fill_ref needs a value".into());
    }
    if let Some(c) = a["checked"].as_bool() {
        s["checked"] = json!(c);
    }
    Ok(s)
}

/// Saved recordings and the last receipts, newest first.
pub fn history(mb: &Mailbox) -> Value {
    let read = |d: &str| -> Vec<Value> {
        let mut v: Vec<Value> = std::fs::read_dir(mb.dir.join(d))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect();
        v.sort_by(|a: &Value, b: &Value| b["saved_at"].as_str().or(b["received_at"].as_str()).cmp(&a["saved_at"].as_str().or(a["received_at"].as_str())));
        v.truncate(50);
        v
    };
    let recordings: Vec<Value> = read("recordings")
        .iter()
        .map(|r| {
            let steps: Vec<Value> = approved(r).iter().map(|a| json!({ "op": a["op"], "summary": a["summary"] })).collect();
            json!({ "recording_id": r["recording_id"], "origin": r["tab"]["origin"], "title": r["tab"]["title"], "saved_at": r["saved_at"], "steps": steps })
        })
        .collect();
    let receipts: Vec<Value> =
        read("receipts").iter().map(|r| json!({ "receipt_id": r["receipt_id"], "recording_id": r["recording_id"], "origin": r["origin"], "status": r["status"], "summary": r["summary"], "at": r["received_at"] })).collect();
    json!({ "recordings": recordings, "receipts": receipts })
}

/// Files a step made, copied where the session can read them (`--out`): only the ones the
/// host itself stored for this request (never a path an answer merely names).
pub fn bring(mb: &Mailbox, result: &mut Value, out: Option<&Path>, request: &str) {
    let Some(out) = out else { return };
    let Ok(home) = mb.dir.join("artifacts").join(request).canonicalize() else { return };
    for a in result["artifacts"].as_array_mut().into_iter().flatten() {
        let named = a["path"].as_str().map(PathBuf::from);
        a["path"] = Value::Null;
        let Some(src) =
            named.filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())).and_then(|p| p.canonicalize().ok()).filter(|p| p.starts_with(&home))
        else {
            continue;
        };
        let Some(name) = src.file_name() else { continue };
        let dst = out.join(format!("{request}-{}", name.to_string_lossy()));
        if std::fs::create_dir_all(out).and_then(|_| std::fs::copy(&src, &dst)).is_ok() {
            a["path"] = json!(dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_extensions_whatever_the_key_order() {
        // The value canonicalJson + SHA-256 gives in background.js (node) for this action.
        let a: Value = serde_json::from_str(
            r#"{"summary":"Pay","target":{"role":"button","name":"お支払い","dom_path":["form",2]},"op":"submit_form","action_id":"step-9f","variable":null}"#,
        )
        .unwrap();
        assert_eq!(action_hash(&a), "04bba5324634569fc6102b9d22400b064e739db2f4811a451c27e205455fa92d");
    }

    #[test]
    fn a_step_stays_on_its_site_and_in_its_tool() {
        let o = "https://shop.example.co.jp";
        assert!(step(&STEP_OPS, o, &json!({ "op": "navigate", "url": "https://shop.example.co.jp/cart" })).is_ok());
        assert!(step(&STEP_OPS, o, &json!({ "op": "navigate", "url": "https://evil.example/" })).is_err());
        assert!(step(&STEP_OPS, o, &json!({ "op": "submit_form", "ref": "e1" })).is_err(), "a risky step is bridge_commit's");
        assert!(step(&COMMIT_OPS, o, &json!({ "op": "submit_form" })).is_err(), "a risky step names its element");
        assert!(step(&STEP_OPS, o, &json!({ "op": "fill_ref", "ref": "e2" })).is_err());
        assert!(step(&STEP_OPS, o, &json!({ "op": "click_ref", "ref": "e2;drop" })).is_err());
        assert!(step(&COMMIT_OPS, o, &json!({ "op": "upload_file", "ref": "e3" })).is_err(), "no uploads from a session");
    }
}
