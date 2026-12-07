use super::{Cpt, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;

const MAX_CALENDAR_BYTES: u64 = 256 * 1024;

fn read_worker(
    mut command: tokio::process::Command,
    timeout: Duration,
    limit: u64,
) -> Result<Vec<u8>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        tokio::time::timeout(timeout, async {
            let mut bytes = Vec::new();
            child
                .stdout
                .take()
                .ok_or("missing worker response")?
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .await?;
            if bytes.len() as u64 > limit {
                return Err("worker response exceeded its output limit".into());
            }
            let status = child.wait().await?;
            if !status.success() {
                return Err(format!("worker exited with {status}").into());
            }
            Ok(bytes)
        })
        .await
        .map_err(|_| "worker timed out")?
    })
}

fn read_schedule(tick: &Value, folder: &str, client: &Cpt) -> Result<Schedule> {
    let agenda = match tick.get("calendar_agenda") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err("calendar_agenda is true or false".into()),
    };
    if agenda {
        if tick.get("calendar_snapshot").is_some() || tick.get("calendar_provider").is_some() {
            return Err(
                "configure exactly one of calendar_snapshot, calendar_provider or calendar_agenda"
                    .into(),
            );
        }
        // The compartment's agenda in cpt, read in the recording folder: its own compartment only.
        let answer = client
            .call_bounded(
                &["agenda", "--here", "--all"],
                "cpt.agenda/1",
                4 * 1024 * 1024,
            )
            .map_err(|error| format!("cpt agenda failed: {error}"))?;
        if !answer.held {
            return Err("cpt agenda did not answer".into());
        }
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        return from_agenda(&answer.value, now);
    }
    let bytes =
        match (tick.get("calendar_snapshot"), tick.get("calendar_provider")) {
            (Some(_), None) => {
                let mut bytes = Vec::new();
                std::fs::File::open(Cpt::path_setting(tick, "calendar_snapshot")?)?
                    .take(MAX_CALENDAR_BYTES + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_CALENDAR_BYTES {
                    return Err("calendar snapshot exceeds 256 KiB".into());
                }
                bytes
            }
            (None, Some(provider)) => {
                let executable = Cpt::path_setting(provider, "command")?;
                let args: Vec<String> = provider
                    .get("args")
                    .map(|value| serde_json::from_value(value.clone()))
                    .transpose()?
                    .unwrap_or_default();
                let mut command = tokio::process::Command::new(executable);
                command.args(args).current_dir(folder);
                read_worker(command, Duration::from_secs(30), MAX_CALENDAR_BYTES)
                    .map_err(|error| format!("calendar provider failed: {error}"))?
            }
            _ => return Err(
                "configure exactly one of calendar_snapshot, calendar_provider or calendar_agenda"
                    .into(),
            ),
        };
    Ok(serde_json::from_slice(&bytes)?)
}

/// The meetings on a `cpt.agenda/1` answer: its events with a time, an end and one
/// `meeting:<event-id>` reference. An open or done entry is confirmed, a cancelled one is
/// not. Two entries that are not cancelled for one meeting are refused (which one holds is
/// the person's to say).
fn from_agenda(answer: &Value, now: i64) -> Result<Schedule> {
    let items = answer["items"]
        .as_array()
        .ok_or("cpt.agenda/1 without items")?;
    let mut found: Vec<(Event, bool)> = Vec::new();
    for item in items {
        let meetings: Vec<&str> = item["refs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str()?.strip_prefix("meeting:"))
            .filter(|id| !id.is_empty())
            .collect();
        let [id] = meetings.as_slice() else {
            if meetings.len() > 1 {
                return Err(
                    format!("agenda entry {} names more than one meeting", item["id"]).into(),
                );
            }
            continue;
        };
        if item["kind"] != "event" || item["all_day"] == true {
            continue;
        }
        let (Some(start_unix), Some(end_unix)) =
            (item["start_unix"].as_i64(), item["end_unix"].as_i64())
        else {
            continue;
        };
        let cancelled = item["state"] == "cancelled";
        let event = Event {
            id: (*id).to_owned(),
            start_unix,
            end_unix,
            confirmed: !cancelled,
        };
        match found.iter_mut().find(|(e, _)| e.id == event.id) {
            None => found.push((event, cancelled)),
            // A cancelled entry gives way to the one that replaced it.
            Some(slot) if slot.1 && !cancelled => *slot = (event, false),
            Some(slot) if !slot.1 && !cancelled => {
                return Err(format!("two agenda entries for meeting {}", event.id).into())
            }
            Some(_) => {}
        }
    }
    Ok(Schedule {
        schema: "cpt.meeting-calendar/1".into(),
        generated_at_unix: now,
        events: found.into_iter().map(|(e, _)| e).collect(),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    schema: String,
    generated_at_unix: i64,
    events: Vec<Event>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    id: String,
    start_unix: i64,
    end_unix: i64,
    confirmed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Memo {
    command: String,
    provider: String,
    history_query: String,
}

impl Memo {
    fn submit(&self, exe: &str, client: &Cpt, event: &Event) -> Result<Value> {
        let evidence = client.call_bounded(
            &["meeting-audio", "evidence", &event.id],
            "cpt.meeting-audio/1",
            4 * 1024 * 1024,
        )?;
        if !evidence.held
            || evidence.value["ended"] != true
            || evidence.value["event"] != event.id
            || evidence.value["start_unix"] != event.start_unix
            || evidence.value["end_unix"] != event.end_unix
        {
            return Err("meeting evidence does not match the scheduled occurrence".into());
        }
        let compartment = evidence.value["compartment"]
            .as_str()
            .ok_or("meeting compartment missing")?;
        let store = client.store("playground", compartment).tree_local();
        let key = format!(
            "meeting-memo:{}:{}:{}",
            event.id, event.start_unix, event.end_unix
        );
        if let Some(receipt) = store.get(&key)?.value {
            return Ok(json!({"status":"already-submitted","work":receipt["work"]}));
        }
        let mut command = tokio::process::Command::new(&self.command);
        command
            .args([
                "--settings",
                exe,
                "meeting-memo",
                &event.id,
                &self.provider,
                &self.history_query,
                "--window",
                &event.start_unix.to_string(),
                &event.end_unix.to_string(),
            ])
            .current_dir(Cpt::path_setting(&evidence.value, "folder")?);
        let memo: Value = serde_json::from_slice(&read_worker(
            command,
            Duration::from_secs(900),
            1024 * 1024,
        )?)?;
        let work = memo["work"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or("memo Work missing")?;
        if memo["schema"] != "cpt.meeting-memo/1"
            || memo["event"] != event.id
            || !matches!(memo["status"].as_str(), Some("delivered" | "accepted"))
        {
            return Err("Voice did not confirm Work submission".into());
        }
        let receipt = json!({"status":"submitted","work":work});
        if store.cas(&key, &receipt, 0)?.is_none()
            && store.get(&key)?.value != Some(receipt.clone())
        {
            return Err("scheduled meeting receipt changed concurrently".into());
        }
        Ok(receipt)
    }
}

pub(super) fn run(exe: &str, cpt: &Cpt, live: bool) -> Result<Value> {
    let playground = cpt.extension_settings("playground")?;
    let tick = &playground["meeting_tick"];
    let memo = tick
        .get("memo")
        .map(|value| {
            Cpt::path_setting(value, "command")?;
            Ok::<_, Box<dyn std::error::Error>>(serde_json::from_value::<Memo>(value.clone())?)
        })
        .transpose()?;
    let armed: BTreeSet<String> = serde_json::from_value(tick["events"].clone())?;
    let max_age = tick["max_snapshot_age_seconds"]
        .as_i64()
        .filter(|seconds| (1..=3600).contains(seconds))
        .ok_or("max_snapshot_age_seconds must be between 1 and 3600")?;
    let settings = cpt.extension_settings("meeting-audio")?;
    let folder = Cpt::path_setting(&settings, "folder")?;
    let client = cpt.clone().in_dir(folder);
    let grants = settings["grants"]
        .as_array()
        .ok_or("meeting audio has no grants")?;
    let calendar = read_schedule(tick, folder, &client)?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
    if calendar.schema != "cpt.meeting-calendar/1"
        || !(now - max_age..=now).contains(&calendar.generated_at_unix)
    {
        return Err("calendar snapshot schema or freshness check failed".into());
    }
    let mut seen = BTreeSet::new();
    if calendar.events.iter().any(|event| !seen.insert(&event.id)) {
        return Err("calendar snapshot contains duplicate event IDs".into());
    }
    let mut items = Vec::new();
    let mut ended = Vec::new();
    for event in calendar.events {
        if !armed.contains(&event.id) {
            continue;
        }
        let matches_grant = grants
            .iter()
            .filter(|grant| grant["event"] == event.id)
            .collect::<Vec<_>>();
        let matches_occurrence = matches!(matches_grant.as_slice(), [grant]
            if grant["start_unix"] == event.start_unix && grant["end_unix"] == event.end_unix);
        let status = if !event.confirmed {
            "not-confirmed"
        } else if event.start_unix < event.end_unix
            && now >= event.end_unix
            && matches_occurrence
            && memo.is_some()
        {
            let index = items.len();
            items.push(json!({"event":event.id,"status":"memo-eligible"}));
            ended.push((index, event));
            continue;
        } else if !(event.start_unix..event.end_unix).contains(&now) {
            "outside-calendar-window"
        } else if matches_occurrence {
            "eligible"
        } else {
            "grant-does-not-match"
        };
        items.push(if live && status == "eligible" {
            let start = event.start_unix.to_string();
            let end = event.end_unix.to_string();
            let window = if matches_grant[0]["window"].is_object() {
                let request = ["meeting-window", "capture", &event.id, "--window", &start, &end];
                match client.call_bounded(&request, "cpt.meeting-window/1", 1024 * 1024) {
                    Ok(answer) if answer.held => answer.value,
                    Ok(_) => json!({"status":"not-authorized"}),
                    Err(error) => json!({"status":"unavailable","error":error.to_string()}),
                }
            } else {
                Value::Null
            };
            let mut request = vec!["meeting-audio", "capture", &event.id, "--window", &start, &end];
            let window_slot;
            if !window.is_null() {
                if !matches!(window["status"].as_str(), Some("recorded" | "already-present"))
                    || window["slot"].as_i64().is_none()
                {
                    items.push(json!({"event":event.id,"status":"window-not-confirmed","window":window}));
                    continue;
                }
                window_slot = window["slot"].to_string();
                request.extend(["--after-window", &window_slot]);
            }
            match client.call_bounded(
                &request,
                "cpt.meeting-audio/1",
                1024 * 1024,
            ) {
                Ok(answer) if answer.held => json!({"event":event.id,"status":answer.value["status"],"capture":answer.value,"window":window}),
                Ok(_) => json!({"event":event.id,"status":"not-authorized","window":window}),
                Err(error) => json!({"event":event.id,"status":"capture-failed","error":error.to_string(),"window":window}),
            }
        } else {
            json!({"event":event.id,"status":status})
        });
    }
    if let Some(memo) = memo.filter(|_| live) {
        for (index, event) in ended {
            let outcome = match memo.submit(exe, &client, &event) {
                Ok(receipt) => receipt,
                Err(error) => json!({"status":"memo-failed","error":error.to_string()}),
            };
            items[index] = json!({"event":event.id,"status":outcome["status"],"memo":outcome});
        }
    }
    Ok(json!({"schema":"cpt.meeting-tick/1","live":live,"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, refs: &[&str], state: &str, start: i64) -> Value {
        json!({"id": id, "kind": "event", "all_day": false, "refs": refs, "state": state,
            "start_unix": start, "end_unix": start + 3600})
    }

    #[test]
    fn meetings_come_from_the_agenda() {
        let answer = json!({"schema": "cpt.agenda/1", "items": [
            item("a-1", &["meeting:weekly", "work:w1"], "open", 100),
            item("a-2", &["meeting:review"], "cancelled", 200),
            item("a-3", &["work:w2"], "open", 300),
            {"id": "a-4", "kind": "due", "all_day": true, "refs": ["meeting:due"], "state": "open", "start_unix": 400, "end_unix": null},
            item("a-5", &["meeting:moved"], "cancelled", 500),
            item("a-6", &["meeting:moved"], "open", 600),
        ]});
        let s = from_agenda(&answer, 42).unwrap();
        assert_eq!(
            (s.schema.as_str(), s.generated_at_unix),
            ("cpt.meeting-calendar/1", 42)
        );
        let got: Vec<(&str, i64, bool)> = s
            .events
            .iter()
            .map(|e| (e.id.as_str(), e.start_unix, e.confirmed))
            .collect();
        assert_eq!(
            got,
            [
                ("weekly", 100, true),
                ("review", 200, false),
                ("moved", 600, true)
            ]
        );
        let twice = json!({"items": [item("a-1", &["meeting:x"], "open", 1), item("a-2", &["meeting:x"], "done", 2)]});
        assert!(from_agenda(&twice, 0).is_err());
        let both = json!({"items": [item("a-1", &["meeting:x", "meeting:y"], "open", 1)]});
        assert!(from_agenda(&both, 0).is_err());
    }
}
