//! What is to be paid (`cpt.payment-request/1`), whoever reads the bill and however it is paid.
use crate::{Fail, Result};
use cpt_client::{days_of, is_sha256, name, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SCHEMA: &str = "cpt.payment-request/1";
pub const MAX_ITEMS: usize = 100;
/// In a currency's smallest unit. Far above any bill, far below where JSON numbers lose digits.
const MAX_AMOUNT: u64 = 1_000_000_000_000;
const MAX_WINDOW: i64 = 86_400;

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// `<scheme>:<identifier>`. A shown name can be forged, so none is kept here.
    pub payee: String,
    /// The bill's own identity, hashed by whoever read it. Never names a payment method: the
    /// same bill through another method is the same bill.
    pub bill: String,
    pub amount: u64,
    pub document_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
}

impl Item {
    pub fn scheme(&self) -> &str {
        self.payee.split_once(':').map_or("", |(scheme, _)| scheme)
    }

    fn valid(&self) -> bool {
        self.payee.len() <= 128
            && self.payee.split_once(':').is_some_and(|(scheme, id)| name::ok(scheme) && name::reference_ok(id))
            && is_sha256(&self.bill)
            && is_sha256(&self.document_sha256)
            && (1..=MAX_AMOUNT).contains(&self.amount)
            && self.due.as_deref().is_none_or(|d| days_of(d).is_some())
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema: String,
    compartment: String,
    items: Vec<Item>,
    currency: String,
    fee: u64,
    total: u64,
    not_before: String,
    expires: String,
}

/// A request that was checked: there is no other way to have one.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
#[serde(try_from = "Wire", into = "Wire")]
pub struct Request {
    wire: Wire,
    not_before: i64,
    expires: i64,
}

impl From<Request> for Wire {
    fn from(r: Request) -> Wire {
        r.wire
    }
}

/// A minute, because the schedule that opens the review counts in minutes.
fn minute(s: &str) -> Option<i64> {
    let t = chrono::DateTime::parse_from_rfc3339(s).ok()?;
    (t.timestamp() % 60 == 0 && t.timestamp_subsec_nanos() == 0 && t.timestamp() > 0).then(|| t.timestamp())
}

impl TryFrom<Wire> for Request {
    type Error = &'static str;

    fn try_from(w: Wire) -> std::result::Result<Request, &'static str> {
        if w.schema != SCHEMA || !name::ok(&w.compartment) {
            return Err("not a cpt.payment-request/1 of a compartment");
        }
        if w.items.is_empty() || w.items.len() > MAX_ITEMS || !w.items.iter().all(Item::valid) {
            return Err("invalid item");
        }
        if w.items.iter().map(|i| &i.bill).collect::<BTreeSet<_>>().len() != w.items.len() {
            return Err("the same bill twice");
        }
        if w.currency.len() != 3 || !w.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err("currency is three capital letters");
        }
        // No overflow: at most MAX_ITEMS amounts and a fee, each at most MAX_AMOUNT.
        if w.fee > MAX_AMOUNT || w.items.iter().map(|i| i.amount).sum::<u64>() + w.fee != w.total || w.total > MAX_AMOUNT {
            return Err("total is not the items and the fee");
        }
        let (Some(not_before), Some(expires)) = (minute(&w.not_before), minute(&w.expires)) else {
            return Err("times are RFC 3339 to the minute");
        };
        if expires <= not_before || expires - not_before > MAX_WINDOW {
            return Err("the window is at most 24 hours");
        }
        Ok(Request { wire: w, not_before, expires })
    }
}

impl Request {
    pub fn compartment(&self) -> &str {
        &self.wire.compartment
    }
    pub fn items(&self) -> &[Item] {
        &self.wire.items
    }
    pub fn currency(&self) -> &str {
        &self.wire.currency
    }
    pub fn fee(&self) -> u64 {
        self.wire.fee
    }
    pub fn total(&self) -> u64 {
        self.wire.total
    }
    pub fn not_before(&self) -> i64 {
        self.not_before
    }
    pub fn expires(&self) -> i64 {
        self.expires
    }
    pub fn open(&self, now: i64) -> bool {
        (self.not_before..self.expires).contains(&now)
    }

    /// The payment's id, from its bills alone: a lost answer to `plan` is found again.
    pub fn id(&self) -> String {
        let bills: BTreeSet<&str> = self.wire.items.iter().map(|i| i.bill.as_str()).collect();
        format!("p-{}", &sha256_hex(bills.into_iter().collect::<Vec<_>>().join("\n"))[..32])
    }

    /// The occurrence that opens the review, and the definition that makes it. In UTC, so
    /// that no country's time zone is written here.
    pub fn schedule(&self) -> (String, String) {
        let at = chrono::DateTime::<chrono::Utc>::from_timestamp(self.not_before, 0).expect("checked timestamp");
        let name = format!("payment-{}", &self.id()[2..]);
        let occurrence = format!("{name}-{}", at.format("%Y%m%dT%H%MZ"));
        let cron = at.format("%M %H %d %m *");
        let definition = format!(
            "schema = \"cpt.cron-schedule/1\"\nname = \"{name}\"\nsource = \"payment-review\"\ncron = \"{cron}\"\ntimezone = \"UTC\"\ndowntime = \"catchup\"\n"
        );
        (occurrence, definition)
    }

    /// Whether what a reader makes of the original now is what this asks to pay.
    pub fn agrees(&self, read: &Read) -> Result<()> {
        let same = |a: &Item, b: &Item| (&a.payee, &a.bill, a.amount, &a.document_sha256) == (&b.payee, &b.bill, b.amount, &b.document_sha256);
        // Each of the request's bills is another one: as many, and all of them found.
        let all = read.items.len() == self.items().len() && self.items().iter().all(|i| read.items.iter().any(|r| same(i, r)));
        if all && read.currency == self.currency() {
            Ok(())
        } else {
            Err(Fail::new("document_mismatch"))
        }
    }
}

/// What a reader found in an original: its part of a request.
#[derive(Deserialize, Serialize, Debug)]
pub struct Read {
    pub items: Vec<Item>,
    pub currency: String,
}

impl Read {
    pub fn checked(self) -> Result<Read> {
        if self.items.is_empty() || self.items.len() > MAX_ITEMS || !self.items.iter().all(Item::valid) {
            return Err(Fail::new("document_invalid"));
        }
        Ok(self)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::{json, Value};

    pub fn value() -> Value {
        json!({"schema":SCHEMA,"compartment":"demo","currency":"JPY","fee":123,"total":12123,
            "items":[{"payee":"power:0001","bill":"b".repeat(64),"amount":12000,"document_sha256":"a".repeat(64)}],
            "not_before":"2027-01-04T08:30:00+09:00","expires":"2027-01-04T09:00:00+09:00"})
    }

    pub fn request() -> Request {
        serde_json::from_value(value()).unwrap()
    }

    #[test]
    fn a_request_is_refused_unless_its_sum_parties_and_window_are_whole() {
        assert_eq!(serde_json::to_value(request()).unwrap(), value());
        let second = |bill: &str| json!({"payee":"rent:2","bill":bill.repeat(64),"amount":1,"document_sha256":"a".repeat(64)});
        for (pointer, bad) in [
            ("/total", json!(12124)),
            ("/total", json!(-1)),
            ("/fee", json!(u64::MAX)),
            ("/fee", json!(1.5)),
            ("/currency", json!("yen")),
            ("/compartment", json!("../demo")),
            ("/items", json!([])),
            ("/items/0/amount", json!(0)),
            ("/items/0/payee", json!("no scheme")),
            ("/items/0/bill", json!("0000-1234")),
            ("/items/0/due", json!("2027-02-30")),
            ("/items/0/card", json!("4111")),
            ("/expires", json!("2027-01-04T08:30:00+09:00")),
            ("/expires", json!("2027-01-05T08:31:00+09:00")),
            ("/not_before", json!("2027-01-04T08:30:01+09:00")),
            ("/card", json!("4111")),
        ] {
            let mut v = value();
            let (parent, key) = pointer.rsplit_once('/').unwrap();
            v.pointer_mut(parent).unwrap()[key] = bad;
            assert!(serde_json::from_value::<Request>(v).is_err(), "{pointer}");
        }
        let mut v = value();
        v["total"] = json!(12124);
        v["items"].as_array_mut().unwrap().push(second("b"));
        assert!(serde_json::from_value::<Request>(v.clone()).is_err(), "the same bill twice");
        v["items"][1] = second("c");
        let two: Request = serde_json::from_value(v.clone()).unwrap();
        v["items"].as_array_mut().unwrap().reverse();
        assert_eq!(serde_json::from_value::<Request>(v).unwrap().id(), two.id(), "the order of the bills is not part of the id");
        assert_ne!(two.id(), request().id());
    }

    #[test]
    fn the_review_is_scheduled_in_utc_at_the_start_of_the_window() {
        let (occurrence, definition) = request().schedule();
        assert!(occurrence.starts_with("payment-") && occurrence.ends_with("-20270103T2330Z"));
        assert!(definition.contains("30 23 03 01 *") && definition.contains("\"UTC\""));
    }

    #[test]
    fn a_reading_of_another_original_or_amount_does_not_agree() {
        let read = |item: Item| Read { items: vec![item], currency: "JPY".into() };
        let item = request().items()[0].clone();
        assert!(request().agrees(&read(item.clone())).is_ok());
        assert!(request().agrees(&read(Item { amount: 12001, ..item.clone() })).is_err());
        assert!(request().agrees(&read(Item { document_sha256: "c".repeat(64), ..item.clone() })).is_err());
        assert!(request().agrees(&Read { currency: "USD".into(), ..read(item.clone()) }).is_err());
        let mut two = value();
        two["total"] = json!(24123);
        two["items"].as_array_mut().unwrap().push(json!(Item { bill: "c".repeat(64), ..item.clone() }));
        let two: Request = serde_json::from_value(two).unwrap();
        assert!(two.agrees(&Read { items: vec![item.clone(), item], currency: "JPY".into() }).is_err(), "one of the two read twice");
    }
}
