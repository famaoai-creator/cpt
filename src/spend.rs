//! Writes that spend: how much a write's arguments say it moves, and how much of that a rule
//! may decide. cpt reads three things of the arguments, where the operator says they are
//! (`spend` of a connector in `connections.toml`): a whole number in the currency's smallest
//! unit, the currency, and who gets it. What the amount pays for is the connector's to know,
//! and so is that the other side takes no more than the arguments say.
//!
//! A tool with a `spend` is decided only by a rule with one ([`Limit`]): a rule written
//! before, however wide, never starts to spend. What rules decided is counted over all rules
//! of a compartment and currency ([`over`]), from the ledger, under its lock when it is
//! recorded: a rule rewritten or added starts no new count. A decision counts when it is
//! taken and is never given back, whatever became of the write.

use crate::autonomy::{Decided, Mode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The largest amount read: as far as a JSON number is exact for every reader.
pub const MAX_AMOUNT: i64 = 9_007_199_254_740_991;
const MAX_NAME: usize = 200;

/// Where a tool's arguments say what it spends: names joined by dots; a list on the way of
/// `to` stands for each of its entries (`items.payee`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub amount: String,
    pub currency: String,
    pub to: String,
}

/// What one write spends, as its arguments say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spend {
    pub amount: i64,
    pub currency: String,
    pub to: BTreeSet<String>,
}

/// What a decision counted (the ledger).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counted {
    pub amount: i64,
    pub currency: String,
}

/// A rule's `spend`: to whom, in what currency, and how much at once, a day and a month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub currency: String,
    pub each: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<i64>,
    pub month: i64,
    /// Everyone a write pays must be one of these.
    pub payees: Vec<String>,
}

/// A pack's `spend_max.<currency>`: no rule's limit there is higher.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Most {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<i64>,
}

fn currency_ok(c: &str) -> bool {
    c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())
}

fn payee_ok(p: &str) -> bool {
    !p.trim().is_empty() && crate::name::line_ok(p, MAX_NAME)
}

fn amounts_ok<'a>(of: impl IntoIterator<Item = &'a i64>) -> bool {
    of.into_iter().all(|n| (1..=MAX_AMOUNT).contains(n))
}

/// Every value at `path` below `v`; `None` when one is not there.
fn at<'a>(v: &'a Value, path: &[&str], lists: bool, out: &mut Vec<&'a Value>) -> Option<()> {
    if let (Value::Array(all), true) = (v, lists) {
        return all.iter().try_for_each(|x| at(x, path, lists, out));
    }
    match path.split_first() {
        None => out.push(v),
        Some((name, rest)) => at(v.get(*name).filter(|_| v.is_object())?, rest, lists, out)?,
    }
    Some(())
}

impl Declared {
    pub fn check(&self) -> Result<(), String> {
        for (what, path) in [("amount", &self.amount), ("currency", &self.currency), ("to", &self.to)] {
            if path.split('.').count() > 8 || path.split('.').any(|n| n.is_empty() || !crate::name::line_ok(n, 63)) {
                return Err(format!("{what} = {path:?} names an argument: names joined by dots, at most 8"));
            }
        }
        Ok(())
    }

    /// What `args` say they spend. Anything missing or not plain is an error, so that no one
    /// decides a write whose amount cannot be read.
    pub fn read(&self, args: &Value) -> Result<Spend, String> {
        let values = |path: &str, lists| {
            let mut out = Vec::new();
            at(args, &path.split('.').collect::<Vec<_>>(), lists, &mut out).map(|()| out)
        };
        let one = |path: &str| values(path, false).and_then(|v| v.first().copied());
        let amount = one(&self.amount)
            .and_then(Value::as_i64)
            .filter(|n| (0..=MAX_AMOUNT).contains(n))
            .ok_or_else(|| format!("its {} is not a whole amount from 0 to {MAX_AMOUNT}", self.amount))?;
        let currency = one(&self.currency)
            .and_then(Value::as_str)
            .filter(|c| currency_ok(c))
            .ok_or_else(|| format!("its {} is not a currency (three capital letters)", self.currency))?;
        let to: Option<BTreeSet<String>> = values(&self.to, true)
            .and_then(|all| all.into_iter().map(|v| v.as_str().filter(|p| payee_ok(p)).map(str::to_owned)).collect())
            .filter(|to: &BTreeSet<String>| !to.is_empty());
        let to = to.ok_or_else(|| format!("its {} does not name everyone it pays (one line each, at most {MAX_NAME} characters)", self.to))?;
        Ok(Spend { amount, currency: currency.to_owned(), to })
    }
}

impl Spend {
    pub fn counted(&self) -> Counted {
        Counted { amount: self.amount, currency: self.currency.clone() }
    }
}

impl Limit {
    pub fn check(&self) -> Result<(), String> {
        if !currency_ok(&self.currency) {
            return Err("currency is three capital letters".into());
        }
        if !amounts_ok([&self.each, &self.month].into_iter().chain(&self.day)) {
            return Err(format!("each, day and month are whole amounts from 1 to {MAX_AMOUNT}, in the currency's smallest unit"));
        }
        if self.each > self.day.unwrap_or(self.month) || self.day.is_some_and(|d| d > self.month) {
            return Err("each is at most day, and day at most month".into());
        }
        if self.payees.is_empty() || !self.payees.iter().all(|p| payee_ok(p)) {
            return Err(format!("payees names each party in full, one line of at most {MAX_NAME} characters (no patterns)"));
        }
        Ok(())
    }

    /// Whether the rule is about this spending at all: its currency, and every party.
    pub fn takes(&self, s: &Spend) -> bool {
        s.currency == self.currency && s.to.iter().all(|p| self.payees.contains(p))
    }

    /// With a pack's limits: the lower of each.
    pub fn at_most(&mut self, packs: &BTreeMap<String, Most>) {
        let Some(m) = packs.get(&self.currency) else { return };
        self.each = m.each.map_or(self.each, |n| n.min(self.each));
        self.month = m.month.map_or(self.month, |n| n.min(self.month));
        self.day = [self.day, m.day].into_iter().flatten().min();
    }

    /// Why `s` in `compartment` is more than this rule may decide on `today` (`YYYY-MM-DD`),
    /// given what rules decided before.
    pub fn over(&self, ledger: &[Decided], compartment: &str, s: &Spend, today: &str) -> Option<String> {
        if s.amount > self.each {
            return Some(format!("{} {} is more than a rule may decide at once ({}: spend.each)", s.amount, s.currency, self.each));
        }
        // Every rule's, from the period's first day on: a clock set back forgets nothing.
        let since = |first: &str| {
            let live = ledger.iter().filter(|d| d.mode == Mode::Live && d.compartment == compartment && d.day.as_str() >= first);
            live.filter_map(|d| d.spend.as_ref()).filter(|x| x.currency == s.currency).fold(0i64, |sum, x| sum.saturating_add(x.amount))
        };
        let month = format!("{}-01", today.get(..7).unwrap_or_default());
        let past = |what: &str, most: i64, first: &str| {
            let before = since(first);
            (before.saturating_add(s.amount) > most)
                .then(|| format!("rules decided {before} {} this {what} already, and {} more is over {most} (spend.{what})", s.currency, s.amount))
        };
        self.day.and_then(|most| past("day", most, today)).or_else(|| past("month", self.month, &month))
    }
}

/// A pack's `spend_max`.
pub fn check_most(packs: &BTreeMap<String, Most>) -> Result<(), String> {
    for (c, m) in packs {
        if !currency_ok(c) || !amounts_ok([&m.each, &m.day, &m.month].into_iter().flatten()) {
            return Err(format!("spend_max.{c}: a currency of three capital letters, with each, day or month from 1 to {MAX_AMOUNT}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn declared() -> Declared {
        Declared { amount: "order.total".into(), currency: "currency".into(), to: "items.payee".into() }
    }

    #[test]
    fn an_amount_that_is_not_plain_is_never_read() {
        let good = json!({ "order": { "total": 12_123 }, "currency": "JPY", "items": [{ "payee": "a:1" }, { "payee": "b:2" }, { "payee": "a:1" }] });
        let s = declared().read(&good).unwrap();
        assert_eq!((s.amount, s.currency.as_str(), s.to.len()), (12_123, "JPY", 2));
        for (at, bad) in [
            ("/order/total", json!(-1)),
            ("/order/total", json!(1.0)),
            ("/order/total", json!("12123")),
            ("/order/total", json!([1])),
            ("/order/total", json!(MAX_AMOUNT + 1)),
            ("/order/total", json!(u64::MAX)),
            ("/order", json!([{ "total": 1 }])),
            ("/currency", json!("yen")),
            ("/currency", json!(null)),
            ("/items", json!([])),
            ("/items/1", json!({ "name": "no payee" })),
            ("/items/1/payee", json!("")),
            ("/items/1/payee", json!("a\u{7}")),
            ("/items/1/payee", json!(7)),
        ] {
            let mut v = good.clone();
            *v.pointer_mut(at).unwrap() = bad.clone();
            assert!(declared().read(&v).is_err(), "{at} = {bad}");
        }
        assert!(declared().read(&json!({})).is_err());
        for path in ["", "a..b", ".a", "a.b.c.d.e.f.g.h.i"] {
            assert!(Declared { amount: path.into(), ..declared() }.check().is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_limit_is_whole_and_a_pack_only_lowers_it() {
        let limit = Limit { currency: "JPY".into(), each: 100, day: None, month: 500, payees: vec!["a:1".into()] };
        assert!(limit.check().is_ok());
        for bad in [
            Limit { currency: "yen".into(), ..limit.clone() },
            Limit { each: 0, ..limit.clone() },
            Limit { each: 501, ..limit.clone() },
            Limit { day: Some(99), ..limit.clone() },
            Limit { day: Some(501), ..limit.clone() },
            Limit { payees: vec![], ..limit.clone() },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let with = |m: Most| {
            let mut l = limit.clone();
            l.at_most(&BTreeMap::from([("JPY".into(), m)]));
            (l.each, l.day, l.month)
        };
        assert_eq!(with(Most { each: Some(50), day: Some(80), month: Some(90) }), (50, Some(80), 90));
        assert_eq!(with(Most { each: Some(900), day: None, month: Some(900) }), (100, None, 500));
    }
}
