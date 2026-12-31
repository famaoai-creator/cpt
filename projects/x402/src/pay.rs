//! One purchase: ask the price, compare it with what was approved, sign once, send once.
//!
//! Until the signed transfer is sent, whatever stops it is an error: nothing was started and
//! nothing will be. From then on the seller may have it settled until `validBefore`, whatever
//! it answers, so only its own success is `reported` and everything else is `unknown`.
use crate::evm::{self, Key, Transfer};
use crate::offers::{Offer, Offers, CURRENCY};
use crate::wire::{self, Required, Terms};
use cpt_client::{clip, files, name, now_unix};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CONTRACT: &str = "cpt.payment-method/1";
const QUOTE_WAIT: Duration = Duration::from_secs(20);
/// A seller refuses a transfer that ends sooner than about this, and so does this program.
const LEAST: u64 = 10;
/// How long after the transfer has ended a seller's answer is still waited for.
const AFTER: u64 = 10;
/// The largest content kept.
const MAX_CONTENT: u64 = 8 << 20;

type Refused = &'static str;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    payee: String,
    #[allow(dead_code)] // the ledger's business
    bill: String,
    amount: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    schema: String,
    attempt: String,
    reference: Option<String>,
    items: Vec<Item>,
    currency: String,
    fee: u64,
    total: u64,
    expires: u64,
}

pub struct Buyer {
    pub offers: Offers,
    pub key: Key,
    /// Where each attempt's record and the content it bought are kept.
    pub out: PathBuf,
}

fn get(url: &str, signature: Option<&str>, wait: Duration) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    // No redirect: the offer is this address. No connection used again: one that the seller had
    // closed would lose the payment's answer.
    let agent: ureq::Agent =
        ureq::Agent::config_builder().max_redirects(0).max_idle_connections(0).http_status_as_error(false).timeout_global(Some(wait)).build().into();
    let request = agent.get(url);
    match signature {
        Some(s) => request.header(wire::SIGNATURE, s).call(),
        None => request.call(),
    }
}

fn header<'a>(r: &'a ureq::http::Response<ureq::Body>, name: &str) -> Option<&'a str> {
    r.headers().get(name).and_then(|v| v.to_str().ok())
}

/// The seller's terms for `o`, without paying.
fn ask(o: &Offer) -> Result<(Required, Vec<Terms>), Refused> {
    let r = get(&o.url, None, QUOTE_WAIT).map_err(|_| "seller_did_not_answer")?;
    if r.status() != 402 {
        return Err("seller_asks_for_no_payment");
    }
    let required = Required::read(header(&r, wire::REQUIRED).ok_or("not_x402_version_2")?)?;
    let terms = required.terms(o);
    if terms.is_empty() {
        return Err("terms_are_not_the_offer");
    }
    Ok((required, terms))
}

/// What a payment request for `o` would say now.
pub fn quote(o: &Offer) -> Result<Value, Refused> {
    let (_, terms) = ask(o)?;
    let cents = terms.iter().find_map(|t| o.cents(t.amount)).ok_or("price_is_not_whole_cents")?;
    Ok(json!({ "payee": o.payee(), "currency": CURRENCY, "amount": cents }))
}

/// `<out>/<attempt>.json`: what is known of the attempt, for whoever has to look it up.
struct Record {
    path: PathBuf,
    said: Value,
}

impl Record {
    /// The attempt's right to run. `None`: it was already taken.
    fn take(out: &Path, attempt: &str) -> Result<Option<Record>, Refused> {
        let cannot = "record_cannot_be_written";
        std::fs::create_dir_all(out).map_err(|_| cannot)?;
        let r = Record { path: out.join(format!("{attempt}.json")), said: json!({ "attempt": attempt, "state": "not_sent" }) };
        match files::create_new_private(&r.path, r.said.to_string().as_bytes()) {
            Ok(()) => Ok(Some(r)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(None),
            Err(_) => Err(cannot),
        }
    }

    fn write(&mut self, more: Value) -> io::Result<()> {
        for (k, v) in more.as_object().into_iter().flatten() {
            self.said[k] = v.clone();
        }
        files::replace_private(&self.path, self.said.to_string().as_bytes())
    }
}

impl Buyer {
    pub fn execute(&self, args: &Value) -> Result<Value, Refused> {
        let a = Asked::deserialize(args).ok().filter(|a| a.schema == CONTRACT && name::id_ok(&a.attempt) && a.attempt.len() >= 16).ok_or("invalid_request")?;
        let Some(mut record) = Record::take(&self.out, &a.attempt)? else {
            // Whatever became of it, this call cannot say that nothing was started.
            return Ok(json!({ "state": "unknown", "reason": "attempt_already_made" }));
        };
        let refused = |record: &mut Record, why: Refused| {
            let _ = record.write(json!({ "reason": why }));
            why
        };
        let (o, units) = self.approved(&a).map_err(|e| refused(&mut record, e))?;
        let (header, transfer) = self.signed(&a, o, units).map_err(|e| refused(&mut record, e))?;
        // Before it is sent, so that a lost answer leaves what to look up. Not the signature:
        // whoever has it can submit the transfer.
        record
            .write(json!({
                "state": "unknown", "reason": "sent", "offer": a.reference, "url": o.url, "network": o.network,
                "asset": o.token.contract.to_string(), "units": units.to_string(), "from": transfer.from.to_string(),
                "to": transfer.to.to_string(), "nonce": transfer.nonce_hex(), "valid_before": transfer.before,
            }))
            .map_err(|_| "record_cannot_be_written")?;
        Ok(self.send(o, &header, &transfer, &mut record, &a.attempt))
    }

    /// The offer and the token's units that the approved request is for.
    fn approved(&self, a: &Asked) -> Result<(&Offer, u128), Refused> {
        let [item] = a.items.as_slice() else { return Err("one_item_only") };
        if a.fee != 0 || a.total != item.amount || a.currency != CURRENCY {
            return Err("only_dollars_without_a_fee");
        }
        let o = a.reference.as_deref().and_then(|r| self.offers.named(r)).ok_or("no_such_offer")?;
        if item.payee != o.payee() {
            return Err("payee_is_not_the_offer");
        }
        Ok((o, o.units(item.amount).filter(|u| *u > 0).ok_or("invalid_request")?))
    }

    fn signed(&self, a: &Asked, o: &Offer, units: u128) -> Result<(String, Transfer), Refused> {
        let left = |before: u64| u64::try_from(now_unix()).ok().filter(|now| now + LEAST <= before).ok_or("window_is_over");
        left(a.expires)?;
        let (required, terms) = ask(o)?;
        let t = terms.iter().find(|t| t.amount == units).ok_or("price_is_not_the_approved_amount")?;
        // The time is read again: the seller took some to answer.
        let before = a.expires.min(left(a.expires)?.saturating_add(t.timeout));
        left(before)?;
        let transfer = Transfer { from: self.key.address(), to: o.pay_to, value: units, before, nonce: evm::nonce(&a.attempt) };
        let signature = self.key.sign(&o.token, &transfer).ok_or("cannot_sign")?;
        Ok((required.answer(t, &transfer, &signature, &a.attempt), transfer))
    }

    fn send(&self, o: &Offer, header_value: &str, transfer: &Transfer, record: &mut Record, attempt: &str) -> Value {
        let now = u64::try_from(now_unix()).unwrap_or(transfer.before);
        let wait = Duration::from_secs(transfer.before.saturating_sub(now) + AFTER);
        let Ok(r) = get(&o.url, Some(header_value), wait) else {
            let _ = record.write(json!({ "reason": "answer_was_lost" }));
            return json!({ "state": "unknown", "reason": "answer_was_lost" });
        };
        let s = wire::settled(header(&r, wire::RESPONSE), o, transfer);
        let mut said = json!({ "state": if s.paid { "reported" } else { "unknown" } });
        for (key, v) in [("reason", s.reason), ("transaction", s.transaction)] {
            if let Some(v) = v {
                said[key] = json!(v);
            }
        }
        let mut more = json!({ "reason": null, "status": r.status().as_u16() });
        more.as_object_mut().unwrap().extend(said.as_object().unwrap().clone());
        // The payment's own outcome first: the content may be slow or never end.
        let _ = record.write(more);
        if s.paid && r.status().is_success() {
            let content = self.keep(r, attempt);
            let _ = record.write(json!({ "content": content }));
            said["content"] = content;
        }
        said
    }

    /// The content that was bought, beside the record. Losing it does not undo the payment.
    fn keep(&self, mut r: ureq::http::Response<ureq::Body>, attempt: &str) -> Value {
        let kind = header(&r, "content-type").map(|t| clip(t, 128));
        let Ok(bytes) = r.body_mut().with_config().limit(MAX_CONTENT).read_to_vec() else {
            return json!({ "error": "not_received_whole_or_too_large" });
        };
        let file = format!("{attempt}.body");
        match files::create_new_private(&self.out.join(&file), &bytes) {
            Ok(()) => json!({ "file": file, "type": kind, "bytes": bytes.len(), "sha256": cpt_client::sha256_hex(&bytes) }),
            Err(_) => json!({ "error": "cannot_be_written" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evm::signer;
    use crate::offers::tests::FILE;
    use crate::wire::tests::{decode, encode, required};
    use cpt_client::http;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};

    const ATTEMPT: &str = "t-00000000-0000-4000-8000-000000000001";
    const PAYEE: &str = "x402:eip155:84532:0x209693Bc6afc0C5328bA36FaF03C514EF312287C";

    /// A seller that answers one connection with each of `answers` (none: it hangs up) and
    /// says which payment, if any, each request carried.
    fn seller(answers: Vec<Option<String>>) -> (String, Receiver<Option<String>>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/premium-data", l.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for answer in answers {
                let (stream, _) = l.accept().unwrap();
                let head = http::read_head(&mut io::BufReader::new(&stream)).unwrap();
                tx.send(head.header(wire::SIGNATURE).map(str::to_owned)).unwrap();
                if let Some(a) = answer {
                    (&stream).write_all(a.as_bytes()).unwrap();
                }
            }
        });
        (url, rx)
    }

    fn http(status: &str, headers: &[(&str, String)], body: &str) -> Option<String> {
        let headers: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        Some(format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()))
    }
    fn price(v: &Value) -> Option<String> {
        http("402 Payment Required", &[(wire::REQUIRED, encode(v))], "{}")
    }
    fn settlement(more: Value) -> (&'static str, String) {
        let mut v = json!({ "success": true, "transaction": format!("0x{}", "ab".repeat(32)), "network": "eip155:84532" });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        (wire::RESPONSE, encode(&v))
    }

    fn buyer(url: &str, out: &Path) -> Buyer {
        let file = FILE.replace("https://api.example.com/premium-data", url);
        Buyer { offers: Offers::read(&file).unwrap(), key: Key::parse(&"46".repeat(32)).unwrap(), out: out.to_owned() }
    }
    fn asked(within: i64) -> Value {
        json!({ "schema": CONTRACT, "attempt": ATTEMPT, "reference": "data", "currency": "USD", "fee": 0, "total": 1,
                "items": [{ "payee": PAYEE, "bill": "a".repeat(64), "amount": 1 }], "expires": now_unix() + within })
    }
    fn record(out: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(out.join(format!("{ATTEMPT}.json"))).unwrap()).unwrap()
    }

    #[test]
    fn a_purchase_signs_what_was_approved_and_keeps_what_it_bought() {
        let out = tempfile::tempdir().unwrap();
        let (url, seen) = seller(vec![price(&required()), http("200 OK", &[settlement(json!({})), ("Content-Type", "text/plain".into())], "the data")]);
        let b = buyer(&url, out.path());
        let args = asked(90);
        let said = b.execute(&args).unwrap();
        assert_eq!((&said["state"], &said["content"]["bytes"]), (&json!("reported"), &json!(8)), "{said}");
        assert!(seen.recv().unwrap().is_none(), "the price is asked without a payment");
        let sent = seen.recv().unwrap().unwrap();
        let p = decode(&sent)["payload"].clone();
        let auth = &p["authorization"];
        let o = b.offers.named("data").unwrap();
        let before: u64 = auth["validBefore"].as_str().unwrap().parse().unwrap();
        // The seller gave 60 seconds, which end before the approved window.
        assert!(before <= u64::try_from(now_unix()).unwrap() + 60 && before < args["expires"].as_u64().unwrap());
        let t = Transfer { from: b.key.address(), to: o.pay_to, value: 10_000, before, nonce: evm::nonce(ATTEMPT) };
        assert_eq!((auth["value"].as_str(), auth["nonce"].as_str()), (Some("10000"), Some(t.nonce_hex().as_str())));
        let signature = p["signature"].as_str().unwrap();
        assert!(signer(&o.token, &t, 0, signature) == Some(t.from));
        // What is kept names the transfer, and could not make it.
        let r = record(out.path());
        assert_eq!(
            (&r["state"], &r["nonce"], &r["status"], &r["content"]["file"]),
            (&json!("reported"), &json!(t.nonce_hex()), &json!(200), &json!(format!("{ATTEMPT}.body")))
        );
        assert_eq!(std::fs::read(out.path().join(format!("{ATTEMPT}.body"))).unwrap(), b"the data");
        for secret in [signature, &sent, &"46".repeat(32)] {
            assert!(!r.to_string().contains(secret) && !said.to_string().contains(secret));
        }
        // Asked again, it does nothing, and does not say that nothing was started.
        assert_eq!(b.execute(&args).unwrap()["state"], "unknown");
        assert!(seen.recv().is_err());
    }

    #[test]
    fn the_transfer_never_outlives_the_approved_window() {
        let out = tempfile::tempdir().unwrap();
        let mut long = required();
        long["accepts"][0]["maxTimeoutSeconds"] = json!(u64::MAX);
        let (url, seen) = seller(vec![price(&long), http("200 OK", &[settlement(json!({}))], "")]);
        let args = asked(30);
        assert_eq!(buyer(&url, out.path()).execute(&args).unwrap()["state"], "reported");
        seen.recv().unwrap();
        let p = decode(&seen.recv().unwrap().unwrap());
        assert_eq!(p["payload"]["authorization"]["validBefore"], args["expires"].to_string());
    }

    #[test]
    fn whatever_stops_it_before_the_transfer_is_sent_is_an_error_and_sends_none() {
        let with = |at: &str, to: Value| {
            let mut v = required();
            *v.pointer_mut(at).unwrap() = to;
            price(&v)
        };
        for (answer, why) in [
            (with("/accepts/0/amount", json!("10001")), "price_is_not_the_approved_amount"),
            (with("/accepts/0/amount", json!("20000")), "price_is_not_the_approved_amount"),
            (with("/accepts/0/payTo", json!("0x857b06519E91e3A54538791bDbb0E22373e36b66")), "terms_are_not_the_offer"),
            (with("/accepts/0/maxTimeoutSeconds", json!(3)), "window_is_over"),
            (with("/x402Version", json!(1)), "not_x402_version_2"),
            (http("402 Payment Required", &[], "{}"), "not_x402_version_2"),
            (http("200 OK", &[], "free"), "seller_asks_for_no_payment"),
            (http("307 Temporary Redirect", &[("Location", "/other".into())], ""), "seller_asks_for_no_payment"),
            (None, "seller_did_not_answer"),
        ] {
            let out = tempfile::tempdir().unwrap();
            let (url, seen) = seller(vec![answer]);
            assert_eq!(buyer(&url, out.path()).execute(&asked(90)), Err(why));
            assert_eq!(seen.iter().collect::<Vec<_>>(), [None], "{why}");
            assert_eq!((&record(out.path())["state"], &record(out.path())["reason"]), (&json!("not_sent"), &json!(why)));
        }
    }

    #[test]
    fn a_request_that_is_not_the_offer_s_asks_the_seller_nothing() {
        let out = tempfile::tempdir().unwrap();
        let b = buyer("http://127.0.0.1:1/", out.path());
        for (at, bad, why) in [
            ("/fee", json!(1), "only_dollars_without_a_fee"),
            ("/total", json!(2), "only_dollars_without_a_fee"),
            ("/currency", json!("JPY"), "only_dollars_without_a_fee"),
            ("/reference", json!("other"), "no_such_offer"),
            ("/reference", Value::Null, "no_such_offer"),
            ("/items/0/payee", json!("x402:eip155:8453:0x209693Bc6afc0C5328bA36FaF03C514EF312287C"), "payee_is_not_the_offer"),
            ("/expires", json!(now_unix() + 5), "window_is_over"),
            ("/schema", json!("another/1"), "invalid_request"),
            ("/attempt", json!("../0000000000000000"), "invalid_request"),
        ] {
            let mut a = asked(90);
            *a.pointer_mut(at).unwrap() = bad;
            a["attempt"] = if at == "/attempt" { a["attempt"].clone() } else { json!(format!("t-{:016}{}", at.len(), why.len())) };
            let _ = std::fs::remove_dir_all(out.path());
            assert_eq!(b.execute(&a), Err(why), "{at}");
        }
        // Somewhere no record can be made, nothing is sent either.
        let file = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(buyer("http://127.0.0.1:1/", file.path()).execute(&asked(90)), Err("record_cannot_be_written"));
    }

    #[test]
    fn once_sent_only_the_seller_s_own_success_is_reported() {
        let failed = settlement(json!({"success": false, "errorReason": "insufficient_funds", "transaction": ""}));
        let pending = settlement(json!({"success": false, "errorReason": "settlement_pending"}));
        for (answer, state, why) in [
            (None, "unknown", json!("answer_was_lost")),
            (http("200 OK", &[], "data"), "unknown", json!("no_settlement_answer")),
            (http("402 Payment Required", &[failed], "{}"), "unknown", json!("insufficient_funds")),
            (http("402 Payment Required", &[pending], "{}"), "unknown", json!("settlement_pending")),
            (http("500 Oops", &[], ""), "unknown", json!("no_settlement_answer")),
            // It took the money and failed: paid all the same.
            (http("500 Oops", &[settlement(json!({}))], ""), "reported", Value::Null),
        ] {
            let out = tempfile::tempdir().unwrap();
            let (url, seen) = seller(vec![price(&required()), answer]);
            let said = buyer(&url, out.path()).execute(&asked(90)).unwrap();
            assert_eq!((&said["state"], &said["reason"]), (&json!(state), &why));
            assert_eq!(seen.iter().count(), 2, "sent once");
            assert_eq!((&record(out.path())["state"], &record(out.path())["reason"]), (&json!(state), &why));
            assert!(record(out.path())["valid_before"].is_u64() && said.get("ended").is_none());
        }
    }

    #[test]
    fn content_that_is_cut_off_does_not_undo_the_payment() {
        let out = tempfile::tempdir().unwrap();
        let (name, value) = settlement(json!({}));
        let cut = Some(format!("HTTP/1.1 200 OK\r\n{name}: {value}\r\nContent-Length: 100\r\n\r\nhalf"));
        let (url, _seen) = seller(vec![price(&required()), cut]);
        let said = buyer(&url, out.path()).execute(&asked(90)).unwrap();
        assert_eq!((&said["state"], &said["content"]["error"]), (&json!("reported"), &json!("not_received_whole_or_too_large")));
    }

    #[test]
    fn a_quote_is_what_a_request_would_say() {
        let out = tempfile::tempdir().unwrap();
        let (url, seen) = seller(vec![price(&required())]);
        let b = buyer(&url, out.path());
        assert_eq!(quote(b.offers.named("data").unwrap()).unwrap(), json!({ "payee": PAYEE, "currency": "USD", "amount": 1 }));
        assert_eq!(seen.iter().collect::<Vec<_>>(), [None]);
        let mut small = required();
        small["accepts"][0]["amount"] = json!("1000");
        let (url, _seen) = seller(vec![price(&small)]);
        assert_eq!(quote(buyer(&url, out.path()).offers.named("data").unwrap()), Err("price_is_not_whole_cents"));
    }
}
