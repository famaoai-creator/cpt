//! Format identifiers are opaque, including any version suffix. Each edge
//! needs its own acceptance. Never infer a converter or start a kit here.
use super::*;

const LIMIT: usize = 64;

/// Look up only the selected kit while the sender acceptance lock is held.
/// Neither instructions nor file paths from the entry enter the receiving Work.
pub(crate) fn input_version(name: &str, format: &str) -> Result<u32, CptError> {
    if !crate::process::name_ok(name) || !crate::process::name_ok(format) {
        return Err(CptError::usage("expected a kit name and an exact format identifier"));
    }
    let home = cpt_client::env::home().ok_or("HOME is not set")?;
    for shelf in shelves(&home, std::env::current_exe().ok().as_deref()) {
        let dir = shelf.join("kits").join(name);
        if !dir.join(FILE).is_file() {
            if shelf.join("projects").join(name).join(FILE).is_file() {
                break;
            }
            continue;
        }
        let entry = read_entry(&crate::kit::inside(&dir, FILE)?).map_err(|_| CptError::refused("invalid kit shelf entry"))?;
        if !entry.accepts.iter().any(|f| f == format) {
            break;
        }
        let manifest = crate::kit::inside(&dir, "kit.toml")?;
        let text = cpt_client::files::read_text_at_most(&manifest, crate::ext::MAX_CONFIG_TEXT as u64).map_err(|_| "cannot read shelf kit")?;
        let kit = crate::kit::parse(&text).map_err(|_| "invalid shelf kit")?;
        if kit.name == name {
            return Ok(kit.version);
        }
        break;
    }
    Err(CptError::refused("the receiving kit does not declare this input format on the shelf"))
}

pub(super) fn suggest(tasks: &[Task], task: &Task, what: &str, answer: &mut Value) {
    let mut direct = Vec::new();
    let mut chains = Vec::new();
    let mut consumers: BTreeMap<&str, Vec<&Task>> = BTreeMap::new();
    let mut more = false;
    for other in tasks {
        for f in &other.entry.accepts {
            consumers.entry(f).or_default().push(other);
        }
        if other.id == task.id {
            continue;
        }
        let mut mentioned = None;
        for (from, to) in [(task, other), (other, task)] {
            for format in from.entry.produces.iter().filter(|f| to.entry.accepts.contains(f)) {
                if direct.len() == LIMIT {
                    more = true;
                    break;
                }
                let named = *mentioned.get_or_insert_with(|| score(other, what) > 0);
                direct.push(json!({"from":from.id,"to":to.id,"format":format,"mentioned":named,"requires_acceptance":true}));
            }
        }
    }
    // Expand only forward from the selected task. Bound the first hop and
    // stop at two edges so dense or cyclic shelves cannot explode the output.
    'paths: for first in direct.iter().filter(|v| v["from"] == task.id) {
        let Some(mid) = tasks.iter().find(|t| first["to"] == t.id) else { continue };
        for format in &mid.entry.produces {
            for end in consumers.get(format.as_str()).into_iter().flatten() {
                if end.id == mid.id || end.id == task.id {
                    continue;
                }
                if chains.len() == LIMIT {
                    more = true;
                    break 'paths;
                }
                chains.push(json!({"tasks":[task.id,mid.id,end.id],"formats":[first["format"],format],"requires_acceptance":true}));
            }
        }
    }
    if !direct.is_empty() {
        answer["handoffs"] = json!(direct);
    }
    if !chains.is_empty() {
        answer["handoff_chains"] = json!(chains);
    }
    if more {
        answer["handoffs_truncated"] = json!(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_versions_all_formats_and_bounded_acyclic_paths() {
        let mut tasks = shelf(&[PathBuf::from(env!("CARGO_MANIFEST_DIR"))]).0;
        tasks.truncate(3);
        for (i, t) in tasks.iter_mut().enumerate() {
            t.id = format!("k{i}");
            t.entry.produces = vec!["a.v1".into(), "b".into()];
            t.entry.accepts = vec!["a.v2".into(), "b".into()];
        }
        tasks[1].entry.accepts.push("a.v1".into());
        let mut answer = json!({});
        suggest(&tasks, &tasks[0], "", &mut answer);
        let links = answer["handoffs"].as_array().unwrap();
        assert_eq!(links.iter().filter(|v| v["from"] == "k0" && v["to"] == "k1").count(), 2);
        assert!(!links.iter().any(|v| v["to"] == "k2" && v["format"] == "a.v1"));
        for row in answer["handoff_chains"].as_array().unwrap() {
            assert_ne!(row["tasks"][2], "k0");
            assert_ne!(row["tasks"][1], row["tasks"][2]);
        }
        for i in 3..90 {
            let mut t = tasks[1].clone();
            t.id = format!("k{i}");
            tasks.push(t);
        }
        suggest(&tasks, &tasks[0], "", &mut answer);
        assert_eq!(answer["handoffs_truncated"], true);
        assert_eq!(answer["handoffs"].as_array().unwrap().len(), LIMIT);
        assert_eq!(answer["handoff_chains"].as_array().unwrap().len(), LIMIT);
    }
}
