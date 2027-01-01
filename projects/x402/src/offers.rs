//! What may be bought: the operator's file. A seller's own words never add to it.
use crate::evm::{Address, Domain};
use cpt_client::{endpoint, files, name};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// The only currency paid. x402's own table of default tokens names dollar ones only.
pub const CURRENCY: &str = "USD";
/// A dollar has two digits after the point: a request's amounts are in cents.
const CENTS: u32 = 2;
const MAX_FILE: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    tokens: BTreeMap<String, Token>,
    #[serde(default)]
    offers: BTreeMap<String, Entry>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Token {
    network: String,
    asset: String,
    name: String,
    version: String,
    decimals: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    url: String,
    token: String,
    pay_to: String,
}

/// One thing to buy, checked.
pub struct Offer {
    pub url: String,
    /// CAIP-2, as `eip155:84532`.
    pub network: String,
    pub token: Domain,
    pub pay_to: Address,
    /// The token's smallest units in one cent.
    per_cent: u128,
}

impl Offer {
    fn new(e: &Entry, t: &Token) -> Result<Offer, &'static str> {
        let chain =
            t.network.strip_prefix("eip155:").filter(|c| !c.starts_with('0')).and_then(|c| c.bytes().all(|b| b.is_ascii_digit()).then(|| c.parse().ok())?);
        let (Some(chain), Some(contract)) = (chain, Address::parse(&t.asset)) else {
            return Err("a token is on eip155:<chain>, and its asset is an address (check its capital letters)");
        };
        if !name::line_ok(&t.name, 64) || !name::word_ok(&t.version, 16) || !(CENTS..=18).contains(&t.decimals) {
            return Err("a token has the name and version of its contract, and 2 to 18 decimals");
        }
        if !url_ok(&e.url) {
            return Err("url is https:// (or http:// on this machine, for a seller of your own tests), without a user or a fragment");
        }
        Ok(Offer {
            url: e.url.clone(),
            network: t.network.clone(),
            token: Domain { name: t.name.clone(), version: t.version.clone(), chain, contract },
            pay_to: Address::parse(&e.pay_to).ok_or("pay_to is an address (check its capital letters)")?,
            per_cent: 10u128.pow(t.decimals - CENTS),
        })
    }

    /// The payee of a payment request: the account itself, so that a rule's `payees` and the
    /// ledger name where the money goes, not a word of this file.
    pub fn payee(&self) -> String {
        format!("x402:{}:{}", self.network, self.pay_to)
    }

    pub fn units(&self, cents: u64) -> Option<u128> {
        u128::from(cents).checked_mul(self.per_cent)
    }

    /// `units` in cents, when it is a whole number of them.
    pub fn cents(&self, units: u128) -> Option<u64> {
        (units > 0 && units.is_multiple_of(self.per_cent)).then(|| (units / self.per_cent).try_into().ok())?
    }
}

/// A URL a signed payment may be sent to: where cpt sends secrets, without credentials or a
/// fragment. An offer's own query is part of what is bought.
fn url_ok(url: &str) -> bool {
    name::word_ok(url, 2048)
        && !url.contains('#')
        && url.parse::<ureq::http::Uri>().is_ok_and(|u| u.authority().is_some_and(|a| !a.as_str().contains('@')))
        && endpoint::may_carry_secret(url)
}

pub struct Offers(BTreeMap<String, Offer>);

impl Offers {
    pub fn load(path: &Path) -> Result<Offers, String> {
        Self::read(&files::read_text_at_most(path, MAX_FILE).map_err(|e| e.to_string())?)
    }

    pub fn read(text: &str) -> Result<Offers, String> {
        let f: File = toml::from_str(text).map_err(|e| e.message().to_owned())?;
        let mut all = BTreeMap::new();
        for (n, e) in &f.offers {
            let said = |why: &str| format!("offers.{n}: {why}");
            if !name::ok(n) {
                return Err(said(name::RULE));
            }
            let token = f.tokens.get(&e.token).ok_or_else(|| said("no such token"))?;
            all.insert(n.clone(), Offer::new(e, token).map_err(said)?);
        }
        Ok(Offers(all))
    }

    pub fn named(&self, n: &str) -> Option<&Offer> {
        self.0.get(n)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const FILE: &str = r#"
[tokens.usdc]
network = "eip155:84532"
asset = "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
name = "USDC"
version = "2"
decimals = 6
[offers.data]
url = "https://api.example.com/premium-data"
token = "usdc"
pay_to = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C"
"#;

    #[test]
    fn an_offer_names_the_account_and_counts_in_cents() {
        let all = Offers::read(FILE).unwrap();
        let o = all.named("data").unwrap();
        assert_eq!(o.payee(), "x402:eip155:84532:0x209693Bc6afc0C5328bA36FaF03C514EF312287C");
        // A payment request takes it: at most 128 bytes, its identifier a reference.
        assert!(o.payee().len() <= 128 && name::reference_ok(o.payee().split_once(':').unwrap().1));
        assert_eq!((o.units(1), o.units(150)), (Some(10_000), Some(1_500_000)));
        assert_eq!((o.cents(1_500_000), o.cents(10_001), o.cents(9_999), o.cents(0)), (Some(150), None, None, None));
        assert!(all.named("other").is_none());
    }

    #[test]
    fn a_file_that_says_something_else_is_refused_whole() {
        for (from, to) in [
            ("https://", "http://"),
            ("https://", "https://me@"),
            ("premium-data", "premium-data#x"),
            ("eip155:84532", "solana:84532"),
            ("eip155:84532", "eip155:+4532"),
            ("eip155:84532", "eip155:084532"),
            ("decimals = 6", "decimals = 1"),
            ("decimals = 6", "decimals = 19"),
            ("name = \"USDC\"", "name = \"\""),
            ("token = \"usdc\"", "token = \"usdt\""),
            ("0x2096", "0x2196"),
            ("0x036C", "0x036c"),
            ("[offers.data]", "[offers.\"../x\"]"),
            ("pay_to", "key = \"x\"\npay_to"),
        ] {
            assert!(FILE.contains(from), "{from}");
            assert!(Offers::read(&FILE.replacen(from, to, 1)).is_err(), "{to}");
        }
        assert!(Offers::read(&FILE.replace("https://api.example.com", "http://127.0.0.1:8402")).is_ok());
        assert!(Offers::read(&FILE.replace("https://api.example.com", "http://[::1]:8402")).is_ok());
        for bad in ["http://api.example.com", "http://localhost.evil.example", "http://127.0.0.1@evil.example", "https://u:p@api.example.com"] {
            assert!(Offers::read(&FILE.replace("https://api.example.com", bad)).is_err(), "{bad}");
        }
    }
}
