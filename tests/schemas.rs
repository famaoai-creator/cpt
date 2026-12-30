//! Every `cpt.<name>/<N>` document that crosses the core's boundary has a JSON Schema, and
//! every schema file says who owns it. The core's own (written or read by cpt) are in
//! `schemas/` with `"x-owner": "core"`; those only programs outside the core use are in their
//! owner's `projects/<p>/schemas/`, `kits/<k>/schemas/`, `adapters/<a>/schemas/` or
//! `crates/<c>/schemas/` with `"x-owner"` naming that folder (for example `projects/<p>` or
//! `crates/cpt-document`).
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[path = "support/schema.rs"]
mod schema;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every file under `dir`, but build output and tool folders.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if ["target", "node_modules", ".git", ".venv", "__pycache__", ".claude"].contains(&name.as_str()) {
            continue;
        }
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The quoted `"cpt.<name>/<N>"` strings in `text`.
fn names_in(text: &str, out: &mut BTreeSet<String>) {
    let b = text.as_bytes();
    let mut i = 0;
    while let Some(at) = text[i..].find("\"cpt.") {
        let start = i + at + 1;
        let mut j = start + 4;
        while j < b.len() && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit() || b[j] == b'-' || b[j] == b'.') {
            j += 1;
        }
        let name_ok = j > start + 4 && b[start + 4].is_ascii_alphanumeric();
        if name_ok && j < b.len() && b[j] == b'/' {
            let mut k = j + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > j + 1 && k < b.len() && b[k] == b'"' {
                out.insert(text[start..k].to_owned());
            }
        }
        i = start;
    }
}

fn used_in(rel: &str) -> BTreeSet<String> {
    let mut all = Vec::new();
    files(&root().join(rel), &mut all);
    let mut out = BTreeSet::new();
    for f in all {
        if let Ok(text) = fs::read_to_string(&f) {
            names_in(&text, &mut out);
        }
    }
    out
}

/// `cpt.<name>-<N>[.request|.answer].schema.json` → (`cpt.<name>/<N>`, variant).
fn id_of(file: &str) -> Option<(String, Option<&str>)> {
    let stem = file.strip_suffix(".schema.json")?;
    let (stem, variant) = match stem.rsplit_once('.') {
        Some((s, v @ ("request" | "answer"))) => (s, Some(v)),
        _ => (stem, None),
    };
    let (name, n) = stem.rsplit_once('-')?;
    let ok = name.starts_with("cpt.") && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit());
    ok.then(|| (format!("{name}/{n}"), variant))
}

/// Each schema folder and the owner its files must name.
fn schema_dirs() -> Vec<(PathBuf, String)> {
    let mut dirs = vec![(root().join("schemas"), "core".to_owned())];
    for top in ["projects", "kits", "adapters", "crates"] {
        let mut subs: Vec<_> = fs::read_dir(root().join(top)).unwrap().flatten().map(|e| e.path()).collect();
        subs.sort();
        for p in subs {
            let d = p.join("schemas");
            if d.is_dir() {
                dirs.push((d, format!("{top}/{}", p.file_name().unwrap().to_string_lossy())));
            }
        }
    }
    dirs
}

/// The schema ids found, with their owner; every file checked on the way.
fn schemas() -> BTreeMap<String, String> {
    let mut have = BTreeMap::new();
    let mut bad = Vec::new();
    for (dir, owner) in schema_dirs() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if !file.ends_with(".json") {
                continue;
            }
            let shown = format!("{}/{file}", dir.display());
            let Some((id, variant)) = id_of(&file) else {
                bad.push(format!("{shown}: name it cpt.<name>-<N>[.request|.answer].schema.json"));
                continue;
            };
            let doc: Value = match serde_json::from_str(&fs::read_to_string(e.path()).unwrap()) {
                Ok(v) => v,
                Err(err) => {
                    bad.push(format!("{shown}: {err}"));
                    continue;
                }
            };
            let ids_ok = match variant {
                None => doc["$id"] == id.as_str(),
                Some(v) => doc["$id"] == id.as_str() || doc["$id"] == format!("{id}#{v}").as_str(),
            };
            if !ids_ok {
                bad.push(format!("{shown}: $id {} is not {id}", doc["$id"]));
            }
            // The document's own `schema` key: at the top, or in each branch that has one.
            let branches: Vec<&Value> = if doc["properties"].get("schema").is_some() {
                vec![&doc]
            } else {
                ["oneOf", "anyOf"].iter().filter_map(|k| doc[*k].as_array()).flatten().collect()
            };
            let consts: Vec<&Value> = branches.iter().filter_map(|b| b["properties"].get("schema")).map(|s| &s["const"]).collect();
            if consts.iter().any(|c| *c != id.as_str()) {
                bad.push(format!("{shown}: properties.schema.const is not {id}"));
            }
            if consts.is_empty() && variant != Some("answer") {
                bad.push(format!("{shown}: no properties.schema.const (only an .answer variant may go without)"));
            }
            if doc["x-owner"] != owner.as_str() {
                bad.push(format!("{shown}: x-owner {} is not {owner:?} (where the file is)", doc["x-owner"]));
            }
            if let Some(other) = have.insert(id.clone(), owner.clone()).filter(|o| o != &owner) {
                bad.push(format!("{shown}: {id} is owned by {other} too"));
            }
        }
    }
    assert!(bad.is_empty(), "schema files:\n{}", bad.join("\n"));
    have
}

#[test]
fn schema_files_are_well_formed_and_owned() {
    let have = schemas();
    assert!(have.values().any(|o| o == "core"), "no core schemas found");
}

#[test]
fn every_schema_used_outside_the_core_has_a_file() {
    let have = schemas();
    let mut outside = BTreeSet::new();
    for rel in ["projects", "kits", "adapters", "crates/cpt-client", "crates/cpt-document"] {
        outside.extend(used_in(rel));
    }
    let core = used_in("src");
    let missing: Vec<String> = outside
        .iter()
        .filter(|s| !have.contains_key(*s))
        .map(|s| {
            let at = if core.contains(s) { "core: schemas/" } else { "its owner's schemas/" };
            format!("{s} (write it in {at})")
        })
        .collect();
    assert!(missing.is_empty(), "schemas used across the boundary without a file:\n{}", missing.join("\n"));
}

/// A contract the catalogue of extension points names (`cpt ext points`) is what someone
/// outside this repository writes a program against: each has a schema file of the core's,
/// and so has what `cpt ext` itself answers.
#[test]
fn every_contract_of_the_extension_catalogue_has_a_schema() {
    let have = schemas();
    let mut named = BTreeSet::new();
    for p in cpt::ext::POINTS {
        // The catalogue writes a contract bare (`cpt.fact/1 (a request file in, ...)`).
        for word in p.contract.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '/'))) {
            names_in(&format!("\"{}\"", word.trim_end_matches('.')), &mut named);
        }
    }
    assert!(named.contains("cpt.fact/1") && named.contains("cpt.gate/1") && named.len() >= 10, "the catalogue's contracts were not read: {named:?}");
    named.extend(["cpt.ext/1", "cpt.ext-points/1", "cpt.ext-check/1", "cpt.ext-status/1", "cpt.ext-files/1", "cpt.ext-accept/1"].map(str::to_owned));
    let missing: Vec<&String> = named.iter().filter(|n| have.get(*n).map(String::as_str) != Some("core")).collect();
    assert!(missing.is_empty(), "contracts of the extension catalogue without a schema in schemas/: {missing:?}");
    // A program reads a request and writes an answer: both forms are there for the
    // contracts whose two sides differ.
    for (name, forms) in [("cpt.fact-1", ["request", "answer"]), ("cpt.judgment-1", ["request", "answer"]), ("cpt.gate-1", ["request", "answer"])] {
        for form in forms {
            assert!(root().join(format!("schemas/{name}.{form}.schema.json")).is_file(), "schemas/{name}.{form}.schema.json");
        }
    }
}

/// The new schemas say what the code writes and reads.
#[test]
fn the_fact_and_judgment_schemas_take_what_cpt_writes() {
    let validator = |file: &str| {
        let mut schema: Value = serde_json::from_str(&fs::read_to_string(root().join("schemas").join(file)).unwrap()).unwrap();
        // The files' `$id` names the form (`cpt.fact/1#request`), which is not a URI a validator takes.
        schema.as_object_mut().unwrap().remove("$id");
        jsonschema::validator_for(&schema).unwrap()
    };
    let fact = validator("cpt.fact-1.request.schema.json");
    let request = serde_json::json!({ "schema": "cpt.fact/1", "op": "observe", "compartment": "a", "matter": "m1", "process": "review",
        "state": "waiting", "vars": {}, "facts": ["ci.passed"], "item": "/t/a/inbox/x", "events": [] });
    assert!(fact.is_valid(&request), "{:?}", fact.iter_errors(&request).map(|e| e.to_string()).collect::<Vec<_>>());
    let answer = validator("cpt.fact-1.answer.schema.json");
    assert!(answer.is_valid(&serde_json::json!({ "facts": [{ "name": "ci.passed", "value": { "ok": true, "run": "r-1", "n": 3 } }] })));
    assert!(!answer.is_valid(&serde_json::json!({ "facts": [{ "name": "ci.passed", "value": { "nested": {} } }] })));
    let judge = validator("cpt.judgment-1.request.schema.json");
    let request = serde_json::json!({ "schema": "cpt.judgment/1", "decision": "share", "subject": "s", "compartment": "a", "kind": "choice",
        "options": ["yes", "no"], "question": "/s/question.txt" });
    assert!(judge.is_valid(&request));
    let answer = validator("cpt.judgment-1.answer.schema.json");
    assert!(answer.is_valid(&serde_json::json!({ "value": 0.7, "confidence": 0.9, "reason": "close to the template" })));
    assert!(!answer.is_valid(&serde_json::json!({ "confidence": 2 })));
}

#[test]
fn the_core_owns_what_it_writes_or_reads() {
    // A schema both the core and a program outside use is the core's contract, but for the
    // definition types the core only names as examples (it never reads their content).
    let have = schemas();
    let core = used_in("src");
    let mut outside = BTreeSet::new();
    for rel in ["projects", "kits", "adapters", "crates/cpt-client", "crates/cpt-document"] {
        outside.extend(used_in(rel));
    }
    let definitions = ["cpt.glossary/1", "cpt.minutes-format/1"];
    let wrong: Vec<String> = core
        .intersection(&outside)
        .filter(|s| !definitions.contains(&s.as_str()))
        .filter_map(|s| have.get(s).filter(|o| *o != "core").map(|o| format!("{s}: owned by {o}")))
        .collect();
    assert!(wrong.is_empty(), "boundary schemas outside schemas/:\n{}", wrong.join("\n"));
}

#[test]
fn crate_extension_schema_directories_are_registered() {
    let dirs = schema_dirs();
    let document = root().join("crates/cpt-document/schemas");
    assert!(
        dirs.iter().any(|(dir, owner)| *dir == document && owner == "crates/cpt-document"),
        "crates/cpt-document/schemas is a registered extension schema directory: {dirs:?}"
    );
    assert_eq!(schemas().get("cpt.document-read/1").map(String::as_str), Some("crates/cpt-document"));
}

#[test]
fn document_read_payloads_validate_against_the_extension_schema() {
    let schema: Value = serde_json::from_str(&fs::read_to_string(root().join("crates/cpt-document/schemas/cpt.document-read-1.schema.json")).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();

    let mut document = cpt_document::DocumentRead::new("pdf");
    document.title = Some("title".into());
    document.sections.push(cpt_document::DocumentSection { kind: "page".into(), index: 1, title: None, hidden: false, has_notes: false });
    document.tables.push(cpt_document::DocumentTable { name: "table 1".into(), markdown: "| a |\n| - |".into() });
    document.images.push(cpt_document::DocumentImage {
        location: "page 1".into(),
        source: "embedded".into(),
        alt_text: None,
        format: Some("png".into()),
        decorative: false,
    });
    document.ocr.push(cpt_document::DocumentOcr { location: "page 1".into(), source: "rendered page".into(), text: "recognized".into() });
    document.warnings.push("warning".into());
    document.truncated = true;
    let payload = serde_json::to_value(&document).unwrap();
    schema::validate(&root().join("crates/cpt-document/schemas/cpt.document-read-1.schema.json"), &payload);

    let missing_format = serde_json::json!({ "schema": "cpt.document-read/1" });
    assert!(validator.validate(&missing_format).is_err(), "format is required");
    let wrong_schema = serde_json::json!({ "schema": "cpt.other/1", "format": "pdf" });
    assert!(validator.validate(&wrong_schema).is_err(), "the payload schema names itself");
    let zero_based_section = serde_json::json!({ "schema": "cpt.document-read/1", "format": "pdf", "sections": [{ "kind": "page", "index": 0 }] });
    assert!(validator.validate(&zero_based_section).is_err(), "section positions are 1-based");
}

#[test]
fn the_generation_extension_schema_keeps_internal_outside_command_transports() {
    let schema_path = root().join("schemas/cpt.generation-extension-1.schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(&schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let manifest = serde_json::json!({
        "schema": "cpt.generation-extension/1",
        "id": "local-image",
        "backend": "model-tool",
        "capability": "image",
        "network": false,
        "transport": {
            "kind": "command",
            "argv": ["/bin/echo", "{in}", "{out}"],
            "sha256": "0".repeat(64)
        }
    });
    schema::validate(&schema_path, &manifest);

    let mut internal = manifest.clone();
    internal["transport"]["argv"] = serde_json::json!(["/bin/echo", "{in}", "{out}", "internal:text"]);
    assert!(validator.validate(&internal).is_err(), "operator transports cannot reserve cpt's implementation namespace");
    internal["transport"]["argv"] = serde_json::json!(["/bin/echo", "{in}", "{out}", "xinternal:text"]);
    schema::validate(&schema_path, &internal);

    let mut wasm = serde_json::json!({
        "schema": "cpt.generation-extension/1",
        "id": "wasm-image",
        "backend": "comfyui",
        "capability": "image",
        "network": true,
        "transport": {
            "kind": "wasm",
            "path": "fixture.wasm",
            "tools": [],
            "optional_tools": ["generator"],
            "sha256": "0".repeat(64)
        }
    });
    schema::validate(&schema_path, &wasm);
    wasm["transport"]["optional_tools"] = serde_json::json!([]);
    assert!(validator.validate(&wasm).is_err(), "a WASM driver declares at least one required or optional tool");
    wasm["transport"]["optional_tools"] = serde_json::json!(["generator", "generator"]);
    assert!(validator.validate(&wasm).is_err(), "tool names do not repeat");
}

#[test]
fn the_engines_schema_includes_optional_tools() {
    let path = root().join("schemas/cpt.engines-1.schema.json");
    let row = serde_json::json!({
        "schema": "cpt.engines/1",
        "items": [{ "name": "local-video", "verb": "listen", "runs_on": "a connection", "tools": ["ffmpeg"], "optional_tools": ["ffprobe"] }]
    });
    schema::validate(&path, &row);

    let schema: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let mut wrong = row.clone();
    wrong["items"][0]["optional_tools"] = serde_json::json!("ffprobe");
    assert!(validator.validate(&wrong).is_err(), "optional tools are a tool-id array");
}

#[test]
fn the_act_schema_describes_explicit_payload_omission() {
    let omitted = serde_json::json!({
        "schema": "cpt.act/1",
        "verb": "read",
        "strategy": "first",
        "input": "large.pdf",
        "compartment": null,
        "derived_from": [],
        "results": [{
            "engine": "document",
            "builtin": true,
            "text": "",
            "document": { "schema": "cpt.document-read/1", "format": "pdf" },
            "payload_omitted": {
                "schema": "cpt.document-read/1",
                "reason": "payload exceeds the compact serialized UTF-8 size limit",
                "bytes": 1048577,
                "limit": 1048576
            }
        }]
    });
    schema::validate(&root().join("schemas/cpt.act-1.schema.json"), &omitted);

    let mut missing_size = omitted.clone();
    missing_size["results"][0]["payload_omitted"].as_object_mut().unwrap().remove("bytes");
    let schema: Value = serde_json::from_str(&fs::read_to_string(root().join("schemas/cpt.act-1.schema.json")).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(validator.validate(&missing_size).is_err(), "an omission says how large the payload was");
}

#[test]
fn names_in_finds_quoted_schema_names() {
    let mut out = BTreeSet::new();
    names_in(r#"print_json("cpt.work-list/2", x); "cpt.gate/1#answer" "cpt.a/b/1" "cpt.x/1""#, &mut out);
    assert_eq!(out.into_iter().collect::<Vec<_>>(), ["cpt.work-list/2", "cpt.x/1"]);
}

#[test]
fn meeting_progress_rejects_contradictory_completion_and_invalid_counts() {
    use serde_json::json;
    let doc = include_str!("../projects/voice/schemas/cpt.meeting-transcribe-1.schema.json");
    let schema: Value = serde_json::from_str(doc).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let answer = json!({"schema":"cpt.meeting-transcribe/1","compartment":"a","event":"demo","start_unix":1,"status":"up-to-date","complete":true});
    assert!(validator.is_valid(&answer));
    for (field, value) in [("ended", json!(false)), ("status", json!("busy")), ("added", json!(-1)), ("segments", json!(-1)), ("files", json!({"ja":null}))] {
        let mut invalid = answer.clone();
        invalid[field] = value;
        assert!(!validator.is_valid(&invalid), "{field}");
    }
    let mut busy = answer;
    busy["status"] = json!("busy");
    busy.as_object_mut().unwrap().remove("complete");
    assert!(validator.is_valid(&busy));
}
