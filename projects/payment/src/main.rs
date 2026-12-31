//! cpt-payment: one ledger for what is to be paid, whatever reads the bill and pays it.
//!
//! An operator's program gives one JSON request on standard input. Reading an original is
//! another extension's (`[cpt.uses.document]`), and paying is a connector's, asked through
//! `cpt act`. No card, no credential and no bill number passes through here.
#![forbid(unsafe_code)]
mod ledger;
mod method;
mod request;

use cpt_client::uses::{Bounds, Called};
use cpt_client::{files, hold, name, uuid4, Cpt};
use ledger::{Evidence, Go, Ledger, Payment, State};
use method::{Methods, Outcome};
use request::{Read, Request};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const RESULT: &str = "cpt.payment-result/1";
const DOCUMENT: &str = "cpt.payment-document/1";
const MAX_INPUT: u64 = 64 * 1024;

type Result<T> = std::result::Result<T, Fail>;

/// A word for a program, and what else was said that is safe to show.
#[derive(Debug, PartialEq, Eq)]
pub struct Fail(&'static str, Option<String>);

impl Fail {
    pub const fn new(word: &'static str) -> Fail {
        Fail(word, None)
    }
    pub fn said(word: &'static str, what: &str) -> Fail {
        Fail(word, Some(name::shown(&cpt_client::clip(what, 300))))
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Do {
    Read {},
    Plan { payment: Request },
    Status { id: String },
    Cancel { id: String, version: i64 },
    Prepare(Go),
    Execute(Go),
    Check { id: String, version: i64 },
    NotPaid { id: String, version: i64, payment: Request, unpaid_confirmed: bool, reason: String },
    Settle { id: String, version: i64, payment: Request, evidence: Evidence, receipt_sha256: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    /// Handed to the reader as it is. With an operation on a payment, the original is read
    /// again and must still say the same.
    document: Option<Value>,
    #[serde(rename = "do")]
    action: Do,
}

fn read(cpt: &Cpt, scope: &str, document: Value) -> Result<Read> {
    let bounds = Bounds { within: Duration::from_secs(45), answer: 256 * 1024 };
    let request = json!({ "document": document });
    match cpt.uses("payment", "document", scope).call(DOCUMENT, &request, &bounds) {
        Ok(Called::Answer(v)) => Read::deserialize(&v).map_err(|_| Fail::new("document_invalid"))?.checked(),
        Ok(Called::Without(why)) => Err(Fail::said("no_document_reader", &why.to_string())),
        Err(e) => Err(Fail::said("document_unread", &e.to_string())),
    }
}

fn allowed(cpt: &Cpt, scope: &str) -> Result<()> {
    let a = cpt.call_within(&["hold", "list"], "cpt.holds/1", 65536, Duration::from_secs(10)).map_err(|_| Fail::new("holds_unavailable"))?;
    if !a.held {
        return Err(Fail::new("holds_unavailable"));
    }
    let ext = format!("ext:payment/{scope}");
    for row in a.value["items"].as_array().ok_or(Fail::new("invalid_holds"))? {
        let h = row["scope"].as_str().ok_or(Fail::new("invalid_hold"))?;
        if hold::quiets(h, scope) || h == ext || h.starts_with(&format!("{ext}/")) {
            return Err(Fail::new("held"));
        }
    }
    Ok(())
}

fn show(p: &Payment, version: i64, now: i64) -> Value {
    let r = &p.request;
    // `null`: money may have moved. Never read as "not paid".
    let submitted = if matches!(p.state, State::Planned | State::Prepared | State::Cancelled) { json!(false) } else { Value::Null };
    let mut out = json!({ "schema": RESULT, "id": p.id, "version": version, "state": p.word(now), "submitted": submitted,
        "currency": r.currency(), "fee": r.fee(), "total": r.total(), "not_before_unix": r.not_before(), "expires_unix": r.expires() });
    if let Some(a) = p.attempt() {
        out["attempt"] = json!(a);
        out["next_action"] = json!("do_not_resend_check_act_and_payment_history");
    }
    if let State::Settled { evidence, .. } = &p.state {
        out["evidence"] = json!(evidence);
    }
    if let Some(looked) = &p.not_paid {
        out["not_paid"] = json!(looked);
    }
    out
}

/// Store what cpt's record settled about a claimed attempt.
fn learn(ledger: &Ledger, p: Payment, version: i64, outcome: Outcome) -> Result<(Payment, i64)> {
    let next = match outcome {
        Outcome::NotStarted(_) => p.not_started()?,
        Outcome::Reported => p.reported(),
        Outcome::Pending | Outcome::Ended | Outcome::Unknown => return Ok((p, version)),
    };
    let version = ledger.save(&next, version)?;
    Ok((next, version))
}

fn prepare(cpt: &Cpt, scope: &str, ledger: &Ledger, go: Go) -> Result<Value> {
    let methods = Methods::load(cpt)?;
    let method = methods.named(&go.method)?;
    let connection = method.connection.as_deref().ok_or(Fail::new("stale_or_invalid_transition"))?;
    let now = cpt_client::now_unix();
    let (p, _) = ledger.load(&go.id)?;
    let p = p.prepare(&go, method, now)?;
    let version = ledger.save(&p, go.version)?;
    allowed(cpt, scope)?;
    let asked = method::ask(cpt, scope, connection, "prepare", &method::prepare_args(&go, p.request.expires()));
    let mut out = show(&p, version, now);
    out["call"] = call(&asked);
    Ok(out)
}

fn call(asked: &method::Asked) -> Value {
    let (status, reason) = match &asked.outcome {
        Outcome::Pending => ("pending", None),
        Outcome::NotStarted(why) => ("not_started", why.clone()),
        Outcome::Reported => ("reported", None),
        Outcome::Ended | Outcome::Unknown => ("asked", None),
    };
    json!({ "act": asked.act, "status": status, "reason": reason })
}

fn execute(cpt: &Cpt, scope: &str, ledger: &Ledger, go: Go) -> Result<Value> {
    let methods = Methods::load(cpt)?;
    let method = methods.named(&go.method)?;
    let now = cpt_client::now_unix();
    let (p, _) = ledger.load(&go.id)?;
    let attempt = uuid4("t-").map_err(|_| Fail::new("no_random"))?;
    let p = p.run(&go, method, attempt, now)?;
    let version = ledger.save(&p, go.version)?;
    let a = p.attempt().expect("just claimed").clone();
    // Held between the claim and the call: nothing was asked, so the claim is given back.
    if let Err(held) = allowed(cpt, scope) {
        learn(ledger, p, version, Outcome::NotStarted(None))?;
        return Err(held);
    }
    let (tool, args) = match (&method.connection, &method.guide) {
        (None, guide) => {
            let mut out = show(&p, version, now);
            out["open_manually"] = json!(guide);
            return Ok(out);
        }
        (Some(_), Some(_)) => {
            let mut args = method::prepare_args(&go, a.until);
            args["attempt"] = json!(a.id);
            ("prepare", args)
        }
        (Some(_), None) => ("execute", method::execute_args(&go, &a)),
    };
    let asked = method::ask(cpt, scope, method.connection.as_deref().unwrap_or_default(), tool, &args);
    let said = call(&asked);
    let p = match asked.act {
        Some(act) => p.asked(act),
        None => p,
    };
    // One write, whatever was learnt: the call's record, and what it says already.
    let p = match asked.outcome {
        Outcome::NotStarted(_) => p.not_started()?,
        Outcome::Reported => p.reported(),
        Outcome::Ended => p.ended(cpt_client::now_unix()),
        Outcome::Pending | Outcome::Unknown => p,
    };
    // Were it not stored, the claim stands, and `check` finds the call by its attempt.
    let version = ledger.save(&p, version)?;
    let mut out = show(&p, version, cpt_client::now_unix());
    out["call"] = said;
    Ok(out)
}

/// Read from cpt's record what came of a claimed attempt. Asks no method for anything.
fn check(cpt: &Cpt, scope: &str, ledger: &Ledger, id: &str, version: i64) -> Result<Value> {
    let now = cpt_client::now_unix();
    let (p, at) = ledger.load(id)?;
    if at != version {
        return Err(Fail::new("conflict_check_status"));
    }
    let State::Running(a) = p.state.clone() else { return Ok(show(&p, version, now)) };
    let act = match &a.act {
        Some(act) => Some(act.clone()),
        // Only shown where to pay: nothing was asked of cpt.
        None if Methods::load(cpt)?.named(&a.method)?.connection.is_none() => return Ok(show(&p, version, now)),
        None => method::find(cpt, scope, &a)?,
    };
    let outcome = match &act {
        Some(act) => method::look(cpt, act, &a, now),
        // Before `until` the call may only not have been written yet; after it, a method refuses it.
        None if now >= a.until => Outcome::NotStarted(None),
        None => Outcome::Unknown,
    };
    let said = call(&method::Asked { act, outcome: Outcome::Unknown })["act"].clone();
    let pending = outcome == Outcome::Pending;
    let (p, version) = learn(ledger, p, version, outcome)?;
    let mut out = show(&p, version, now);
    out["call"] = json!({ "act": said, "status": if pending { "pending" } else { "asked" }, "reason": null });
    Ok(out)
}

fn run() -> Result<Value> {
    let bytes = files::read_at_most(std::io::stdin().lock(), MAX_INPUT).map_err(|_| Fail::new("input_limit"))?;
    // Serde's words may repeat what was typed: only where it stopped is said.
    let input: Input = serde_json::from_slice(&bytes).map_err(|e| Fail("invalid_request", Some(format!("line {} column {}", e.line(), e.column()))))?;
    let cpt = Cpt::installed().map_err(|_| Fail::new("missing_cpt"))?;
    cpt.require_operator("payment").map_err(|_| Fail::new("operator_context_required"))?;
    let which = cpt.call_within(&["which", "."], "cpt.which/1", 65536, Duration::from_secs(10)).map_err(|_| Fail::new("missing_scope"))?;
    let scope = which.value["compartment"].as_str().filter(|s| which.held && name::ok(s)).ok_or(Fail::new("missing_scope"))?;
    allowed(&cpt, scope)?;

    let asked = match &input.action {
        Do::Plan { payment } | Do::Settle { payment, .. } | Do::NotPaid { payment, .. } => Some(payment),
        Do::Prepare(go) | Do::Execute(go) => Some(&go.payment),
        _ => None,
    };
    if asked.is_some_and(|p| p.compartment() != scope) {
        return Err(Fail::new("another_compartment"));
    }
    let found = input.document.map(|d| read(&cpt, scope, d)).transpose()?;
    match (&input.action, &found, asked) {
        (Do::Read {}, Some(found), _) => return Ok(json!({ "schema": RESULT, "read": found, "submitted": false })),
        (Do::Read {}, None, _) | (_, Some(_), None) => return Err(Fail::new("invalid_request")),
        (_, Some(found), Some(p)) => p.agrees(found)?,
        (_, None, _) => {}
    }

    let ledger = Ledger::open(cpt.store("payment", scope))?;
    let now = cpt_client::now_unix();
    match input.action {
        Do::Read {} => unreachable!("answered above"),
        Do::Plan { payment } => {
            let methods = Methods::load(&cpt)?;
            let id = uuid4("").map_err(|_| Fail::new("no_random"))?.replace('-', "");
            let p = Payment::plan(format!("p-{id}"), payment, now)?;
            let version = ledger.add(&p)?;
            let (occurrence, definition) = p.request.schedule(&p.id);
            let mut out = show(&p, version, now);
            out["occurrence"] = json!(occurrence);
            out["definition"] = json!(definition);
            out["methods"] = json!(methods.for_request(&p.request));
            Ok(out)
        }
        Do::Status { id } => {
            let (p, version) = ledger.load(&id)?;
            let mut out = show(&p, version, now);
            if p.state == State::Planned {
                let (occurrence, definition) = p.request.schedule(&p.id);
                out["occurrence"] = json!(occurrence);
                out["definition"] = json!(definition);
            }
            Ok(out)
        }
        Do::Cancel { id, version } => {
            let p = ledger.load(&id)?.0.cancel()?;
            Ok(show(&p, ledger.release(&p, version)?, now))
        }
        Do::Prepare(go) => prepare(&cpt, scope, &ledger, go),
        Do::Execute(go) => execute(&cpt, scope, &ledger, go),
        Do::Check { id, version } => check(&cpt, scope, &ledger, &id, version),
        Do::NotPaid { id, version, payment, unpaid_confirmed, reason } => {
            if !unpaid_confirmed {
                return Err(Fail::new("review_required"));
            }
            let p = ledger.load(&id)?.0.found_not_paid(&payment, reason, now)?;
            Ok(show(&p, ledger.save(&p, version)?, now))
        }
        Do::Settle { id, version, payment, evidence, receipt_sha256 } => {
            let p = ledger.load(&id)?.0.settle(&payment, evidence, receipt_sha256, now)?;
            Ok(show(&p, ledger.save(&p, version)?, now))
        }
    }
}

fn main() {
    match run() {
        Ok(v) => println!("{v}"),
        Err(Fail(error, detail)) => {
            // As every program beside cpt says an error: `cpt_client` of either language reads it.
            let message = detail.as_ref().map_or(error.to_owned(), |d| format!("{error}: {d}"));
            eprintln!("{}", cpt_client::Error { kind: "refused".into(), message }.to_json());
            // Not "nothing was paid": see `cpt-payment` status for that.
            println!("{}", json!({ "schema": RESULT, "error": error, "detail": detail, "submitted": null }));
            std::process::exit(2);
        }
    }
}
