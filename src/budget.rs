//! Spending limits per compartment: the operator's, in `<config>/budgets.toml`.
//!
//! ```toml
//! [company-b]
//! monthly = 50.0     # in the price list's currency, per calendar month (UTC)
//! ```
//!
//! `cpt run` refuses to start a session of a compartment that has spent its month's
//! budget, by what `cpt cost` counts (priced usage; usage without a price is named, not
//! guessed). A compartment with a budget needs a price list: without one cpt cannot tell
//! what it spent, and refuses. A session already running is not cut short.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const BUDGETS_FILE: &str = "budgets.toml";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub monthly: Option<f64>,
    pub work_tokens: Option<u64>,
}

pub fn load(config_dir: &Path) -> Result<BTreeMap<String, Budget>, String> {
    let path = config_dir.join(BUDGETS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let b: BTreeMap<String, Budget> = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some((k, _)) = b.iter().find(|(_, v)| v.monthly.is_some_and(|m| !m.is_finite() || m < 0.0)) {
        return Err(format!("{}: [{k}] monthly is a number of 0 or more", path.display()));
    }
    if let Some((k, _)) = b.iter().find(|(_, v)| v.monthly.is_none() && v.work_tokens.is_none()) {
        return Err(format!("{}: [{k}] set monthly or work_tokens", path.display()));
    }
    Ok(b)
}

/// Where a compartment stands this month.
#[derive(Debug, Clone, Serialize)]
pub struct Standing {
    pub compartment: String,
    pub month: String,
    pub monthly: f64,
    pub spent: f64,
    pub left: f64,
    pub currency: Option<String>,
    /// Models used without a price: their cost is not in `spent`.
    pub unpriced: Vec<String>,
}

/// The standing of `compartment` in the month of `today`, if it has a budget.
pub fn standing(root: &Path, config_dir: &Path, compartment: &str, today: &str) -> Result<Option<Standing>, crate::CptError> {
    let Some(monthly) = load(config_dir)?.remove(compartment).and_then(|b| b.monthly) else { return Ok(None) };
    let prices = crate::prices::load(config_dir)?
        .ok_or_else(|| crate::CptError::budget(format!("compartment '{compartment}' has a budget, but there is no price list to tell what it spent")))?;
    let prices = crate::prices::effective(Some(prices));
    let month = &today[..7];
    let since = format!("{month}-01");
    let rows = crate::usage::report(root, Some(&prices), &["compartment"], Some(&since), None)?;
    let mut spent = 0.0;
    let mut unpriced = std::collections::BTreeSet::new();
    for r in rows.iter().filter(|r| r.key.get("compartment").map(String::as_str) == Some(compartment)) {
        spent += r.priced_subtotal;
        unpriced.extend(r.unpriced.iter().cloned());
    }
    Ok(Some(Standing {
        compartment: compartment.to_owned(),
        month: month.to_owned(),
        monthly,
        spent,
        left: monthly - spent,
        currency: Some(prices.currency.clone()),
        unpriced: unpriced.into_iter().collect(),
    }))
}

/// A launch boundary, based on recorded tokens, independent of prices and subscription quotas.
/// Count fresh input, both cache-write durations and output once. Cache hits are reported separately.
pub fn check_work(root: &Path, config: &Path, compartment: &str, reference: Option<&str>, adapter: &cpt_adapter::Describe) -> Result<(), crate::CptError> {
    let Some(key) = reference.and_then(crate::usage::work_key) else { return Ok(()) };
    let Some(limit) = load(config)?.remove(compartment).and_then(|b| b.work_tokens) else { return Ok(()) };
    if adapter.usage.is_empty() {
        return Err(crate::CptError::budget(format!("work {key}: {} cannot report usage for work_tokens", adapter.display)));
    }
    let mut used = 0u64;
    for l in crate::usage::launches(root)? {
        if l.compartment != compartment || l.reference.as_deref().and_then(crate::usage::work_key) != Some(key) {
            continue;
        }
        let usage = l
            .usage
            .filter(|u| u["models"].as_array().is_some_and(|a| !a.is_empty()))
            .ok_or_else(|| crate::CptError::budget(format!("work {key}: usage unavailable for {}", l.run)))?;
        for model in usage["models"].as_array().into_iter().flatten() {
            let t: crate::prices::Tokens = serde_json::from_value(model["tokens"].clone())
                .map_err(|_| crate::CptError::budget(format!("work {key}: incomplete token counts for {}", l.run)))?;
            for n in [t.input, t.output, t.cache_write, t.cache_write_1h] {
                used = used.saturating_add(n);
            }
        }
    }
    if used >= limit {
        return Err(crate::CptError::budget(format!(
            "work {key}: {used} recorded tokens reached work_tokens={limit}; review the work before raising its budget"
        )));
    }
    Ok(())
}
