//! cpt-tax-slip: reads a Japanese tax payment slip into what `cpt-payment` can pay
//! (`[cpt.provides."cpt.payment-document/1"]`). Pays nothing, and keeps nothing.
#![forbid(unsafe_code)]
use cpt_client::uses::{end, provide};
use cpt_client::{is_sha256, sha256_hex};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

const CONTRACT: &str = "cpt.payment-document/1";

/// What is printed on the slip. Never leaves this program but as its hash.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Slip {
    agency: String,
    number: String,
    category: String,
    tax_yen: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Document {
    /// A photo of the slip, read on this machine.
    Photo(PathBuf),
    /// Typed by the person, with the hash of the original they kept.
    Typed { slip: Slip, document_sha256: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    document: Document,
}

impl Slip {
    /// The item to pay. The page of the payment site makes the same `bill` from what it shows
    /// (projects/browser/extension/procedures/fregi-card.js).
    fn item(&self, document_sha256: &str) -> Result<Value, &'static str> {
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if self.agency.len() != 5
            || !matches!(self.number.len(), 11 | 12)
            || self.category.len() != 3
            || ![&self.agency, &self.number, &self.category].into_iter().all(|s| digits(s))
        {
            return Err("invalid_bill_format");
        }
        if !(1..10_000_000).contains(&self.tax_yen) || !is_sha256(document_sha256) {
            return Err("invalid_amount_or_document");
        }
        let bill = sha256_hex(format!("jp-tax/{}/{}/{}", self.agency, self.number, self.category));
        Ok(json!({ "payee": format!("jp-tax:{}", self.agency), "bill": bill, "amount": self.tax_yen, "document_sha256": document_sha256 }))
    }
}

/// The scanner and its pin, from this program's own command line: a provider runs as a copy
/// of what was accepted, so nothing is looked for beside it.
#[cfg(target_os = "macos")]
fn photo(path: &std::path::Path, scanner: Option<(&str, &str)>) -> Result<(Slip, String), &'static str> {
    use cpt_client::{files, pinned::pinned_command, run_bounded, Limits};
    use std::time::Duration;
    if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("invalid_photo_path");
    }
    let bytes = files::read_file_at_most(path, 10 * 1024 * 1024).map_err(|_| "photo_read_failed")?;
    // The same bytes make the fingerprint and are looked at.
    let digest = sha256_hex(&bytes);
    let (program, sha256) = scanner.ok_or("scanner_not_configured")?;
    let (mut command, _copy) = pinned_command(program, sha256).map_err(|_| "scanner_unavailable")?;
    let limits = Limits { within: Some(Duration::from_secs(30)), stdout: 512, stderr: 0, own_group: true };
    let output = run_bounded(&mut command, Some(bytes), &limits).map_err(|_| "scanner_unavailable_or_timeout")?;
    if !output.status.success() {
        return Err("photo_unverified");
    }
    let slip: Slip = serde_json::from_slice(&output.stdout).map_err(|_| "invalid_scan")?;
    if slip.number.len() != 12 {
        return Err("invalid_scan");
    }
    Ok((slip, digest))
}

#[cfg(not(target_os = "macos"))]
fn photo(_: &std::path::Path, _: Option<(&str, &str)>) -> Result<(Slip, String), &'static str> {
    Err("scanner_requires_macos")
}

fn answer(request: Request, scanner: Option<(&str, &str)>) -> Result<Value, &'static str> {
    let (slip, digest) = match request.document {
        Document::Photo(path) => photo(&path, scanner)?,
        Document::Typed { slip, document_sha256 } => (slip, document_sha256),
    };
    Ok(json!({ "items": [slip.item(&digest)?], "currency": "JPY" }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let scanner = match words[..] {
        [CONTRACT] => None,
        ["--scanner", program, sha256, CONTRACT] => Some((program, sha256)),
        _ => {
            eprintln!("usage: cpt-tax-slip [--scanner <absolute program> <sha256>] {CONTRACT}   (a provider: cpt-payment runs it)");
            std::process::exit(2);
        }
    };
    end(provide(CONTRACT, std::io::stdin().lock(), 8192, |_, request| answer(request, scanner)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slip() -> Slip {
        Slip { agency: "00000".into(), number: "000000000015".into(), category: "000".into(), tax_yen: 12000 }
    }

    #[test]
    fn a_slip_becomes_an_item_without_its_number() {
        let item = slip().item(&"a".repeat(64)).unwrap();
        // The same value as projects/browser/tests/fregi-card.test.mjs makes from a page.
        assert_eq!(item["bill"], sha256_hex("jp-tax/00000/000000000015/000"));
        assert_eq!((&item["payee"], &item["amount"]), (&json!("jp-tax:00000"), &json!(12000)));
        assert!(!item.to_string().contains("000000000015"));
    }

    #[test]
    fn a_slip_of_another_form_is_refused() {
        let ok = "a".repeat(64);
        for bad in [
            Slip { number: "12345-67890".into(), ..slip() },
            Slip { number: "1234567890".into(), ..slip() },
            Slip { agency: "0000".into(), ..slip() },
            Slip { category: "00a".into(), ..slip() },
            Slip { tax_yen: 0, ..slip() },
            Slip { tax_yen: 10_000_000, ..slip() },
        ] {
            assert!(bad.item(&ok).is_err());
        }
        assert!(slip().item("original").is_err());
        let typed = json!({"document":{"typed":{"slip":{"agency":"00000","number":"00000000001","category":"000","tax_yen":1},"document_sha256":ok}}});
        assert!(answer(serde_json::from_value(typed.clone()).unwrap(), None).is_ok());
        let mut card = typed;
        card["document"]["typed"]["slip"]["card"] = json!("x");
        assert!(serde_json::from_value::<Request>(card).is_err());
    }
}
