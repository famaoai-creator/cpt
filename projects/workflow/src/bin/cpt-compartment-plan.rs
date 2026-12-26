#![forbid(unsafe_code)]
//! Operator-side planning only. Never copy documents or infer a permission from a contract.
use cpt_client::{files, name, Cpt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal};
use std::time::Duration;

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
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Work {
    work: String,
    opened_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    owner: String,
    reader: String,
    agreement: String,
    #[serde(default)]
    artifact: Option<Artifact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    work: String,
    opened_sha256: String,
    criterion: usize,
}

fn parse(bytes: &[u8]) -> Result<Template, &'static str> {
    let t: Template = serde_json::from_slice(bytes).map_err(|_| "invalid compartment template")?;
    if t.schema != "cpt.compartment-template/1" || !(1..=16).contains(&t.compartments.len()) || t.handoffs.len() > 32 {
        return Err("expected cpt.compartment-template/1 with 1-16 compartments and at most 32 handoffs");
    }
    let mut names = BTreeSet::new();
    for c in &t.compartments {
        if !name::ok(&c.name) || c.name == "common" || !names.insert(&c.name) {
            return Err("use distinct work compartments");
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
    let args = ["work", "handoff", &spec, &r.reader, &r.agreement];
    let v = read(cpt, &args, "cpt.work-handoff/1").map_err(|_| "preview_unavailable")?;
    project_preview(&v, root, r, a, &args)
}

fn project_preview(v: &Value, root: &str, r: &Route, a: &Artifact, args: &[&str]) -> Result<Value, &'static str> {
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

fn run(t: Template, cpt: &Cpt) -> Result<Value, &'static str> {
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    let root = base["managed_root"].as_str().ok_or("run in a managed tree")?;
    let existing = base["compartments"].as_array().ok_or("missing compartment list")?;
    let mut scopes = Vec::new();
    let mut folders = BTreeMap::new();
    for c in t.compartments {
        if !existing.iter().any(|v| v == &c.name) {
            scopes.push(json!({"name":c.name,"next":"check_or_create","requested":c.kits}));
            continue;
        }
        let guide = read(cpt, &["guide", "--compartment", &c.name], "cpt.guide/1")?;
        let overview = &guide["kit_overview"];
        let unavailable = guide["kit_overview_unavailable"] == true;
        if guide["managed_root"] != root
            || guide["compartment"] != c.name
            || (!unavailable && (overview["compartment"] != c.name || overview["schema"] != "cpt.kit-overview/1"))
        {
            return Err("unavailable or mismatched kit overview");
        }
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
            let v = read(&cpt.clone().in_dir(folder), &["work", "inventory"], "cpt.work-inventory/1")?;
            if v["managed_root"] != root || v["compartment"] != c.name {
                return Err("Work inventory scope changed");
            }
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
    Ok(json!({"schema":"cpt.compartment-plan/1","compartments":scopes,"handoffs":routes,"read_only":true}))
}

fn init(cpt: &Cpt) -> Result<Value, &'static str> {
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    let _root = base["managed_root"].as_str().ok_or("run in a managed tree")?;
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
        let guide = read(cpt, &["guide", "--compartment", c], "cpt.guide/1")?;
        let mut kits = BTreeSet::new();
        if guide["kit_overview_unavailable"] == true {
            cpt_client::diag::note("compartment_plan", format!("kit overview unavailable for compartment {c}; leaving kits empty"));
        } else if let Some(rows) = guide["kit_overview"]["kits"].as_array() {
            for row in rows {
                let configured = row["all_adopted"] == true || matches!(row["next"].as_str(), Some("configured" | "define" | "conflict" | "extensions"));
                if configured {
                    if let Some(k) = row["kit"].as_str().filter(|k| name::dotted_ok(k)) {
                        kits.insert(k.to_owned());
                    }
                }
            }
        }
        let kit_list: Vec<String> = kits.into_iter().take(32).collect();
        let mut track = Vec::new();
        if let Some(folder) = guide["folder"].as_str() {
            let inv = read(&cpt.clone().in_dir(folder), &["work", "inventory"], "cpt.work-inventory/1")?;
            if let Some(items) = inv["items"].as_array() {
                let mut seen = BTreeSet::new();
                for item in items {
                    let (Some(w), Some(h)) =
                        (item["work"].as_str().filter(|s| name::id_ok(s)), item["opened_sha256"].as_str().filter(|s| cpt_client::is_sha256(s)))
                    else {
                        continue;
                    };
                    if seen.insert(w.to_owned()) {
                        track.push(json!({"work": w, "opened_sha256": h}));
                        if track.len() >= 64 {
                            cpt_client::diag::note("compartment_plan", format!("compartment {c} has more than 64 Work items; template includes 64"));
                            break;
                        }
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
                handoffs.push(json!({"owner": owner, "reader": reader, "agreement": id}));
                if handoffs.len() >= 32 {
                    cpt_client::diag::note("compartment_plan", "more than 32 active agreements found; template includes 32");
                    break;
                }
            }
        }
    }
    let template = json!({
        "schema": "cpt.compartment-template/1",
        "compartments": compartments,
        "handoffs": handoffs
    });
    let bytes = serde_json::to_vec_pretty(&template).map_err(|_| "cannot serialize template")?;
    parse(&bytes)?;
    Ok(template)
}

fn main() {
    const HELP: &str = "cpt-compartment-plan [--init] < template.json   Read-only checks for compartments, kits, agreements and tracked Work (--init prints a starter template).";
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 1 && matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return;
    }
    if args.len() == 1 && args[0] == "--init" {
        let result = Cpt::installed().map_err(|_| "cpt not found").and_then(|cpt| init(&cpt));
        match result {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string())),
            Err(e) => {
                cpt_client::diag::warn("compartment_plan", e);
                std::process::exit(1);
            }
        }
        return;
    }
    if !args.is_empty() || io::stdin().is_terminal() {
        println!("{HELP}");
        std::process::exit(2);
    }
    let result = files::read_at_most(io::stdin().lock(), 65536)
        .map_err(|_| "expected at most 64 KiB")
        .and_then(|b| parse(&b))
        .and_then(|t| run(t, &Cpt::installed().map_err(|_| "cpt not found")?));
    match result {
        Ok(v) => println!("{v}"),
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
        let r = Route { owner: "a".into(), reader: "b".into(), agreement: "sale".into(), artifact: None };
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
    fn contract_is_only_a_prompt_to_check_the_file() {
        let r = Route { owner: "a".into(), reader: "b".into(), agreement: "sale".into(), artifact: None };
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
