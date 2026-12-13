//! List prices of models, to put a figure on the tokens sessions used.
//!
//! The host supplies rates and aliases from the model cost registry.
//!
//! ```json
//! { "version": "1.0.0", "currency": "USD", "unit": "per_1k_tokens",
//!   "models": { "claude-opus-5-5": { "prompt": 0.004, "completion": 0.02, "cache_read": 0.0002,
//!                                    "cache_write": 0.005, "cache_write_1h": 0.008 },
//!               "grok-4.7": { "prompt": 0.002, "completion": 0.006,
//!                             "tiers": [{ "input_tokens_above": 200000, "prompt": 0.004, "completion": 0.012 }] } },
//!   "aliases": { "opus": "claude-opus-5-5" },
//!   "default": { "prompt": 0, "completion": 0 } }
//! ```
//!
//! A model is found by its id, an alias, or else the longest id or alias its name contains
//! once both are stripped to letters and digits (`claude-opus-5-5-20261101` and "Claude
//! Opus 5.5" both find `claude-opus-5-5`). A model found nowhere, or one whose tokens need a
//! cache rate the file does not give, has no price: cpt says so rather than guess.
//!
//! Where the file gives no rate, cpt uses the rules a provider publishes, and names each
//! rule it used (`derived`):
//! * Claude (Anthropic's pricing page, read 2026-12-05): a five-minute cache write costs
//!   1.25 times the input rate, a one-hour write 2 times; a cache read 0.1 times, 0.05 on
//!   Opus 5.5 and Sonnet 5.5, 0.025 on Fable and Mythos 5.1 and 5.2; Haiku 5.5 costs 5
//!   times as much for a call of more than 100,000 input tokens. Whatever the file says,
//!   fast mode doubles every token rate, US-only inference adds a tenth, and a web search
//!   costs $10 per thousand.
//! * Others: a cache write costs what input costs (Codex's), unless the file says more;
//!   a cache read needs the file's rate.
//!
//! These are list prices. A session signed in with a subscription, or a contract with its
//! own terms, is not billed this: the figure says what the tokens would cost at list
//! price, which is what makes compartments comparable.

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Rate {
    pub prompt: f64,
    pub completion: f64,
    #[serde(default)]
    pub cache_read: Option<f64>,
    #[serde(default)]
    pub cache_write: Option<f64>,
    #[serde(default)]
    pub cache_write_1h: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub rate: Rate,
    #[serde(default)]
    pub tiers: Vec<Tier>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Tier {
    /// From this many input tokens (all of them, cached or not) in one call.
    pub input_tokens_above: u64,
    #[serde(flatten)]
    pub rate: Rate,
}

/// The tokens of one call (or a sum of calls), in disjoint buckets, and its web searches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cache_write_1h: u64,
    #[serde(default)]
    pub web_searches: u64,
}

/// How a call ran, where that changes its price.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mode<'a> {
    /// One call, so a long-context tier can apply.
    pub per_call: bool,
    /// `fast` for Claude's fast mode.
    pub speed: Option<&'a str>,
    /// `us` for Claude's US-only inference.
    pub geo: Option<&'a str>,
}

/// A price, and the published rules it took that the file did not give.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Priced {
    pub cost: f64,
    pub derived: Vec<&'static str>,
}

impl Tokens {
    pub fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
        self.cache_write_1h += o.cache_write_1h;
        self.web_searches += o.web_searches;
    }
    /// Every input token, cached or not.
    pub fn all_input(&self) -> u64 {
        self.input.saturating_add(self.cache_read).saturating_add(self.cache_write).saturating_add(self.cache_write_1h)
    }
}

fn skeleton(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

impl Entry {
    /// Reject negative rates before they can offset a compartment's spending.
    pub fn validate(&self, model: &str) -> Result<(), String> {
        let check = |rate: &Rate, tier: Option<usize>| {
            for (field, value) in [
                ("prompt", Some(rate.prompt)),
                ("completion", Some(rate.completion)),
                ("cache_read", rate.cache_read),
                ("cache_write", rate.cache_write),
                ("cache_write_1h", rate.cache_write_1h),
            ] {
                if value.is_some_and(|n| !n.is_finite() || n < 0.0) {
                    let path = tier.map(|i| format!(".tiers[{i}]")).unwrap_or_default();
                    return Err(format!("models[{model:?}]{path}.{field}: set a finite rate of 0 or more"));
                }
            }
            Ok(())
        };
        check(&self.rate, None)?;
        for (i, tier) in self.tiers.iter().enumerate() {
            check(&tier.rate, Some(i))?;
        }
        Ok(())
    }
}

/// Resolve a model against the supplied registry, preferring exact ids, then aliases.
pub fn find<'a>(models: &'a BTreeMap<String, Entry>, aliases: &'a BTreeMap<String, String>, model: &str) -> Option<&'a str> {
    let id = model.trim();
    if id.is_empty() {
        return None;
    }
    if let Some((k, _)) = models.get_key_value(id) {
        return Some(k);
    }
    if let Some(t) = aliases.get(id).filter(|t| models.contains_key(*t)) {
        return Some(t);
    }
    let sk = skeleton(id);
    // Preserve the stable tie order (models before aliases, then map order).
    let mut best: Option<&String> = None;
    for key in models.keys().chain(aliases.keys()) {
        if best.is_some_and(|prev| prev.len() >= key.len()) {
            continue;
        }
        let candidate = skeleton(key);
        if !candidate.is_empty() && sk.contains(&candidate) {
            best = Some(key);
        }
    }
    let key = best?;
    let target = if models.contains_key(key) { key } else { aliases.get(key)? };
    models.get_key_value(target).map(|(k, _)| k.as_str())
}

/// Price a resolved registry entry. Missing rates stay unknown.
pub fn cost(key: &str, e: &Entry, currency: &str, t: &Tokens, mode: Mode) -> Option<Priced> {
    let claude = key.starts_with("claude-");
    let mut derived = Vec::new();
    let mut r = if !mode.per_call {
        e.rate.clone()
    } else {
        let input = t.all_input();
        if claude && e.tiers.is_empty() && input > 100_000 && skeleton(key).contains("haiku55") {
            derived.push("Haiku 5.5 over 100k input: 5x");
            scale(&e.rate, 5.0)
        } else {
            e.tiers.iter().filter(|x| x.input_tokens_above <= input).max_by_key(|x| x.input_tokens_above).map_or(&e.rate, |x| &x.rate).clone()
        }
    };
    if claude {
        if r.cache_write.is_none() && t.cache_write > 0 {
            r.cache_write = Some(r.prompt * 1.25);
            derived.push("Claude 5m cache write: 1.25x input");
        }
        if r.cache_write_1h.is_none() && t.cache_write_1h > 0 {
            r.cache_write_1h = Some(r.prompt * 2.0);
            derived.push("Claude 1h cache write: 2x input");
        }
        if r.cache_read.is_none() && t.cache_read > 0 {
            let sk = skeleton(key);
            let m = if ["fable52", "mythos52", "fable51", "mythos51"].iter().any(|x| sk.contains(x)) {
                0.025
            } else if ["opus55", "sonnet55"].iter().any(|x| sk.contains(x)) {
                0.05
            } else {
                0.1
            };
            r.cache_read = Some(r.prompt * m);
            derived.push("Claude cache read: the model's published multiplier");
        }
        if mode.speed == Some("fast") {
            r = scale(&r, 2.0);
            derived.push("Claude fast mode: 2x");
        }
        if mode.geo == Some("us") {
            r = scale(&r, 1.1);
            derived.push("Claude US-only inference: 1.1x");
        }
    } else if r.cache_write.is_none() && t.cache_write > 0 {
        r.cache_write = Some(r.prompt);
        derived.push("cache write at the input rate");
    }
    let need = |n: u64, r: Option<f64>| if n == 0 { Some(r.unwrap_or(0.0)) } else { r };
    let per_k = t.input as f64 * r.prompt
        + t.output as f64 * r.completion
        + t.cache_read as f64 * need(t.cache_read, r.cache_read)?
        + t.cache_write as f64 * need(t.cache_write, r.cache_write)?
        + t.cache_write_1h as f64 * need(t.cache_write_1h, r.cache_write_1h)?;
    let mut cost = per_k / 1000.0;
    if t.web_searches > 0 {
        if !claude || currency != "USD" {
            return None;
        }
        cost += t.web_searches as f64 * 0.01;
        derived.push("Claude web search: $10 per 1000");
    }
    (cost.is_finite() && cost >= 0.0).then_some(Priced { cost, derived })
}

fn scale(r: &Rate, k: f64) -> Rate {
    Rate {
        prompt: r.prompt * k,
        completion: r.completion * k,
        cache_read: r.cache_read.map(|x| x * k),
        cache_write: r.cache_write.map(|x| x * k),
        cache_write_1h: r.cache_write_1h.map(|x| x * k),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_length_matches_prefer_models_and_longer_aliases_win() {
        let models = BTreeMap::from([("base".into(), Entry::default()), ("beta".into(), Entry::default())]);
        let aliases = BTreeMap::from([("aaaa".into(), "base".into()), ("special".into(), "beta".into())]);
        assert_eq!(find(&models, &aliases, "AAAA Beta"), Some("beta"));
        assert_eq!(find(&models, &aliases, "base-special"), Some("beta"));
        assert_eq!(find(&models, &aliases, "base beta"), Some("base"));
        assert_eq!(find(&models, &aliases, "unknown"), None);
    }

    #[test]
    fn an_explicit_tier_overrides_the_default_and_only_applies_per_call() {
        let entry = Entry {
            rate: Rate { prompt: 1.0, ..Default::default() },
            tiers: vec![Tier { input_tokens_above: 100_000, rate: Rate { prompt: 3.0, ..Default::default() } }],
        };
        let t = Tokens { input: 101_000, ..Default::default() };
        let price = |per_call| cost("claude-haiku-5-5", &entry, "USD", &t, Mode { per_call, ..Default::default() }).unwrap();
        assert_eq!(price(true).cost, 303.0);
        assert_eq!(price(false).cost, 101.0);
        assert!(price(true).derived.is_empty());
        let web = Tokens { web_searches: 1, ..t };
        assert!(cost("claude-haiku-5-5", &entry, "JPY", &web, Mode::default()).is_none());
    }
}
