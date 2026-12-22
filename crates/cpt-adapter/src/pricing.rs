//! List prices of models, to put a figure on the tokens sessions used.
//!
//! The host supplies registry rates and aliases, then adapter defaults for unmatched models.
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
//! Opus 5.5" both find `claude-opus-5-5`). An id that is another model's in the adapters'
//! tables does not stand for a newer one they also list ([`Prices::find`]). A model found
//! nowhere, or one whose tokens need a cache rate the file does not give, has no price: cpt
//! says so rather than guess.
//!
//! Where the file gives no rate, cpt uses the rules a provider publishes, and names each
//! rule it used (`derived`):
//! * Claude (Anthropic's pricing page, read 2026-12-23): a five-minute cache write costs
//!   1.25 times the input rate, a one-hour write 2 times; a cache read 0.1 times, 0.05 on
//!   Opus and Sonnet 5.5 and 5.6, 0.025 on Fable and Mythos 5.1 and 5.2; Haiku 5.5 costs 5
//!   times as much for a call of more than 100,000 input tokens. Whatever the file says,
//!   fast mode doubles every token rate, US-only inference adds a tenth, and a web search
//!   costs $10 per thousand.
//! * Grok (xAI's pricing page, read 2026-12-08): adapter list prices carry the published
//!   input, cached-input and output rates; from 200,000 input tokens every rate doubles
//!   (`long_scale_halves = 4`). Grok Build's Fast variant lists the doubled short rates and
//!   scales them by 1.5 from 200,000 (`long_scale_halves = 3`). Priority Processing doubles
//!   every token rate; the US regional endpoint adds a tenth; Batch takes 20% off; a web
//!   search costs $5 per thousand. A cache write without a rate costs what input costs.
//!   Grok Build's product page bills long context above 256k for some plans; list prices
//!   here follow the API threshold (200k).
//! * Gemini / Antigravity (Google AI Studio & Vertex AI pricing, read 2026-12-23): Gemini 4
//!   (`gemini-4-*`, `gemini-helium`) carries flat rates across its unified 1M-token context window, 0.05 times
//!   the input rate for cache reads, and 1.25 times for cache writes; Gemini 3 (`gemini-3*`)
//!   reads at 0.1 times and writes at the input rate (`gemini-3.1-pro` uses the >200,000
//!   input tier: 2× input/cache, 1.5× output). A non-global regional endpoint (`geo`) adds a
//!   tenth, Batch takes 50% off, and Google Search grounding costs $14 per thousand queries.
//! * Others: a cache write costs what input costs (Codex's), unless the file says more;
//!   a cache read needs the file's rate.
//!
//! These are list prices. A session signed in with a subscription, or a contract with its
//! own terms, is not billed this: the figure says what the tokens would cost at list
//! price, which is what makes compartments comparable.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Integer nanodollars per token keep adapter descriptions exact on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListPrice {
    pub prompt: u64,
    pub completion: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cache_write_1h: Option<u64>,
    /// First input count charged at the long-context tier. Without [`Self::long_scale_halves`]:
    /// input and cache 2×, completion 1.5× (Codex). With it: every rate × halves/2 (Grok
    /// uses 4 for 2× all; Grok Build Fast long context uses 3 for 1.5× of the listed rates).
    pub long_context_from: Option<u64>,
    /// Uniform long-context multiplier in halves of a rate (4 = 2×, 3 = 1.5×). `None` keeps
    /// Codex's split (2× input/cache, 1.5× completion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_scale_halves: Option<u64>,
}

impl ListPrice {
    fn entry(&self) -> Entry {
        let per_k = |n: u64| n as f64 / 1_000_000.0;
        let rate = Rate {
            prompt: per_k(self.prompt),
            completion: per_k(self.completion),
            cache_read: Some(per_k(self.cache_read)),
            cache_write: Some(per_k(self.cache_write)),
            cache_write_1h: self.cache_write_1h.map(per_k),
        };
        let mut tiers = Vec::new();
        if let Some(input_tokens_above) = self.long_context_from {
            // `Some(0)` would zero every long-context rate; skip the tier rather than guess.
            let long = match self.long_scale_halves {
                Some(0) => None,
                Some(halves) => Some(scale(&rate, halves as f64 / 2.0)),
                None => {
                    let mut long = scale(&rate, 2.0);
                    long.completion = rate.completion * 1.5;
                    Some(long)
                }
            };
            if let Some(rate) = long {
                tiers.push(Tier { input_tokens_above, rate });
            }
        }
        Entry { rate, tiers }
    }

    /// Whether this list price is safe to use as a default (a zero long-context scale
    /// would undercharge).
    pub fn usable(&self) -> bool {
        self.long_scale_halves != Some(0)
    }
}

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
    /// `fast` for Claude's fast mode; `priority` for Grok Priority Processing.
    pub speed: Option<&'a str>,
    /// `us` for Claude US-only inference or Grok's US regional endpoint.
    pub geo: Option<&'a str>,
    /// The call used a Batch API (Grok: 20% off).
    pub batch: bool,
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

pub(crate) fn skeleton(s: &str) -> String {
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
    lookup(models, aliases, model).map(|(_, target)| target)
}

/// [`find`], with the id or alias that matched before the entry it stands for.
fn lookup<'a>(models: &'a BTreeMap<String, Entry>, aliases: &'a BTreeMap<String, String>, model: &str) -> Option<(&'a str, &'a str)> {
    let id = model.trim();
    if id.is_empty() {
        return None;
    }
    if let Some((k, _)) = models.get_key_value(id) {
        return Some((k, k));
    }
    if let Some((k, t)) = aliases.get_key_value(id).filter(|(_, t)| models.contains_key(*t)) {
        return Some((k, t));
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
    models.get_key_value(target).map(|(k, _)| (key.as_str(), k.as_str()))
}

/// Price a resolved registry entry. Missing rates stay unknown.
pub fn cost(key: &str, e: &Entry, currency: &str, t: &Tokens, mode: Mode) -> Option<Priced> {
    let claude = key.starts_with("claude-");
    let grok = key.starts_with("grok-");
    let gemini = key.starts_with("gemini-");
    let gemini4 = key.starts_with("gemini-4") || key.starts_with("gemini-helium");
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
            r.cache_read = Some(r.prompt / crate::builtin::claude::claude_cache_divisor(key) as f64);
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
    } else if gemini {
        if r.cache_write.is_none() && t.cache_write > 0 {
            if gemini4 {
                r.cache_write = Some(r.prompt * 1.25);
                derived.push("Gemini 4 cache write: 1.25x input");
            } else {
                r.cache_write = Some(r.prompt);
                derived.push("cache write at the input rate");
            }
        }
        if r.cache_read.is_none() && t.cache_read > 0 {
            if gemini4 {
                r.cache_read = Some(r.prompt / 20.0);
                derived.push("Gemini 4 cache read: 0.05x input");
            } else {
                r.cache_read = Some(r.prompt / 10.0);
                derived.push("Gemini cache read: 0.1x input");
            }
        }
        if mode.geo.is_some() {
            r = scale(&r, 1.1);
            derived.push("Gemini non-global endpoint: 1.1x");
        }
        if mode.batch {
            r = scale(&r, 0.5);
            derived.push("Gemini Batch API: 50% off");
        }
    } else {
        if r.cache_write.is_none() && t.cache_write > 0 {
            r.cache_write = Some(r.prompt);
            derived.push("cache write at the input rate");
        }
        if grok {
            // Caching discounts are already in the rate; multipliers apply after.
            if mode.speed == Some("priority") {
                r = scale(&r, 2.0);
                derived.push("Grok priority processing: 2x");
            }
            if mode.geo == Some("us") {
                r = scale(&r, 1.1);
                derived.push("Grok US regional endpoint: 1.1x");
            }
            if mode.batch {
                r = scale(&r, 0.8);
                derived.push("Grok Batch API: 20% off");
            }
        }
    }
    let need = |n: u64, r: Option<f64>| if n == 0 { Some(r.unwrap_or(0.0)) } else { r };
    let per_k = t.input as f64 * r.prompt
        + t.output as f64 * r.completion
        + t.cache_read as f64 * need(t.cache_read, r.cache_read)?
        + t.cache_write as f64 * need(t.cache_write, r.cache_write)?
        + t.cache_write_1h as f64 * need(t.cache_write_1h, r.cache_write_1h)?;
    let mut cost = per_k / 1000.0;
    if t.web_searches > 0 {
        if currency != "USD" {
            return None;
        }
        if claude {
            cost += t.web_searches as f64 * 0.01;
            derived.push("Claude web search: $10 per 1000");
        } else if grok {
            cost += t.web_searches as f64 * 0.005;
            derived.push("Grok web search: $5 per 1000");
        } else if gemini {
            cost += t.web_searches as f64 * 0.014;
            derived.push("Gemini Google Search grounding: $14 per 1000");
        } else {
            return None;
        }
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

/// A model cost registry (`model-prices.json`): token rates by model, their aliases, and
/// one billing basis per generation engine. Checked once, by [`Prices::parse`].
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
    #[serde(skip)]
    defaults: BTreeMap<String, Entry>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

/// How a generation engine's delivered outputs are billed.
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

impl Default for Prices {
    fn default() -> Self {
        Self { currency: usd(), unit: per_1k(), models: BTreeMap::new(), aliases: BTreeMap::new(), generation: BTreeMap::new(), defaults: BTreeMap::new() }
    }
}

impl Prices {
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

    /// Keep defaults out of the operator's fuzzy lookup. Unknown variants must
    /// not inherit a price just because their names contain a known id.
    pub fn with_defaults(mut self, models: impl IntoIterator<Item = crate::ModelLimit>) -> Self {
        if self.currency == "USD" {
            for m in models {
                if let Some(price) = m.price.filter(|p| p.usable()) {
                    self.defaults.entry(m.model).or_insert_with(|| price.entry());
                }
            }
        }
        self
    }

    /// The registry's id for `model`, if it has one, or else the adapters'. A registry entry
    /// found only because `model`'s name contains another listed model's id (`claude-opus-5` in
    /// `claude-opus-5-6`) is that other model's price: the adapters' own entry goes first.
    pub fn find(&self, model: &str) -> Option<&str> {
        let id = self.aliases.get(model.trim()).map(String::as_str).unwrap_or(model);
        let listed = self.defaults.get_key_value(&crate::builtin::normalize_model(id)).map(|(key, _)| key.as_str());
        match lookup(&self.models, &self.aliases, model) {
            Some((matched, target)) => match listed {
                Some(own) if matched != model.trim() && matched != own && self.defaults.contains_key(matched) => Some(own),
                _ => Some(target),
            },
            None => listed,
        }
    }

    /// What `t` costs with `model`, in the registry's currency; `None`: no price.
    pub fn cost(&self, model: &str, t: &Tokens, mode: Mode) -> Option<Priced> {
        let key = self.find(model)?;
        if let Some(entry) = self.models.get(key) {
            return cost(key, entry, &self.currency, t, mode);
        }
        let mut priced = cost(key, self.defaults.get(key)?, &self.currency, t, mode)?;
        priced.derived.push("adapter list price (USD)");
        Some(priced)
    }

    /// What one delivered output of `engine` costs: `kind` (`image`, `video`) and what the
    /// output reported. `None`: no rate for it, or a usage the rate needs is missing.
    pub fn media_cost(&self, engine: &str, kind: &str, model: Option<&str>, input: Option<u64>, output: Option<u64>, seconds: Option<u64>) -> Option<f64> {
        match self.generation.get(engine)? {
            MediaRate::PerImage(rate) if kind == "image" => Some(*rate),
            MediaRate::PerVideo(rate) if kind == "video" => Some(*rate),
            MediaRate::PerSecond(rate) if kind == "video" => Some(*rate * seconds? as f64),
            MediaRate::Tokens => {
                let tokens = Tokens { input: input?, output: output?, ..Default::default() };
                tokens.input.checked_add(tokens.output)?;
                self.cost(model?, &tokens, Mode { per_call: true, ..Default::default() }).map(|r| r.cost)
            }
            _ => None,
        }
        .filter(|n| n.is_finite() && *n >= 0.0)
    }
}

/// The tokens of one recorded call.
pub fn tokens_of(u: &crate::Usage) -> Tokens {
    Tokens {
        input: u.input,
        output: u.output,
        cache_read: u.cache_read,
        cache_write: u.cache_write,
        cache_write_1h: u.cache_write_1h,
        web_searches: u.web_searches,
    }
}

/// By model (and how it ran: fast mode, US-only inference): calls, tokens and their list
/// price, each call priced alone, so a long-context tier applies to the calls that reach
/// it; and the published rules used where the price file gave no rate.
pub fn by_model(usages: &[crate::Usage], prices: Option<&Prices>) -> serde_json::Value {
    #[derive(Default)]
    struct Part {
        calls: u64,
        tokens: Tokens,
        cost: Option<f64>,
        totals: bool,
        derived: std::collections::BTreeSet<&'static str>,
    }
    let mut m = BTreeMap::new();
    for u in usages {
        let name = u.model.clone().unwrap_or_else(|| "unknown".into());
        let speed = u.speed.clone().filter(|s| s != "standard");
        let geo = u.geo.clone().filter(|g| g != "global");
        let batch = u.batch;
        let t = tokens_of(u);
        let mode = Mode { per_call: !u.cumulative, speed: speed.as_deref(), geo: geo.as_deref(), batch };
        let priced = prices.and_then(|p| p.cost(&name, &t, mode));
        // A missing cache rate on one call must not discard priced calls of the same model.
        let e = m.entry((name, speed, geo, batch, priced.is_none())).or_insert_with(|| Part { cost: Some(0.0), ..Part::default() });
        e.calls += 1;
        e.tokens.add(&t);
        if let Some(p) = &priced {
            e.derived.extend(p.derived.iter().copied());
        }
        e.cost = e.cost.zip(priced.map(|p| p.cost)).map(|(a, b)| a + b);
        e.totals |= u.cumulative;
    }
    serde_json::Value::Array(
        m.into_iter()
            .map(|((model, speed, geo, batch, _), p)| {
                let mut v = serde_json::json!({ "model": model, "tokens": p.tokens,
                                    "cost": if prices.is_some() { serde_json::json!(p.cost) } else { serde_json::Value::Null },
                                    "calls": if p.totals { serde_json::Value::Null } else { serde_json::json!(p.calls) } });
                if let Some(s) = speed {
                    v["speed"] = serde_json::json!(s);
                }
                if let Some(g) = geo {
                    v["geo"] = serde_json::json!(g);
                }
                if batch {
                    v["batch"] = serde_json::json!(true);
                }
                if !p.derived.is_empty() {
                    v["derived"] = serde_json::json!(p.derived);
                }
                v
            })
            .collect(),
    )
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
    fn a_uniform_long_scale_doubles_every_rate_including_completion() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        let price = ListPrice {
            prompt: 2_000,
            completion: 6_000,
            cache_read: 500,
            cache_write: 2_000,
            cache_write_1h: None,
            long_context_from: Some(200_000),
            long_scale_halves: Some(4),
        };
        let entry = price.entry();
        assert_eq!(entry.tiers[0].input_tokens_above, 200_000);
        assert!(near(entry.tiers[0].rate.prompt, 0.004));
        assert!(near(entry.tiers[0].rate.completion, 0.012));
        assert!(near(entry.tiers[0].rate.cache_read.unwrap(), 0.001));
        let fast = ListPrice { prompt: 4_000, completion: 12_000, cache_read: 1_000, long_scale_halves: Some(3), ..price };
        let long = &fast.entry().tiers[0].rate;
        assert!(near(long.prompt, 0.006) && near(long.completion, 0.018));
        let zero = ListPrice { long_scale_halves: Some(0), ..price };
        assert!(!zero.usable() && zero.entry().tiers.is_empty());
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

    #[test]
    fn outputs_are_priced_only_by_the_rate_their_kind_and_usage_fit() {
        let p = Prices::parse(
            r#"{"models":{"draw":{"prompt":1,"completion":2}},"generation":{"t":"tokens","i":{"per_image":0.1},"v":{"per_video":3},"s":{"per_second":0.5}}}"#,
        )
        .unwrap();
        assert_eq!(p.media_cost("i", "image", None, None, None, None), Some(0.1));
        assert_eq!(p.media_cost("i", "video", None, None, None, None), None);
        assert_eq!(p.media_cost("v", "video", None, None, None, None), Some(3.0));
        assert_eq!(p.media_cost("s", "video", None, None, None, Some(4)), Some(2.0));
        assert_eq!(p.media_cost("s", "video", None, None, None, None), None);
        assert_eq!(p.media_cost("t", "image", Some("draw"), Some(1000), Some(500), None), Some(2.0));
        assert_eq!(p.media_cost("t", "image", Some("draw"), Some(1000), None, None), None);
        assert_eq!(p.media_cost("t", "image", None, Some(1000), Some(500), None), None);
        assert_eq!(p.media_cost("t", "image", Some("draw"), Some(u64::MAX), Some(1), None), None);
        assert_eq!(p.media_cost("unknown", "image", None, None, None, None), None);
        assert_eq!(Prices::parse(r#"{"models":{},"generation":{"x":{"per_image":-1}}}"#).unwrap_err(), "invalid generation rate for x");
    }

    #[test]
    fn gemini_rules_derive_cache_rates_region_batch_and_grounding() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        let entry = Entry { rate: Rate { prompt: 0.003, completion: 0.015, ..Default::default() }, tiers: Vec::new() };
        let m = 1_000_000;
        let t = Tokens { input: m, output: m, cache_read: m, cache_write: m, cache_write_1h: 0, web_searches: 1000 };
        let p = cost("gemini-4-neon", &entry, "USD", &t, Mode { per_call: true, geo: Some("us-central1"), batch: true, ..Default::default() }).unwrap();
        // Base token sum: 3.0 + 15.0 + 0.15 (0.05x) + 3.75 (1.25x) = 21.90; * 1.1 * 0.5 = 12.045; + $14 grounding = 26.045
        assert!(near(p.cost, 26.045), "{p:?}");
        assert!(p.derived.contains(&"Gemini 4 cache read: 0.05x input"));
        assert!(p.derived.contains(&"Gemini 4 cache write: 1.25x input"));
        assert!(p.derived.contains(&"Gemini non-global endpoint: 1.1x"));
        assert!(p.derived.contains(&"Gemini Batch API: 50% off"));
        assert!(p.derived.contains(&"Gemini Google Search grounding: $14 per 1000"));
        assert!(cost("gemini-4-neon", &entry, "EUR", &t, Mode::default()).is_none());

        let t3 = Tokens { input: m, output: m, cache_read: m, cache_write: m, ..Default::default() };
        let entry3 = Entry { rate: Rate { prompt: 0.0015, completion: 0.009, ..Default::default() }, tiers: Vec::new() };
        let p3 = cost("gemini-3.5-flash", &entry3, "USD", &t3, Mode::default()).unwrap();
        assert!(near(p3.cost, 1.5 + 9.0 + 0.15 + 1.5), "{p3:?}");

        let entry_he = Entry { rate: Rate { prompt: 0.0015, completion: 0.0075, ..Default::default() }, tiers: Vec::new() };
        let p_he = cost("gemini-helium", &entry_he, "USD", &t3, Mode::default()).unwrap();
        assert!(near(p_he.cost, 1.5 + 7.5 + 0.075 + 1.875), "{p_he:?}");
        assert!(p_he.derived.contains(&"Gemini 4 cache read: 0.05x input"));
        assert!(p_he.derived.contains(&"Gemini 4 cache write: 1.25x input"));
    }
}
