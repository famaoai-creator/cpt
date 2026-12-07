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
//! Windows come from `<config>/models.toml`, then a table of the models cpt knows:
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

/// Context windows of the Claude models (platform.claude.com, models overview, 2026-12).
const CLAUDE: &[(&str, u64, u64)] = &[
    ("claude-fable-5-2", 1_000_000, 128_000),
    ("claude-fable-5-1", 1_000_000, 128_000),
    ("claude-fable-5", 1_000_000, 128_000),
    ("claude-mythos-5-2", 1_000_000, 128_000),
    ("claude-mythos-5-1", 1_000_000, 128_000),
    ("claude-mythos-5", 1_000_000, 128_000),
    ("claude-opus-5-5", 1_000_000, 128_000),
    ("claude-opus-5", 1_000_000, 128_000),
    ("claude-sonnet-5-5", 1_000_000, 128_000),
    ("claude-sonnet-5", 1_000_000, 128_000),
    ("claude-haiku-5-5", 1_000_000, 128_000),
    ("claude-opus-4-8", 1_000_000, 128_000),
    ("claude-opus-4-7", 1_000_000, 128_000),
    ("claude-opus-4-6", 1_000_000, 128_000),
    ("claude-sonnet-4-6", 1_000_000, 128_000),
    ("claude-opus-4-5", 200_000, 64_000),
    ("claude-opus-4-1", 200_000, 32_000),
    ("claude-opus-4", 200_000, 32_000),
    ("claude-sonnet-4-5", 200_000, 64_000),
    ("claude-sonnet-4", 200_000, 64_000),
    ("claude-haiku-4-5", 200_000, 64_000),
];

/// A fall in the context to under this share of the call before it is taken for a
/// compaction (or a clearing of old tool results).
const DROP: f64 = 0.6;
/// Context below this is too small for a fall to mean anything.
const DROP_FLOOR: u64 = 20_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitEntry {
    context: u64,
    #[serde(default)]
    output: Option<u64>,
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
    /// `models.toml` or `builtin`.
    pub source: String,
}

/// The windows the person set, and cpt's table.
#[derive(Debug, Clone, Default)]
pub struct Limits {
    set: BTreeMap<String, LimitEntry>,
}

/// The windows there are: the person's (`models.toml`) and cpt's table, for a person to see
/// and change (`cpt models`).
pub fn windows(config: Option<&Path>) -> Result<serde_json::Value, String> {
    let l = Limits::load(config)?;
    let set: Vec<serde_json::Value> = l.set.iter().map(|(k, e)| serde_json::json!({ "model": k, "context": e.context, "output": e.output })).collect();
    let builtin: Vec<serde_json::Value> = CLAUDE.iter().map(|(id, c, o)| serde_json::json!({ "model": id, "context": c, "output": o })).collect();
    Ok(serde_json::json!({ "file": config.map(|c| c.join(LIMITS_FILE)), "set": set, "builtin": builtin }))
}

impl Limits {
    pub fn load(config: Option<&Path>) -> Result<Limits, String> {
        let Some(path) = config.map(|c| c.join(LIMITS_FILE)) else { return Ok(Limits::default()) };
        match std::fs::read_to_string(&path) {
            Ok(t) => {
                let f: LimitsFile = toml::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))?;
                if let Some((k, _)) = f.model.iter().find(|(_, v)| v.context == 0) {
                    return Err(format!("{}: model {k:?}: context is a positive number", path.display()));
                }
                Ok(Limits { set: f.model })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Limits::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The window of `model`: the person's entry (exact, then the longest `*` prefix), then
    /// cpt's table.
    pub fn of(&self, model: &str) -> Option<Limit> {
        let from = |e: &LimitEntry| Limit { context: e.context, output: e.output, source: LIMITS_FILE.into() };
        if let Some(e) = self.set.get(model) {
            return Some(from(e));
        }
        let n = normalize(model);
        if let Some(e) = self.set.get(&n) {
            return Some(from(e));
        }
        let star = self
            .set
            .iter()
            .filter_map(|(k, e)| k.strip_suffix('*').filter(|p| model.starts_with(p) || n.starts_with(p)).map(|p| (p.len(), e)))
            .max_by_key(|(l, _)| *l);
        if let Some((_, e)) = star {
            return Some(from(e));
        }
        CLAUDE.iter().find(|(id, _, _)| *id == n).map(|(_, c, o)| Limit { context: *c, output: Some(*o), source: "builtin".into() })
    }
}

/// A Claude model id as the table names it: without a cloud's prefix or suffix, a date,
/// or a Claude Code window mark (`[1m]`).
pub fn normalize(model: &str) -> String {
    let mut m = model.trim().to_ascii_lowercase();
    if let Some(i) = m.find('[') {
        m.truncate(i);
    }
    if let Some(i) = m.find("anthropic.") {
        m = m[i + "anthropic.".len()..].to_owned();
    }
    for cut in ['@', ':'] {
        if let Some(i) = m.find(cut) {
            m.truncate(i);
        }
    }
    if let Some(s) = m.strip_suffix("-v1") {
        m = s.to_owned();
    }
    // A date: -YYYYMMDD.
    if let Some(i) = m.rfind('-') {
        if m.len() - i == 9 && m[i + 1..].bytes().all(|b| b.is_ascii_digit()) {
            m.truncate(i);
        }
    }
    m
}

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
pub fn snapshots(root: &Path, config: &Path, state: &Path, run: Option<&str>, only: Option<&CompartmentId>) -> Result<Vec<Snapshot>, String> {
    let limits = Limits::load(Some(config))?;
    let now = crate::clock::now_unix();
    let mut out = Vec::new();
    let all = crate::usage::launches(root)?;
    if let Some(r) = run {
        if !all.iter().any(|l| l.run == r) {
            return Err(format!("no run {r} in this tree"));
        }
    }
    for l in all {
        if run.is_some_and(|r| r != l.run) || (run.is_none() && l.end.is_some()) || only.is_some_and(|c| c.as_str() != l.compartment) {
            continue;
        }
        let mut s = Snapshot {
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
        match crate::usage::agent_of(&l, config, state).and_then(|(adapter, home)| crate::usage::collect(&*adapter, &home, l.start, l.end.unwrap_or(now), &l.conversations)) {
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
        Usage { conversation: Some(conv.into()), id: Some(id.into()), time: Some(t), model: Some(model.into()), input, cache_read: read, output: out, ..Usage::default() }
    }

    #[test]
    fn names() {
        assert_eq!(normalize("claude-opus-4-5-20251101"), "claude-opus-4-5");
        assert_eq!(normalize("us.anthropic.claude-sonnet-4-5-20250929-v1:0"), "claude-sonnet-4-5");
        assert_eq!(normalize("claude-opus-5-5[1m]"), "claude-opus-5-5");
        assert_eq!(normalize("claude-sonnet-4-6@20260101"), "claude-sonnet-4-6");
        let l = Limits::default();
        assert_eq!(l.of("claude-haiku-4-5-20251001").unwrap().context, 200_000);
        assert_eq!(l.of("claude-opus-5-5").unwrap().context, 1_000_000);
        assert!(l.of("gpt-6.2-sol").is_none());
    }

    #[test]
    fn the_persons_table_wins() {
        let set: LimitsFile = toml::from_str("[model.\"gpt-6*\"]\ncontext = 400000\n[model.\"claude-opus-5-5\"]\ncontext = 200000\n").unwrap();
        let l = Limits { set: set.model };
        assert_eq!(l.of("gpt-6.2-sol").unwrap().context, 400_000);
        assert_eq!(l.of("claude-opus-5-5").unwrap(), Limit { context: 200_000, output: None, source: LIMITS_FILE.into() });
        assert_eq!(l.of("claude-opus-5-5[1m]").unwrap().context, 200_000);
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
