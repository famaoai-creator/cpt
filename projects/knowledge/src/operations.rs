//! Operator commands over fresh, access-checked snapshots.
use super::{analysis::Analysis, json, proposal, snapshot, Request, Result, Value};
use cpt_client::files;
use serde::Deserialize;
use std::{
    io::{self, Write},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    task: String,
}

fn recommend(cpt: &str, folder: &str, policy: &str, stream: bool) -> Result<()> {
    let mut loaded = None;
    let mut input = io::stdin().lock();
    for n in 0..=64 {
        let raw = if stream {
            let Some(line) = files::read_line_at_most(&mut input, 8192)? else { break };
            if n == 64 {
                return Err("restart recommend-stream after 64 requests".into());
            }
            line
        } else {
            files::read_string_at_most(&mut input, 8192)?
        };
        let task: Task = serde_json::from_str(&raw).map_err(|_| "expected a JSON object with a task string")?;
        let bytes = files::read_file_at_most(Path::new(policy), 256 * 1024)?;
        let key = (cpt_client::sha256_hex(&bytes), cpt_client::now_unix().div_euclid(86400));
        if !matches!(&loaded,Some((old,_)) if old==&key) {
            let mut analysis = Analysis::parse(&bytes, None, key.1)?;
            if stream {
                analysis.enable_index();
            }
            loaded = Some((key, analysis));
        }
        let (_, analysis) = loaded.as_mut().ok_or("policy unavailable")?;
        analysis.set_task(&task.task)?;
        let mut result = snapshot(cpt, folder, &[], Request::Analyze(analysis))?;
        if !stream {
            result.as_object_mut().ok_or("invalid result")?.remove("graph");
        }
        let mut out = io::stdout().lock();
        serde_json::to_writer(&mut out, &result)?;
        writeln!(out)?;
        out.flush()?;
        if !stream {
            break;
        }
    }
    Ok(())
}

fn graph(cpt: &str, folder: &str, policy: &str) -> Result<Value> {
    snapshot(cpt, folder, &[], Request::Analyze(&Analysis::load(policy, None)?))
}

fn nodes(result: &Value) -> Result<&[Value]> {
    result["graph"]["nodes"].as_array().map(Vec::as_slice).ok_or_else(|| "missing graph nodes".into())
}

fn review_flag(result: &Value, pair: Option<(&str, &str)>) -> Result<Option<String>> {
    let all = nodes(result)?;
    let mut refs = vec![];
    let reason = if let Some((left, right)) = pair {
        if left == right {
            return Err("choose two distinct local notes".into());
        }
        for name in [left, right] {
            let node = all.iter().find(|n| n["compartment"] == result["compartment"] && n["note"] == name).ok_or("expected a visible local note")?;
            refs.push(node);
        }
        "compare"
    } else {
        refs.extend(all.iter().filter(|n| n["compartment"] == result["compartment"] && matches!(n["status"].as_str(), Some("stale" | "changed"))));
        "refresh"
    };
    if refs.is_empty() {
        return Ok(None);
    }
    let mut text = format!("target: missing\nkind: missing\nsource: knowledge-{reason}/1\n\n");
    for n in refs {
        let row = json!({"note":n["note"],"sha256":n["sha256"],"reason":n["status"]});
        text.push_str(&format!("{row}\n"));
    }
    Ok(Some(text))
}

pub fn run(cpt: &str, folder: &str, action: &str, args: &[String]) -> Result<bool> {
    match (action, args) {
        ("recommend-input" | "recommend-stream", [policy]) => recommend(cpt, folder, policy, action == "recommend-stream")?,
        ("graph-html", [policy]) => {
            let data = graph(cpt, folder, policy)?;
            let payload = serde_json::to_string(&data["graph"])?.replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026");
            print!("{}", include_str!("graph.html").replacen("GRAPH_JSON", &payload, 1));
        }
        ("refresh", [policy]) | ("compare-notes", [policy, _, _]) => {
            let data = graph(cpt, folder, policy)?;
            let pair = if let [_, a, b] = args { Some((a.as_str(), b.as_str())) } else { None };
            if let Some(flag) = review_flag(&data, pair)? {
                println!("{}", proposal::put(cpt, folder, "review", &flag, Some(data["compartment"].as_str().ok_or("missing scope")?))?);
            } else {
                println!("{}", json!({"queued":false,"reason":"no_local_stale_or_changed_notes"}));
            }
        }
        ("sync-reviews", [policy]) => {
            let bytes = files::read_file_at_most(Path::new(policy), 256 * 1024)?;
            let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid policy JSON")?;
            let updates = files::read_at_most(io::stdin(), 256 * 1024)?;
            let reviews: Vec<Value> = serde_json::from_slice(&updates).map_err(|_| "expected an array of approved revisions")?;
            let a = Analysis::parse(&bytes, None, cpt_client::now_unix().div_euclid(86400))?;
            let data = snapshot(cpt, folder, &[], Request::Analyze(&a))?;
            merge(&mut value, reviews, nodes(&data)?)?;
            let output = serde_json::to_vec(&value)?;
            Analysis::validate(&output)?;
            io::stdout().write_all(&output)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

// Never move approval to a different revision simply because its filename still exists.
fn merge(policy: &mut Value, updates: Vec<Value>, visible: &[Value]) -> Result<()> {
    if updates.is_empty() || updates.len() > 512 {
        return Err("expected 1-512 review decisions".into());
    }
    let mut keys = std::collections::BTreeSet::new();
    let rows =
        policy.as_object_mut().ok_or("expected policy object")?.entry("reviewed").or_insert(json!([])).as_array_mut().ok_or("expected reviewed array")?;
    for mut r in updates {
        let pin = r["sha256"].as_str().and_then(cpt_client::sha256_pin).ok_or("missing revision")?;
        if r.get("owner").is_none() && r.get("note").is_none() {
            let mut candidates = visible.iter().filter(|n| n["sha256"] == pin);
            let hit = candidates.next().ok_or("approved revision unavailable")?;
            if candidates.next().is_some() {
                return Err("ambiguous revision; provide owner and note".into());
            }
            r["owner"] = hit["compartment"].clone();
            r["note"] = hit["note"].clone();
        }
        let owner = r["owner"].as_str().ok_or("missing owner")?;
        let note = r["note"].as_str().ok_or("missing note")?;
        if !keys.insert((owner.to_owned(), note.to_owned())) || !visible.iter().any(|n| n["compartment"] == owner && n["note"] == note && n["sha256"] == pin) {
            return Err("duplicate, invisible or changed revision; review the current graph".into());
        }
        rows.retain(|old| old["owner"] != owner || old["note"] != note);
        r["sha256"] = json!(pin);
        rows.push(r);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_requires_a_unique_visible_revision_and_preserves_other_reviews() {
        let hash = "a".repeat(64);
        let entry = json!({"owner":"team","note":"n.md","sha256":hash,"as_of":"2026-01-01"});
        let update = json!({"sha256":hash,"as_of":"2026-02-01"});
        let node = json!({"compartment":"team","note":"n.md","sha256":hash});
        let mut p = json!({"reviewed":[entry,{"note":"other.md","owner":"team"}]});
        assert!(merge(&mut p, vec![update.clone()], &[]).is_err());
        assert!(merge(&mut p, vec![update.clone()], &[node.clone(), node.clone()]).is_err());
        merge(&mut p, vec![update], &[node]).unwrap();
        assert_eq!(p["reviewed"][0]["note"], "other.md");
        assert_eq!(p["reviewed"][1]["note"], "n.md");
        assert_eq!(p["reviewed"][1]["as_of"], "2026-02-01");
    }

    #[test]
    fn review_requests_are_local_and_do_not_contain_bodies() {
        let data = json!({"compartment":"team","graph":{"nodes":[
          {"note":"a.md","compartment":"common","status":"stale"},
          {"note":"b.md","compartment":"team","status":"stale","text":"private"},
          {"note":"c.md","compartment":"team","status":"current"}
        ]}});
        let flag = review_flag(&data, None).unwrap().unwrap();
        assert!(flag.contains("b.md") && !flag.contains("a.md") && !flag.contains("c.md") && !flag.contains("private"));
        assert!(review_flag(&data, Some(("a.md", "b.md"))).is_err());
        assert!(review_flag(&data, Some(("b.md", "b.md"))).is_err());
    }
}
