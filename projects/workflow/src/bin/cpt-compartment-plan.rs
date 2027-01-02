#![forbid(unsafe_code)]
//! Operator diagnostics and request routing. CPT decides every mutation.
#[path = "compartment/request.rs"]
mod request;
#[path = "compartment/steward.rs"]
mod steward;
use cpt_client::{files, name, Cpt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal};
use std::time::Duration;

// Include the final newline emitted by --init in the wire limit.
const TEMPLATE_BYTES: u64 = 512 << 10;

#[derive(Clone, serde::Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Boundary {
    owner: String,
    access: String,
    retention: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    schema: String,
    compartments: Vec<Scope>,
    #[serde(default)]
    handoffs: Vec<Route>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    name: String,
    kits: Vec<String>,
    #[serde(default)]
    track: Vec<Work>,
    #[serde(default)]
    boundaries: Vec<Boundary>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Work {
    work: String,
    opened_sha256: String,
}
// Only omission selects the default route. Explicit null is not an object.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    owner: String,
    reader: String,
    agreement: String,
    #[serde(default, deserialize_with = "present")]
    artifact: Option<Artifact>,
    #[serde(default, deserialize_with = "present")]
    target: Option<Target>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    kit: String,
    format: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    work: String,
    opened_sha256: String,
    criterion: usize,
}

fn parse(bytes: &[u8]) -> Result<Template, &'static str> {
    if bytes.len() as u64 > TEMPLATE_BYTES {
        return Err("template exceeds 512 KiB");
    }
    let t: Template = serde_json::from_slice(bytes).map_err(|_| "invalid compartment template")?;
    validate(t)
}

fn validate(t: Template) -> Result<Template, &'static str> {
    if t.schema != "cpt.compartment-template/1" || !(1..=16).contains(&t.compartments.len()) || t.handoffs.len() > 32 {
        return Err("expected cpt.compartment-template/1 with 1-16 compartments and at most 32 handoffs");
    }
    let mut names = BTreeSet::new();
    for c in &t.compartments {
        if !name::ok(&c.name) || c.name == "common" || !names.insert(&c.name) {
            return Err("use distinct work compartments");
        }
        if c.boundaries.len() > 32 || c.boundaries.iter().any(|b| !name::ok(&b.owner) || !name::ok(&b.access) || !name::ok(&b.retention)) {
            return Err("use up to 32 owner, access and retention identifiers per compartment");
        }
        let mut kits = BTreeSet::new();
        if c.kits.len() > 32 || c.kits.iter().any(|k| !name::dotted_ok(k) || !kits.insert(k)) {
            return Err("expected up to 32 distinct kit names per compartment");
        }
        let mut ids = BTreeSet::new();
        if c.track.len() > 64 || c.track.iter().any(|w| !name::id_ok(&w.work) || !ids.insert(&w.work) || !cpt_client::is_sha256(&w.opened_sha256)) {
            return Err("expected up to 64 distinct Work ids and opening hashes per compartment");
        }
    }
    let mut agreements = BTreeMap::new();
    let mut artifacts = BTreeSet::new();
    for r in &t.handoffs {
        if r.artifact.as_ref().is_some_and(|a| !name::id_ok(&a.work) || !cpt_client::is_sha256(&a.opened_sha256) || a.criterion >= 256) {
            return Err("expected an artifact with Work id, opening hash and criterion index");
        }
        if r.target.as_ref().is_some_and(|t| r.artifact.is_none() || !name::dotted_ok(&t.kit) || !name::dotted_ok(&t.format)) {
            return Err("a kit target needs an artifact, kit and exact format");
        }
        if r.owner == r.reader
            || !names.contains(&r.owner)
            || !names.contains(&r.reader)
            || !name::reference_ok(&r.agreement)
            || agreements.insert(&r.agreement, (&r.owner, &r.reader)).is_some_and(|pair| pair != (&r.owner, &r.reader))
            || !artifacts.insert((&r.agreement, r.artifact.as_ref().map(|a| (&a.work, a.criterion))))
        {
            return Err("declare distinct endpoints and use each agreement with one direction and distinct artifacts");
        }
    }
    Ok(t)
}

fn read(cpt: &Cpt, args: &[&str], schema: &str) -> Result<Value, &'static str> {
    let a = cpt.call_within(args, schema, 4 << 20, Duration::from_secs(20)).map_err(|_| "CPT diagnostic failed, check guide and agreement list locally")?;
    if !a.held {
        return Err("CPT declined diagnostic");
    }
    Ok(a.value)
}

fn route(r: &Route, items: &[Value]) -> &'static str {
    let mut matching = items.iter().filter(|v| v["id"] == r.agreement);
    let Some(a) = matching.next() else { return "missing" };
    if matching.next().is_some() {
        return "ambiguous";
    }
    if a["owner"] != r.owner || a["reader"] != r.reader {
        return "wrong_direction";
    }
    if a["in_force"] != true {
        return "inactive";
    }
    if a["folder_exists"] != true {
        return "folder_missing";
    }
    "check_file"
}

fn track(w: &Work, items: &[Value]) -> Value {
    let mut matches = items.iter().filter(|v| v["work"] == w.work);
    if let Some(v) = matches.next() {
        if matches.next().is_none() && v["opened_sha256"] == w.opened_sha256 && v["status"].as_str().is_some_and(name::ok) && v["revision"].is_u64() {
            return json!({"work":w.work,"status":v["status"],"revision":v["revision"]});
        }
    }
    json!({"work":w.work,"status":"unverified"})
}

fn preview(cpt: &Cpt, root: &str, r: &Route, a: &Artifact) -> Result<Value, &'static str> {
    let spec = format!("{}:{}", a.work, a.criterion);
    let mut args = vec!["work", "handoff", spec.as_str(), r.reader.as_str(), r.agreement.as_str()];
    if let Some(t) = &r.target {
        args.extend(["--kit", &t.kit, "--format", &t.format]);
    }
    let v = read(cpt, &args, "cpt.work-handoff/1").map_err(|_| "preview_unavailable")?;
    project_preview(&v, root, r, a, &args)
}

fn project_preview(v: &Value, root: &str, r: &Route, a: &Artifact, args: &[&str]) -> Result<Value, &'static str> {
    if r.target.as_ref().is_some_and(|t| v["target"]["kit"] != t.kit || v["target"]["format"] != t.format) || (r.target.is_none() && v.get("target").is_some())
    {
        return Err("scope_mismatch");
    }
    if v["managed_root"] != root
        || v["owner"] != r.owner
        || v["reader"] != r.reader
        || v["agreement"] != r.agreement
        || v["artifact"]["work"] != a.work
        || v["artifact"]["criterion"] != a.criterion
    {
        return Err("scope_mismatch");
    }
    if v["opened_sha256"] != a.opened_sha256 {
        return Err("opening_mismatch");
    }
    if !v["completed"].is_boolean() || v.get("copy_present").is_some_and(|c| !c.is_boolean()) {
        return Err("invalid_response");
    }
    match v["stage"].as_str() {
        Some("planned") if v["completed"] == false && v.get("follow_up").is_none() => {
            let hash = v["plan_sha256"].as_str().filter(|h| cpt_client::is_sha256(h)).ok_or("invalid_response")?;
            let mut apply = args.to_vec();
            apply.extend(["--apply", hash]);
            let mut row = json!({"next":"review_handoff","preview_args":args,"apply_args":apply});
            if let Some(present) = v["copy_present"].as_bool() {
                row["copy_present"] = json!(present);
            }
            Ok(row)
        }
        Some("linked") => {
            let f = &v["follow_up"];
            if !f["work"].as_str().is_some_and(name::id_ok)
                || !f["opened_sha256"].as_str().is_some_and(cpt_client::is_sha256)
                || !f["revision"].is_u64()
                || (v["completed"] == true && f["status"] != "accepted")
                || v["copy_present"] == false
            {
                return Err("invalid_response");
            }
            let next = match f["status"].as_str() {
                Some("accepted") if v["completed"] == true => "completed",
                Some("accepted") => "check_result",
                Some("rejected") => "rejected",
                Some("open") => "track_follow_up",
                Some("delivered") => "review_follow_up",
                _ => return Err("invalid_response"),
            };
            Ok(json!({"next":next,"follow_up":{"work":f["work"],"opened_sha256":f["opened_sha256"],"revision":f["revision"],"status":f["status"]}}))
        }
        _ => Err("invalid_response"),
    }
}

// Only explicit operator classifications are comparable. Never infer ownership
// or permission from installed kits, names or a sharing agreement.
fn boundary_review(scopes: &[Scope]) -> Vec<Value> {
    let mut notes = Vec::new();
    let mut candidates: BTreeMap<(&str, &str, &str), Vec<&str>> = BTreeMap::new();
    for c in scopes {
        let Some(first) = c.boundaries.first() else { continue };
        let mut differences = BTreeSet::new();
        for b in &c.boundaries {
            if b.owner != first.owner {
                differences.insert("owner");
            }
            if b.access != first.access {
                differences.insert("access");
            }
            if b.retention != first.retention {
                differences.insert("retention");
            }
        }
        if differences.is_empty() {
            candidates.entry((&first.owner, &first.access, &first.retention)).or_default().push(&c.name);
        } else {
            notes.push(json!({"next":"review_split","compartments":[c.name],"differences":differences}));
        }
    }
    for group in candidates.values().filter(|g| g.len() > 1) {
        notes.push(json!({"next":"review_merge","compartments":group}));
    }
    notes
}

fn check_scope(v: &Value, root: &str, c: &str) -> Result<(), &'static str> {
    if v["managed_root"] != root || v["compartment"] != c {
        return Err("diagnostic scope changed");
    }
    Ok(())
}

fn guide_for(cpt: &Cpt, root: &str, c: &str) -> Result<Value, &'static str> {
    let guide = read(cpt, &["guide", "--compartment", c], "cpt.guide/1")?;
    check_scope(&guide, root, c)?;
    let overview = &guide["kit_overview"];
    if guide["kit_overview_unavailable"] != true && (overview["compartment"] != c || overview["schema"] != "cpt.kit-overview/1" || !overview["kits"].is_array())
    {
        return Err("unavailable or mismatched kit overview");
    }
    Ok(guide)
}

fn inventory(cpt: &Cpt, root: &str, c: &str, folder: &str) -> Result<Value, &'static str> {
    let v = read(&cpt.clone().in_dir(folder), &["work", "inventory"], "cpt.work-inventory/1")?;
    check_scope(&v, root, c)?;
    if !v["items"].is_array() {
        return Err("missing Work inventory");
    }
    Ok(v)
}

fn run(t: Template, cpt: &Cpt) -> Result<Value, &'static str> {
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    diagnose(t, cpt, &base)
}

fn diagnose(t: Template, cpt: &Cpt, base: &Value) -> Result<Value, &'static str> {
    let root = base["managed_root"].as_str().ok_or("run in a managed tree")?;
    let existing = base["compartments"].as_array().ok_or("missing compartment list")?;
    let review = boundary_review(&t.compartments);
    let mut scopes = Vec::new();
    let mut folders = BTreeMap::new();
    for c in t.compartments {
        if !existing.iter().any(|v| v == &c.name) {
            scopes.push(json!({"name":c.name,"next":"check_or_create","requested":c.kits}));
            continue;
        }
        let guide = guide_for(cpt, root, &c.name)?;
        let overview = &guide["kit_overview"];
        let unavailable = guide["kit_overview_unavailable"] == true;
        let installed = if unavailable { None } else { Some(overview["kits"].as_array().ok_or("missing kit list")?) };
        let kits: Vec<_> = c
            .kits
            .iter()
            .map(|k| match installed {
                None => json!({"kit":k,"next":"overview_unavailable"}),
                Some(rows) => rows.iter().find(|v| v["kit"] == *k).cloned().unwrap_or_else(|| json!({"kit":k,"next":"check_install"})),
            })
            .collect();
        let mut tracked = Vec::new();
        let folder = guide["folder"].as_str().ok_or("missing compartment folder")?;
        folders.insert(c.name.clone(), folder.to_owned());
        if !c.track.is_empty() {
            let v = inventory(cpt, root, &c.name, folder)?;
            let items = v["items"].as_array().ok_or("missing Work inventory")?;
            tracked.extend(c.track.iter().map(|w| track(w, items)));
        }
        scopes.push(json!({"name":c.name,"next":guide["stage"],"kits":kits,"tracked":tracked}));
    }
    let mut routes = Vec::new();
    if !t.handoffs.is_empty() {
        let agreements = read(cpt, &["agreement", "list"], "cpt.agreements/1")?;
        let items = agreements["items"].as_array().ok_or("missing agreements")?;
        for r in t.handoffs {
            let next = if [&r.owner, &r.reader].iter().any(|n| !existing.iter().any(|v| v == *n)) { "check_compartments" } else { route(&r, items) };
            let mut row = json!({"owner":r.owner,"reader":r.reader,"agreement":r.agreement,"next":next});
            if let Some(t) = &r.target {
                row["target"] = json!({"kit":t.kit,"format":t.format});
            }
            if let Some(a) = &r.artifact {
                row["artifact"] = json!({"work":a.work,"criterion":a.criterion,"opened_sha256":a.opened_sha256});
            }
            if let Some(a) = r.artifact.as_ref().filter(|_| matches!(next, "check_file" | "folder_missing")) {
                let sender = cpt.clone().in_dir(&folders[&r.owner]);
                let fields = preview(&sender, root, &r, a).unwrap_or_else(|reason| json!({"next":"check_source","reason":reason}));
                for (k, v) in fields.as_object().ok_or("invalid preview")? {
                    row[k] = v.clone();
                }
            }
            routes.push(row);
        }
    }
    let mut result = json!({"schema":"cpt.compartment-plan/1","compartments":scopes,"handoffs":routes,"read_only":true});
    if !review.is_empty() {
        result["boundary_review"] = json!(review);
    }
    Ok(result)
}

fn init(cpt: &Cpt) -> Result<String, &'static str> {
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    let root = base["managed_root"].as_str().ok_or("run in a managed tree")?;
    let existing = base["compartments"].as_array().ok_or("missing compartment list")?;
    let mut names: Vec<String> = existing.iter().filter_map(|v| v.as_str()).filter(|n| *n != "common" && name::ok(n)).map(str::to_owned).collect();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err("no work compartments found in managed tree");
    }
    if names.len() > 16 {
        cpt_client::diag::note("compartment_plan", "more than 16 work compartments found; template includes the first 16");
        names.truncate(16);
    }
    let included: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut compartments = Vec::new();
    for c in &names {
        let guide = guide_for(cpt, root, c)?;
        let mut kits = BTreeSet::new();
        if guide["kit_overview_unavailable"] == true {
            cpt_client::diag::note("compartment_plan", format!("kit overview unavailable for compartment {c}; leaving kits empty"));
        } else if let Some(rows) = guide["kit_overview"]["kits"].as_array() {
            for row in rows {
                if row["all_adopted"] == true {
                    if let Some(k) = row["kit"].as_str().filter(|k| name::dotted_ok(k)) {
                        kits.insert(k.to_owned());
                    }
                }
            }
        }
        if kits.len() > 32 {
            cpt_client::diag::note("compartment_plan", format!("compartment {c} has more than 32 kits; template includes 32"));
        }
        let kit_list: Vec<String> = kits.into_iter().take(32).collect();
        let mut track = Vec::new();
        {
            let folder = guide["folder"].as_str().ok_or("missing compartment folder")?;
            let inv = inventory(cpt, root, c, folder)?;
            if let Some(items) = inv["items"].as_array() {
                let mut seen = BTreeSet::new();
                for item in items {
                    let (Some(w), Some(h)) =
                        (item["work"].as_str().filter(|s| name::id_ok(s)), item["opened_sha256"].as_str().filter(|s| cpt_client::is_sha256(s)))
                    else {
                        continue;
                    };
                    if seen.insert(w.to_owned()) {
                        if track.len() >= 64 {
                            cpt_client::diag::note("compartment_plan", format!("compartment {c} has more than 64 Work items; template includes 64"));
                            break;
                        }
                        track.push(json!({"work": w, "opened_sha256": h}));
                    }
                }
            }
        }
        let mut entry = json!({"name": c, "kits": kit_list});
        if !track.is_empty() {
            entry["track"] = json!(track);
        }
        compartments.push(entry);
    }
    let mut handoffs = Vec::new();
    let agreements = read(cpt, &["agreement", "list"], "cpt.agreements/1")?;
    if let Some(items) = agreements["items"].as_array() {
        let mut seen = BTreeSet::new();
        for a in items {
            if a["in_force"] != true {
                continue;
            }
            let (Some(id), Some(owner), Some(reader)) = (a["id"].as_str().filter(|s| name::reference_ok(s)), a["owner"].as_str(), a["reader"].as_str()) else {
                continue;
            };
            if owner == reader || !included.contains(owner) || !included.contains(reader) {
                continue;
            }
            if seen.insert(id.to_owned()) {
                if handoffs.len() >= 32 {
                    cpt_client::diag::note("compartment_plan", "more than 32 active agreements found; template includes 32");
                    break;
                }
                handoffs.push(json!({"owner": owner, "reader": reader, "agreement": id}));
            }
        }
    }
    let template = json!({
        "schema": "cpt.compartment-template/1",
        "compartments": compartments,
        "handoffs": handoffs
    });
    encode_template(&template)
}

fn encode_template(template: &Value) -> Result<String, &'static str> {
    let mut text = serde_json::to_string_pretty(template).map_err(|_| "cannot serialize template")?;
    text.push('\n');
    parse(text.as_bytes())?;
    Ok(text)
}

fn main() {
    const HELP: &str = "cpt-compartment-plan [--init] < template.json   Read-only checks for compartments, kits, agreements and tracked Work (--init prints a starter template).\ncpt-compartment-plan --request [--apply <sha256>] < request.json   Route and plan a request. Only --apply starts work.\ncpt-compartment-plan --steward [--apply <sha256> | --tick] < steward.json   Preview clients. --apply takes one action. --tick opens enrolled monthly Work in the named root, never creates agreements.";
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 1 && matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return;
    }
    if args.len() == 1 && args[0] == "--init" {
        let result = Cpt::installed().map_err(|_| "cpt not found").and_then(|cpt| init(&cpt));
        match result {
            Ok(v) => print!("{v}"),
            Err(e) => {
                cpt_client::diag::warn("compartment_plan", e);
                std::process::exit(1);
            }
        }
        return;
    }
    let apply = match args.as_slice() {
        [] => None,
        [flag, tick] if flag == "--steward" && tick == "--tick" => None,
        [flag] if matches!(flag.as_str(), "--request" | "--steward") => None,
        [flag, action, pin] if matches!(flag.as_str(), "--request" | "--steward") && action == "--apply" && cpt_client::is_sha256(pin) => Some(pin.as_str()),
        _ => {
            println!("{HELP}");
            std::process::exit(2);
        }
    };
    if io::stdin().is_terminal() {
        println!("{HELP}");
        std::process::exit(2);
    }
    let result = files::read_at_most(io::stdin().lock(), TEMPLATE_BYTES).map_err(|_| "expected at most 512 KiB").and_then(|b| {
        let cpt = Cpt::installed().map_err(|_| "cpt not found")?;
        if args.is_empty() {
            run(parse(&b)?, &cpt)
        } else if args[0] == "--steward" {
            steward::execute(&b, &cpt, apply, args.len() == 2)
        } else {
            request::execute(&b, &cpt, apply)
        }
    });
    match result {
        Ok(v) => {
            println!("{v}");
            if v["stage"] == "partial" {
                std::process::exit(1);
            }
        }
        Err(e) => {
            cpt_client::diag::warn("compartment_plan", e);
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omitted_route_fields_are_optional_but_null_is_invalid() {
        let route = json!({"owner":"a","reader":"b","agreement":"ab"});
        assert!(serde_json::from_value::<Route>(route.clone()).is_ok());
        for key in ["target", "artifact"] {
            let mut invalid = route.clone();
            invalid[key] = Value::Null;
            assert!(serde_json::from_value::<Route>(invalid).is_err());
        }
    }

    #[test]
    fn template_roundtrip_and_scope_guards() {
        let works: Vec<_> = (1..=64).map(|i| json!({"work":format!("w{i}"),"opened_sha256":"a".repeat(64)})).collect();
        let compartments: Vec<_> = (0..16).map(|i| json!({"name":format!("c{i}"),"kits":[],"track":works})).collect();
        let text = encode_template(&json!({"schema":"cpt.compartment-template/1","compartments":compartments})).unwrap();
        assert!(text.len() > 65536);
        let readback = files::read_at_most(text.as_bytes(), TEMPLATE_BYTES).unwrap();
        assert_eq!(parse(&readback).unwrap().compartments[15].track.len(), 64);
        assert!(parse(&vec![0; TEMPLATE_BYTES as usize + 1]).is_err());
        let row = json!({"compartment":"a","managed_root":"r"});
        assert!(check_scope(&row, "r", "a").is_ok());
        assert!(check_scope(&row, "r", "b").is_err());
        assert!(check_scope(&row, "other", "a").is_err());
    }
    #[test]
    fn only_compare_explicit_homogeneous_boundaries() {
        let b = json!({"owner":"sales","access":"team","retention":"year"});
        let c = json!({"owner":"sales","access":"team","retention":"month"});
        let input = json!({"schema":"cpt.compartment-template/1","compartments":[
            {"name":"a","kits":[],"boundaries":[b,c]},{"name":"b","kits":[],"boundaries":[b]},
            {"name":"c","kits":[],"boundaries":[b]},{"name":"d","kits":[]}]});
        let t = parse(input.to_string().as_bytes()).unwrap();
        assert_eq!(
            json!(boundary_review(&t.compartments)),
            json!([{"next":"review_split","compartments":["a"],"differences":["retention"]},{"next":"review_merge","compartments":["b","c"]}])
        );
    }
    #[test]
    fn require_declared_distinct_endpoints() {
        let template = include_str!("../../examples/client-office.json");
        assert!(parse(template.as_bytes()).is_ok());
        assert!(parse(include_bytes!("../../examples/client.json")).is_ok());
        for bad in ["common", "../other", "accounting"] {
            assert!(parse(template.replace("customer-a", bad).as_bytes()).is_err());
        }
        assert!(parse(template.replacen("accounting", "other", 1).as_bytes()).is_err());
    }
    #[test]
    fn one_agreement_can_cover_distinct_outputs_in_the_same_direction() {
        let mut t: Value = serde_json::from_str(include_str!("../../examples/client-office.json")).unwrap();
        let mut r = t["handoffs"][0].clone();
        r["artifact"] = json!({"work":"w1","criterion":0,"opened_sha256":"a".repeat(64)});
        t["handoffs"] = json!([r, r]);
        assert!(parse(t.to_string().as_bytes()).is_err());
        t["handoffs"][1]["artifact"]["criterion"] = json!(1);
        assert!(parse(t.to_string().as_bytes()).is_ok());
        t["handoffs"][1]["reader"] = json!("management");
        assert!(parse(t.to_string().as_bytes()).is_err());
    }

    #[test]
    fn invalid_preview_never_suggests_applying_or_claims_completion() {
        let r = Route { owner: "a".into(), reader: "b".into(), agreement: "sale".into(), target: None, artifact: None };
        let a = Artifact { work: "w1".into(), criterion: 0, opened_sha256: "a".repeat(64) };
        let mut v = json!({"managed_root":"root","owner":"a","reader":"b","agreement":"sale","artifact":{"work":"w1","criterion":0},
            "opened_sha256":a.opened_sha256,"stage":"planned","completed":false,"plan_sha256":"a".repeat(64),"copy_present":true});
        let project = |v: &Value| project_preview(v, "root", &r, &a, &["work", "handoff", "w1:0", "b", "sale"]);
        assert_eq!(project(&v).unwrap()["copy_present"], true);
        v["owner"] = json!("unknown");
        assert_eq!(project(&v), Err("scope_mismatch"));
        v["owner"] = json!("a");
        v["completed"] = json!(true);
        assert_eq!(project(&v), Err("invalid_response"));
        v["stage"] = json!("linked");
        v["follow_up"] = json!({"work":"w2","opened_sha256":"b".repeat(64),"revision":0,"status":"delivered"});
        assert_eq!(project(&v), Err("invalid_response"));
        v["follow_up"]["status"] = json!("accepted");
        v["copy_present"] = json!(false);
        assert_eq!(project(&v), Err("invalid_response"));
    }

    #[test]
    fn kit_target_requires_exact_preview_and_is_kept_on_apply() {
        let a = Artifact { work: "w1".into(), criterion: 0, opened_sha256: "c".repeat(64) };
        let r = Route {
            owner: "a".into(),
            reader: "b".into(),
            agreement: "link".into(),
            target: Some(Target { kit: "draft".into(), format: "memo.v1".into() }),
            artifact: None,
        };
        let mut v = json!({"managed_root":"root","owner":"a","reader":"b","agreement":"link","artifact":{"work":"w1","criterion":0},
            "opened_sha256":a.opened_sha256,"stage":"planned","completed":false,"plan_sha256":"a".repeat(64),"copy_present":false});
        let args = ["work", "handoff", "w1:0", "b", "link", "--kit", "draft", "--format", "memo.v1"];
        assert_eq!(project_preview(&v, "root", &r, &a, &args), Err("scope_mismatch"));
        v["target"] = json!({"kit":"draft","format":"memo.v1"});
        let row = project_preview(&v, "root", &r, &a, &args).unwrap();
        assert_eq!(row["apply_args"][8], "memo.v1");
        assert_eq!(row["apply_args"][9], "--apply");
        v["target"]["format"] = json!("memo.v2");
        assert_eq!(project_preview(&v, "root", &r, &a, &args), Err("scope_mismatch"));
    }
    #[test]
    fn contract_is_only_a_prompt_to_check_the_file() {
        let r = Route { owner: "a".into(), reader: "b".into(), agreement: "sale".into(), target: None, artifact: None };
        let mut a = json!({"owner":"b","reader":"a","id":"sale","in_force":true,"folder_exists":true});
        assert_eq!(route(&r, &[]), "missing");
        assert_eq!(route(&r, &[a.clone()]), "wrong_direction");
        a["owner"] = json!("a");
        a["reader"] = json!("b");
        assert_eq!(route(&r, &[a.clone()]), "check_file");
        assert_eq!(route(&r, &[a.clone(), a.clone()]), "ambiguous");
        a["in_force"] = json!(false);
        assert_eq!(route(&r, &[a]), "inactive");
    }
    #[test]
    fn same_local_work_id_cannot_replace_a_tracked_opening() {
        let w = Work { work: "w1".into(), opened_sha256: "1".repeat(64) };
        let mut item = json!({"work":"w1","opened_sha256":"2".repeat(64),"revision":0,"status":"accepted"});
        assert_eq!(track(&w, &[item.clone()])["status"], "unverified");
        item["opened_sha256"] = json!(w.opened_sha256);
        assert_eq!(track(&w, &[item])["status"], "accepted");
    }
}
