//! Host configuration for list prices. The adapter resolves model names and prices calls.
pub use cpt_adapter::pricing::{Entry, Mode, Priced, Rate, Tier, Tokens};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

pub const PRICES_FILE: &str = "model-prices.json";

#[derive(Debug, Clone, Deserialize)]
pub struct Prices {
    /// One billing basis per generation engine. Token rates remain in models.
    #[serde(default)]
    pub generation: BTreeMap<String, MediaRate>,
    #[serde(default = "usd")]
    pub currency: String,
    #[serde(default = "per_1k")]
    pub unit: String,
    pub models: BTreeMap<String, Entry>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MediaRate {
    PerImage(f64),
    PerVideo(f64),
    PerSecond(f64),
    Tokens,
}

fn usd() -> String {
    "USD".into()
}
fn per_1k() -> String {
    "per_1k_tokens".into()
}

impl Prices {
    /// `<dir>/model-prices.json`, if there is one.
    pub fn load(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(PRICES_FILE);
        match std::fs::read_to_string(&path) {
            Ok(t) => Self::parse(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let p: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if p.unit != "per_1k_tokens" {
            return Err(format!("unit {:?}: cpt reads per_1k_tokens", p.unit));
        }
        for (model, entry) in &p.models {
            entry.validate(model)?;
        }
        for (name, rate) in &p.generation {
            match rate {
                MediaRate::PerImage(n) | MediaRate::PerVideo(n) | MediaRate::PerSecond(n) if !n.is_finite() || *n < 0.0 => {
                    return Err(format!("invalid generation rate for {name}"))
                }
                _ => {}
            }
        }
        Ok(p)
    }

    /// The registry's id for `model`, if it has one.
    pub fn find(&self, model: &str) -> Option<&str> {
        cpt_adapter::pricing::find(&self.models, &self.aliases, model)
    }

    /// What `t` costs with `model`, in the registry's currency; `None`: no price.
    pub fn cost(&self, model: &str, t: &Tokens, mode: Mode) -> Option<Priced> {
        let key = self.find(model)?;
        cpt_adapter::pricing::cost(key, self.models.get(key)?, &self.currency, t, mode)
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
