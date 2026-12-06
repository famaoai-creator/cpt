#![forbid(unsafe_code)]

mod process_cli;

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Envelope {
    schema: String,
    #[serde(flatten)]
    row: Row,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Row {
    Scope {
        compartment: String,
    },
    Note {
        compartment: String,
        note: String,
        sha256: String,
        derived_from: Vec<Value>,
        text: String,
    },
}

enum Request<'a> {
    Search(&'a str),
    Resolve {
        owner: &'a str,
        note: &'a str,
        hash: &'a str,
        reference: &'a str,
    },
}

fn query(snapshot: impl BufRead, request: Request<'_>) -> Result<Value> {
    const LIMIT: usize = 20;
    let mut scope = None;
    let mut hits = Vec::new();
    let mut scanned = 0_u64;
    let needle = match request {
        Request::Search(query) => query.to_lowercase(),
        Request::Resolve { .. } => String::new(),
    };

    for line in snapshot.lines() {
        let entry: Envelope = serde_json::from_str(&line?)?;
        if entry.schema != "cpt.knowledge-snapshot/1" {
            return Err("unknown CPT knowledge snapshot version".into());
        }
        match entry.row {
            Row::Scope { compartment } if scope.is_none() => scope = Some(compartment),
            Row::Scope { .. } => return Err("duplicate CPT snapshot scope".into()),
            Row::Note {
                compartment,
                note,
                sha256,
                derived_from,
                text,
            } => {
                let viewer = scope.as_deref().ok_or("snapshot is missing its scope")?;
                if compartment != viewer && compartment != "common" {
                    return Err("CPT snapshot contains a note outside its scope".into());
                }
                scanned += 1;
                match request {
                    Request::Search(_) => {
                        let score = text.to_lowercase().matches(&needle).count()
                            + 4 * note.to_lowercase().matches(&needle).count();
                        if score == 0 {
                            continue;
                        }
                        let hit = json!({ "compartment": compartment, "note": note, "sha256": sha256,
                            "derived_from": derived_from, "score": score });
                        let position = hits.partition_point(|(rank, value): &(usize, Value)| {
                            *rank > score
                                || (*rank == score
                                    && (value["compartment"].as_str(), value["note"].as_str())
                                        < (Some(compartment.as_str()), Some(note.as_str())))
                        });
                        if position < LIMIT {
                            hits.insert(position, (score, hit));
                            hits.truncate(LIMIT);
                        }
                    }
                    Request::Resolve {
                        owner,
                        note: expected,
                        hash,
                        reference,
                    } if compartment == owner && note == expected && sha256 == hash => {
                        if format!("{:x}", Sha256::digest(text.as_bytes())) != sha256
                            || !hits.is_empty()
                        {
                            return Err("invalid or ambiguous document revision".into());
                        }
                        hits.push((0, json!({
                            "schema": "cpt.knowledge-retrieval/1", "compartment": viewer,
                            "ref": reference, "source": { "compartment": compartment, "note": note,
                                "sha256": sha256, "derived_from": derived_from }, "text": text
                        })));
                    }
                    Request::Resolve { .. } => {}
                }
            }
        }
    }
    let scope = scope.ok_or("CPT returned no snapshot scope")?;
    match request {
        Request::Search(_) => Ok(json!({
            "schema": "cpt.knowledge-search/1", "compartment": scope,
            "scanned": scanned, "matches": hits.into_iter().map(|(_, item)| item).collect::<Vec<_>>()
        })),
        Request::Resolve { .. } => hits
            .pop()
            .map(|(_, item)| item)
            .ok_or_else(|| "the requested revision is unavailable in this scope".into()),
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match args.as_slice() {
        [flag, cpt, rest @ ..] if flag == "--settings" => {
            let settings = cpt_client::Cpt::new(cpt).extension_settings("knowledge")?;
            let mut configured = vec![
                cpt.clone(),
                cpt_client::Cpt::path_setting(&settings, "folder")?.into(),
            ];
            configured.extend_from_slice(rest);
            configured
        }
        _ => args,
    };
    let [cpt, folder, action, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-knowledge <absolute-cpt> <compartment-dir> search <query> | resolve <owner> <note> <sha256> <ref> | used <work> <criterion> <owner> <note> <sha256> | compare | adopt | measure".into());
    };
    if !Path::new(cpt).is_absolute() {
        return Err("CPT executable must be an absolute path".into());
    }
    if matches!(
        action.as_str(),
        "compare" | "compare-save" | "comparison" | "adopt" | "adopt-saved" | "measure"
    ) {
        return process_cli::run(cpt, folder, action, rest);
    }
    if let ("used", [work, criterion, owner, note, hash]) = (action.as_str(), rest) {
        let status = Command::new(cpt)
            .current_dir(folder)
            .args(["knowledge", "used", work, criterion, owner, note, hash])
            .status()?;
        if !status.success() {
            return Err("CPT did not record the knowledge-use attestation".into());
        }
        return Ok(());
    }
    let request = match (action.as_str(), rest) {
        ("search", [query]) if !query.trim().is_empty() && query.len() <= 256 => {
            Request::Search(query.trim())
        }
        ("resolve", [owner, note, hash, reference])
            if hash.len() == 64 && !reference.is_empty() && reference.len() <= 128 =>
        {
            Request::Resolve {
                owner,
                note,
                hash,
                reference,
            }
        }
        _ => return Err("invalid knowledge command or arguments".into()),
    };
    let start = Instant::now();
    let mut command = Command::new(cpt);
    command.current_dir(folder).args(["knowledge", "snapshot"]);
    if let Request::Resolve { owner, note, .. } = request {
        command.args(["--note", owner, note]);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = query(
        BufReader::new(child.stdout.take().ok_or("missing snapshot output")?),
        request,
    );
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let mut output = result?;
    if !status.success() {
        return Err("CPT snapshot failed".into());
    }
    output["elapsed_ms"] = json!(start.elapsed().as_millis());
    println!("{output}");
    Ok(())
}
