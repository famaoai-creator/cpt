//! How full a session's context is, per conversation and model: observed, never steered.
//!
//! An agent's records of use say, call by call, how many tokens the model was given
//! (input, read from a cache, written to one). The last call's sum is how full the context
//! was then; the model's window says how much there is. cpt reads the same records as for
//! `cpt cost` ([`crate::usage`]), while the session runs too.
//!
//! What to do about a full context is a policy, and stays outside the core (an observer of
//! `cpt context`: `cpt tell` the session to wrap up, `cpt stop` it and start a new one with
//! a brief, or the API agent's own server-side compaction, set in its connection's `body`).
//! Whatever a session forgets, its run keeps every tag of what it read: forgetting is not
//! proof that the information is gone from what it wrote.
//!
//! Windows come from `<config>/models.toml`, then the tables the adapters publish for their
//! makers' models (`Describe::model_limits`):
//! ```toml
//! [model."gpt-6.2-sol"]
//! context = 400000      # tokens the model takes in
//! output = 128000       # optional
//! [model."claude-opus-5-5"]
//! context = 200000      # a smaller window than the model's (an agent's own limit)
//! ```
//! A name ending in `*` covers every model it begins.

use crate::adapter::Usage;
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const LIMITS_FILE: &str = "models.toml";

/// The windows the built-in adapters publish for their makers' models
/// (`Describe::model_limits`), the first adapter's entry for a model winning.
fn builtin() -> &'static [cpt_adapter::ModelLimit] {
    static TABLE: std::sync::OnceLock<Vec<cpt_adapter::ModelLimit>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut out: Vec<cpt_adapter::ModelLimit> = Vec::new();
        for m in crate::adapter::all().iter().flat_map(|a| a.describe().model_limits) {
            if !out.iter().any(|o| o.model == m.model) {
                out.push(m);
            }
        }
        out
    })
}

/// A fall in the context to under this share of the call before it is taken for a
/// compaction (or a clearing of old tool results).
const DROP: f64 = 0.6;
/// Context below this is too small for a fall to mean anything.
const DROP_FLOOR: u64 = 20_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitEntry {
    /// Absent: the entry only lists the model for an agent (its window is not known).
    #[serde(default)]
    context: Option<u64>,
    #[serde(default)]
    output: Option<u64>,
    /// The agent the model is listed for (`cpt agents`), as an adapter names it.
    #[serde(default)]
    agent: Option<String>,
    /// One of [`cpt_adapter::TIERS`].
    #[serde(default)]
    tier: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitsFile {
    #[serde(default)]
    model: BTreeMap<String, LimitEntry>,
}

/// A model's window, and where it was found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limit {
    pub context: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    /// `models.toml`, `builtin`, or `adapter` (an adapter loaded as a module).
    pub source: String,
}

/// The windows the person set (the adapters' tables are looked up after them).
#[derive(Debug, Clone, Default)]
pub struct Limits {
    set: BTreeMap<String, LimitEntry>,
    /// What the adapters loaded as modules publish for models no built-in adapter lists
    /// (`Describe::model_limits`): looked up last, so a module names its own models and
    /// changes no window the person or a built-in adapter gave.
    loaded: Vec<cpt_adapter::ModelLimit>,
}

/// The windows the loaded adapters of `config` publish, the first module's entry for a
/// model winning; a model a built-in adapter lists is the built-in's.
fn loaded(config: &Path) -> Vec<cpt_adapter::ModelLimit> {
    let builtin_names = crate::adapter::builtin_names();
    let mut out: Vec<cpt_adapter::ModelLimit> = Vec::new();
    for d in crate::adapter::every(Some(config)).iter().map(|a| a.describe()).filter(|d| !builtin_names.contains(&d.name.as_str())) {
        for m in d.model_limits {
            if m.context > 0 && !builtin().iter().chain(&out).any(|o| o.model == m.model) {
                out.push(m);
            }
        }
    }
    out
}

/// The windows there are: the person's (`models.toml`) and the adapters' tables, for a person to see
/// and change (`cpt models`).
pub fn windows(config: Option<&Path>) -> Result<serde_json::Value, String> {
    let l = Limits::load(config)?;
    let set: Vec<serde_json::Value> =
        l.set.iter().map(|(k, e)| serde_json::json!({ "model": k, "context": e.context, "output": e.output, "agent": e.agent, "tier": e.tier })).collect();
    let table = |all: &[cpt_adapter::ModelLimit]| -> Vec<serde_json::Value> {
        all.iter().map(|m| serde_json::json!({ "model": m.model, "context": m.context, "output": m.output, "tier": m.tier })).collect()
    };
    Ok(serde_json::json!({ "file": config.map(|c| c.join(LIMITS_FILE)), "set": set, "builtin": table(builtin()), "loaded": table(&l.loaded) }))
}

/// The agents cpt can start, each with the efforts it takes and the models to choose from
/// (`cpt agents`): what its adapter publishes, then what the person listed for it in
/// `models.toml` (`agent = "<name>"`), which wins for the same id. A face builds its choices
/// from this, so it names no agent, model or effort itself.
pub fn agents(config: Option<&Path>) -> Result<serde_json::Value, String> {
    let l = Limits::load(config)?;
    let items: Vec<serde_json::Value> = crate::adapter::all()
        .iter()
        .map(|a| {
            let d = a.describe();
            let mut models: Vec<serde_json::Value> = Vec::new();
            for (k, e) in l.set.iter().filter(|(_, e)| e.agent.as_deref() == Some(d.name.as_str())) {
                models.push(serde_json::json!({ "model": k, "context": e.context, "output": e.output, "tier": e.tier, "source": LIMITS_FILE }));
            }
            for m in &d.model_limits {
                if !models.iter().any(|x| x["model"] == m.model.as_str()) {
                    models.push(serde_json::json!({ "model": m.model, "context": m.context, "output": m.output, "tier": m.tier, "source": "builtin" }));
                }
            }
            serde_json::json!({ "name": d.name, "display": d.display, "sign_in": d.sign_in, "efforts": d.efforts, "models": models,
                "can_disable_subagents":d.can_disable_subagents, "explicit_effort_only":d.explicit_effort_only, "reports_usage":!d.usage.is_empty() })
        })
        .collect();
    Ok(serde_json::json!({ "file": config.map(|c| c.join(LIMITS_FILE)), "tiers": cpt_adapter::TIERS, "items": items }))
}

impl Limits {
    pub fn load(config: Option<&Path>) -> Result<Limits, String> {
        let Some(config) = config else { return Ok(Limits::default()) };
        let path = config.join(LIMITS_FILE);
        let mut limits = match std::fs::read_to_string(&path) {
            Ok(t) => Limits::parse(&t).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Limits::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        limits.loaded = loaded(config);
        Ok(limits)
    }

    /// A `models.toml` text, checked as cpt reads it.
    pub fn parse(text: &str) -> Result<Limits, String> {
        let f: LimitsFile = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some((k, _)) = f.model.iter().find(|(_, v)| v.context == Some(0)) {
            return Err(format!("model {k:?}: context is a positive number"));
        }
        if let Some((k, _)) = f.model.iter().find(|(_, v)| v.context.is_none() && v.agent.is_none()) {
            return Err(format!("model {k:?}: say its context, or the agent it is listed for (agent = \"codex\")"));
        }
        if let Some((k, v)) = f.model.iter().find(|(_, v)| v.tier.as_deref().is_some_and(|t| !cpt_adapter::TIERS.contains(&t))) {
            return Err(format!("model {k:?}: tier {:?} is not one of {}", v.tier.as_deref().unwrap_or_default(), cpt_adapter::TIERS.join(", ")));
        }
        if let Some((k, v)) = f.model.iter().find(|(_, v)| v.agent.as_deref().is_some_and(|a| !crate::adapter::builtin_names().contains(&a))) {
            return Err(format!("model {k:?}: no agent {:?} (one of {})", v.agent.as_deref().unwrap_or_default(), crate::adapter::builtin_names().join(", ")));
        }
        Ok(Limits { set: f.model, loaded: Vec::new() })
    }

    /// A role's tier uses only this agent's catalogue. A connection mapping pins an id.
    pub(crate) fn for_tier(&self, d: &cpt_adapter::Describe, choice: &crate::connect::Choice, tier: &str, minimum: Option<u64>) -> Result<String, String> {
        if let Some(id) = choice.tiers.get(tier) {
            return Ok(id.clone());
        }
        let listed = self.set.iter().filter(|(_, e)| e.agent.as_deref() == Some(d.name.as_str()));
        let candidates = choice.model.iter().chain(&choice.models).chain(listed.map(|(k, _)| k)).chain(d.model_limits.iter().map(|m| &m.model));
        for id in candidates {
            if id.contains('*') || (!choice.models.is_empty() && !choice.models.contains(id)) {
                continue;
            }
            let n = normalize(id);
            let set_tier = |key: &str| self.set.get(key).filter(|e| e.agent.as_deref() == Some(d.name.as_str())).and_then(|e| e.tier.as_deref());
            let actual = set_tier(id)
                .or_else(|| set_tier(&n))
                .or_else(|| d.model_limits.iter().find(|m| m.model == *id || m.model == n).and_then(|m| m.tier.as_deref()));
            if actual == Some(tier) && minimum.is_none_or(|n| self.window_for(d, id).is_some_and(|w| w >= n)) {
                return Ok(id.clone());
            }
        }
        Err(format!(
            "no allowed {tier} model for {} satisfies this role. Set tiers.{tier} in connections.toml or list a suitable model for this agent in models.toml",
            d.name
        ))
    }

    /// A minimum is checked against the chosen id, never another agent's built-in limits.
    pub(crate) fn window_for(&self, d: &cpt_adapter::Describe, id: &str) -> Option<u64> {
        let n = normalize(id);
        let entries = self.set.iter().filter(|(_, e)| e.agent.as_ref().is_none_or(|a| a == &d.name));
        entries
            .filter_map(|(k, e)| {
                let context = e.context?;
                if k == id {
                    Some((usize::MAX, context))
                } else if k == &n {
                    Some((usize::MAX - 1, context))
                } else {
                    k.strip_suffix('*').filter(|p| id.starts_with(p) || n.starts_with(p)).map(|p| (p.len(), context))
                }
            })
            .max()
            .map(|(_, context)| context)
            .or_else(|| d.model_limits.iter().find(|m| m.model == id || m.model == n).map(|m| m.context))
    }

    /// The window of `model`: the person's entry (exact, then the longest `*` prefix), then
    /// the adapters' tables.
    pub fn of(&self, model: &str) -> Option<Limit> {
        // An entry that only lists a model for an agent says nothing about its window.
        let from = |e: &LimitEntry| e.context.map(|context| Limit { context, output: e.output, source: LIMITS_FILE.into() });
        if let Some(l) = self.set.get(model).and_then(from) {
            return Some(l);
        }
        let n = normalize(model);
        if let Some(l) = self.set.get(&n).and_then(from) {
            return Some(l);
        }
        let star = self
            .set
            .iter()
            .filter(|(_, e)| e.context.is_some())
            .filter_map(|(k, e)| k.strip_suffix('*').filter(|p| model.starts_with(p) || n.starts_with(p)).map(|p| (p.len(), e)))
            .max_by_key(|(l, _)| *l);
        if let Some(l) = star.and_then(|(_, e)| from(e)) {
            return Some(l);
        }
        let adapters = |all: &[cpt_adapter::ModelLimit], source: &str| {
            all.iter().find(|m| m.model == n).map(|m| Limit { context: m.context, output: m.output, source: source.into() })
        };
        adapters(builtin(), "builtin").or_else(|| adapters(&self.loaded, "adapter"))
    }
}

pub use cpt_adapter::builtin::normalize_model as normalize;

/// One conversation of a run, as its last call left it.
#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub calls: u64,
    /// Tokens the model was given in the last call.
    pub used: u64,
    /// The most it was given in one call.
    pub peak: u64,
    /// What the last call wrote (it is in the next call's context).
    pub last_output: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<Limit>,
    /// `used` / the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// Times the context was summarized or cleared: a server-side compaction recorded, or
    /// a fall to under 60% of the call before.
    pub compactions: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_call: Option<String>,
}

fn context_of(u: &Usage) -> u64 {
    u.input + u.cache_read + u.cache_write + u.cache_write_1h
}

fn is_compaction(u: &Usage) -> bool {
    u.id.as_deref().is_some_and(|i| i.contains("#compaction"))
}

/// Fold a run's records into its conversations.
pub fn conversations(usages: &[Usage], limits: &Limits) -> Vec<Conversation> {
    let mut by: BTreeMap<Option<String>, Vec<&Usage>> = BTreeMap::new();
    for u in usages.iter().filter(|u| !u.cumulative) {
        by.entry(u.conversation.clone()).or_default().push(u);
    }
    let mut out = Vec::new();
    for (conversation, mut us) in by {
        // In time; a call's compaction step before the call.
        us.sort_by_key(|u| (u.time.unwrap_or(0), !is_compaction(u)));
        let calls: Vec<&&Usage> = us.iter().filter(|u| !is_compaction(u)).collect();
        let Some(last) = calls.last() else { continue };
        let mut compactions = us.iter().filter(|u| is_compaction(u)).count() as u64;
        let mut seen_compaction = false;
        let mut prev: Option<u64> = None;
        for u in &us {
            if is_compaction(u) {
                seen_compaction = true;
                continue;
            }
            let c = context_of(u);
            if let Some(p) = prev {
                if !seen_compaction && p >= DROP_FLOOR && (c as f64) < p as f64 * DROP {
                    compactions += 1;
                }
            }
            seen_compaction = false;
            prev = Some(c);
        }
        let used = context_of(last);
        let model = last.model.clone();
        let window = model.as_deref().and_then(|m| limits.of(m));
        out.push(Conversation {
            conversation,
            ratio: window.as_ref().map(|w| (used as f64 / w.context as f64 * 1000.0).round() / 1000.0),
            window,
            model,
            calls: calls.len() as u64,
            used,
            peak: calls.iter().map(|u| context_of(u)).max().unwrap_or(0),
            last_output: last.output,
            compactions,
            last_call: last.time.map(crate::clock::rfc3339),
        });
    }
    out
}

/// One run's context.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_profile_sha256: Option<String>,
    pub run: String,
    pub compartment: String,
    pub llm: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_chosen: Option<String>,
    pub ended: bool,
    pub conversations: Vec<Conversation>,
    /// The fullest conversation's ratio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// Why nothing could be read, when so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What the runs of `root` (the one named, or those not ended, of one compartment when
/// given) hold in their context now.
pub fn snapshots(root: &Path, config: &Path, state: &Path, run: Option<&str>, only: Option<&CompartmentId>) -> Result<Vec<Snapshot>, crate::CptError> {
    let limits = Limits::load(Some(config))?;
    let now = crate::clock::now_unix();
    let mut out = Vec::new();
    let all = crate::usage::launches(root)?;
    if let Some(r) = run {
        if !all.iter().any(|l| l.run == r) {
            return Err(crate::CptError::not_found(format!("no run {r} in this tree")));
        }
    }
    for l in all {
        if run.is_some_and(|r| r != l.run) || (run.is_none() && l.end.is_some()) || only.is_some_and(|c| c.as_str() != l.compartment) {
            continue;
        }
        let mut s = Snapshot {
            connection_profile_sha256: l.connection_profile_sha256.clone(),
            run: l.run.clone(),
            compartment: l.compartment.clone(),
            llm: l.llm.clone(),
            agent: l.agent.clone(),
            model_chosen: l.model.clone(),
            ended: l.end.is_some(),
            conversations: Vec::new(),
            ratio: None,
            error: None,
        };
        match crate::usage::agent_of(&l, config, state)
            .and_then(|(adapter, home)| crate::usage::collect(&*adapter, &home, l.start, l.end.unwrap_or(now), &l.conversations))
        {
            Ok(mut u) => {
                u.retain(|u| u.run.as_ref().is_none_or(|r| *r == l.run));
                s.conversations = conversations(&u, &limits);
                s.ratio = s.conversations.iter().filter_map(|c| c.ratio).fold(None, |a: Option<f64>, r| Some(a.map_or(r, |a| a.max(r))));
            }
            Err(e) => s.error = Some(e),
        }
        out.push(s);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(conv: &str, id: &str, t: i64, model: &str, input: u64, read: u64, out: u64) -> Usage {
        Usage {
            conversation: Some(conv.into()),
            id: Some(id.into()),
            time: Some(t),
            model: Some(model.into()),
            input,
            cache_read: read,
            output: out,
            ..Usage::default()
        }
    }

    #[test]
    fn names() {
        assert_eq!(normalize("claude-opus-4-5-20251101"), "claude-opus-4-5");
        assert_eq!(normalize("us.anthropic.claude-sonnet-4-5-20250929-v1:0"), "claude-sonnet-4-5");
        assert_eq!(normalize("claude-opus-5-5[1m]"), "claude-opus-5-5");
        assert_eq!(normalize("claude-sonnet-4-6@20260101"), "claude-sonnet-4-6");
        assert_eq!(normalize("gemini-4-neon-high"), "gemini-4-neon");
        assert_eq!(normalize("gemini-helium-high"), "gemini-helium");
        assert_eq!(normalize("gemini-helium-minimal"), "gemini-helium");
        assert_eq!(normalize("claude-opus-5-5-max"), "claude-opus-5-5");
        assert_eq!(normalize("models/gemini-4-hydrogen"), "gemini-4-hydrogen");
        assert_eq!(normalize("gemini-3.1-pro-preview"), "gemini-3.1-pro");
        let l = Limits::default();
        assert_eq!(l.of("claude-haiku-4-5-20251001").unwrap().context, 200_000);
        assert_eq!(l.of("claude-opus-5-5").unwrap().context, 1_000_000);
        assert_eq!(l.of("gpt-6.2-sol").unwrap().context, 500_000);
        assert_eq!(l.of("gpt-6.3-astra").unwrap(), Limit { context: 272_000, output: None, source: "builtin".into() });
        assert_eq!(l.of("gemini-4-neon-high").unwrap(), Limit { context: 1_048_576, output: Some(65_536), source: "builtin".into() });
        assert_eq!(l.of("gemini-helium-xhigh").unwrap(), Limit { context: 1_048_576, output: Some(65_536), source: "builtin".into() });
        assert_eq!(l.of("gemini-pro-orchestrator-neon").unwrap(), Limit { context: 1_048_576, output: Some(65_536), source: "builtin".into() });
        assert_eq!(l.of("gemini-pro-orchestrator").unwrap(), Limit { context: 1_048_576, output: Some(65_536), source: "builtin".into() });
        assert!(l.of("gpt-unknown").is_none());
    }

    #[test]
    fn a_person_lists_models_for_any_agent_and_the_adapters_tiers_come_along() {
        let l = Limits::parse("[model.\"gpt-6.2\"]\nagent = \"codex\"\ntier = \"deep\"\n").unwrap();
        assert!(l.of("gpt-6.2").is_none(), "a listing alone says no window");
        let dir = std::env::temp_dir().join(format!("cpt-agents-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(LIMITS_FILE), "[model.\"gpt-6.2\"]\nagent = \"codex\"\ntier = \"deep\"\n").unwrap();
        let v = agents(Some(&dir)).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let of = |n: &str| v["items"].as_array().unwrap().iter().find(|a| a["name"] == n).unwrap().clone();
        let codex = of("codex");
        assert_eq!(codex["models"][0]["model"], "gpt-6.2");
        assert_eq!(codex["models"][0]["source"], LIMITS_FILE);
        assert!(!codex["efforts"].as_array().unwrap().is_empty(), "efforts come from the adapter");
        let claude = of("claude");
        let haiku = claude["models"].as_array().unwrap().iter().find(|m| m["model"] == "claude-haiku-5-5").unwrap();
        assert_eq!(haiku["tier"], "fast");
        // Refused: a listing for no agent, an unknown tier or agent.
        assert!(Limits::parse("[model.m]\ntier = \"fast\"\n").is_err());
        assert!(Limits::parse("[model.m]\nagent = \"codex\"\ntier = \"quick\"\n").is_err());
        assert!(Limits::parse("[model.m]\nagent = \"nobody\"\n").is_err());
    }

    #[test]
    fn the_persons_table_wins() {
        let set: LimitsFile = toml::from_str("[model.\"gpt-6*\"]\ncontext = 400000\n[model.\"claude-opus-5-5\"]\ncontext = 200000\n").unwrap();
        let l = Limits { set: set.model, loaded: Vec::new() };
        assert_eq!(l.of("gpt-6.2-sol").unwrap().context, 400_000);
        assert_eq!(l.of("claude-opus-5-5").unwrap(), Limit { context: 200_000, output: None, source: LIMITS_FILE.into() });
        assert_eq!(l.of("claude-opus-5-5[1m]").unwrap().context, 200_000);
    }

    /// An adapter loaded as a module names the windows of its own models; the person's
    /// table and the built-in adapters' come first for a model they list.
    #[test]
    fn a_loaded_adapters_windows_come_last() {
        let known = builtin().first().unwrap().clone();
        let own = cpt_adapter::ModelLimit { model: "newagent-1".into(), context: 123_000, ..Default::default() };
        let taken = cpt_adapter::ModelLimit { model: known.model.clone(), context: 1, ..Default::default() };
        let mut l = Limits { set: BTreeMap::new(), loaded: vec![own, taken] };
        assert_eq!(l.of("newagent-1").unwrap(), Limit { context: 123_000, output: None, source: "adapter".into() });
        assert_eq!(l.of(&known.model).unwrap(), Limit { context: known.context, output: known.output, source: "builtin".into() });
        l.set = toml::from_str::<LimitsFile>("[model.newagent-1]\ncontext = 50000\n").unwrap().model;
        assert_eq!(l.of("newagent-1").unwrap().source, LIMITS_FILE);
        assert!(Limits::default().of("newagent-1").is_none());
    }

    #[test]
    fn the_last_call_says_how_full() {
        let m = "claude-haiku-4-5";
        let u = vec![
            call("a", "1", 10, m, 1000, 30_000, 500),
            call("a", "2", 20, m, 2000, 90_000, 800),
            call("a", "3", 30, m, 1000, 20_000, 300), // compacted by the agent: a fall
            call("a", "4#compaction0", 40, m, 120_000, 0, 3000),
            call("a", "4", 40, m, 500, 40_000, 100),
            call("b", "x", 15, "unknown-model", 10, 0, 1),
        ];
        let c = conversations(&u, &Limits::default());
        let a = c.iter().find(|c| c.conversation.as_deref() == Some("a")).unwrap();
        assert_eq!((a.calls, a.used, a.peak, a.last_output, a.compactions), (4, 40_500, 92_000, 100, 2));
        assert_eq!(a.ratio, Some(0.203));
        let b = c.iter().find(|c| c.conversation.as_deref() == Some("b")).unwrap();
        assert_eq!((b.window.clone(), b.ratio), (None, None));
    }
}
