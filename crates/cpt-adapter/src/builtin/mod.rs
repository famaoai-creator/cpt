//! The adapters cpt has built in: Claude Code, Codex, Devin, Grok Build, Cursor Agent, the Antigravity CLI, and an API through cpt's own agent.

pub mod agy;
pub mod api;
pub mod chatgpt;
pub mod claude;
pub mod claude_ai;
pub mod codex;
pub mod cursor;
pub mod devin;
pub mod grok;

use crate::Adapter;
use std::sync::Arc;

/// The agent an `llm` connection runs when it names none (`agent = ...`), and the one a
/// compartment that allows no LLM is told to allow: Claude Code, the first cpt had.
pub const DEFAULT: &str = "claude";

/// Every built-in adapter, in the order `cpt llms` lists them.
pub fn all() -> [&'static dyn Adapter; 7] {
    [&claude::Claude, &codex::Codex, &devin::Devin, &grok::Grok, &cursor::Cursor, &agy::Agy, &api::Api]
}

/// The built-in adapter named `name`, owned.
pub fn new(name: &str) -> Option<Arc<dyn Adapter>> {
    Some(match name {
        "claude" => Arc::new(claude::Claude),
        "codex" => Arc::new(codex::Codex),
        "devin" => Arc::new(devin::Devin),
        "grok" => Arc::new(grok::Grok),
        "cursor" => Arc::new(cursor::Cursor),
        "agy" => Arc::new(agy::Agy),
        "api" => Arc::new(api::Api),
        _ => return None,
    })
}

/// A Claude model id as the table names it: without a cloud's prefix or suffix, a date,
/// or a Claude Code window mark (`[1m]`).
pub fn normalize_model(model: &str) -> String {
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
