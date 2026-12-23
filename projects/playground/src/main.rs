#![forbid(unsafe_code)]

mod meeting_tick;
mod panel;
mod settings_check;

use cpt_client::Cpt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::error::Error;
use std::path::{Component, Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const EXT: &str = "playground";
const MAX_STEPS: usize = 32;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Operation {
    ReadLocal,
    ShowWork,
    Engines,
    CameraDevices,
    CameraStatus,
    CameraEvidence,
}

impl Operation {
    const ALL: [Self; 6] = [Self::ReadLocal, Self::ShowWork, Self::Engines, Self::CameraDevices, Self::CameraStatus, Self::CameraEvidence];

    fn id(self) -> &'static str {
        match self {
            Self::ReadLocal => "read-local",
            Self::ShowWork => "show-work",
            Self::Engines => "engines",
            Self::CameraDevices => "camera-devices",
            Self::CameraStatus => "camera-status",
            Self::CameraEvidence => "camera-evidence",
        }
    }

    fn describe(self) -> Value {
        let (description, argument) = match self {
            Self::ReadLocal => ("Extract text with CPT's local document reader", Some("relative document path")),
            Self::ShowWork => ("Inspect an existing Work in this compartment", Some("Work ID")),
            Self::Engines => ("List CPT perception engines and scope availability", None),
            Self::CameraDevices => ("List cameras visible to the approved media profile", None),
            Self::CameraStatus => ("Inspect camera configuration, lock owner, grants and ad hoc sessions", None),
            Self::CameraEvidence => ("Verify camera artifacts for an event in this compartment", Some("event ID")),
        };
        json!({"operation":self.id(),"description":description,"argument":argument,"effect":"read"})
    }

    fn parse(id: &str) -> Result<Self> {
        Self::ALL.into_iter().find(|op| op.id() == id).ok_or_else(|| format!("unknown Playground operation {id:?}").into())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Step {
    operation: Operation,
    input: Option<String>,
}

fn relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('-')
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

fn work_id(id: &str) -> bool {
    id.strip_prefix('w').is_some_and(|n| !n.is_empty() && n.len() <= 20 && n.bytes().all(|c| c.is_ascii_digit()))
}

impl Step {
    fn parse(args: &[String]) -> Result<Self> {
        let [operation, rest @ ..] = args else {
            return Err("expected an operation".into());
        };
        let input = match rest {
            [] => None,
            [value] => Some(value.clone()),
            _ => return Err("expected at most one operation argument".into()),
        };
        let step = Self { operation: Operation::parse(operation)?, input };
        step.validate()?;
        Ok(step)
    }

    fn validate(&self) -> Result<()> {
        match (self.operation, self.input.as_deref()) {
            (Operation::ReadLocal, Some(path)) if relative(path) => Ok(()),
            (Operation::ShowWork, Some(id)) if work_id(id) => Ok(()),
            (Operation::Engines | Operation::CameraDevices | Operation::CameraStatus, None) => Ok(()),
            (Operation::CameraEvidence, Some(id)) if cpt_client::name::id_ok(id) => Ok(()),
            _ => Err(format!("invalid argument for {}", self.operation.id()).into()),
        }
    }

    fn run(&self, cpt: &Cpt, scope: &Scope) -> Result<Value> {
        self.validate()?;
        let (args, schema) = match (self.operation, self.input.as_deref()) {
            (Operation::ReadLocal, Some(path)) => (vec!["read", "--local", "--json", path], "cpt.act/1"),
            (Operation::ShowWork, Some(id)) => (vec!["work", "show", id], "cpt.work/1"),
            (Operation::Engines, None) => (vec!["engines", "."], "cpt.engines/1"),
            (Operation::CameraDevices, None) => (vec!["capture-camera", "devices"], "cpt.capture-camera/1"),
            (Operation::CameraStatus, None) => (vec!["capture-camera", "status"], "cpt.capture-camera/1"),
            (Operation::CameraEvidence, Some(id)) => (vec!["capture-camera", "evidence", id], "cpt.capture-camera/1"),
            _ => return Err("invalid Playground step".into()),
        };
        let answer = cpt.call_bounded(&args, schema, 16 * 1024 * 1024)?;
        let value = answer.value;
        let matches = match self.operation {
            Operation::ReadLocal => {
                value["verb"] == "read"
                    && value["compartment"] == scope.compartment
                    && value["results"].as_array().is_some_and(|items| items.len() == 1 && items[0]["builtin"] == true && items[0]["text"].is_string())
            }
            Operation::ShowWork => value["compartment"] == scope.compartment && value["id"].as_str() == self.input.as_deref(),
            Operation::Engines | Operation::CameraDevices => value["items"].is_array(),
            Operation::CameraStatus => value["compartment"] == scope.compartment,
            Operation::CameraEvidence => value["compartment"] == scope.compartment && value["event"].as_str() == self.input.as_deref(),
        };
        if !answer.held || !matches {
            return Err("CPT returned a refusal or a result outside the trial scope".into());
        }
        Ok(value)
    }
}

#[derive(Deserialize, Serialize)]
struct Scope {
    compartment: String,
    managed_root: String,
}

impl Scope {
    fn read(cpt: &Cpt) -> Result<Self> {
        let response = cpt.call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)?;
        if !response.held {
            return Err("CPT did not identify the Playground scope".into());
        }
        Ok(serde_json::from_value(response.value)?)
    }

    fn store(&self, cpt: &Cpt) -> cpt_client::Store {
        cpt.store(EXT, &self.compartment).tree_local()
    }
}

fn digest(value: &Value) -> Result<String> {
    Ok(cpt_client::sha256_hex(serde_json::to_vec(value)?))
}

#[derive(Deserialize, Serialize)]
struct Recorded {
    step: Step,
    result_sha256: Option<String>,
}

fn session_key(name: &str) -> Result<String> {
    cpt_client::name::check("a Playground session", name)?;
    Ok(format!("session:{name}"))
}

fn draft(scope: &Scope, name: &str, records: &[Recorded]) -> Result<Value> {
    if records.is_empty() || records.len() > MAX_STEPS {
        return Err("a draft needs 1–32 recorded steps".into());
    }
    for record in records {
        record.step.validate()?;
    }
    Ok(json!({"schema":"cpt.playground-draft/1","scope":scope,"session":name,"steps":records}))
}

fn receipt(scope: &Scope, name: &str, records: &[Recorded]) -> Result<Value> {
    let draft = draft(scope, name, records)?;
    Ok(json!({"schema":"cpt.playground-draft-receipt/1","sha256":digest(&draft)?,"draft":draft}))
}

fn append(store: &cpt_client::Store, key: &str, record: Recorded, prior: cpt_client::Kv) -> Result<usize> {
    let mut records: Vec<Recorded> = prior.value.map(serde_json::from_value).transpose()?.unwrap_or_default();
    if records.len() >= MAX_STEPS {
        return Err("Playground session is full; use a new session name".into());
    }
    records.push(record);
    if store.cas(key, &serde_json::to_value(&records)?, prior.version)?.is_none() {
        return Err("Playground session changed concurrently; inspect it before retrying".into());
    }
    Ok(records.len())
}

fn handoff_evidence(cpt: &Cpt, scope: &Scope, event: &str) -> Result<Value> {
    if !cpt_client::name::id_ok(event) {
        return Err(format!("invalid event id {event:?}").into());
    }
    let answer = cpt.call_bounded(&["capture-camera", "evidence", event], "cpt.capture-camera/1", 4 * 1024 * 1024)?;
    if !answer.held || answer.value["compartment"] != scope.compartment || answer.value["event"] != event {
        return Err("camera evidence is outside the trial compartment".into());
    }
    let filtered: Vec<&Value> =
        answer.value["artifacts"].as_array().into_iter().flatten().filter(|a| matches!(a["kind"].as_str(), Some("camera" | "camera-video"))).collect();
    let total_artifacts = filtered.len();
    let truncated = total_artifacts > 32;
    let artifacts: Vec<Value> = filtered
        .into_iter()
        .take(32)
        .map(|a| {
            json!({
                "file": a["file"],
                "kind": a["kind"],
                "slot": a["slot"],
                "status": a["status"],
                "sha256": a["sha256"],
                "frames": a["frames"],
            })
        })
        .collect();
    Ok(json!({
        "event": event,
        "work_folder": answer.value["work_folder"],
        "total_artifacts": total_artifacts,
        "truncated": truncated,
        "artifacts": artifacts,
    }))
}

fn handoff(cpt: &Cpt, scope: &Scope, draft: &Value, expected: &str, artifact: &str, from_event: Option<&str>) -> Result<Value> {
    if !relative(artifact) || !artifact.starts_with("work/") {
        return Err("a handoff needs a relative output path under work/".into());
    }
    if digest(draft)? != expected {
        return Err("Playground draft changed; review a fresh emit result".into());
    }
    let name = draft["session"].as_str().ok_or("draft is missing its session")?;
    let inferred_event = from_event.map(str::to_owned).or_else(|| {
        draft["steps"].as_array().into_iter().flatten().rev().find_map(|s| {
            if s["step"]["operation"] == "camera-evidence" {
                s["step"]["input"].as_str().map(str::to_owned)
            } else {
                None
            }
        })
    });
    let camera_evidence = match inferred_event.as_deref() {
        Some(ev) => Some(handoff_evidence(cpt, scope, ev)?),
        None => None,
    };
    let mut goal = format!("Reproduce the local trials in Playground session {name} and record the observations.\n\n{}", serde_json::to_string(draft)?);
    if let Some(ev) = &camera_evidence {
        goal.push_str("\n\nCamera evidence:\n");
        goal.push_str(&serde_json::to_string(ev)?);
    }
    if goal.len() > 16 * 1024 {
        return Err("the draft is too large for one Work; split the trial into smaller sessions".into());
    }
    let reference = format!("playground:{expected}");
    let answer = cpt.call_bounded(
        &[
            "work",
            "open",
            "--json",
            "--goal",
            &goal,
            "--ref",
            &reference,
            "--source-sha256",
            expected,
            "--artifact",
            artifact,
            "--ask",
            "Do the findings agree with the recorded trial evidence?",
        ],
        "cpt.work-open/1",
        1024 * 1024,
    )?;
    let item = answer.value;
    if !answer.held
        || item["compartment"] != scope.compartment
        || item["managed_root"] != scope.managed_root
        || item["source"]["reference"] != reference
        || item["source"]["sha256"] != expected
        || !item["work"].as_str().is_some_and(work_id)
    {
        return Err("CPT returned a mismatched Work opening".into());
    }
    let mut out = json!({"schema":"cpt.playground-handoff/1","draft_sha256":expected,"work":item});
    if let Some(ev) = camera_evidence {
        out["camera_evidence"] = ev;
    }
    Ok(out)
}

fn dispatch(cpt: &Cpt, args: &[String]) -> Result<Value> {
    let [verb, rest @ ..] = args else {
        return Err("expected a Playground command".into());
    };
    match (verb.as_str(), rest) {
        ("list", [] | [_]) => {
            let query = rest.first().map_or(String::new(), |word| word.to_lowercase());
            let items: Vec<_> = Operation::ALL.into_iter().map(Operation::describe).filter(|op| op.to_string().to_lowercase().contains(&query)).collect();
            return Ok(json!({"schema":"cpt.playground-operations/1","items":items}));
        }
        ("describe", [operation]) => {
            return Ok(json!({"schema":"cpt.playground-operation/1",
            "item":Operation::parse(operation)?.describe()}))
        }
        ("check", _) => return Ok(json!({"schema":"cpt.playground-check/1","step":Step::parse(rest)?,"executed":false})),
        _ => {}
    }

    let scope = Scope::read(cpt)?;
    let store = scope.store(cpt);
    match (verb.as_str(), rest) {
        ("dry-run", _) => {
            let step = Step::parse(rest)?;
            let result = step.run(cpt, &scope)?;
            Ok(json!({"schema":"cpt.playground-trial/1","step":step,"result":result}))
        }
        ("record" | "stage", [name, action @ ..]) => {
            let key = session_key(name)?;
            let step = Step::parse(action)?;
            let prior = store.get(&key)?;
            if prior.value.as_ref().and_then(Value::as_array).is_some_and(|arr| arr.len() >= MAX_STEPS) {
                return Err("Playground session is full; use a new session name".into());
            }
            let result_sha256 = if verb == "record" { Some(digest(&step.run(cpt, &scope)?)?) } else { None };
            let at = append(&store, &key, Recorded { step, result_sha256: result_sha256.clone() }, prior)?;
            Ok(json!({"schema":"cpt.playground-record/1","session":name,"step":at,"result_sha256":result_sha256}))
        }
        ("sessions", []) => {
            let items: Vec<_> = store
                .list("session:")?
                .into_iter()
                .map(|(key, value, version)| {
                    json!({
                        "session":key.strip_prefix("session:"),"steps":value.as_array().map(Vec::len),"revision":version
                    })
                })
                .collect();
            Ok(json!({"schema":"cpt.playground-sessions/1","items":items}))
        }
        ("emit", [name]) | ("replay", [name, _]) | ("handoff", [name, _, _]) | ("handoff", [name, _, _, _, _]) => {
            let key = session_key(name)?;
            let records: Vec<Recorded> = serde_json::from_value(store.get(&key)?.value.ok_or("no such Playground session in this scope")?)?;
            let report = receipt(&scope, name, &records)?;
            let draft = &report["draft"];
            match (verb.as_str(), rest) {
                ("emit", _) => Ok(report),
                ("replay", [_, expected]) if report["sha256"] == expected.as_str() => {
                    let mut outcomes = Vec::with_capacity(records.len());
                    for record in records {
                        let actual = digest(&record.step.run(cpt, &scope)?)?;
                        outcomes.push(json!({"step":record.step,"result_sha256":actual,
                            "matches_recording":record.result_sha256.as_deref().map(|prior| prior == actual)}));
                    }
                    Ok(json!({"schema":"cpt.playground-replay/1","draft_sha256":expected,"results":outcomes}))
                }
                ("handoff", [_, expected, artifact]) => handoff(cpt, &scope, draft, expected, artifact, None),
                ("handoff", [_, expected, artifact, flag, event]) if flag == "--from-event" => handoff(cpt, &scope, draft, expected, artifact, Some(event)),
                ("handoff", _) => Err("expected handoff <session> <sha256> <work/...> [--from-event <event>]".into()),
                _ => Err("Playground draft changed; review a fresh emit result".into()),
            }
        }
        _ => Err("use list, describe, check, dry-run, record, stage, sessions, emit, replay or handoff".into()),
    }
}

/// Resolve `(compartment_name, folder)` from either legacy single-compartment settings
/// (`folder`) or multi-compartment settings (`[compartments.<name>]`).
fn resolve_compartment_folder_named(client: &Cpt, settings: &Value, ext_name: &str, requested: Option<&str>) -> Result<(Option<String>, String)> {
    let has_folder = settings.get("folder").is_some();
    if let Some(comps_val) = settings.get("compartments") {
        if has_folder {
            return Err(format!("{ext_name}.toml may use either top-level folder or [compartments.<name>], not both").into());
        }
        let comps = comps_val.as_object().ok_or_else(|| format!("{ext_name}.toml [compartments] must be a table"))?;
        let chosen = match requested {
            Some(c) => {
                cpt_client::name::check("a compartment", c)?;
                c.to_owned()
            }
            None if comps.len() == 1 => comps.keys().next().cloned().ok_or("no compartment configured")?,
            None => {
                let cwd = std::env::current_dir()?;
                let scope = client.clone().in_dir(cwd.to_string_lossy().as_ref()).call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)?;
                let name = scope.value["compartment"].as_str().ok_or("pass --compartment <name> or run inside a compartment folder")?;
                name.to_owned()
            }
        };
        let slice = comps.get(&chosen).ok_or_else(|| {
            let mut names: Vec<&str> = comps.keys().map(String::as_str).collect();
            names.sort_unstable();
            format!("{ext_name}.toml has no [compartments.{chosen}] (configured: {})", names.join(", "))
        })?;
        return Ok((Some(chosen), Cpt::path_setting(slice, "folder")?.to_owned()));
    }
    let folder = Cpt::path_setting(settings, "folder")?.to_owned();
    if let Some(c) = requested {
        cpt_client::name::check("a compartment", c)?;
        let scope = client.clone().in_dir(&folder).call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)?;
        if !scope.held || scope.value["compartment"] != c {
            return Err(format!("{ext_name}.toml folder belongs to '{}', not '{c}'", scope.value["compartment"].as_str().unwrap_or("unknown")).into());
        }
    }
    Ok((requested.map(str::to_owned), folder))
}

#[cfg(test)]
fn resolve_compartment_folder(client: &Cpt, settings: &Value, ext_name: &str, requested: Option<&str>) -> Result<String> {
    resolve_compartment_folder_named(client, settings, ext_name, requested).map(|(_, f)| f)
}

fn resolve_media_folder(client: &Cpt, media: &Value, requested: Option<&str>) -> Result<String> {
    resolve_compartment_folder_named(client, media, "media", requested).map(|(_, f)| f)
}

/// Fail closed if both `playground.toml` and `media.toml` define the compartment with different folders.
fn check_media_playground_alignment(client: &Cpt, resolved_compartment: Option<&str>, media_folder: &str) -> Result<()> {
    let Ok(pg) = client.extension_settings(EXT) else {
        return Ok(());
    };
    let pg_folder = if pg.get("compartments").is_some() {
        let comp = match resolved_compartment {
            Some(c) => c.to_owned(),
            None => {
                let scope = Scope::read(&client.clone().in_dir(media_folder))?;
                scope.compartment
            }
        };
        if pg["compartments"].get(&comp).is_some() {
            resolve_compartment_folder_named(client, &pg, EXT, Some(&comp))?.1
        } else {
            return Ok(());
        }
    } else if pg.get("folder").is_some() {
        Cpt::path_setting(&pg, "folder")?.to_owned()
    } else {
        return Ok(());
    };
    let media_canon = std::fs::canonicalize(media_folder).map_err(|e| format!("{media_folder}: {e}"))?;
    let pg_canon = std::fs::canonicalize(&pg_folder).map_err(|e| format!("{pg_folder}: {e}"))?;
    if media_canon != pg_canon {
        return Err(format!("playground.toml folder ({}) does not match media.toml folder ({})", pg_canon.display(), media_canon.display()).into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["check-settings"] {
        return settings_check::run_cli();
    }
    let [flag, exe, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-playground --settings <absolute-cpt> [--compartment <name>] <command> [...] | check-settings".into());
    };
    if flag != "--settings" {
        return Err("expected --settings <absolute-cpt>".into());
    }
    let (compartment, command): (Option<&str>, &[String]) = match rest {
        [opt, name, tail @ ..] if opt == "--compartment" => {
            cpt_client::name::check("a compartment", name)?;
            (Some(name.as_str()), tail)
        }
        _ => (None, rest),
    };
    let client = Cpt::new(exe);
    if matches!(command, [v] if v == "panel") {
        return panel::run_cli(&client);
    }
    if command.first().is_some_and(|verb| verb == "meeting-tick") {
        let live = match &command[1..] {
            [] => false,
            [flag] if flag == "--live" => true,
            _ => return Err("expected meeting-tick [--live]".into()),
        };
        println!("{}", meeting_tick::run(exe, &client, compartment, live)?);
        return Ok(());
    }
    if let [device @ ("capture-audio" | "capture-camera" | "capture-window"), rest @ ..] = command.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        let settings = client.extension_settings("media")?;
        let (resolved_comp, folder) = resolve_compartment_folder_named(&client, &settings, "media", compartment)?;
        check_media_playground_alignment(&client, resolved_comp.as_deref(), &folder)?;
        let mut args = vec![*device];
        let schema = if *device == "capture-camera" {
            "cpt.capture-camera/1"
        } else if *device == "capture-window" {
            "cpt.capture-window/1"
        } else {
            "cpt.capture-audio/1"
        };
        args.extend_from_slice(rest);
        let client = client.in_dir(&folder);
        let answer = if rest.first() == Some(&"select") { client.call_terminal(&args, schema)? } else { client.call_bounded(&args, schema, 1024 * 1024)? };
        if !answer.held {
            return Err("CPT did not complete the media operation".into());
        }
        println!("{}", answer.value);
        return Ok(());
    }
    // The discovery/check path needs no settings, filesystem scope, or child process.
    let result = if command.first().is_some_and(|verb| matches!(verb.as_str(), "list" | "describe" | "check")) {
        dispatch(&client, command)?
    } else {
        let settings = client.extension_settings(EXT)?;
        let (_, folder) = resolve_compartment_folder_named(&client, &settings, EXT, compartment)?;
        dispatch(&client.in_dir(&folder), command)?
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// `path` as an absolute path of this system: on Windows, one without a drive is not.
    pub(crate) fn abs(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{path}")
        } else {
            path.to_owned()
        }
    }

    #[test]
    fn a_playground_session_uses_the_shared_name_rule() {
        assert!(super::session_key("trial-1").is_ok());
        assert!(super::session_key("Trial").is_err());
        assert!(super::session_key(&"a".repeat(64)).is_err());
        assert!(super::session_key("con").is_err());
    }

    #[test]
    fn camera_operations_are_validated_and_described() {
        assert!(super::Step::parse(&["camera-devices".into()]).is_ok());
        assert!(super::Step::parse(&["camera-status".into()]).is_ok());
        assert!(super::Step::parse(&["camera-evidence".into(), "demo-1".into()]).is_ok());
        assert!(super::Step::parse(&["camera-evidence".into(), "../bad".into()]).is_err());
    }

    #[test]
    fn multi_compartment_folder_resolution_rejects_mixed_and_missing() {
        let client = cpt_client::Cpt::new("/nonexistent/cpt");
        let mixed = json!({ "folder": abs("/a"), "compartments": { "a": { "folder": abs("/a") } } });
        assert!(super::resolve_compartment_folder(&client, &mixed, "media", Some("a")).is_err());
        let multi = json!({ "compartments": { "a": { "folder": abs("/tree/a") }, "b": { "folder": abs("/tree/b") } } });
        assert_eq!(super::resolve_compartment_folder(&client, &multi, "media", Some("b")).unwrap(), abs("/tree/b"));
        assert!(super::resolve_compartment_folder(&client, &multi, "media", Some("c")).is_err());
    }
}
