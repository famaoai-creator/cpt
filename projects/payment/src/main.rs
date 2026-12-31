//! Operator-side handoff ledger. Optional scoped tab request, no card credentials.
mod browser;
mod photo;
use chrono::{DateTime, FixedOffset, Timelike, Utc};
use cpt_client::{files, hold, is_sha256, name, sha256_hex, Cpt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

type Result<T> = std::result::Result<T, &'static str>;
const UNCERTAIN: &str = "store_unconfirmed_check_status";
const SITE: &str = "https://www.payment.eltax.lta.go.jp/";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bill {
    agency: String,
    number: String,
    category: String,
}

impl Bill {
    fn key(&self) -> Result<String> {
        if self.agency.len() != 5
            || !matches!(self.number.len(), 11 | 12)
            || self.category.len() != 3
            || ![&self.agency, &self.number, &self.category].iter().all(|s| s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("invalid_bill_format");
        }
        Ok(sha256_hex(format!("el-card-v1/{}/{}/{}", self.agency, self.number, self.category)))
    }
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Quote {
    document_sha256: String,
    tax_yen: u32,
    fee_yen: u32,
    total_yen: u32,
}

impl Quote {
    fn valid(&self) -> bool {
        is_sha256(&self.document_sha256)
            && (1..10_000_000).contains(&self.tax_yen)
            && self.tax_yen.checked_add(self.fee_yen) == Some(self.total_yen)
            && self.total_yen <= 11_000_000
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Plan {
        quote: Quote,
        due: String,
        expires: String,
    },
    Scan {},
    Status {},
    Cancel {
        version: i64,
    },
    Handoff {
        version: i64,
        quote: Quote,
        occurrence: String,
        unpaid_confirmed: bool,
        service_available: bool,
        bridge_session: Option<String>,
        #[serde(default)]
        direct: bool,
    },
    SubmitCard {
        version: i64,
        quote: Quote,
        bridge_session: String,
        unpaid_confirmed: bool,
    },
    Reconcile {
        version: i64,
        quote: Quote,
        receipt_sha256: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    bill: Option<Bill>,
    photo: Option<std::path::PathBuf>,
    request: Request,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Phase {
    Planned,
    AwaitingConfirmation,
    CardReview { session_sha256: String },
    SubmissionUnknown,
    ReportedPaid { receipt_sha256: String },
    Cancelled,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Plan {
    quote: Quote,
    due: i64,
    expires: i64,
    phase: Phase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    submit_until: Option<i64>,
}

fn timestamp(s: &str) -> Result<i64> {
    let t = DateTime::parse_from_rfc3339(s).map_err(|_| "invalid_time")?;
    if t.second() != 0 || t.timestamp_subsec_nanos() != 0 {
        return Err("minute_precision_required");
    }
    Ok(t.timestamp())
}

fn now() -> Result<i64> {
    Ok(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_err(|_| "clock_error")?.as_secs() as i64)
}

impl Plan {
    fn valid(&self) -> bool {
        self.quote.valid()
            && self.due > 0
            && self.due % 60 == 0
            && self.expires % 60 == 0
            && self.expires > self.due
            && self.expires - self.due <= 86400
            && DateTime::from_timestamp(self.expires, 0).is_some()
            && match &self.phase {
                Phase::SubmissionUnknown => self.submit_until.is_some_and(|t| t > self.due && t <= self.expires),
                Phase::CardReview { session_sha256 } => is_sha256(session_sha256) && self.submit_until.is_none(),
                _ => self.submit_until.is_none(),
            }
            && !matches!(&self.phase, Phase::ReportedPaid {receipt_sha256} if !is_sha256(receipt_sha256))
    }

    fn schedule(&self, key: &str) -> (String, String) {
        let utc = DateTime::<Utc>::from_timestamp(self.due, 0).expect("validated timestamp");
        let tokyo = utc.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap());
        let name = format!("tax-{}", &key[..32]);
        let occurrence = format!("{name}-{}", utc.format("%Y%m%dT%H%MZ"));
        let cron = tokyo.format("%M %H %d %m *");
        let definition = format!("schema = \"cpt.cron-schedule/1\"\nname = \"{name}\"\nsource = \"tax-review\"\ncron = \"{cron}\"\ntimezone = \"Asia/Tokyo\"\ndowntime = \"catchup\"\n");
        (occurrence, definition)
    }
}

fn transition(old: Option<Plan>, version: i64, req: Request, key: &str, now: i64) -> Result<Plan> {
    if let Request::Plan { quote, due, expires } = req {
        let p = Plan { quote, due: timestamp(&due)?, expires: timestamp(&expires)?, phase: Phase::Planned, submit_until: None };
        if !p.valid() || p.expires <= now {
            return Err("invalid_quote_or_window");
        }
        if old.is_some() || version != 0 {
            return Err("already_registered");
        }
        return Ok(p);
    }
    let mut p = old.ok_or("not_registered")?;
    if !p.valid() || version <= 0 {
        return Err("invalid_record");
    }
    p.phase = match req {
        Request::Status {} => return Ok(p),
        Request::Cancel { version: v } if v == version && p.phase == Phase::Planned => Phase::Cancelled,
        Request::Handoff { version: v, quote, occurrence, unpaid_confirmed, service_available, direct, bridge_session }
            if v == version && p.phase == Phase::Planned =>
        {
            if now < p.due || now >= p.expires || occurrence != p.schedule(key).0 {
                return Err("wrong_occurrence_or_window");
            }
            if quote != p.quote || !unpaid_confirmed || !service_available {
                return Err("review_required");
            }
            if direct {
                Phase::CardReview { session_sha256: sha256_hex(bridge_session.ok_or("missing_bridge_session")?) }
            } else {
                Phase::AwaitingConfirmation
            }
        }
        Request::SubmitCard { version: v, quote, bridge_session, unpaid_confirmed } if v == version => {
            if !matches!(&p.phase,Phase::CardReview{session_sha256} if *session_sha256==sha256_hex(&bridge_session))
                || quote != p.quote
                || !unpaid_confirmed
                || !(p.due..p.expires).contains(&now)
            {
                return Err("payment_review_required");
            }
            p.submit_until = Some(p.expires.min(now + 120));
            Phase::SubmissionUnknown
        }
        Request::Reconcile { version: v, quote, receipt_sha256 }
            if v == version && matches!(p.phase, Phase::AwaitingConfirmation | Phase::SubmissionUnknown | Phase::CardReview { .. }) =>
        {
            if p.submit_until.is_some_and(|until| now < until) {
                return Err("submission_still_possible_check_history");
            }
            p.submit_until = None;
            if quote != p.quote || !is_sha256(&receipt_sha256) || receipt_sha256 == quote.document_sha256 {
                return Err("check_receipt");
            }
            Phase::ReportedPaid { receipt_sha256 }
        }
        _ => return Err("stale_or_invalid_transition"),
    };
    Ok(p)
}

fn allowed(cpt: &Cpt, scope: &str) -> Result<()> {
    let a = cpt.call_within(&["hold", "list"], "cpt.holds/1", 65536, Duration::from_secs(10)).map_err(|_| "holds_unavailable")?;
    if !a.held {
        return Err("holds_unavailable");
    }
    let ext = format!("ext:payment/{scope}");
    for row in a.value["items"].as_array().ok_or("invalid_holds")? {
        let h = row["scope"].as_str().ok_or("invalid_hold")?;
        if hold::quiets(h, scope) || h == ext || h.starts_with(&format!("{ext}/")) {
            return Err("held");
        }
    }
    Ok(())
}

fn run() -> Result<Value> {
    let bytes = files::read_at_most(std::io::stdin().lock(), 8192).map_err(|_| "input_limit")?;
    let input: Input = serde_json::from_slice(&bytes).map_err(|_| "invalid_request")?;

    let cpt = Cpt::installed().map_err(|_| "missing_cpt")?;
    cpt.require_operator("payment").map_err(|_| "operator_context_required")?;
    let bill = match (input.bill, input.photo) {
        (Some(bill), None) if !matches!(input.request, Request::Scan {}) => bill,
        (None, Some(path)) => {
            let (scan, digest) = photo::read(&path)?;
            let tax = scan.tax_yen;
            let bill = scan.check(&digest, &input.request)?;
            if matches!(input.request, Request::Scan {}) {
                return Ok(json!({"schema":"payment.result/1","phase":"scanned","tax_yen":tax,"document_sha256":digest,"submitted":false}));
            }
            bill
        }
        _ => return Err("choose_one_bill_or_photo"),
    };
    let key = bill.key()?;
    let tab = match &input.request {
        Request::Handoff { bridge_session: Some(session), direct, .. } => Some(browser::tab(session, *direct)?),
        _ => None,
    };
    let a = cpt.call_within(&["which", "."], "cpt.which/1", 65536, Duration::from_secs(10)).map_err(|_| "missing_scope")?;
    let scope = a.value["compartment"].as_str().filter(|s| a.held && name::ok(s)).ok_or("missing_scope")?;
    let store = cpt.store("payment", scope);
    allowed(&cpt, scope)?;
    let kv = store.get_with_status(&key).map_err(|_| "store_unavailable")?;
    if kv.audit_pending {
        return Err(UNCERTAIN);
    }
    let mut version = kv.value.version;
    let old = kv.value.value.map(serde_json::from_value).transpose().map_err(|_| "invalid_record")?;
    let write = !matches!(input.request, Request::Status {});
    let submit_session = match &input.request {
        Request::SubmitCard { bridge_session, .. } => Some(bridge_session.clone()),
        _ => None,
    };
    let handoff = matches!(input.request, Request::Handoff { .. });
    if write {
        allowed(&cpt, scope)?;
    }
    let p = transition(old, version, input.request, &key, now()?)?;
    if write {
        let saved = store.cas_with_status(&key, &json!(p), version).map_err(|_| UNCERTAIN)?;
        if saved.audit_pending {
            return Err(UNCERTAIN);
        }
        version = saved.value.ok_or("conflict_check_status")?;
    }
    let mut out = json!({"schema":"payment.result/1","phase":p.phase,"version":version,"submitted":false,
        "tax_yen":p.quote.tax_yen,"fee_yen":p.quote.fee_yen,"total_yen":p.quote.total_yen,"due_unix":p.due,"expires_unix":p.expires});
    if p.phase == Phase::Planned {
        let (id, definition) = p.schedule(&key);
        out["occurrence"] = json!(id);
        out["definition"] = json!(definition);
    }
    if matches!(p.phase, Phase::SubmissionUnknown) {
        out["submitted"] = Value::Null;
        out["submit_until_unix"] = json!(p.submit_until);
        out["next_action"] = json!("do_not_resend_check_act_and_payment_history");
    }
    if handoff || submit_session.is_some() {
        allowed(&cpt, scope).map_err(|_| UNCERTAIN)?;
        if !(p.due..p.expires).contains(&now()?) {
            return Err(UNCERTAIN);
        }
        if let Some(session) = submit_session {
            let args = json!({"session":session,"bill_sha256":key,"tax_yen":p.quote.tax_yen,"fee_yen":p.quote.fee_yen,"total_yen":p.quote.total_yen,
            "expires":p.submit_until});
            out["browser"] = browser::request(&cpt, scope, args, true);
            if out["browser"]["status"] == "pending" {
                out["next_action"] = json!("review_pending_act_before_expiry_do_not_resend");
            }
        } else if let Some(tab) = tab {
            out["browser"] = browser::request(&cpt, scope, tab, false);
        } else {
            out["open_manually"] = json!(SITE);
        }
    }
    Ok(out)
}

fn main() {
    match run() {
        Ok(v) => println!("{v}"),
        Err(reason) => {
            println!("{}", json!({"schema":"payment.result/1","error":reason,"submitted":false}));
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote() -> Quote {
        Quote { document_sha256: "a".repeat(64), tax_yen: 12000, fee_yen: 123, total_yen: 12123 }
    }

    fn planned() -> Plan {
        transition(
            None,
            0,
            Request::Plan { quote: quote(), due: "2027-01-04T08:30:00+09:00".into(), expires: "2027-01-04T09:00:00+09:00".into() },
            &"a".repeat(64),
            1,
        )
        .unwrap()
    }

    #[test]
    fn only_matching_review_within_absolute_window_can_open() {
        let key = "a".repeat(64);
        let p = planned();
        let (id, def) = p.schedule(&key);
        assert!(id.ends_with("-20270103T2330Z"));
        assert!(def.contains("30 08 04 01 *"));
        let claim = |now, occurrence, quote, service_available| {
            transition(
                Some(planned()),
                1,
                Request::Handoff { version: 1, quote, occurrence, unpaid_confirmed: true, service_available, bridge_session: None, direct: false },
                &key,
                now,
            )
        };
        for t in [p.due - 1, p.expires, p.due + 365 * 86400] {
            assert!(claim(t, id.clone(), quote(), true).is_err());
        }
        assert!(claim(p.due, id.clone(), quote(), false).is_err());
        assert!(claim(p.due, id.replace("2027", "2028"), quote(), true).is_err());
        assert!(claim(p.due, id.clone(), Quote { document_sha256: "b".repeat(64), ..quote() }, true).is_err());
        assert!(claim(p.due, id.clone(), Quote { fee_yen: 124, total_yen: 12124, ..quote() }, true).is_err());
        assert_eq!(claim(p.due, id, quote(), true).unwrap().phase, Phase::AwaitingConfirmation);
    }

    #[test]
    fn reject_invalid_money_unexpected_fields_and_noncanonical_identifiers() {
        assert!(!Quote { fee_yen: u32::MAX, ..quote() }.valid());
        assert!(!Quote { tax_yen: 0, ..quote() }.valid());
        assert!(serde_json::from_value::<Request>(json!({"op":"status","card":"forbidden"})).is_err());
        assert!(Bill { agency: "00000".into(), number: "12345-67890".into(), category: "000".into() }.key().is_err());
        assert!(timestamp("2027-01-04T08:30:01+09:00").is_err());
    }

    #[test]
    fn payment_is_bound_to_one_session_and_cannot_settle_before_expiry() {
        let key = "a".repeat(64);
        let t = planned().due;
        let review = || Plan { phase: Phase::CardReview { session_sha256: sha256_hex("session") }, ..planned() };
        let request = || Request::SubmitCard { version: 2, quote: quote(), bridge_session: "session".into(), unpaid_confirmed: true };
        let claimed = || transition(Some(review()), 2, request(), &key, t).unwrap();
        let receipt = || Request::Reconcile { version: 3, quote: quote(), receipt_sha256: "b".repeat(64) };
        assert!(transition(Some(review()), 2, request(), &key, planned().expires).is_err());
        assert!(transition(Some(claimed()), 3, request(), &key, t + 1).is_err());
        assert!(transition(Some(claimed()), 3, receipt(), &key, t + 119).is_err());
        assert!(transition(Some(claimed()), 3, receipt(), &key, t + 120).is_ok());
    }

    #[test]
    fn cannot_cancel_after_claim_or_reuse_document_as_receipt() {
        let key = "a".repeat(64);
        let mut p = planned();
        let t = p.due;
        let cancelled = transition(Some(planned()), 1, Request::Cancel { version: 1 }, &key, t).unwrap();
        assert_eq!(cancelled.phase, Phase::Cancelled);
        let receipt = || Request::Reconcile { version: 2, quote: quote(), receipt_sha256: "a".repeat(64) };
        assert!(transition(Some(cancelled), 2, receipt(), &key, t).is_err());
        p.phase = Phase::AwaitingConfirmation;
        assert!(transition(Some(p), 2, receipt(), &key, t).is_err());
        assert!(transition(Some(Plan { phase: Phase::AwaitingConfirmation, ..planned() }), 2, Request::Cancel { version: 2 }, &key, t).is_err());
    }
}
