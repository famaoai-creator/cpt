#![forbid(unsafe_code)]

mod meeting_tick;

use cpt_client::Cpt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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
}

impl Operation {
    const ALL: [Self; 3] = [Self::ReadLocal, Self::ShowWork, Self::Engines];

    fn id(self) -> &'static str {
        match self {
            Self::ReadLocal => "read-local",
            Self::ShowWork => "show-work",
            Self::Engines => "engines",
        }
    }

    fn describe(self) -> Value {
        let (description, argument) = match self {
            Self::ReadLocal => (
                "Extract text with CPT's local document reader",
                Some("relative document path"),
            ),
            Self::ShowWork => (
                "Inspect an existing Work in this compartment",
                Some("Work ID"),
            ),
            Self::Engines => ("List CPT perception engines and scope availability", None),
        };
        json!({"operation":self.id(),"description":description,"argument":argument,"effect":"read"})
    }

    fn parse(id: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|op| op.id() == id)
            .ok_or_else(|| format!("unknown Playground operation {id:?}").into())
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
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn work_id(id: &str) -> bool {
    id.strip_prefix('w')
        .is_some_and(|n| !n.is_empty() && n.len() <= 20 && n.bytes().all(|c| c.is_ascii_digit()))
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
        let step = Self {
            operation: Operation::parse(operation)?,
            input,
        };
        step.validate()?;
        Ok(step)
    }

    fn validate(&self) -> Result<()> {
        match (self.operation, self.input.as_deref()) {
            (Operation::ReadLocal, Some(path)) if relative(path) => Ok(()),
            (Operation::ShowWork, Some(id)) if work_id(id) => Ok(()),
            (Operation::Engines, None) => Ok(()),
            _ => Err(format!("invalid argument for {}", self.operation.id()).into()),
        }
    }

    fn run(&self, cpt: &Cpt, scope: &Scope) -> Result<Value> {
        self.validate()?;
        let (args, schema) = match (self.operation, self.input.as_deref()) {
            (Operation::ReadLocal, Some(path)) => {
                (vec!["read", "--local", "--json", path], "cpt.act/1")
            }
            (Operation::ShowWork, Some(id)) => (vec!["work", "show", id], "cpt.work/1"),
            (Operation::Engines, None) => (vec!["engines", "."], "cpt.engines/1"),
            _ => return Err("invalid Playground step".into()),
        };
        let answer = cpt.call_bounded(&args, schema, 16 * 1024 * 1024)?;
        let value = answer.value;
        let matches = match self.operation {
            Operation::ReadLocal => {
                value["verb"] == "read"
                    && value["compartment"] == scope.compartment
                    && value["results"].as_array().is_some_and(|items| {
                        items.len() == 1
                            && items[0]["builtin"] == true
                            && items[0]["text"].is_string()
                    })
            }
            Operation::ShowWork => {
                value["compartment"] == scope.compartment
                    && value["id"].as_str() == self.input.as_deref()
            }
            Operation::Engines => value["items"].is_array(),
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
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

#[derive(Deserialize, Serialize)]
struct Recorded {
    step: Step,
    result_sha256: Option<String>,
}

fn session_key(name: &str) -> Result<String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    {
        return Err(
            "use a session name of 1–64 ASCII letters, digits, underscores or hyphens".into(),
        );
    }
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

fn append(
    store: &cpt_client::Store,
    key: &str,
    record: Recorded,
    prior: cpt_client::Kv,
) -> Result<usize> {
    let mut records: Vec<Recorded> = prior
        .value
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    if records.len() >= MAX_STEPS {
        return Err("Playground session is full; use a new session name".into());
    }
    records.push(record);
    if store
        .cas(key, &serde_json::to_value(&records)?, prior.version)?
        .is_none()
    {
        return Err("Playground session changed concurrently; inspect it before retrying".into());
    }
    Ok(records.len())
}

fn handoff(
    cpt: &Cpt,
    scope: &Scope,
    draft: &Value,
    expected: &str,
    artifact: &str,
) -> Result<Value> {
    if !relative(artifact) || !artifact.starts_with("work/") {
        return Err("a handoff needs a relative output path under work/".into());
    }
    if digest(draft)? != expected {
        return Err("Playground draft changed; review a fresh emit result".into());
    }
    let name = draft["session"]
        .as_str()
        .ok_or("draft is missing its session")?;
    let goal = format!("Reproduce the local trials in Playground session {name} and record the observations.\n\n{}",
        serde_json::to_string(draft)?);
    if goal.len() > 16 * 1024 {
        return Err(
            "the draft is too large for one Work; split the trial into smaller sessions".into(),
        );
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
    Ok(json!({"schema":"cpt.playground-handoff/1","draft_sha256":expected,"work":item}))
}

fn dispatch(cpt: &Cpt, args: &[String]) -> Result<Value> {
    let [verb, rest @ ..] = args else {
        return Err("expected a Playground command".into());
    };
    match (verb.as_str(), rest) {
        ("list", [] | [_]) => {
            let query = rest
                .first()
                .map_or(String::new(), |word| word.to_lowercase());
            let items: Vec<_> = Operation::ALL
                .into_iter()
                .map(Operation::describe)
                .filter(|op| op.to_string().to_lowercase().contains(&query))
                .collect();
            return Ok(json!({"schema":"cpt.playground-operations/1","items":items}));
        }
        ("describe", [operation]) => {
            return Ok(json!({"schema":"cpt.playground-operation/1",
            "item":Operation::parse(operation)?.describe()}))
        }
        ("check", _) => {
            return Ok(
                json!({"schema":"cpt.playground-check/1","step":Step::parse(rest)?,"executed":false}),
            )
        }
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
            if prior
                .value
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.len() >= MAX_STEPS)
            {
                return Err("Playground session is full; use a new session name".into());
            }
            let result_sha256 = if verb == "record" {
                Some(digest(&step.run(cpt, &scope)?)?)
            } else {
                None
            };
            let at = append(
                &store,
                &key,
                Recorded {
                    step,
                    result_sha256: result_sha256.clone(),
                },
                prior,
            )?;
            Ok(
                json!({"schema":"cpt.playground-record/1","session":name,"step":at,"result_sha256":result_sha256}),
            )
        }
        ("sessions", []) => {
            let items: Vec<_> = store.list("session:")?.into_iter().map(|(key, value, version)| json!({
                "session":key.strip_prefix("session:"),"steps":value.as_array().map(Vec::len),"revision":version
            })).collect();
            Ok(json!({"schema":"cpt.playground-sessions/1","items":items}))
        }
        ("emit", [name]) | ("replay", [name, _]) | ("handoff", [name, _, _]) => {
            let key = session_key(name)?;
            let records: Vec<Recorded> = serde_json::from_value(
                store
                    .get(&key)?
                    .value
                    .ok_or("no such Playground session in this scope")?,
            )?;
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
                    Ok(
                        json!({"schema":"cpt.playground-replay/1","draft_sha256":expected,"results":outcomes}),
                    )
                }
                ("handoff", [_, expected, artifact]) => {
                    handoff(cpt, &scope, draft, expected, artifact)
                }
                _ => Err("Playground draft changed; review a fresh emit result".into()),
            }
        }
        _ => Err(
            "use list, describe, check, dry-run, record, stage, sessions, emit, replay or handoff"
                .into(),
        ),
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, exe, command @ ..] = args.as_slice() else {
        return Err("usage: cpt-playground --settings <absolute-cpt> <command> [...]".into());
    };
    if flag != "--settings" {
        return Err("expected --settings <absolute-cpt>".into());
    }
    let client = Cpt::new(exe);
    if command.first().is_some_and(|verb| verb == "meeting-tick") {
        let live = match &command[1..] {
            [] => false,
            [flag] if flag == "--live" => true,
            _ => return Err("expected meeting-tick [--live]".into()),
        };
        println!("{}", meeting_tick::run(exe, &client, live)?);
        return Ok(());
    }
    if let [device @ ("meeting-audio" | "meeting-camera" | "meeting-window"), rest @ ..] = command
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        let settings = client.extension_settings("meeting-audio")?;
        let folder = Cpt::path_setting(&settings, "folder")?;
        let mut args = vec![*device];
        let schema = if *device == "meeting-camera" {
            "cpt.meeting-camera/1"
        } else if *device == "meeting-window" {
            "cpt.meeting-window/1"
        } else {
            "cpt.meeting-audio/1"
        };
        args.extend_from_slice(rest);
        let client = client.in_dir(folder);
        let answer = if rest.first() == Some(&"select") {
            client.call_terminal(&args, schema)?
        } else {
            client.call_bounded(&args, schema, 1024 * 1024)?
        };
        if !answer.held {
            return Err("CPT did not complete the audio operation".into());
        }
        println!("{}", answer.value);
        return Ok(());
    }
    // The discovery/check path needs no settings, filesystem scope, or child process.
    let result = if command
        .first()
        .is_some_and(|verb| matches!(verb.as_str(), "list" | "describe" | "check"))
    {
        dispatch(&client, command)?
    } else {
        let settings = client.extension_settings(EXT)?;
        let folder = Cpt::path_setting(&settings, "folder")?;
        dispatch(&client.in_dir(folder), command)?
    };
    println!("{result}");
    Ok(())
}
