//! The adapters cpt has built in: Claude Code, Codex, Devin, Grok Build, the Antigravity CLI, and an API through cpt's own agent.

pub mod claude;
pub mod codex;
pub mod devin;
pub mod grok;
pub mod agy;
pub mod api;

use crate::Adapter;

/// Every built-in adapter, in the order `cpt llms` lists them.
pub fn all() -> [&'static dyn Adapter; 6] {
    [&claude::Claude, &codex::Codex, &devin::Devin, &grok::Grok, &agy::Agy, &api::Api]
}
