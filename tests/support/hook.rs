//! Hook input helpers for integration tests. The production hook is `cpt hook <agent>` and
//! resolves its adapter by name; these helpers name the built-in adapters only so tests can
//! compare the exact legacy wire forms.
#![allow(dead_code)]

use cpt::hook::HookEnv;
use std::path::Path;

/// Evaluate one payload as Claude Code's hook and render the refusal in Claude Code's JSON.
pub fn pre_tool_use(input: &str, env: &HookEnv) -> Option<String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    cpt::hook::check(&cpt::adapter::builtin::claude::Claude, input, env, &cwd).map(|r| cpt::adapter::claude_deny(&r))
}

/// Like [`pre_tool_use`], with no state directory (no pinning).
pub fn pre_tool_use_unpinned(input: &str, env_session: Option<&str>) -> Option<String> {
    pre_tool_use(input, &HookEnv { session: env_session, ..HookEnv::default() })
}

/// The same check through the built-in Devin adapter, rendered in the test's Claude-shaped JSON.
pub fn devin(input: &str, env: &HookEnv, cwd: &Path) -> Option<String> {
    cpt::hook::check(&cpt::adapter::builtin::devin::Devin, input, env, cwd).map(|r| cpt::adapter::claude_deny(&r))
}
