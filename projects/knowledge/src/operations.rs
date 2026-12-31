//! Operator commands over fresh, access-checked snapshots.
use super::{analysis::Analysis, json, proposal, snapshot, Request, Result, Value};
use cpt_client::files;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    task: String,
}

// Untagged alternatives reject partially specified identities, null fields and duplicate
// keys before the JSON is converted to Value. A short decision must match uniquely.
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Decision {
    Named { owner: String, note: String, sha256: String, as_of: String },
    Unique { sha256: String, as_of: String },
}

fn decisions(bytes: &[u8]) -> Result<Vec<Value>> {
    let rows: Vec<Decision> =
        serde_json::from_slice(bytes).map_err(|_| "expected an array of approved revisions with sha256, as_of and optionally both owner and note")?;
    if !(1..=512).contains(&rows.len()) {
        return Err("expected 1-512 review decisions".into());
    }
    Ok(rows.into_iter().map(|r| json!(r)).collect())
}

// This binding must outlive the index. A policy reload or a UTC day change
// invalidates cached features but must never switch a running stream's scope.
#[derive(Default)]
struct Stream {
    scope: Option<String>,
    loaded: Option<((String, i64), Analysis)>,
}

impl Stream {
    fn prepare(&mut self, bytes: &[u8], day: i64, task: &str, incremental: bool) -> Result<&Analysis> {
        let key = (cpt_client::sha256_hex(bytes), day);
        if self.loaded.as_ref().is_none_or(|(old, _)| old != &key) {
            let mut analysis = Analysis::parse(bytes, None, day)?;
            if incremental {
                analysis.enable_index();
            }
            self.loaded = Some((key, analysis));
        }
        let (_, analysis) = self.loaded.as_mut().ok_or("policy unavailable")?;
        analysis.set_task(task)?;
        Ok(analysis)
    }

    fn check_scope(&mut self, result: &Value) -> Result<()> {
        let scope = result["compartment"].as_str().ok_or("missing scope")?;
        if self.scope.get_or_insert_with(|| scope.to_owned()) != scope {
            return Err("knowledge scope changed; restart the stream".into());
        }
        Ok(())
    }
}

fn recommend(cpt: &str, folder: &str, policy: &str, stream: bool) -> Result<()> {
    let mut state = Stream::default();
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
        let analysis = state.prepare(&bytes, cpt_client::now_unix().div_euclid(86400), &task.task, stream)?;
        let mut result = snapshot(cpt, folder, &[], Request::Analyze(analysis))?;
        state.check_scope(&result)?;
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
        let mut names = [left, right];
        names.sort_unstable();
        for name in names {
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
        ("check-claim", [policy, owner, note, hash, number]) => {
            let line = number.parse::<usize>().ok().filter(|n| *n > 0).ok_or("expected a 1-based source line")?;
            let analysis = Analysis::load(policy, None)?;
            let input = files::read_string_at_most(io::stdin(), 8192)?;
            let claim = input.strip_suffix("\r\n").or_else(|| input.strip_suffix('\n')).unwrap_or(&input);
            let row = super::read(cpt, folder, owner, note, hash, "check-claim")?;
            let source = row["text"].as_str().and_then(|s| s.lines().nth(line - 1)).ok_or("source line unavailable")?;
            let mut result = analysis.check_claim(owner, note, hash, source, claim)?;
            result["source"] = json!({"owner":owner,"note":note,"sha256":hash,"line":line});
            result["claim_sha256"] = json!(cpt_client::sha256_hex(claim.as_bytes()));
            println!("{result}");
        }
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
        ("sync-reviews", [policy]) | ("review-excerpt", [policy, _, _, _, _, _, _]) => {
            let bytes = files::read_file_at_most(Path::new(policy), 256 * 1024)?;
            let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid policy JSON")?;
            let reviews = if let [_, owner, note, hash, date, kind, id] = args {
                let source = super::okf::Source::read(io::stdin())?;
                let row = super::read(cpt, folder, owner, note, hash, "review-excerpt")?;
                let text = row["text"].as_str().ok_or("missing excerpt")?;
                source.verified_excerpt(kind, id, text).ok_or("excerpt does not match the original source")?;
                vec![json!({"owner":owner,"note":note,"sha256":hash,"as_of":date})]
            } else {
                decisions(&files::read_at_most(io::stdin(), 256 * 1024)?)?
            };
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
    fn duplicate_decision_keys_and_partial_owners_are_rejected() {
        for bytes in [
            r#"[{"sha256":"x","sha256":"y","as_of":"2026-01-01"}]"#,
            r#"[{"owner":null,"sha256":"x","as_of":"2026-01-01"}]"#,
            r#"[{"note":"a.md","sha256":"x","as_of":"2026-01-01"}]"#,
            r#"[{"sha256":"x","as_of":"2026-01-01","extra":true}]"#,
        ] {
            assert!(decisions(bytes.as_bytes()).is_err());
        }
        assert_eq!(decisions(br#"[{"sha256":"x","as_of":"2026-01-01"}]"#).unwrap().len(), 1);
    }

    #[test]
    fn policy_reload_and_new_day_do_not_reset_stream_scope() {
        let mut stream = Stream::default();
        let p = br#"{"concepts":[["tax"]],"max_age_days":1}"#;
        stream.prepare(p, 1, "tax", true).unwrap();
        stream.check_scope(&json!({"compartment":"a"})).unwrap();
        stream.prepare(p, 2, "tax", true).unwrap();
        stream.prepare(br#"{"concepts":[["revenue"]],"max_age_days":1}"#, 2, "revenue", true).unwrap();
        assert!(stream.check_scope(&json!({"compartment":"b"})).is_err());
    }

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
        assert_eq!(review_flag(&data, Some(("b.md", "c.md"))).unwrap(), review_flag(&data, Some(("c.md", "b.md"))).unwrap());
        assert!(review_flag(&data, Some(("a.md", "b.md"))).is_err());
        assert!(review_flag(&data, Some(("b.md", "b.md"))).is_err());
    }
}
