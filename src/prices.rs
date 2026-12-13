//! List prices of models, to put a figure on the tokens sessions used.
//!
//! The file is Kyberion's model cost registry, unchanged (`<config>/model-prices.json`):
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
use std::path::Path;

pub const PRICES_FILE: &str = "model-prices.json";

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
        self.input + self.cache_read + self.cache_write + self.cache_write_1h
    }
}

fn skeleton(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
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
        let id = model.trim();
        if id.is_empty() {
            return None;
        }
        if let Some((k, _)) = self.models.get_key_value(id) {
            return Some(k);
        }
        if let Some(t) = self.aliases.get(id).filter(|t| self.models.contains_key(*t)) {
            return Some(t);
        }
        let sk = skeleton(id);
        let mut keys: Vec<&String> = self.models.keys().chain(self.aliases.keys()).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        keys.into_iter().find(|k| !skeleton(k).is_empty() && sk.contains(&skeleton(k))).and_then(|k| {
            let target = if self.models.contains_key(k) { k } else { self.aliases.get(k)? };
            self.models.get_key_value(target).map(|(k, _)| k.as_str())
        })
    }

    /// What `t` costs with `model`, in the registry's currency; `None`: no price.
    pub fn cost(&self, model: &str, t: &Tokens, mode: Mode) -> Option<Priced> {
        let key = self.find(model)?;
        let e = self.models.get(key)?;
        let claude = key.starts_with("claude-");
        let mut derived = Vec::new();
        let mut tiers: Vec<&Tier> = e.tiers.iter().collect();
        let haiku_long;
        if claude && tiers.is_empty() && skeleton(key).contains("haiku55") {
            haiku_long = Tier { input_tokens_above: 100_001, rate: scale(&e.rate, 5.0) };
            if mode.per_call && t.all_input() >= haiku_long.input_tokens_above {
                derived.push("Haiku 5.5 over 100k input: 5x");
            }
            tiers.push(&haiku_long);
        }
        let rate = if mode.per_call {
            tiers.into_iter().filter(|x| x.input_tokens_above <= t.all_input()).max_by_key(|x| x.input_tokens_above).map_or(&e.rate, |x| &x.rate)
        } else {
            &e.rate
        };
        let mut r = rate.clone();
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
            if !claude || self.currency != "USD" {
                return None;
            }
            cost += t.web_searches as f64 * 0.01;
            derived.push("Claude web search: $10 per 1000");
        }
        Some(Priced { cost, derived })
    }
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
