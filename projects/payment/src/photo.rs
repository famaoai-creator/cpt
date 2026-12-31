//! The same bounded bytes supply both the document fingerprint and the Vision input.
use super::{Bill, Request, Result};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    agency: String,
    number: String,
    category: String,
    pub tax_yen: u32,
}

impl Scan {
    pub fn check(self, digest: &str, request: &Request) -> Result<Bill> {
        if !(1..10_000_000).contains(&self.tax_yen) || self.number.len() != 12 {
            return Err("invalid_scan");
        }
        match request {
            Request::SubmitCard { quote, .. } | Request::Plan { quote, .. } | Request::Handoff { quote, .. } | Request::Reconcile { quote, .. }
                if quote.document_sha256 != digest || quote.tax_yen != self.tax_yen =>
            {
                return Err("photo_mismatch")
            }
            _ => {}
        }
        let bill = Bill { agency: self.agency, number: self.number, category: self.category };
        bill.key()?;
        Ok(bill)
    }
}

#[cfg(target_os = "macos")]
pub fn read(path: &std::path::Path) -> Result<(Scan, String)> {
    use cpt_client::{files, run_bounded, sha256_hex, Limits};
    use std::{process::Command, time::Duration};
    if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("invalid_photo_path");
    }
    let bytes = files::read_file_at_most(path, 10 * 1024 * 1024).map_err(|_| "photo_read_failed")?;
    let digest = sha256_hex(&bytes);
    let helper = std::env::current_exe().map_err(|_| "scanner_unavailable")?.with_file_name("cpt-payment-scan");
    let limits = Limits { within: Some(Duration::from_secs(30)), stdout: 512, stderr: 0, own_group: true };
    let output = run_bounded(&mut Command::new(helper), Some(bytes), &limits).map_err(|_| "scanner_unavailable_or_timeout")?;
    if !output.status.success() {
        return Err("photo_unverified");
    }
    let scan = serde_json::from_slice(&output.stdout).map_err(|_| "invalid_scan")?;
    Ok((scan, digest))
}

#[cfg(not(target_os = "macos"))]
pub fn read(_: &std::path::Path) -> Result<(Scan, String)> {
    Err("scanner_requires_macos")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Quote;

    #[test]
    fn wrong_image_or_total_never_registers() {
        let scan = || Scan { agency: "00000".into(), number: "000000000001".into(), category: "000".into(), tax_yen: 12000 };
        let digest = "a".repeat(64);
        let request = |tax_yen| Request::Plan {
            quote: Quote { document_sha256: digest.clone(), tax_yen, fee_yen: 100, total_yen: tax_yen + 100 },
            due: String::new(),
            expires: String::new(),
        };
        assert!(scan().check(&digest, &request(12000)).is_ok());
        assert!(scan().check(&digest, &request(12001)).is_err());
        assert!(scan().check(&"b".repeat(64), &request(12000)).is_err());
    }
}
