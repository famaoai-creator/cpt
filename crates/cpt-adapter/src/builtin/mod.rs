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

/// A single ordered list supplies the static views and owned handles.
macro_rules! adapters {
    ($($adapter:path),+) => {
        pub fn all() -> &'static [&'static dyn Adapter] {
            &[$(&$adapter),+]
        }

        pub fn new(name: &str) -> Option<Arc<dyn Adapter>> {
            $(if $adapter.describe().name == name {
                return Some(Arc::new($adapter));
            })+
            None
        }
    };
}
adapters!(claude::Claude, codex::Codex, devin::Devin, grok::Grok, cursor::Cursor, agy::Agy, api::Api);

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
