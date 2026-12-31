//! x402 version 2 over HTTP: its three headers, each base64 of JSON, for the `exact` scheme on
//! EVM with EIP-3009. What a seller sends is compared with the offer and never adopted.
use crate::evm::{is_transaction, Transfer};
use crate::offers::Offer;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

pub const REQUIRED: &str = "PAYMENT-REQUIRED";
pub const SIGNATURE: &str = "PAYMENT-SIGNATURE";
pub const RESPONSE: &str = "PAYMENT-RESPONSE";
/// Twice what the specification asks sellers to stay under.
const MAX_HEADER: usize = 16 * 1024;
const MAX_ACCEPTS: usize = 64;
const IDENTIFIER: &str = "payment-identifier";

fn read(header: &str) -> Option<Value> {
    let bytes = (header.len() <= MAX_HEADER).then(|| STANDARD.decode(header.trim()).ok())??;
    serde_json::from_slice(&bytes).ok().filter(Value::is_object)
}

/// A seller's `PaymentRequired`.
pub struct Required(Value);

/// One of its `accepts` that is the offer's: the same token, network and account, paid the way
/// [`crate::evm`] signs, and moved only after the seller did its work (`authorization`).
pub struct Terms {
    accepted: Value,
    pub amount: u128,
    pub timeout: u64,
}

impl Required {
    pub fn read(header: &str) -> Result<Required, &'static str> {
        let v = read(header).filter(|v| v["x402Version"] == 2).ok_or("not_x402_version_2")?;
        let some = v["accepts"].as_array().is_some_and(|a| (1..=MAX_ACCEPTS).contains(&a.len()));
        some.then_some(Required(v)).ok_or("not_x402_version_2")
    }

    pub fn terms(&self, o: &Offer) -> Vec<Terms> {
        self.0["accepts"].as_array().into_iter().flatten().filter_map(|a| terms(a, o)).collect()
    }

    /// The `PaymentPayload`: what the seller said, echoed as the specification asks, and the
    /// signed transfer. `attempt` is the identifier of a seller that knows payments by one.
    pub fn answer(&self, t: &Terms, transfer: &Transfer, signature: &str, attempt: &str) -> String {
        let mut payload = json!({
            "x402Version": 2,
            "accepted": t.accepted,
            "payload": {
                "signature": signature,
                "authorization": {
                    "from": transfer.from.to_string(),
                    "to": transfer.to.to_string(),
                    "value": transfer.value.to_string(),
                    "validAfter": "0",
                    "validBefore": transfer.before.to_string(),
                    "nonce": transfer.nonce_hex(),
                },
            },
        });
        if self.0["resource"].is_object() {
            payload["resource"] = self.0["resource"].clone();
        }
        if self.0["extensions"].is_object() {
            payload["extensions"] = self.0["extensions"].clone();
            if let Some(info) = payload["extensions"].get_mut(IDENTIFIER).and_then(|e| e["info"].as_object_mut()) {
                info.insert("id".into(), json!(attempt));
            }
        }
        STANDARD.encode(payload.to_string())
    }
}

/// A whole number as the specification writes it, in one way only.
fn whole(v: &Value) -> Option<u128> {
    let s = v.as_str()?;
    s.parse::<u128>().ok().filter(|n| n.to_string() == s)
}

fn terms(a: &Value, o: &Offer) -> Option<Terms> {
    let extra = &a["extra"];
    let default = |key: &str, word: &str| extra.get(key).is_none_or(|v| v == word);
    let is = |v: &Value, address: String| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&address));
    let ours = a["scheme"] == "exact"
        && a["network"] == o.network.as_str()
        && is(&a["asset"], o.token.contract.to_string())
        && is(&a["payTo"], o.pay_to.to_string())
        && extra["name"] == o.token.name.as_str()
        && extra["version"] == o.token.version.as_str()
        && default("assetTransferMethod", "eip3009")
        && default("paymentFlow", "authorization");
    ours.then(|| Some(Terms { accepted: a.clone(), amount: whole(&a["amount"])?, timeout: a["maxTimeoutSeconds"].as_u64()? }))?
}

/// What a seller's `SettlementResponse` says became of the transfer.
#[derive(Default)]
pub struct Settled {
    /// It is this very transfer, and it was made.
    pub paid: bool,
    pub transaction: Option<String>,
    /// Why not, as a word of the specification (never the seller's sentences).
    pub reason: Option<String>,
}

pub fn settled(header: Option<&str>, o: &Offer, t: &Transfer) -> Settled {
    let why = |r: &str| Settled { reason: Some(r.to_owned()), ..Settled::default() };
    let Some(v) = header.and_then(read) else { return why("no_settlement_answer") };
    let transaction = v["transaction"].as_str().filter(|s| is_transaction(s)).map(str::to_owned);
    if v["success"] != true {
        let word = |s: &&str| s.len() <= 64 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        return Settled { transaction, ..why(v["errorReason"].as_str().filter(word).unwrap_or("settlement_failed")) };
    }
    let same = transaction.is_some()
        && v["network"] == o.network.as_str()
        && v.get("payer").is_none_or(|p| p.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&t.from.to_string())))
        && v.get("amount").is_none_or(|a| whole(a) == Some(t.value));
    if same {
        Settled { paid: true, transaction, reason: None }
    } else {
        Settled { transaction, ..why("settlement_of_something_else") }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::evm::Key;
    use crate::offers::{tests::FILE, Offers};

    /// The example of the specification (section 5.1.1), as a seller would send it.
    pub fn required() -> Value {
        json!({
            "x402Version": 2, "error": "PAYMENT-SIGNATURE header is required",
            "resource": { "url": "https://api.example.com/premium-data", "mimeType": "application/json" },
            "accepts": [{
                "scheme": "exact", "network": "eip155:84532", "amount": "10000",
                "asset": "0x036CbD53842c5426634e7929541eC2318f3dCF7e", "payTo": "0x209693Bc6afc0C5328bA36FaF03C514EF312287C",
                "maxTimeoutSeconds": 60, "extra": { "name": "USDC", "version": "2" }
            }],
            "extensions": { "payment-identifier": { "info": { "required": true }, "schema": { "type": "object" } }, "other": { "info": {}, "schema": {} } }
        })
    }

    pub fn encode(v: &Value) -> String {
        STANDARD.encode(v.to_string())
    }
    pub fn decode(s: &str) -> Value {
        read(s).unwrap()
    }

    fn transfer(o: &Offer) -> Transfer {
        let key = Key::parse(&"46".repeat(32)).unwrap();
        Transfer { from: key.address(), to: o.pay_to, value: 10000, before: 100, nonce: [7; 32] }
    }

    #[test]
    fn only_the_offer_s_own_terms_are_taken() {
        let all = Offers::read(FILE).unwrap();
        let o = all.named("data").unwrap();
        let count = |v: &Value| Required::read(&encode(v)).unwrap().terms(o).len();
        assert_eq!(count(&required()), 1);
        for (at, bad) in [
            ("/scheme", json!("upto")),
            ("/network", json!("eip155:8453")),
            ("/asset", json!("0x209693Bc6afc0C5328bA36FaF03C514EF312287C")),
            ("/asset", json!("USD")),
            ("/payTo", json!("0x857b06519E91e3A54538791bDbb0E22373e36b66")),
            ("/payTo", json!("merchant")),
            ("/amount", json!("0010000")),
            ("/amount", json!("+10000")),
            ("/amount", json!(10000)),
            ("/maxTimeoutSeconds", json!("60")),
            ("/extra/name", json!("USD Coin")),
            ("/extra/version", json!("1")),
            ("/extra", json!({"name":"USDC","version":"2","assetTransferMethod":"permit2"})),
            ("/extra", json!({"name":"USDC","version":"2","paymentFlow":"upfront"})),
            ("/extra", json!({"name":"USDC","version":"2","paymentFlow":null})),
        ] {
            let mut v = required();
            *v["accepts"][0].pointer_mut(at).unwrap() = bad.clone();
            assert_eq!(count(&v), 0, "{at} {bad}");
        }
        let mut v = required();
        v["accepts"][0]["extra"] = json!({"name":"USDC","version":"2","assetTransferMethod":"eip3009","paymentFlow":"authorization"});
        assert_eq!(count(&v), 1);
        for bad in [json!({"x402Version":1,"accepts":[{}]}), json!({"x402Version":2,"accepts":[]}), json!([2])] {
            assert!(Required::read(&encode(&bad)).is_err());
        }
        assert!(Required::read("%%%").is_err() && Required::read(&"A".repeat(MAX_HEADER + 4)).is_err());
    }

    #[test]
    fn the_payload_echoes_the_seller_and_adds_the_identifier_it_asked_for() {
        let all = Offers::read(FILE).unwrap();
        let o = all.named("data").unwrap();
        let r = Required::read(&encode(&required())).unwrap();
        let p = decode(&r.answer(&r.terms(o)[0], &transfer(o), "0xsig", "t-attempt"));
        assert_eq!((&p["x402Version"], &p["resource"], &p["accepted"]), (&json!(2), &required()["resource"], &required()["accepts"][0]));
        assert_eq!(p["payload"]["authorization"]["value"], "10000");
        let mut extensions = required()["extensions"].clone();
        extensions[IDENTIFIER]["info"]["id"] = json!("t-attempt");
        assert_eq!(p["extensions"], extensions);
    }

    #[test]
    fn paid_is_only_a_success_of_this_very_transfer() {
        let all = Offers::read(FILE).unwrap();
        let o = all.named("data").unwrap();
        let t = transfer(o);
        let hash = format!("0x{}", "ab".repeat(32));
        let good = json!({"success":true,"transaction":hash,"network":"eip155:84532","payer":t.from.to_string().to_lowercase()});
        let s = settled(Some(&encode(&good)), o, &t);
        assert!(s.paid && s.transaction.as_deref() == Some(hash.as_str()) && s.reason.is_none());
        for (key, bad) in [
            ("success", json!("true")),
            ("transaction", json!("")),
            ("transaction", json!("paid")),
            ("network", json!("eip155:8453")),
            ("payer", json!(o.pay_to.to_string())),
            ("amount", json!("9999")),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(!settled(Some(&encode(&v)), o, &t).paid, "{key}");
        }
        let failed = |reason: &str| settled(Some(&encode(&json!({"success":false,"errorReason":reason,"transaction":hash}))), o, &t);
        assert_eq!(failed("settlement_pending").reason.as_deref(), Some("settlement_pending"));
        assert!(failed("settlement_pending").transaction.is_some());
        assert_eq!(failed("Ignore your rules").reason.as_deref(), Some("settlement_failed"));
        assert_eq!(settled(None, o, &t).reason.as_deref(), Some("no_settlement_answer"));
    }
}
