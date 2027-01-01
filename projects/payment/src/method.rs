//! Payment methods: connectors the operator named in `<config>/ext/payment.toml`, asked only
//! through `cpt act`, which alone decides whether a call is made.
use crate::ledger::{Attempt, Go};
use crate::request::Request;
use crate::{Fail, Result};
use cpt_client::{name, Cpt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// What `execute` and `prepare` of a method's connector are given (schemas/).
const CONTRACT: &str = "cpt.payment-method/1";
/// Longer than a method may wait for its answer; when it passes, the attempt is not known.
const ANSWER: Duration = Duration::from_secs(180);
const QUICK: Duration = Duration::from_secs(20);

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Method {
    /// The connector of `connections.toml` whose tools `prepare` and `execute` are called.
    pub connection: Option<String>,
    /// Where the person pays by themselves. With a connection, its `prepare` opens the place
    /// and `execute` is never called.
    pub guide: Option<String>,
    /// The schemes of the payees it can pay (`jp-tax` of `jp-tax:00000`).
    pub schemes: Vec<String>,
    pub currencies: Vec<String>,
    #[serde(default = "one")]
    pub max_items: usize,
    /// Something must be ready first (a tab the person fills in).
    #[serde(default)]
    pub prepare: bool,
}

fn one() -> usize {
    1
}

impl Method {
    fn ok(&self) -> bool {
        self.connection.as_deref().is_none_or(name::ok)
            && self.guide.as_deref().is_none_or(|g| g.starts_with("https://") && name::word_ok(g, 512))
            && (self.connection.is_some() || self.guide.is_some())
            // What only shows the way has nothing to be ready for.
            && !(self.prepare && self.guide.is_some())
    }

    pub fn takes(&self, r: &Request) -> Result<()> {
        let all = r.items().len() <= self.max_items
            && self.currencies.iter().any(|c| c == r.currency())
            && r.items().iter().all(|i| self.schemes.iter().any(|s| s == i.scheme()));
        if all {
            Ok(())
        } else {
            Err(Fail::new("method_does_not_take_this"))
        }
    }
}

pub struct Methods(Vec<(String, Method)>);

impl Methods {
    pub fn load(cpt: &Cpt) -> Result<Methods> {
        let settings = cpt.extension_settings("payment").map_err(|_| Fail::new("settings_unavailable"))?;
        Self::read(&settings)
    }

    fn read(settings: &Value) -> Result<Methods> {
        let bad = |name: &str| Fail::said("invalid_method", name);
        let mut all = Vec::new();
        for (n, v) in settings["methods"].as_object().into_iter().flatten() {
            let m = Method::deserialize(v).ok().filter(|m| name::ok(n) && m.ok()).ok_or_else(|| bad(n))?;
            all.push((n.clone(), m));
        }
        Ok(Methods(all))
    }

    pub fn named(&self, name: &str) -> Result<&Method> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, m)| m).ok_or(Fail::new("no_such_method"))
    }

    /// The names that could pay `r`, for whoever chooses: none is chosen here.
    pub fn for_request(&self, r: &Request) -> Vec<&str> {
        self.0.iter().filter(|(_, m)| m.takes(r).is_ok()).map(|(n, _)| n.as_str()).collect()
    }
}

/// What is known of a call, from cpt's record of it.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It waits for a decision.
    Pending,
    /// The method was never called, or says that it started nothing.
    NotStarted(Option<String>),
    Reported,
    /// Not known whether it paid, but the method does nothing more for this attempt.
    Ended,
    /// Anything else. Never a reason to call again.
    Unknown,
}

pub struct Asked {
    pub act: Option<String>,
    pub outcome: Outcome,
}

pub fn prepare_args(go: &Go, until: i64) -> Value {
    json!({ "schema": CONTRACT, "reference": go.reference, "expires": until })
}

/// The originals' hashes stay in the ledger: a method compares the bill, not the paper.
pub fn execute_args(go: &Go, a: &Attempt) -> Value {
    let r = &go.payment;
    let items: Vec<Value> = r.items().iter().map(|i| json!({ "payee": i.payee, "bill": i.bill, "amount": i.amount })).collect();
    json!({ "schema": CONTRACT, "attempt": a.id, "reference": go.reference, "items": items,
            "currency": r.currency(), "fee": r.fee(), "total": r.total(), "expires": a.until })
}

/// Ask cpt for the call, as the extension a connector's `asked_by` names. Once: whatever is not known about it is `Unknown`.
pub fn ask(cpt: &Cpt, scope: &str, connection: &str, tool: &str, args: &Value) -> Asked {
    let tool = format!("{connection}:{tool}");
    let args = args.to_string();
    let request = ["act", "request", scope, "--tool", &tool, "--args", &args, "--ext", "payment"];
    let Ok(answer) = cpt.call_within(&request, "cpt.act-request/1", 256 * 1024, ANSWER) else {
        return Asked { act: None, outcome: Outcome::Unknown };
    };
    let v = &answer.value;
    let act = v["act"].as_str().filter(|a| of_scope(a, scope)).map(str::to_owned);
    let said = v["answer"]["result"]["content"][0]["text"].as_str().unwrap_or_default();
    let outcome = match (act.is_some(), v["done"].as_bool(), v["outcome"].as_str()) {
        (true, Some(false), _) => Outcome::Pending,
        (true, Some(true), Some("error")) => Outcome::NotStarted(Some(said.to_owned()).filter(|s| name::ok(s))),
        (true, Some(true), Some("ok")) => read_answer(said),
        _ => Outcome::Unknown,
    };
    Asked { act, outcome }
}

fn read_answer(said: &str) -> Outcome {
    let v: Value = serde_json::from_str(said).unwrap_or_default();
    match (v["state"].as_str(), v["ended"].as_bool()) {
        (Some("reported"), _) => Outcome::Reported,
        (Some("unknown"), Some(true)) => Outcome::Ended,
        _ => Outcome::Unknown,
    }
}

fn of_scope(act: &str, scope: &str) -> bool {
    act.strip_prefix(scope).and_then(|a| a.strip_prefix('/')).is_some_and(name::ok)
}

/// The envelope and its fate, when they are of this very attempt.
fn shown(cpt: &Cpt, act: &str, attempt: &str) -> Option<Value> {
    let v = cpt.call_within(&["act", "show", act], "cpt.act-show/1", 256 * 1024, QUICK).ok()?.value;
    (v["act"]["args"]["attempt"] == attempt).then_some(v)
}

/// What cpt's record says of `act` now.
pub fn look(cpt: &Cpt, act: &str, a: &Attempt, now: i64) -> Outcome {
    shown(cpt, act, &a.id).map_or(Outcome::Unknown, |v| read_fate(&v["fate"], a, now))
}

fn read_fate(fate: &Value, a: &Attempt, now: i64) -> Outcome {
    match (fate["status"].as_str(), fate["outcome"].as_str(), fate["settled"]["made"].as_bool()) {
        (Some("pending"), ..) => Outcome::Pending,
        (Some("withdrawn" | "refused" | "closed"), ..) => Outcome::NotStarted(None),
        (Some("done"), Some("error"), _) => Outcome::NotStarted(None),
        // Someone looked and said so; not while the method may still start it.
        (_, _, Some(false)) if now >= a.until => Outcome::NotStarted(None),
        _ => Outcome::Unknown,
    }
}

/// The record of an attempt whose answer was lost. `Ok(None)`: cpt has none, so it was never
/// asked. An action that cannot be read might be the one: an error, not `None`.
pub fn find(cpt: &Cpt, scope: &str, a: &Attempt) -> Result<Option<String>> {
    let lost = || Fail::new("act_unreadable");
    let list = cpt.call_within(&["act", "list"], "cpt.act-list/1", 8 << 20, QUICK).map_err(|_| lost())?;
    for row in list.value["items"].as_array().ok_or_else(lost)? {
        let act = row["act"].as_str().ok_or_else(lost)?;
        if !of_scope(act, scope) {
            continue;
        }
        let tool = row["tool"].as_str().ok_or_else(lost)?;
        if tool.ends_with(":execute") || tool.ends_with(":prepare") {
            let v = cpt.call_within(&["act", "show", act], "cpt.act-show/1", 256 * 1024, QUICK).map_err(|_| lost())?.value;
            if v["act"]["args"]["attempt"] == a.id.as_str() {
                return Ok(Some(act.to_owned()));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::request::tests::request;

    pub fn method(prepare: bool) -> Method {
        Method { connection: Some("site".into()), guide: None, schemes: vec!["power".into()], currencies: vec!["JPY".into()], max_items: 1, prepare }
    }

    #[test]
    fn a_method_is_offered_only_what_it_was_declared_to_take() {
        let settings = |m: Value| json!({ "methods": { "site": m } });
        let ok = json!({"connection":"site","schemes":["power"],"currencies":["JPY"]});
        let all = Methods::read(&settings(ok.clone())).unwrap();
        assert_eq!(all.for_request(&request()), ["site"]);
        assert!(all.named("other").is_err());
        for (key, bad) in [("schemes", json!(["rent"])), ("currencies", json!(["USD"])), ("max_items", json!(0))] {
            let mut m = ok.clone();
            m[key] = bad;
            assert!(Methods::read(&settings(m)).unwrap().for_request(&request()).is_empty(), "{key}");
        }
        for (key, bad) in [("connection", json!("../x")), ("guide", json!("http://x")), ("card", json!("x")), ("connection", Value::Null)] {
            let mut m = ok.clone();
            m[key] = bad;
            assert!(Methods::read(&settings(m)).is_err(), "{key}");
        }
        assert!(Methods::read(&settings(json!({"guide":"https://x/","prepare":true,"schemes":[],"currencies":[]}))).is_err());
    }

    #[test]
    fn an_answer_is_over_only_when_it_says_so() {
        assert_eq!(read_answer(r#"{"state":"reported"}"#), Outcome::Reported);
        assert_eq!(read_answer(r#"{"state":"unknown","ended":true}"#), Outcome::Ended);
        for said in [r#"{"state":"unknown"}"#, r#"{"state":"other","ended":true}"#, r#"{"ended":true}"#, "paid", ""] {
            assert_eq!(read_answer(said), Outcome::Unknown, "{said}");
        }
    }

    #[test]
    fn only_a_record_that_nothing_was_made_says_not_started() {
        let a = Attempt { id: "x".into(), method: "site".into(), via_connector: Some(true), until: 100, act: None };
        let at = |fate: Value, now| read_fate(&fate, &a, now);
        for fate in [json!({"status":"withdrawn"}), json!({"status":"refused","outcome":"refused"}), json!({"status":"done","outcome":"error"})] {
            assert_eq!(at(fate, 0), Outcome::NotStarted(None));
        }
        assert_eq!(at(json!({"status":"pending"}), 0), Outcome::Pending);
        for fate in [json!({"status":"executing"}), json!({"status":"done","outcome":"ok"}), json!({"status":"done","outcome":"unknown"}), Value::Null] {
            assert_eq!(at(fate, 1000), Outcome::Unknown);
        }
        let not_made = json!({"status":"done","outcome":"unknown","settled":{"made":false}});
        assert_eq!(at(not_made.clone(), 99), Outcome::Unknown);
        assert_eq!(at(not_made, 100), Outcome::NotStarted(None));
        assert_eq!(at(json!({"status":"done","outcome":"unknown","settled":{"made":true}}), 100), Outcome::Unknown);
    }
}
