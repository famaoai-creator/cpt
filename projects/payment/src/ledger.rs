//! Where a payment stands, and the store that lets one attempt at a bill through.
//!
//! Nothing here knows how a payment is made: a method is a name, its reference a hash.
use crate::method::Method;
use crate::request::Request;
use crate::{Fail, Result};
use cpt_client::{is_sha256, name, sha256_hex, Error, Sql, Statement, Store, StoreOutcome};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// How long an attempt may start something after it was claimed.
pub const ATTEMPT_SECS: i64 = 120;
const UNCERTAIN: &str = "store_unconfirmed_check_status";

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Receipt,
    Statement,
    Inquiry,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub id: String,
    pub method: String,
    /// Only a connector leaves an act to look for. Older attempts lack this evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_connector: Option<bool>,
    /// Nothing may start from here on; before it, the outcome is not looked for elsewhere.
    pub until: i64,
    /// cpt's record of the call (`<compartment>/<action>`): what came of it is read there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<String>,
}

impl Attempt {
    /// An absent act proves nothing for a manual handoff or an older row with no route.
    /// A connector must refuse any new request after the deadline.
    pub fn missing_act_rules_out_submission(&self, now: i64) -> bool {
        self.via_connector == Some(true) && self.act.is_none() && now >= self.until
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(tag = "at", rename_all = "snake_case", deny_unknown_fields)]
pub enum State {
    Planned,
    Prepared,
    /// Claimed before the method is asked. Once `until` has passed with nothing more known,
    /// it is said as `unknown` ([`Payment::word`]): a crash needs no second write to be safe.
    Running(Attempt),
    Reported(Attempt),
    Settled {
        evidence: Evidence,
        receipt_sha256: String,
    },
    Cancelled,
}

/// What was got ready, so that the attempt uses that and no other.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    pub method: String,
    pub reference_sha256: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    /// The key of its row, not in the stored body. One bill may have had several payments,
    /// each cancelled before the next.
    #[serde(skip)]
    pub id: String,
    pub request: Request,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<Prepared>,
    /// The last attempt that someone looked into and found not paid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_paid: Option<NotPaid>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct NotPaid {
    pub attempt: String,
    pub reason: String,
}

/// What the person checked just before a payment is prepared or made.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Go {
    pub id: String,
    pub version: i64,
    pub method: String,
    /// The method's own handle (a browser session). Kept only as its hash.
    pub reference: Option<String>,
    pub occurrence: String,
    pub payment: Request,
    pub unpaid_confirmed: bool,
    pub service_available: bool,
}

fn reference_hash(go: &Go) -> String {
    sha256_hex(go.reference.as_deref().unwrap_or_default())
}

impl Payment {
    pub fn plan(id: String, request: Request, now: i64) -> Result<Payment> {
        if request.expires() <= now {
            return Err(Fail::new("window_is_over"));
        }
        Ok(Payment { id, request, state: State::Planned, prepared: None, not_paid: None })
    }

    pub fn word(&self, now: i64) -> &'static str {
        match &self.state {
            State::Planned => "planned",
            State::Prepared => "prepared",
            State::Running(a) if now < a.until => "running",
            State::Running(_) => "unknown",
            State::Reported(_) => "reported",
            State::Settled { .. } => "settled",
            State::Cancelled => "cancelled",
        }
    }

    fn reviewed(&self, go: &Go, now: i64) -> Result<()> {
        if !self.request.open(now) || go.occurrence != self.request.schedule(&self.id).0 {
            return Err(Fail::new("wrong_occurrence_or_window"));
        }
        if go.payment != self.request || !go.unpaid_confirmed || !go.service_available {
            return Err(Fail::new("review_required"));
        }
        Ok(())
    }

    /// Moves no money, so it may be done again (a session that ended, a tab that was closed).
    pub fn prepare(mut self, go: &Go, method: &Method, now: i64) -> Result<Payment> {
        if !matches!(self.state, State::Planned | State::Prepared) || !method.prepare {
            return Err(Fail::new("stale_or_invalid_transition"));
        }
        self.reviewed(go, now)?;
        method.takes(&self.request)?;
        self.prepared = Some(Prepared { method: go.method.clone(), reference_sha256: reference_hash(go) });
        self.state = State::Prepared;
        Ok(self)
    }

    /// Claim the one attempt. The caller asks the method only once this is stored.
    pub fn run(mut self, go: &Go, method: &Method, attempt: String, now: i64) -> Result<Payment> {
        if !matches!(self.state, State::Planned | State::Prepared) {
            return Err(Fail::new("stale_or_invalid_transition"));
        }
        self.reviewed(go, now)?;
        method.takes(&self.request)?;
        let ready = Prepared { method: go.method.clone(), reference_sha256: reference_hash(go) };
        if method.prepare && self.prepared.as_ref() != Some(&ready) {
            return Err(Fail::new("prepare_first"));
        }
        // A person who was only shown where to pay may do so at once: nothing to wait for.
        let until = if method.connection.is_some() { self.request.expires().min(now + ATTEMPT_SECS) } else { now };
        self.state = State::Running(Attempt { id: attempt, method: go.method.clone(), via_connector: Some(method.connection.is_some()), until, act: None });
        Ok(self)
    }

    pub fn attempt(&self) -> Option<&Attempt> {
        match &self.state {
            State::Running(a) | State::Reported(a) => Some(a),
            _ => None,
        }
    }

    /// Only on proof that nothing was started: what was ready before stays ready.
    pub fn not_started(mut self) -> Result<Payment> {
        if !matches!(self.state, State::Running(_)) {
            return Err(Fail::new("stale_or_invalid_transition"));
        }
        self.state = if self.prepared.is_some() { State::Prepared } else { State::Planned };
        Ok(self)
    }

    /// Someone looked and the money did not move. Only once the method can start nothing more.
    pub fn found_not_paid(mut self, request: &Request, reason: String, now: i64) -> Result<Payment> {
        let State::Running(a) = &self.state else { return Err(Fail::new("stale_or_invalid_transition")) };
        if now < a.until {
            return Err(Fail::new("submission_still_possible_check_history"));
        }
        if *request != self.request || !name::line_ok(&reason, 300) || reason.trim().is_empty() {
            return Err(Fail::new("review_required"));
        }
        self.not_paid = Some(NotPaid { attempt: a.id.clone(), reason });
        self.not_started()
    }

    /// The method said that it does nothing more for this attempt; whether it paid is not known.
    pub fn ended(mut self, now: i64) -> Payment {
        if let State::Running(a) = &mut self.state {
            a.until = a.until.min(now);
        }
        self
    }

    pub fn asked(mut self, act: String) -> Payment {
        if let State::Running(a) = &mut self.state {
            a.act = Some(act);
        }
        self
    }

    /// The method said it was paid: not yet that the payee has it.
    pub fn reported(mut self) -> Payment {
        if let State::Running(a) = self.state {
            self.state = State::Reported(a);
        }
        self
    }

    pub fn cancel(mut self) -> Result<Payment> {
        if !matches!(self.state, State::Planned | State::Prepared) {
            return Err(Fail::new("stale_or_invalid_transition"));
        }
        self.state = State::Cancelled;
        Ok(self)
    }

    pub fn settle(mut self, request: &Request, evidence: Evidence, receipt_sha256: String, now: i64) -> Result<Payment> {
        match &self.state {
            State::Running(a) if now < a.until => return Err(Fail::new("submission_still_possible_check_history")),
            // From prepared too: the person may have finished on the site by hand.
            State::Running(_) | State::Reported(_) | State::Prepared => {}
            _ => return Err(Fail::new("stale_or_invalid_transition")),
        }
        let original = request.items().iter().any(|i| i.document_sha256 == receipt_sha256);
        if *request != self.request || !is_sha256(&receipt_sha256) || original {
            return Err(Fail::new("check_receipt"));
        }
        self.state = State::Settled { evidence, receipt_sha256 };
        Ok(self)
    }
}

/// The payments of one compartment. A bill belongs to one payment, whichever method pays it:
/// the rows of `payment_bill` are what refuses the second. Only a cancelled payment lets go.
pub struct Ledger(Store);

fn sure<T>(done: std::result::Result<StoreOutcome<T>, Error>) -> Result<T> {
    match done {
        Ok(StoreOutcome { value, audit_pending: false }) => Ok(value),
        _ => Err(Fail::new(UNCERTAIN)),
    }
}

impl Ledger {
    pub fn open(store: Store) -> Result<Ledger> {
        let tables = "CREATE TABLE payment (id TEXT PRIMARY KEY, version BIGINT NOT NULL, body TEXT NOT NULL);
            CREATE TABLE payment_bill (bill TEXT PRIMARY KEY, payment TEXT NOT NULL);";
        store.migrate(&[(1, Sql::numbered(tables))]).map_err(|e| Fail::said("store_unavailable", &e.to_string()))?;
        Ok(Ledger(store))
    }

    pub fn load(&self, id: &str) -> Result<(Payment, i64)> {
        let rows = sure(self.0.query_with_status(Sql::numbered("SELECT version, body FROM payment WHERE id = ?1"), &[json!(id)]))?;
        let row = rows.first().ok_or(Fail::new("not_registered"))?;
        let payment: Option<Payment> = row["body"].as_str().and_then(|b| serde_json::from_str(b).ok());
        let payment = Payment { id: id.to_owned(), ..payment.ok_or(Fail::new("invalid_record"))? };
        Ok((payment, row["version"].as_i64().ok_or(Fail::new("invalid_record"))?))
    }

    /// Check the caller's version before deriving a transition. Otherwise a future
    /// version could match a concurrent write while we still hold the older body.
    /// The SQL update checks it again in case the row changed since this read.
    pub fn load_at(&self, id: &str, version: i64) -> Result<Payment> {
        let (payment, at) = self.load(id)?;
        if at != version {
            return Err(Fail::new("conflict_check_status"));
        }
        Ok(payment)
    }

    fn body(p: &Payment) -> Value {
        json!(json!(p).to_string())
    }

    /// Register the payment and take all of its bills, or nothing.
    pub fn add(&self, p: &Payment) -> Result<i64> {
        let id = &p.id;
        let mut all = vec![Statement::new(Sql::numbered("INSERT INTO payment (id, version, body) VALUES (?1, 1, ?2) ON CONFLICT DO NOTHING"))
            .param(id.clone())
            .param(Self::body(p))
            .changed(1)];
        for item in p.request.items() {
            all.push(
                Statement::new(Sql::numbered("INSERT INTO payment_bill (bill, payment) VALUES (?1, ?2) ON CONFLICT DO NOTHING"))
                    .param(item.bill.clone())
                    .param(id.clone())
                    .changed(1),
            );
        }
        if sure(self.0.tx_with_status(&all))?.committed {
            Ok(1)
        } else {
            Err(self.holder(p)?.map_or(Fail::new("already_registered"), |id| Fail::said("already_registered", &id)))
        }
    }

    /// The payment that holds one of the bills of `p`: a lost answer to `plan` is found by it.
    fn holder(&self, p: &Payment) -> Result<Option<String>> {
        for item in p.request.items() {
            let rows = sure(self.0.query_with_status(Sql::numbered("SELECT payment FROM payment_bill WHERE bill = ?1"), &[json!(item.bill)]))?;
            if let Some(id) = rows.first().and_then(|r| r["payment"].as_str()) {
                return Ok(Some(id.to_owned()));
            }
        }
        Ok(None)
    }

    /// Write `p` over `version` and no other.
    pub fn save(&self, p: &Payment, version: i64) -> Result<i64> {
        self.write(p, version, vec![])
    }

    /// [`Ledger::save`] a cancelled payment and let go of its bills, or neither: an attempt
    /// that was claimed meanwhile keeps them.
    pub fn release(&self, p: &Payment, version: i64) -> Result<i64> {
        let bills = Statement::new(Sql::numbered("DELETE FROM payment_bill WHERE payment = ?1")).param(p.id.clone());
        self.write(p, version, vec![bills])
    }

    fn write(&self, p: &Payment, version: i64, more: Vec<Statement>) -> Result<i64> {
        let update = Statement::new(Sql::numbered("UPDATE payment SET version = version + 1, body = ?1 WHERE id = ?2 AND version = ?3"))
            .param(Self::body(p))
            .param(p.id.clone())
            .param(version)
            .changed(1);
        let all: Vec<Statement> = std::iter::once(update).chain(more).collect();
        if sure(self.0.tx_with_status(&all))?.committed {
            Ok(version + 1)
        } else {
            Err(Fail::new("conflict_check_status"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::tests::method;
    use crate::request::tests::request;

    fn planned() -> Payment {
        Payment::plan("p-1".into(), request(), 1).unwrap()
    }

    fn go() -> Go {
        Go {
            id: "p-1".into(),
            version: 1,
            method: "site".into(),
            reference: Some("session".into()),
            occurrence: request().schedule("p-1").0,
            payment: request(),
            unpaid_confirmed: true,
            service_available: true,
        }
    }

    fn receipt(p: Payment, now: i64) -> Result<Payment> {
        p.settle(&request(), Evidence::Receipt, "c".repeat(64), now)
    }

    #[test]
    fn recovery_uses_the_recorded_route_even_if_the_method_name_is_reused() {
        let now = request().not_before();
        let run = |m: &Method| {
            let p = planned().run(&go(), m, "x".into(), now).unwrap();
            let stored = serde_json::to_vec(&p).unwrap();
            serde_json::from_slice::<Payment>(&stored).unwrap().attempt().unwrap().clone()
        };
        let connector = run(&method(false));
        assert!(!connector.missing_act_rules_out_submission(connector.until - 1));
        assert!(connector.missing_act_rules_out_submission(connector.until));
        let manual = run(&Method { connection: None, guide: Some("https://example.org".into()), ..method(false) });
        assert_eq!(manual.method, connector.method);
        assert_eq!(manual.via_connector, Some(false));
        assert!(!manual.missing_act_rules_out_submission(connector.until));
        let old: Attempt = serde_json::from_value(json!({"id":"x","method":"site","until":now})).unwrap();
        assert!(!old.missing_act_rules_out_submission(connector.until));
    }

    #[test]
    fn only_a_matching_review_inside_the_window_runs() {
        let t = request().not_before();
        let run = |go: Go, now| planned().run(&go, &method(false), "x".into(), now);
        assert!(run(go(), t).is_ok());
        for now in [t - 1, request().expires(), t + 365 * 86_400] {
            assert!(run(go(), now).is_err());
        }
        let mut other = crate::request::tests::value();
        other["fee"] = json!(124);
        other["total"] = json!(12_124);
        for bad in [
            Go { unpaid_confirmed: false, ..go() },
            Go { service_available: false, ..go() },
            Go { occurrence: go().occurrence.replace("2027", "2028"), ..go() },
            Go { payment: serde_json::from_value(other).unwrap(), ..go() },
        ] {
            assert!(run(bad, t).is_err());
        }
        assert!(Payment::plan("p-1".into(), request(), request().expires()).is_err());
    }

    #[test]
    fn a_method_to_prepare_runs_only_with_what_was_prepared() {
        let t = request().not_before();
        let m = method(true);
        assert!(planned().run(&go(), &m, "x".into(), t).is_err());
        let ready = || planned().prepare(&go(), &m, t).unwrap();
        assert!(ready().run(&Go { reference: Some("another".into()), ..go() }, &m, "x".into(), t).is_err());
        assert!(ready().run(&Go { method: "another".into(), ..go() }, &m, "x".into(), t).is_err());
        let again = ready().prepare(&Go { reference: Some("another".into()), ..go() }, &m, t).unwrap();
        assert!(again.run(&go(), &m, "x".into(), t).is_err(), "the session prepared last is the one");
        assert!(planned().prepare(&go(), &method(false), t).is_err());
    }

    #[test]
    fn an_attempt_is_neither_repeated_nor_settled_while_it_may_still_start() {
        let t = request().not_before();
        let m = method(true);
        let running = || planned().prepare(&go(), &m, t).unwrap().run(&go(), &m, "x".into(), t).unwrap();
        assert!(running().run(&go(), &m, "y".into(), t + 1).is_err());
        assert!(running().prepare(&go(), &m, t + 1).is_err());
        assert!(running().cancel().is_err());
        assert_eq!(running().word(t + ATTEMPT_SECS - 1), "running");
        assert!(receipt(running(), t + ATTEMPT_SECS - 1).is_err());
        assert_eq!(running().word(t + ATTEMPT_SECS), "unknown");
        assert!(running().run(&go(), &m, "y".into(), t + ATTEMPT_SECS).is_err(), "unknown is not permission to pay again");
        assert!(receipt(running(), t + ATTEMPT_SECS).is_ok());
        let back = running().not_started().unwrap();
        assert_eq!(back.state, State::Prepared);
        assert!(back.run(&go(), &m, "y".into(), t + 1).is_ok());
        assert!(running().reported().not_started().is_err(), "what was reported paid does not go back");
        assert!(receipt(running().reported(), t).is_ok());

        let looked = |p: Payment, now| p.found_not_paid(&request(), "the history shows nothing".into(), now);
        assert!(looked(running(), t + ATTEMPT_SECS - 1).is_err(), "it may still start");
        let again = looked(running(), t + ATTEMPT_SECS).unwrap();
        assert_eq!((again.state.clone(), again.not_paid.clone().unwrap().attempt), (State::Prepared, "x".into()));
        assert!(again.run(&go(), &m, "y".into(), t + ATTEMPT_SECS).is_ok());
        assert!(running().found_not_paid(&request(), " ".into(), t + ATTEMPT_SECS).is_err());
        assert!(looked(running().reported(), t + ATTEMPT_SECS).is_err() && looked(planned(), t).is_err());
        assert_eq!(running().ended(t + 1).word(t + 1), "unknown", "over as soon as the method says so");
        assert!(looked(running().ended(t + 1), t + 1).is_ok());
    }

    #[test]
    fn a_payment_ends_once_and_its_original_is_no_receipt() {
        let t = request().not_before();
        assert!(receipt(planned(), t).is_err());
        let cancelled = planned().cancel().unwrap();
        assert!(cancelled.clone().run(&go(), &method(false), "x".into(), t).is_err());
        assert!(receipt(cancelled, t).is_err());
        let shown = || planned().run(&go(), &Method { connection: None, guide: Some("https://pay.example/".into()), ..method(false) }, "x".into(), t).unwrap();
        assert_eq!(shown().word(t), "unknown", "the person may pay as soon as they are shown where");
        assert!(shown().settle(&request(), Evidence::Receipt, "a".repeat(64), t).is_err());
        assert!(shown().settle(&request(), Evidence::Receipt, "receipt".into(), t).is_err());
        let settled = receipt(shown(), t).unwrap();
        assert!(receipt(settled.clone(), t).is_err());
        assert!(settled.run(&go(), &method(false), "x".into(), t).is_err());
    }

    #[test]
    fn a_stored_payment_is_checked_again_when_it_is_read() {
        let mut v = json!(planned());
        assert_eq!(Payment { id: "p-1".into(), ..serde_json::from_value(v.clone()).unwrap() }, planned());
        v["request"]["total"] = json!(1);
        assert!(serde_json::from_value::<Payment>(v).is_err());
    }
}
