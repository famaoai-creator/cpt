//! Read-only `cpt` CLI integration via `cpt_client` (zero direct access to internals).

use crate::pack::CharacterSummary;
use crate::state::{reduce_snapshot, CompanionState, Locale, SnapshotInput};
use cpt_client::layout::ROOT_FILE;
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAX_ANSWER_BYTES: usize = 8 << 20;

/// Find the `cpt` binary: explicit path, beside this executable, or on `PATH` via `cpt_client::platform::find_on`.
pub fn find_cpt(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return if p.is_absolute() && p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(format!("--cpt {}: must be an absolute path to an existing cpt binary", p.display()))
        };
    }
    let exe = if cfg!(windows) { "cpt.exe" } else { "cpt" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(exe))).filter(|p| p.is_file()) {
        return Ok(beside);
    }
    std::env::var_os("PATH")
        .and_then(|p| cpt_client::platform::find_on(exe, &p))
        .ok_or_else(|| format!("cpt was not found: pass --cpt /absolute/path/cpt or put it on PATH ({})", cpt_client::platform::SEARCHED))
}

/// Find the managed tree root using `cpt_client::layout::managed_root`.
pub fn find_root(named: Option<&Path>, from: &Path) -> Result<PathBuf, String> {
    if let Some(r) = named {
        return if r.join(ROOT_FILE).is_file() { Ok(r.to_path_buf()) } else { Err(format!("--root {}: not a managed tree", r.display())) };
    }
    cpt_client::layout::managed_root(from)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: not inside a managed tree (pass --root <dir>)", from.display()))
}

fn items(v: &Value) -> Vec<Value> {
    v["items"].as_array().cloned().unwrap_or_default()
}

/// List all labeled compartments in the managed tree via `cpt label show`.
pub fn list_compartments(cpt_exe: &Path, root: &Path) -> Result<Vec<String>, String> {
    let client = cpt_client::Cpt::new(cpt_exe).in_dir(root);
    let labels = client.call_bounded(&["label", "show"], "cpt.labels/1", MAX_ANSWER_BYTES).map_err(|e| format!("label show: {e}"))?;
    let mut out: Vec<String> = items(&labels.value).into_iter().filter_map(|l| l["compartment"].as_str().map(str::to_owned)).collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// Query `cpt` (`label show`, `queue list`, `hold list`, `work list`, `sessions`) and reduce the
/// snapshot for a single compartment. Fails closed if `compartment` is not labeled in the tree.
pub fn fetch_compartment_snapshot(cpt_exe: &Path, root: &Path, compartment: &str, locale: Locale, pack: &CharacterSummary) -> Result<CompanionState, String> {
    cpt_client::name::check("compartment", compartment)?;
    let client = cpt_client::Cpt::new(cpt_exe).in_dir(root);

    let labels = client.call_bounded(&["label", "show"], "cpt.labels/1", MAX_ANSWER_BYTES).map_err(|e| format!("label show: {e}"))?;
    let known = labels.value["items"].as_array().is_some_and(|arr| arr.iter().any(|l| l["compartment"].as_str() == Some(compartment)));
    if !known {
        return Err(format!("compartment {compartment:?} is not labeled in {}", root.display()));
    }

    let queue = client.call_bounded(&["queue", "list"], "cpt.queue/1", MAX_ANSWER_BYTES).map_err(|e| format!("queue list: {e}"))?;
    let holds = client.call_bounded(&["hold", "list"], "cpt.holds/1", MAX_ANSWER_BYTES).map_err(|e| format!("hold list: {e}"))?;
    let works = client.call_bounded(&["work", "list"], "cpt.work-list/2", MAX_ANSWER_BYTES).map_err(|e| format!("work list: {e}"))?;
    let sessions = client.call_bounded(&["sessions"], "cpt.sessions/1", MAX_ANSWER_BYTES).map_err(|e| format!("sessions: {e}"))?;

    reduce_snapshot(&SnapshotInput {
        compartment,
        locale,
        pack,
        queue_items: &items(&queue.value),
        hold_items: &items(&holds.value),
        work_items: &items(&works.value),
        session_items: &items(&sessions.value),
        desk_thinking: false,
        at_unix: cpt_client::now_unix(),
    })
}
