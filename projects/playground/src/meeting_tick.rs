use super::{Cpt, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;

const MAX_CALENDAR_BYTES: u64 = 256 * 1024;
/// The widest start window and overrun a `record` rule may have (cpt's policy maximums):
/// around a calendar meeting, the tick asks cpt to record and cpt decides who may.
const RULE_LEAD_SECONDS: i64 = 10 * 60;
const RULE_OVERRUN_SECONDS: i64 = 30 * 60;

fn read_worker(mut command: tokio::process::Command, timeout: Duration, limit: u64) -> Result<Vec<u8>> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true).spawn()?;
        tokio::time::timeout(timeout, async {
            let mut bytes = Vec::new();
            child.stdout.take().ok_or("missing worker response")?.take(limit + 1).read_to_end(&mut bytes).await?;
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
            return Err("configure exactly one of calendar_snapshot, calendar_provider or calendar_agenda".into());
        }
        // The compartment's agenda in cpt, read in the recording folder: its own compartment only.
        let answer =
            client.call_bounded(&["agenda", "--here", "--all"], "cpt.agenda/1", 4 * 1024 * 1024).map_err(|error| format!("cpt agenda failed: {error}"))?;
        if !answer.held {
            return Err("cpt agenda did not answer".into());
        }
        let now = cpt_client::now_unix();
        let sources: BTreeSet<String> = match tick.get("calendar_sources") {
            None => BTreeSet::new(),
            Some(value) => serde_json::from_value(value.clone()).map_err(|_| "calendar_sources is a list of calendar intake names")?,
        };
        return from_agenda(&answer.value, now, &sources);
    }
    if tick.get("calendar_sources").is_some() {
        return Err("calendar_sources needs calendar_agenda = true".into());
    }
    let bytes = match (tick.get("calendar_snapshot"), tick.get("calendar_provider")) {
        (Some(_), None) => {
            let file = std::fs::File::open(Path::new(Cpt::path_setting(tick, "calendar_snapshot")?))?;
            cpt_client::files::read_at_most(file, MAX_CALENDAR_BYTES).map_err(|e| {
                if cpt_client::files::too_large(&e).is_some() {
                    "calendar snapshot exceeds 256 KiB".into()
                } else {
                    e.to_string()
                }
            })?
        }
        (None, Some(provider)) => {
            let executable = Cpt::path_setting(provider, "command")?;
            let args: Vec<String> = provider.get("args").map(|value| serde_json::from_value(value.clone())).transpose()?.unwrap_or_default();
            let mut command = tokio::process::Command::new(executable);
            command.args(args).current_dir(folder);
            read_worker(command, Duration::from_secs(30), MAX_CALENDAR_BYTES).map_err(|error| format!("calendar provider failed: {error}"))?
        }
        _ => return Err("configure exactly one of calendar_snapshot, calendar_provider or calendar_agenda".into()),
    };
    Ok(serde_json::from_slice(&bytes)?)
}

/// The meetings on a `cpt.agenda/1` answer: its events with a time, an end and one
/// `capture:<event-id>` reference, and (marked `calendared`) the events a calendar of
/// `sources` put there (`intake:<source>/<event-id>`), which a `record` rule may record. An
/// open or done entry is confirmed, a cancelled one is not. Two entries that are not
/// cancelled for one meeting are refused (which one holds is the person's to say).
fn from_agenda(answer: &Value, now: i64, sources: &BTreeSet<String>) -> Result<Schedule> {
    let items = answer["items"].as_array().ok_or("cpt.agenda/1 without items")?;
    let mut found: Vec<(Event, bool)> = Vec::new();
    for item in items {
        let refs = || item["refs"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let mut meetings: Vec<(&str, bool)> = refs().filter_map(|r| r.strip_prefix("capture:")).filter(|id| !id.is_empty()).map(|id| (id, false)).collect();
        // A `capture:` reference (the person's grant) comes first.
        if meetings.is_empty() {
            meetings.extend(
                refs()
                    .filter_map(|r| r.strip_prefix("intake:")?.split_once('/'))
                    .filter(|(source, id)| sources.contains(*source) && !id.is_empty() && !id.contains('/'))
                    .map(|(_, id)| (id, true)),
            );
        }
        let [(id, calendared)] = meetings.as_slice() else {
            if meetings.len() > 1 {
                return Err(format!("agenda entry {} names more than one meeting", item["id"]).into());
            }
            continue;
        };
        if item["kind"] != "event" || item["all_day"] == true {
            continue;
        }
        let (Some(start_unix), Some(end_unix)) = (item["start_unix"].as_i64(), item["end_unix"].as_i64()) else {
            continue;
        };
        let cancelled = item["state"] == "cancelled";
        let event = Event { id: (*id).to_owned(), start_unix, end_unix, confirmed: !cancelled, calendared: *calendared };
        match found.iter_mut().find(|(e, _)| e.id == event.id) {
            None => found.push((event, cancelled)),
            // A cancelled entry gives way to the one that replaced it.
            Some(slot) if slot.1 && !cancelled => *slot = (event, false),
            Some(slot) if !slot.1 && !cancelled => return Err(format!("two agenda entries for meeting {}", event.id).into()),
            Some(_) => {}
        }
    }
    Ok(Schedule { schema: "cpt.meeting-calendar/1".into(), generated_at_unix: now, events: found.into_iter().map(|(e, _)| e).collect() })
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
    /// From the compartment's calendar (not a snapshot's field): no grant per event; cpt
    /// decides whether a `record` rule (or the person) starts it.
    #[serde(skip)]
    calendared: bool,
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
        let evidence = client.call_bounded(&["capture-audio", "evidence", &event.id], "cpt.capture-audio/1", 4 * 1024 * 1024)?;
        let span = (evidence.value["start_unix"].as_i64().unwrap_or(i64::MIN), evidence.value["end_unix"].as_i64().unwrap_or(i64::MIN));
        if !evidence.held || evidence.value["ended"] != true || evidence.value["event"] != event.id || !covers(event, span) {
            return Err("meeting evidence does not match the scheduled occurrence".into());
        }
        let compartment = evidence.value["compartment"].as_str().ok_or("meeting compartment missing")?;
        let store = client.store("playground", compartment).tree_local();
        let key = format!("meeting-memo:{}:{}:{}", event.id, event.start_unix, event.end_unix);
        if let Some(receipt) = store.get(&key)?.value {
            return Ok(json!({"status":"already-submitted","work":receipt["work"]}));
        }
        let mut command = tokio::process::Command::new(&self.command);
        command
            .args(["--settings", exe, "meeting-memo", &event.id, &self.provider, &self.history_query, "--window", &span.0.to_string(), &span.1.to_string()])
            .current_dir(Cpt::path_setting(&evidence.value, "folder")?);
        let memo: Value = serde_json::from_slice(&read_worker(command, Duration::from_secs(900), 1024 * 1024)?)?;
        let work = memo["work"].as_str().filter(|value| !value.is_empty()).ok_or("memo Work missing")?;
        if memo["schema"] != "cpt.meeting-memo/1" || memo["event"] != event.id || !matches!(memo["status"].as_str(), Some("delivered" | "accepted")) {
            return Err("Voice did not confirm Work submission".into());
        }
        let receipt = json!({"status":"submitted","work":work});
        if store.cas(&key, &receipt, 0)?.is_none() && store.get(&key)?.value != Some(receipt.clone()) {
            return Err("scheduled meeting receipt changed concurrently".into());
        }
        Ok(receipt)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcribe {
    command: String,
    provider: String,
    /// A `.txt` in the Voice folder: the meeting's hint for whisper (Voice `--prompt-file`).
    #[serde(default)]
    prompt_file: Option<String>,
}

impl Transcribe {
    /// Have Voice transcribe the segments of `event` that closed since the last tick (it keeps
    /// what it did, so each is transcribed once). Asked only for evidence cpt authorizes, of
    /// this occurrence; once the meeting is over and all of it is transcribed, the receipt in
    /// the compartment's Store says so and Voice is not asked again.
    fn run(&self, exe: &str, client: &Cpt, event: &Event) -> Value {
        self.progress(exe, client, event).unwrap_or_else(|error| json!({"status":"not-transcribed","error":error.to_string()}))
    }

    /// Have Voice remove the transcripts older than `days` from its folder.
    fn expire(&self, exe: &str, days: u64) -> Result<Value> {
        let days = days.to_string();
        let mut command = tokio::process::Command::new(&self.command);
        command.args(["--settings", exe, "transcripts-expire", &days]);
        Ok(serde_json::from_slice(&read_worker(command, Duration::from_secs(60), 1024 * 1024)?)?)
    }

    fn progress(&self, exe: &str, client: &Cpt, event: &Event) -> Result<Value> {
        let evidence = client.call_bounded(&["capture-audio", "evidence", &event.id], "cpt.capture-audio/1", 4 * 1024 * 1024)?;
        let span = (evidence.value["start_unix"].as_i64().unwrap_or(i64::MIN), evidence.value["end_unix"].as_i64().unwrap_or(i64::MIN));
        if !evidence.held || evidence.value["event"] != event.id || !covers(event, span) {
            return Err("meeting evidence does not match the scheduled occurrence".into());
        }
        let compartment = evidence.value["compartment"].as_str().ok_or("meeting compartment missing")?;
        let store = client.store("playground", compartment).tree_local();
        let key = format!("meeting-transcript:{}:{}:{}", event.id, span.0, span.1);
        if let Some(receipt) = store.get(&key)?.value {
            // The receipt outlives the files: Voice removes them after keep_days.
            let folder = Cpt::path_setting(&evidence.value, "folder")?;
            return Ok(if transcript_kept(std::path::Path::new(folder), &receipt["files"]) {
                json!({"status":"already-transcribed","files":receipt["files"]})
            } else {
                json!({"status":"transcript-expired","note":"it was transcribed, and its files have since been removed from Voice's folder (keep_days)"})
            });
        }
        let (start, end) = (span.0.to_string(), span.1.to_string());
        let mut args = vec!["--settings", exe, "transcribe-progress", &event.id, &self.provider];
        if let Some(file) = &self.prompt_file {
            args.extend(["--prompt-file", file]);
        }
        args.extend(["--window", &start, &end]);
        let mut command = tokio::process::Command::new(&self.command);
        command.args(args).current_dir(Cpt::path_setting(&evidence.value, "folder")?);
        let out: Value = serde_json::from_slice(&read_worker(command, Duration::from_secs(900), 1024 * 1024)?)?;
        if out["schema"] != "cpt.meeting-transcript-progress/1" || out["event"] != event.id {
            return Err("Voice did not confirm the transcript".into());
        }
        if out["complete"] == true {
            let receipt = json!({"status":"transcribed","files":out["files"]});
            if store.cas(&key, &receipt, 0)?.is_none() && store.get(&key)?.value != Some(receipt.clone()) {
                return Err("meeting transcript receipt changed concurrently".into());
            }
        }
        Ok(out)
    }
}

/// Whether the transcript files a receipt names (`{<lang>: {raw, clean, ...}}`, names in
/// Voice's `folder`) are all still there.
fn transcript_kept(folder: &std::path::Path, files: &Value) -> bool {
    let Some(langs) = files.as_object().filter(|l| !l.is_empty()) else { return false };
    langs.values().all(|f| {
        ["raw", "clean"].iter().all(|k| {
            f[*k].as_str().is_some_and(|name| !name.is_empty() && !name.contains('/') && folder.join(name).symlink_metadata().is_ok_and(|m| m.is_file()))
        })
    })
}

/// Whether recorded `span` is this occurrence: the scheduled times for a granted meeting; for
/// a calendar meeting, its times widened by at most a rule's lead and overrun.
fn covers(event: &Event, (start, end): (i64, i64)) -> bool {
    if event.calendared {
        (event.start_unix - RULE_LEAD_SECONDS..=event.start_unix).contains(&start) && (event.end_unix..=event.end_unix + RULE_OVERRUN_SECONDS).contains(&end)
    } else {
        (start, end) == (event.start_unix, event.end_unix)
    }
}

/// What the tick does with a calendar meeting now: cpt decides whether it is recorded. Its
/// overrun stops at `next`, the start of the next meeting on the agenda (cpt never records
/// two meetings as one).
fn calendared_status(event: &Event, now: i64, memo: bool, next: Option<i64>) -> &'static str {
    let until = (event.end_unix + RULE_OVERRUN_SECONDS).min(next.map_or(i64::MAX, |next| next.max(event.end_unix)));
    if !event.confirmed {
        "not-confirmed"
    } else if event.start_unix >= event.end_unix || now < event.start_unix - RULE_LEAD_SECONDS {
        "outside-calendar-window"
    } else if now < until {
        "rule-eligible"
    } else if memo {
        "memo-eligible"
    } else {
        "outside-calendar-window"
    }
}

/// A meeting the tick would still record, which the person said is over (`cpt capture-audio
/// done`: its evidence is final, `finished_unix`): its memo need not wait for the scheduled
/// end. `done` asks cpt, only then.
fn when_done(status: &'static str, memo: bool, done: impl FnOnce() -> bool) -> &'static str {
    if !matches!(status, "rule-eligible" | "eligible") || !done() {
        status
    } else if memo {
        "memo-eligible"
    } else {
        "finished"
    }
}

/// What a meeting that is over waits for: its memo, or (with no memo set) the last segments
/// of its transcript.
fn ended_status(memo: bool) -> &'static str {
    if memo {
        "memo-eligible"
    } else {
        "transcribe-eligible"
    }
}

/// The ad hoc recordings on a `cpt capture-audio recordings` answer (meetings no calendar
/// scheduled, started with `cpt capture-audio start`): each a meeting from its start to its
/// end, and whether cpt says it runs now. Not those whose id a calendar meeting has.
fn adhoc_from(answer: &Value, calendar: &BTreeSet<String>) -> Result<Vec<(Event, bool)>> {
    let items = answer["items"].as_array().ok_or("cpt capture-audio recordings without items")?;
    let mut out = Vec::new();
    for item in items {
        let (Some(id), Some(start_unix), Some(end_unix)) = (item["event"].as_str(), item["from"].as_i64(), item["until"].as_i64()) else {
            return Err("an ad hoc recording without event, from or until".into());
        };
        if calendar.contains(id) || out.iter().any(|(e, _): &(Event, bool)| e.id == id) {
            continue;
        }
        out.push((Event { id: id.to_owned(), start_unix, end_unix, confirmed: true, calendared: false }, item["running"] == true));
    }
    Ok(out)
}

/// What the tick does with an ad hoc recording now: records its next segment while cpt says
/// it runs; once it is over (its end passed, or `done`), writes it up; stopped before its end
/// without `done`, waits for the end.
fn adhoc_status(running: bool, end: i64, now: i64, after: bool, done: impl FnOnce() -> bool) -> &'static str {
    if running {
        "adhoc-eligible"
    } else if now >= end || done() {
        if after {
            "memo-eligible"
        } else {
            "finished"
        }
    } else {
        "stopped"
    }
}

/// For each meeting, the start of the next confirmed meeting after it (where its overrun stops).
fn next_starts(events: &[Event]) -> Vec<Option<i64>> {
    events
        .iter()
        .map(|event| events.iter().filter(|other| other.confirmed && other.start_unix > event.start_unix).map(|other| other.start_unix).min())
        .collect()
}

fn check_aligned_folders(pg_slice: &Value, media: &Value, comp: &str) -> Result<()> {
    if let (Some(pg_f), Some(med_f)) = (pg_slice.get("folder").and_then(Value::as_str), media.get("folder").and_then(Value::as_str)) {
        let pg_canon = std::fs::canonicalize(pg_f).map_err(|e| format!("playground.toml [compartments.{comp}].folder {pg_f}: {e}"))?;
        let med_canon = std::fs::canonicalize(med_f).map_err(|e| format!("media.toml [compartments.{comp}].folder {med_f}: {e}"))?;
        if pg_canon != med_canon {
            return Err(
                format!("playground.toml [compartments.{comp}].folder ({}) does not match media.toml ({})", pg_canon.display(), med_canon.display()).into()
            );
        }
    }
    Ok(())
}

pub(super) fn run(exe: &str, cpt: &Cpt, compartment: Option<&str>, live: bool) -> Result<Value> {
    let playground = cpt.extension_settings("playground")?;
    let media_raw = cpt.extension_settings("media")?;
    if let Some(comps) = playground.get("compartments").and_then(Value::as_object) {
        if let Some(comp) = compartment {
            let slice = comps.get(comp).ok_or_else(|| format!("playground.toml has no [compartments.{comp}]"))?;
            let tick = &slice["meeting_tick"];
            let media = resolve_media_slice(&media_raw, comp)?;
            check_aligned_folders(slice, &media, comp)?;
            return run_one(exe, cpt, tick, &media, Some(comp), live);
        }
        let mut all_items = Vec::new();
        let mut per_comp = serde_json::Map::new();
        let mut names: Vec<&String> = comps.keys().collect();
        names.sort();
        for comp in names {
            let slice = &comps[comp];
            if slice.get("meeting_tick").is_none() {
                continue;
            }
            let media = resolve_media_slice(&media_raw, comp)?;
            check_aligned_folders(slice, &media, comp)?;
            let mut report = run_one(exe, cpt, &slice["meeting_tick"], &media, Some(comp), live)?;
            let count = report["items"].as_array().map_or(0, Vec::len);
            if let Some(arr) = report["items"].as_array_mut() {
                for item in arr {
                    item["compartment"] = json!(comp);
                    all_items.push(item.clone());
                }
            }
            let mut summary = json!({ "items_count": count });
            for key in ["expired", "adhoc_error", "camera_adhoc_error", "transcripts_expired"] {
                if let Some(v) = report.get(key) {
                    summary[key] = v.clone();
                }
            }
            per_comp.insert(comp.clone(), summary);
        }
        return Ok(json!({
            "schema": "cpt.meeting-tick/1",
            "live": live,
            "items": all_items,
            "compartments": per_comp,
        }));
    }
    let media = if media_raw.get("compartments").is_some() {
        let comp = compartment.ok_or("media.toml uses [compartments.<name>]; pass --compartment <name>")?;
        resolve_media_slice(&media_raw, comp)?
    } else {
        media_raw
    };
    run_one(exe, cpt, &playground["meeting_tick"], &media, compartment, live)
}

fn resolve_media_slice(raw: &Value, compartment: &str) -> Result<Value> {
    if raw.get("folder").is_some() && raw.get("compartments").is_some() {
        return Err("media.toml may use either top-level folder or [compartments.<name>], not both".into());
    }
    let Some(comps) = raw.get("compartments").and_then(Value::as_object) else {
        return Ok(raw.clone());
    };
    let slice = comps.get(compartment).and_then(Value::as_object).ok_or_else(|| format!("media.toml has no [compartments.{compartment}]"))?;
    let mut merged = serde_json::Map::new();
    if let Some(obj) = raw.as_object() {
        for (k, v) in obj {
            if k != "compartments" && k != "grants" {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    for (k, v) in slice {
        merged.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(merged))
}

fn run_one(exe: &str, cpt: &Cpt, tick: &Value, settings: &Value, _compartment: Option<&str>, live: bool) -> Result<Value> {
    let camera_enabled =
        tick.get("camera").and_then(|c| c.get("enabled")).and_then(Value::as_bool).unwrap_or(false) && settings.get("camera_snapshot").is_some();
    let memo = tick
        .get("memo")
        .map(|value| {
            Cpt::path_setting(value, "command")?;
            Ok::<_, Box<dyn std::error::Error>>(serde_json::from_value::<Memo>(value.clone())?)
        })
        .transpose()?;
    let transcribe = tick
        .get("transcribe")
        .map(|value| {
            Cpt::path_setting(value, "command")?;
            Ok::<_, Box<dyn std::error::Error>>(serde_json::from_value::<Transcribe>(value.clone())?)
        })
        .transpose()?;
    // Something to do once a meeting is over: its memo, or the rest of its transcript.
    let after = memo.is_some() || transcribe.is_some();
    let ended_status = ended_status(memo.is_some());
    let armed: BTreeSet<String> = serde_json::from_value(tick["events"].clone())?;
    let max_age = tick["max_snapshot_age_seconds"]
        .as_i64()
        .filter(|seconds| (1..=3600).contains(seconds))
        .ok_or("max_snapshot_age_seconds must be between 1 and 3600")?;
    let folder = Cpt::path_setting(settings, "folder")?;
    let client = cpt.clone().in_dir(folder);
    let no_grants = Vec::new();
    let grants = match settings.get("grants") {
        Some(grants) => grants.as_array().ok_or("meeting audio grants must be a list")?,
        None => &no_grants,
    };
    // The person's grant takes screenshots of the meeting's window ([screen]): ask on every
    // tick; cpt keeps its own cadence and drops a picture like the last one.
    let screenshots = settings.get("screen").is_some();
    let screen = |id: &str| -> Value {
        if !screenshots {
            return Value::Null;
        }
        match client.call_bounded(&["capture-audio", "screen", id], "cpt.capture-audio/1", 1024 * 1024) {
            Ok(answer) if answer.held => answer.value,
            Ok(_) => json!({"status":"not-authorized"}),
            Err(error) => json!({"status":"not-taken","error":error.to_string()}),
        }
    };
    let camera_snap = |id: &str, allowed: bool| -> Value {
        if !camera_enabled || !allowed {
            return Value::Null;
        }
        match client.call_bounded(&["capture-camera", "snapshot", id], "cpt.capture-camera/1", 1024 * 1024) {
            Ok(answer) if answer.held => answer.value,
            Ok(_) => json!({"status":"not-authorized"}),
            Err(error) => json!({"status":"not-taken","error":error.to_string()}),
        }
    };
    // While recording, the segments closed so far (only after a capture cpt allowed).
    let transcript = |item: &mut Value, event: &Event| {
        if let Some(t) = transcribe.as_ref().filter(|_| item.get("capture").is_some()) {
            item["transcript"] = t.run(exe, &client, event);
        }
    };
    // Whether the meeting was marked done (its evidence is final before its scheduled end).
    let done = |id: &str| {
        client
            .call_bounded(&["capture-audio", "evidence", id], "cpt.capture-audio/1", 4 * 1024 * 1024)
            .is_ok_and(|answer| answer.held && answer.value["event"] == id && answer.value["finished_unix"].is_i64())
    };
    let calendar = read_schedule(tick, folder, &client)?;
    let now = cpt_client::now_unix();
    if calendar.schema != "cpt.meeting-calendar/1" || !(now - max_age..=now).contains(&calendar.generated_at_unix) {
        return Err("calendar snapshot schema or freshness check failed".into());
    }
    let mut seen = BTreeSet::new();
    if calendar.events.iter().any(|event| !seen.insert(&event.id)) {
        return Err("calendar snapshot contains duplicate event IDs".into());
    }
    let mut items = Vec::new();
    let mut ended = Vec::new();
    let nexts = next_starts(&calendar.events);
    // The ad hoc recordings of the folder's compartment (no calendar, no grant): cpt lists
    // them, the tick records each segment while it runs and writes it up once it is over.
    let calendar_ids: BTreeSet<String> = calendar.events.iter().map(|event| event.id.clone()).collect();
    let mut adhoc_error = None;
    let adhoc = match client.call_bounded(&["capture-audio", "recordings"], "cpt.capture-audio/1", 1024 * 1024) {
        Ok(answer) if answer.held => adhoc_from(&answer.value, &calendar_ids)?,
        Ok(_) => Vec::new(),
        Err(error) => {
            adhoc_error = Some(error.to_string());
            Vec::new()
        }
    };
    for (event, next) in calendar.events.into_iter().zip(nexts) {
        if event.calendared {
            // No grant per event: the tick asks, cpt decides (a live `record` rule under the
            // person's standing grant, in its window), and refuses otherwise.
            let status = calendared_status(&event, now, after, next);
            match when_done(status, after, || done(&event.id)) {
                "memo-eligible" => {
                    let index = items.len();
                    items.push(json!({"event":event.id,"status":ended_status}));
                    ended.push((index, event));
                }
                "rule-eligible" if live => {
                    let request = ["capture-audio", "capture", event.id.as_str()];
                    let mut item = match client.call_bounded(&request, "cpt.capture-audio/1", 1024 * 1024) {
                        Ok(answer) if answer.held => {
                            json!({"event":event.id,"status":answer.value["status"],"capture":answer.value,"screen":screen(&event.id)})
                        }
                        Ok(_) => json!({"event":event.id,"status":"not-authorized"}),
                        Err(error) => json!({"event":event.id,"status":"not-recorded","error":error.to_string()}),
                    };
                    transcript(&mut item, &event);
                    items.push(item);
                }
                status => items.push(json!({"event":event.id,"status":status})),
            }
            continue;
        }
        if !armed.contains(&event.id) {
            continue;
        }
        let matches_grant = grants.iter().filter(|grant| grant["event"] == event.id).collect::<Vec<_>>();
        let matches_occurrence = matches!(matches_grant.as_slice(), [grant]
            if grant["start_unix"] == event.start_unix && grant["end_unix"] == event.end_unix);
        let status = if !event.confirmed {
            "not-confirmed"
        } else if event.start_unix < event.end_unix && now >= event.end_unix && matches_occurrence && after {
            let index = items.len();
            items.push(json!({"event":event.id,"status":ended_status}));
            ended.push((index, event));
            continue;
        } else if !(event.start_unix..event.end_unix).contains(&now) {
            "outside-calendar-window"
        } else if matches_occurrence {
            "eligible"
        } else {
            "grant-does-not-match"
        };
        let status = when_done(status, after, || done(&event.id));
        if status == "memo-eligible" {
            let index = items.len();
            items.push(json!({"event":event.id,"status":ended_status}));
            ended.push((index, event));
            continue;
        }
        items.push(if live && status == "eligible" {
            let start = event.start_unix.to_string();
            let end = event.end_unix.to_string();
            let window = if matches_grant[0]["window"].is_object() {
                let request = ["capture-window", "capture", &event.id, "--window", &start, &end];
                match client.call_bounded(&request, "cpt.capture-window/1", 1024 * 1024) {
                    Ok(answer) if answer.held => answer.value,
                    Ok(_) => json!({"status":"not-authorized"}),
                    Err(error) => json!({"status":"unavailable","error":error.to_string()}),
                }
            } else {
                Value::Null
            };
            let mut request = vec!["capture-audio", "capture", &event.id, "--window", &start, &end];
            let window_slot;
            if !window.is_null() {
                if !matches!(window["status"].as_str(), Some("recorded" | "already-present")) || window["slot"].as_i64().is_none() {
                    items.push(json!({"event":event.id,"status":"window-not-confirmed","window":window}));
                    continue;
                }
                window_slot = window["slot"].to_string();
                request.extend(["--after-window", &window_slot]);
            }
            let mut item = match client.call_bounded(&request, "cpt.capture-audio/1", 1024 * 1024) {
                Ok(answer) if answer.held => {
                    json!({"event":event.id,"status":answer.value["status"],"capture":answer.value,"window":window,"screen":screen(&event.id),"camera":camera_snap(&event.id, matches_grant[0]["camera"] == true)})
                }
                Ok(_) => json!({"event":event.id,"status":"not-authorized","window":window}),
                Err(error) => json!({"event":event.id,"status":"capture-failed","error":error.to_string(),"window":window}),
            };
            transcript(&mut item, &event);
            item
        } else {
            json!({"event":event.id,"status":status})
        });
    }
    for (event, running) in adhoc {
        match adhoc_status(running, event.end_unix, now, after, || done(&event.id)) {
            "memo-eligible" => {
                let index = items.len();
                items.push(json!({"event":event.id,"status":ended_status,"adhoc":true}));
                ended.push((index, event));
            }
            "adhoc-eligible" if live => {
                let request = ["capture-audio", "capture", event.id.as_str()];
                let mut item = match client.call_bounded(&request, "cpt.capture-audio/1", 1024 * 1024) {
                    Ok(answer) if answer.held => json!({"event":event.id,"status":answer.value["status"],"adhoc":true,"capture":answer.value}),
                    Ok(_) => json!({"event":event.id,"status":"not-authorized","adhoc":true}),
                    Err(error) => json!({"event":event.id,"status":"not-recorded","adhoc":true,"error":error.to_string()}),
                };
                transcript(&mut item, &event);
                items.push(item);
            }
            status => items.push(json!({"event":event.id,"status":status,"adhoc":true})),
        }
    }
    let mut camera_adhoc_error = None;
    if camera_enabled {
        match client.call_bounded(&["capture-camera", "recordings"], "cpt.capture-camera/1", 1024 * 1024) {
            Ok(answer) if answer.held => {
                if let Some(cam_items) = answer.value["items"].as_array() {
                    for cam in cam_items {
                        let Some(id) = cam["event"].as_str() else { continue };
                        if cam["running"] == true && live {
                            let snap = camera_snap(id, true);
                            items.push(json!({"event": id, "status": snap["status"], "adhoc": true, "media": "camera", "camera": snap}));
                        } else if cam["running"] == true {
                            items.push(json!({"event": id, "status": "adhoc-camera-eligible", "adhoc": true, "media": "camera"}));
                        }
                    }
                }
            }
            Ok(_) => {
                camera_adhoc_error = Some("capture-camera recordings was not authorized".to_owned());
            }
            Err(error) => {
                camera_adhoc_error = Some(error.to_string());
            }
        }
    }
    for (index, event) in ended.into_iter().filter(|_| live) {
        // The transcript's last segments first, then the memo.
        let text = transcribe.as_ref().map(|t| t.run(exe, &client, &event));
        let mut item = match &memo {
            Some(memo) => {
                let outcome = match memo.submit(exe, &client, &event) {
                    Ok(receipt) => receipt,
                    Err(error) => json!({"status":"memo-failed","error":error.to_string()}),
                };
                json!({"event":event.id,"status":outcome["status"],"memo":outcome})
            }
            None => json!({"event":event.id,"status":text.as_ref().map_or(Value::Null, |t| t["status"].clone())}),
        };
        if let Some(text) = text {
            item["transcript"] = text;
        }
        items[index] = item;
    }
    // What was recorded longer ago than the person's keep_days (media.toml) goes:
    // cpt removes its recordings, Voice the transcripts of them.
    let mut tick_report = json!({"schema":"cpt.meeting-tick/1","live":live,"items":items});
    if let Some(error) = adhoc_error {
        tick_report["adhoc_error"] = json!(error);
    }
    if let Some(error) = camera_adhoc_error {
        tick_report["camera_adhoc_error"] = json!(error);
    }
    if let (true, Some(days)) = (live, settings.get("keep_days").and_then(Value::as_u64)) {
        tick_report["expired"] = match client.call_bounded(&["capture-audio", "expire"], "cpt.capture-audio/1", 4 * 1024 * 1024) {
            Ok(answer) if answer.held => answer.value,
            Ok(_) => json!({"status":"not-authorized"}),
            Err(error) => json!({"status":"not-expired","error":error.to_string()}),
        };
        if let Some(t) = &transcribe {
            tick_report["transcripts_expired"] = t.expire(exe, days).unwrap_or_else(|error| json!({"status":"not-expired","error":error.to_string()}));
        }
    }
    Ok(tick_report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, refs: &[&str], state: &str, start: i64) -> Value {
        json!({"id": id, "kind": "event", "all_day": false, "refs": refs, "state": state,
            "start_unix": start, "end_unix": start + 3600})
    }

    #[test]
    fn a_receipt_whose_transcript_files_expired_is_not_already_transcribed() {
        let dir = std::env::temp_dir().join(format!("cpt-playground-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = json!({"ja": {"raw": "m-1-transcript.ja.md", "clean": "m-1-transcript.ja.clean.md", "segments": 1}});
        for name in ["m-1-transcript.ja.md", "m-1-transcript.ja.clean.md"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert!(transcript_kept(&dir, &files));
        std::fs::remove_file(dir.join("m-1-transcript.ja.md")).unwrap();
        assert!(!transcript_kept(&dir, &files));
        assert!(!transcript_kept(&dir, &json!({})));
        assert!(!transcript_kept(&dir, &json!({"ja": {"raw": "../x", "clean": "m-1-transcript.ja.clean.md"}})));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ad_hoc_recordings_are_recorded_while_they_run_and_written_up_once_over() {
        let answer = json!({"items": [
            {"event": "standup", "from": 100, "until": 1000, "running": true},
            {"event": "weekly", "from": 100, "until": 1000, "running": true},
            {"event": "old", "from": 10, "until": 50, "running": false},
        ]});
        let calendar: BTreeSet<String> = ["weekly".to_owned()].into();
        let got = adhoc_from(&answer, &calendar).unwrap();
        let ids: Vec<(&str, i64, i64, bool)> = got.iter().map(|(e, r)| (e.id.as_str(), e.start_unix, e.end_unix, *r)).collect();
        assert_eq!(ids, [("standup", 100, 1000, true), ("old", 10, 50, false)], "a calendar meeting's id stays the calendar's");
        // Its memo checks the evidence is exactly its span.
        assert!(covers(&got[0].0, (100, 1000)) && !covers(&got[0].0, (90, 1000)));
        assert!(adhoc_from(&json!({"items": [{"event": "x"}]}), &calendar).is_err());
        assert_eq!(adhoc_status(true, 1000, 500, true, || unreachable!()), "adhoc-eligible");
        assert_eq!(adhoc_status(false, 1000, 1000, true, || false), "memo-eligible");
        assert_eq!(adhoc_status(false, 1000, 500, true, || true), "memo-eligible", "done before its end");
        assert_eq!(adhoc_status(false, 1000, 500, false, || true), "finished");
        assert_eq!(adhoc_status(false, 1000, 500, true, || false), "stopped");
    }

    #[test]
    fn meetings_come_from_the_agenda() {
        let answer = json!({"schema": "cpt.agenda/1", "items": [
            item("a-1", &["capture:weekly", "work:w1"], "open", 100),
            item("a-2", &["capture:review"], "cancelled", 200),
            item("a-3", &["work:w2"], "open", 300),
            {"id": "a-4", "kind": "due", "all_day": true, "refs": ["capture:due"], "state": "open", "start_unix": 400, "end_unix": null},
            item("a-5", &["capture:moved"], "cancelled", 500),
            item("a-6", &["capture:moved"], "open", 600),
        ]});
        let s = from_agenda(&answer, 42, &BTreeSet::new()).unwrap();
        assert_eq!((s.schema.as_str(), s.generated_at_unix), ("cpt.meeting-calendar/1", 42));
        let got: Vec<(&str, i64, bool)> = s.events.iter().map(|e| (e.id.as_str(), e.start_unix, e.confirmed)).collect();
        assert_eq!(got, [("weekly", 100, true), ("review", 200, false), ("moved", 600, true)]);
        let twice = json!({"items": [item("a-1", &["capture:x"], "open", 1), item("a-2", &["capture:x"], "done", 2)]});
        assert!(from_agenda(&twice, 0, &BTreeSet::new()).is_err());
        let both = json!({"items": [item("a-1", &["capture:x", "capture:y"], "open", 1)]});
        assert!(from_agenda(&both, 0, &BTreeSet::new()).is_err());
    }

    #[test]
    fn a_calendar_meeting_is_read_only_from_the_named_sources() {
        let answer = json!({"items": [
            item("a-1", &["intake:cal/weekly-1a2b"], "open", 100),
            item("a-2", &["intake:other/standup-3c4d"], "open", 200),
            item("a-3", &["intake:cal/a/b"], "open", 300),
        ]});
        let sources = BTreeSet::from(["cal".to_owned()]);
        let s = from_agenda(&answer, 0, &sources).unwrap();
        let got: Vec<(&str, bool)> = s.events.iter().map(|e| (e.id.as_str(), e.calendared)).collect();
        assert_eq!(got, [("weekly-1a2b", true)]);
        assert!(from_agenda(&answer, 0, &BTreeSet::new()).unwrap().events.is_empty());
    }

    #[test]
    fn the_tick_asks_cpt_to_record_a_calendar_meeting_only_around_its_time() {
        let event = Event { id: "m".into(), start_unix: 10_000, end_unix: 13_600, confirmed: true, calendared: true };
        assert_eq!(calendared_status(&event, 10_000 - RULE_LEAD_SECONDS - 1, true, None), "outside-calendar-window");
        assert_eq!(calendared_status(&event, 10_000 - RULE_LEAD_SECONDS, true, None), "rule-eligible");
        assert_eq!(calendared_status(&event, 13_600 + RULE_OVERRUN_SECONDS - 1, true, None), "rule-eligible");
        assert_eq!(calendared_status(&event, 13_600 + RULE_OVERRUN_SECONDS, true, None), "memo-eligible");
        assert_eq!(calendared_status(&event, 13_600 + RULE_OVERRUN_SECONDS, false, None), "outside-calendar-window");
        let cancelled = Event { confirmed: false, ..event };
        assert_eq!(calendared_status(&cancelled, 11_000, true, None), "not-confirmed");
    }

    #[test]
    fn a_meeting_marked_done_is_memo_eligible_before_its_scheduled_end() {
        let event = Event { id: "m".into(), start_unix: 10_000, end_unix: 13_600, confirmed: true, calendared: true };
        let status = calendared_status(&event, 11_000, true, None);
        assert_eq!(when_done(status, true, || true), "memo-eligible");
        assert_eq!(when_done("eligible", true, || true), "memo-eligible");
        assert_eq!(when_done(status, false, || true), "finished");
        // Not marked done: recorded on, as before.
        assert_eq!(when_done(status, true, || false), "rule-eligible");
        // Outside its window, cpt is not asked.
        assert_eq!(when_done("outside-calendar-window", true, || panic!("not asked")), "outside-calendar-window");
    }

    /// Seconds of 2026-01-15 at `h:m` UTC.
    fn at(h: i64, m: i64) -> i64 {
        1_768_435_200 + h * 3600 + m * 60
    }

    fn timed(id: &str, refs: &[&str], start: i64, end: i64) -> Value {
        json!({"id": id, "kind": "event", "all_day": false, "refs": refs, "state": "open",
            "start_unix": start, "end_unix": end})
    }

    /// Back to back: 10:10-10:45 and 11:00-12:00 from the calendar, and between them an
    /// unscheduled conversation 10:44-10:59 someone noted on the agenda.
    fn back_to_back() -> (Vec<Event>, Vec<Option<i64>>) {
        let answer = json!({"items": [
            timed("a-1", &["intake:cal/first-1a2b"], at(10, 10), at(10, 45)),
            timed("a-2", &["hallway chat"], at(10, 44), at(10, 59)),
            timed("a-3", &["intake:cal/second-3c4d"], at(11, 0), at(12, 0)),
        ]});
        let s = from_agenda(&answer, 0, &BTreeSet::from(["cal".to_owned()])).unwrap();
        let next = next_starts(&s.events);
        (s.events, next)
    }

    #[test]
    fn back_to_back_calendar_meetings_are_two_items_and_the_gap_conversation_is_neither() {
        let (events, next) = back_to_back();
        let ids: Vec<&str> = events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["first-1a2b", "second-3c4d"], "the conversation between them is no meeting of the tick");
        let status = |now: i64| -> Vec<&'static str> { events.iter().zip(&next).map(|(e, n)| calendared_status(e, now, true, *n)).collect() };
        assert_eq!(status(at(10, 0)), ["rule-eligible", "outside-calendar-window"]);
        assert_eq!(status(at(10, 44)), ["rule-eligible", "outside-calendar-window"]);
        // In the second's lead the tick asks for both; cpt refuses the second while the
        // first's recording runs (see tests/rule_recording.rs).
        assert_eq!(status(at(10, 55)), ["rule-eligible", "rule-eligible"]);
        // The first's overrun stops at the second's scheduled start, not 30 minutes on.
        assert_eq!(status(at(11, 0)), ["memo-eligible", "rule-eligible"]);
        assert_eq!(status(at(12, 29)), ["memo-eligible", "rule-eligible"]);
        assert_eq!(status(at(12, 30)), ["memo-eligible", "memo-eligible"]);
    }

    #[test]
    fn the_calendar_time_governs_not_the_time_the_person_remembered() {
        // The person thought the meeting was at 10:30; the calendar says 11:00.
        let answer = json!({"items": [timed("a-1", &["intake:cal/review-5e6f"], at(11, 0), at(12, 0))]});
        let s = from_agenda(&answer, 0, &BTreeSet::from(["cal".to_owned()])).unwrap();
        let e = &s.events[0];
        assert_eq!(calendared_status(e, at(10, 30), true, None), "outside-calendar-window");
        assert_eq!(calendared_status(e, at(10, 50), true, None), "rule-eligible");
    }

    #[test]
    fn a_calendar_meetings_evidence_may_widen_by_a_rules_lead_and_overrun_only() {
        let event = Event { id: "m".into(), start_unix: 10_000, end_unix: 13_600, confirmed: true, calendared: true };
        assert!(covers(&event, (10_000 - 300, 13_600 + 600)));
        assert!(!covers(&event, (10_000 - RULE_LEAD_SECONDS - 1, 13_600)));
        assert!(!covers(&event, (10_000, 13_600 + RULE_OVERRUN_SECONDS + 1)));
        assert!(!covers(&event, (10_060, 13_600)));
        let granted = Event { calendared: false, ..event };
        assert!(covers(&granted, (10_000, 13_600)) && !covers(&granted, (9_700, 13_600)));
    }

    #[test]
    fn a_meeting_with_only_its_transcript_to_finish_waits_for_that_after_its_window() {
        let event = Event { id: "m".into(), start_unix: 10_000, end_unix: 13_600, confirmed: true, calendared: true };
        let after = 13_600 + RULE_OVERRUN_SECONDS;
        // Transcribing (no memo) is something to do after the meeting, as a memo is.
        assert_eq!(calendared_status(&event, after, true, None), "memo-eligible");
        assert_eq!(ended_status(false), "transcribe-eligible");
        assert_eq!(ended_status(true), "memo-eligible");
        // With neither, nothing is done after the window.
        assert_eq!(calendared_status(&event, after, false, None), "outside-calendar-window");
    }
}
