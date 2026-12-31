#![forbid(unsafe_code)]
//! cpt-x402: a payment method for `cpt-payment` (`cpt.payment-method/1`) that buys one thing
//! over HTTP with x402 version 2.
//!
//! ```text
//! cpt-x402 serve --offers <file> --out <dir>     the connector (MCP on stdio); the wallet's key in CPT_X402_KEY
//! cpt-x402 quote --offers <file> <offer>         what a payment request for the offer would say now; pays nothing
//! cpt-x402 address                               the account of the key in CPT_X402_KEY, to put tokens in
//! ```
mod evm;
mod offers;
mod pay;
mod wire;

use cpt_client::connector;
use offers::Offers;
use pay::Buyer;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: cpt-x402 serve --offers <file> --out <dir> | cpt-x402 quote --offers <file> <offer> | cpt-x402 address";

fn tools() -> Vec<Value> {
    let item = json!({ "type": "object", "additionalProperties": false, "required": ["payee", "bill", "amount"],
        "properties": { "payee": { "type": "string" }, "bill": { "type": "string" }, "amount": { "type": "integer", "minimum": 1 } } });
    vec![json!({
        "name": "execute",
        "description": "Buys one of the operator's offers with x402: the signed transfer moves money and cannot be taken back. Only cpt-payment asks for it.",
        "annotations": { "readOnlyHint": false, "destructiveHint": true },
        "inputSchema": { "type": "object", "additionalProperties": false,
            "required": ["schema", "attempt", "reference", "items", "currency", "fee", "total", "expires"],
            "properties": { "schema": { "const": "cpt.payment-method/1" }, "attempt": { "type": "string" },
                "reference": { "type": ["string", "null"], "description": "The name of the offer." },
                "items": { "type": "array", "minItems": 1, "maxItems": 1, "items": item }, "currency": { "type": "string" },
                "fee": { "type": "integer" }, "total": { "type": "integer" }, "expires": { "type": "integer" } } },
    })]
}

fn key() -> Result<evm::Key, String> {
    let key = std::env::var("CPT_X402_KEY").map_err(|_| "no wallet key (CPT_X402_KEY, from the compartment's secret box)")?;
    evm::Key::parse(key.trim()).ok_or_else(|| "CPT_X402_KEY is not a private key (32 bytes of hex)".into())
}

/// Prints an answer, or the reason there is none.
fn say(said: Result<String, String>) -> ExitCode {
    match said {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cpt-x402: {e}");
            ExitCode::from(1)
        }
    }
}

/// Its settings are read once. While they are wrong, every call says so and pays nothing.
fn buyer(offers: &str, out: &str) -> Result<Buyer, String> {
    let out = PathBuf::from(out);
    if !out.is_absolute() {
        return Err("--out is an absolute path".into());
    }
    let key = key()?;
    Ok(Buyer { offers: Offers::load(Path::new(offers))?, key, out })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["serve", "--offers", offers, "--out", out] => {
            let buyer = buyer(offers, out).inspect_err(|e| eprintln!("cpt-x402: {e}"));
            connector::serve("cpt-x402", env!("CARGO_PKG_VERSION"), tools(), |name, args| {
                let buyer = buyer.as_ref().map_err(|_| "settings_are_wrong")?;
                match name {
                    "execute" => Ok(connector::text(buyer.execute(args)?.to_string())),
                    _ => Err("no_such_tool".into()),
                }
            });
            ExitCode::SUCCESS
        }
        ["quote", "--offers", file, offer] => {
            let offers = Offers::load(Path::new(file));
            say(offers.and_then(|all| Ok(pay::quote(all.named(offer).ok_or("no_such_offer")?)?.to_string())))
        }
        ["address"] => say(key().map(|k| k.address().to_string())),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
