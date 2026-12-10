//! Scoped evidence for comparing and adopting intake recipe revisions.
use crate::work::{self, Place};
use serde_json::{json, Value};
use std::fs;

pub(crate) fn recipe_hash(recipe: &crate::intake::Recipe) -> Result<String, String> {
    Ok(crate::audit::sha256_hex(&serde_json::to_vec(recipe).map_err(|err| err.to_string())?))
}

fn recipe_ref(reference: &str) -> Result<(&str, u32), String> {
    let (name, version) = reference.rsplit_once('@').ok_or("expected recipe@version")?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) {
        return Err("invalid recipe name".into());
    }
    let number = version.parse::<u32>().map_err(|_| "invalid recipe version")?;
    if number == 0 || number.to_string() != version {
        return Err("invalid recipe version".into());
    }
    Ok((name, number))
}

pub fn observations(p: &Place, recipe: &str, start: u64, cutoff: Option<u64>) -> Result<Value, String> {
    recipe_ref(recipe)?;
    let index = crate::index::load(&p.root)?;
    let cutoff = cutoff.unwrap_or_else(|| index.lines());
    if start > cutoff || cutoff > index.lines() {
        return Err("observation window is outside the available audit history".into());
    }
    let mut items = Vec::new();
    for work in work::load_at(&index, &p.compartment, cutoff)?.into_values() {
        if work.opened_seq < start {
            continue;
        }
        if let Some(origin) = work.from.as_ref().filter(|origin| origin.recipe == recipe) {
            if items.len() == 10_000 {
                return Err("recipe observation window contains more than 10,000 Work items".into());
            }
            items.push(json!({
                "work": work.id, "opened_seq": work.opened_seq, "status": work.status,
                "reworks": work.reworks, "handoffs": work.handoffs, "recipe_sha256": origin.recipe_sha256,
            }));
        }
    }
    items.sort_by_key(|row| row["opened_seq"].as_u64().unwrap_or_default());
    let adoption = index.recipe_adoption(p.compartment.as_str(), recipe)?;
    Ok(json!({
        "compartment": p.compartment, "managed_root": p.root, "recipe": recipe, "start_seq": start, "cutoff_seq": cutoff,
        "adoption": adoption.filter(|row| row["seq"].as_u64().is_some_and(|seq| seq < cutoff)),
        "items": items,
    }))
}

pub fn measure(p: &Place, recipe: &str) -> Result<Value, String> {
    recipe_ref(recipe)?;
    let index = crate::index::load(&p.root)?;
    let adoption = index.recipe_adoption(p.compartment.as_str(), recipe)?.ok_or("recipe has no adoption record")?;
    let start = adoption["seq"].as_u64().ok_or("recipe adoption has no sequence")? + 1;
    observations(p, recipe, start, Some(index.lines()))
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn adopt(p: &Place, recipe: &str, definition: &str, evaluation: &str, cutoff: u64, by: &str) -> Result<Value, String> {
    let (name, version) = recipe_ref(recipe)?;
    if !valid_sha(definition) || !valid_sha(evaluation) {
        return Err("recipe definition and evaluation need lowercase SHA-256 digests".into());
    }
    let lock_dir = p.root.join(crate::audit::AUDIT_DIR);
    crate::platform::create_private_dir(&lock_dir).map_err(|err| err.to_string())?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(lock_dir.join("recipe-adoption.lock")).map_err(|err| err.to_string())?;
    lock.lock().map_err(|err| err.to_string())?;
    let (_, label) = match crate::locate::locate(&p.dir, &p.dir)?.location {
        crate::locate::Location::Compartment { label, label_dir, .. }
            if label.compartment == p.compartment && label.phase(&crate::clock::today(&p.root)?).open() =>
        {
            (label_dir, label)
        }
        _ => return Err("recipe adoption requires an active compartment".into()),
    };
    let current = label.recipe.get(name).ok_or("the recipe is not configured")?;
    if current.version != version || recipe_hash(current)? != definition {
        return Err("the configured recipe revision does not match the evaluated definition".into());
    }
    let index = crate::index::load(&p.root)?;
    if cutoff > index.lines() {
        return Err("evaluation cutoff is ahead of the audit log".into());
    }
    if let Some(previous) = index.recipe_adoption(p.compartment.as_str(), recipe)? {
        if previous["recipe_sha256"] == definition && previous["evaluation_sha256"] == evaluation && previous["evaluation_cutoff"] == cutoff {
            return Ok(previous);
        }
        return Err("this recipe version already has a different adoption record".into());
    }
    let event = json!({
        "tool": "cpt knowledge adopt-recipe", "access": "process-evidence", "event": "recipe-adoption",
        "compartment": p.compartment, "recipe": recipe, "recipe_sha256": definition,
        "evaluation_sha256": evaluation, "evaluation_cutoff": cutoff, "by": by,
    });
    crate::audit::append(&p.root, &event)?;
    crate::index::load(&p.root)?.recipe_adoption(p.compartment.as_str(), recipe)?.ok_or("the recipe adoption is missing from the index".into())
}
