//! Host configuration for list prices: where the registry file is and reading it. The
//! adapter checks the registry, resolves model names and prices calls and outputs.
pub use cpt_adapter::pricing::{Entry, MediaRate, Mode, Priced, Prices, Rate, Tier, Tokens};
use std::path::Path;

pub const PRICES_FILE: &str = "model-prices.json";

/// `<dir>/model-prices.json`, if there is one.
pub fn load(dir: &Path) -> Result<Option<Prices>, String> {
    let path = dir.join(PRICES_FILE);
    match std::fs::read_to_string(&path) {
        Ok(t) => Prices::parse(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_rates_and_the_unit_are_checked_once_on_parse() {
        let p = Prices::parse(r#"{"models":{},"generation":{"a":{"per_image":0.5},"b":{"per_video":0},"c":{"per_second":2},"d":"tokens"}}"#).unwrap();
        assert_eq!((p.currency.as_str(), p.unit.as_str(), p.generation.len()), ("USD", "per_1k_tokens", 4));
        assert!(matches!(p.generation["a"], MediaRate::PerImage(r) if r == 0.5));
        assert!(matches!(p.generation["d"], MediaRate::Tokens));
        assert_eq!(Prices::parse(r#"{"models":{},"generation":{"x":{"per_image":-1}}}"#).unwrap_err(), "invalid generation rate for x");
        assert_eq!(Prices::parse(r#"{"models":{},"generation":{"x":{"per_second":-0.5}}}"#).unwrap_err(), "invalid generation rate for x");
        assert!(Prices::parse(r#"{"models":{},"generation":{"x":{"per_minute":1}}}"#).is_err());
        assert!(Prices::parse(r#"{"models":{},"generation":{"x":{"per_image":1,"per_video":1}}}"#).is_err());
        assert_eq!(Prices::parse(r#"{"models":{},"unit":"per_1m_tokens"}"#).unwrap_err(), "unit \"per_1m_tokens\": cpt reads per_1k_tokens");
        assert!(Prices::parse(r#"{"generation":{}}"#).unwrap_err().contains("models"));
        let p = Prices::parse(r#"{"models":{},"currency":"EUR"}"#).unwrap();
        assert_eq!(p.currency, "EUR");
        assert!(p.find("anything").is_none());
    }
}
