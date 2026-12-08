//! The adapters cpt has built in: Claude Code, Codex, Devin, Grok Build, Cursor Agent, the Antigravity CLI, and an API through cpt's own agent.

pub mod claude;
pub mod claude_ai;
pub mod chatgpt;
pub mod codex;
pub mod devin;
pub mod grok;
pub mod agy;
pub mod api;
pub mod cursor;

use crate::Adapter;

/// Every built-in adapter, in the order `cpt llms` lists them.
pub fn all() -> [&'static dyn Adapter; 7] {
    [&claude::Claude, &codex::Codex, &devin::Devin, &grok::Grok, &cursor::Cursor, &agy::Agy, &api::Api]
}
