#![forbid(unsafe_code)]
//! `cpt-meeting`: one tick reads a fresh calendar snapshot, asks cpt to record the meetings
//! that are due, has Voice transcribe the segments as they close, and puts a finished
//! transcript in the compartment's intake with `cpt intake put` (never by writing an inbox).
//!
//! What is a meeting's business is here: its link, Voice, the transcript. How far a recording
//! may reach around its event, and whether cpt's evidence is of that event, is
//! `cpt_client::recording`, the rule cpt and the Playground use too.

mod calendar;
mod join;
mod settings;
mod transcript;

use calendar::Meeting;
use cpt_client::recording::next_start;
use cpt_client::Cpt;
use serde_json::{json, Value};
use settings::Settings;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

type Result<T> = std::result::Result<T, cpt_client::Error>;

const USAGE: &str = "usage: cpt-meeting </absolute/path/to/cpt> tick [--live]";
/// How long cpt may take over what it only looks up or writes down.
const SOON: Duration = Duration::from_secs(30);
/// How long cpt may take to record one segment.
const RECORDING: Duration = Duration::from_secs(360);
/// How long before its start a meeting's link is opened.
const JOIN_LEAD_SECONDS: i64 = 2 * 60;

/// Ask cpt to record `meeting` now: the status, and cpt's answer or its error.
fn capture(client: &Cpt, meeting: &Meeting, item: &mut Value) {
    let (start, end) = (meeting.span.start.to_string(), meeting.span.end.to_string());
    let mut request = vec!["capture-audio", "capture", &meeting.id];
    if meeting.granted {
        request.extend(["--window", &start, &end]);
    }
    match client.call_within(&request, "cpt.capture-audio/1", 1 << 20, RECORDING) {
        Ok(answer) if answer.held => {
            item["status"] = json!(answer.value["status"].as_str().unwrap_or("recorded"));
            item["capture"] = answer.value;
        }
        Ok(_) => item["status"] = json!("not-authorized"),
        Err(e) => {
            item["status"] = json!("capture-failed");
            item["error"] = json!(e.message);
        }
    }
}

/// What the tick does with one meeting, the next confirmed one starting at `next`.
fn one(client: &Cpt, cpt: &str, settings: &Settings, meeting: &Meeting, next: Option<i64>, now: i64, live: bool) -> Result<Value> {
    let mut item = json!({ "event": meeting.id, "status": "outside-calendar-window" });
    if !meeting.confirmed {
        item["status"] = json!("not-confirmed");
        return Ok(item);
    }
    // A granted meeting is recorded at its exact times; any other as a rule may, at most.
    let window = if meeting.granted { meeting.span } else { meeting.span.widest(next) };
    // Before the recording, which may take minutes to answer. Opening a link records nothing.
    if let Some(join) = settings.join.as_ref().filter(|_| (meeting.span.start - JOIN_LEAD_SECONDS..meeting.span.end).contains(&now)) {
        item["join"] = if live { join::open(join, meeting)? } else { json!({ "status": "due" }) };
    }
    if window.holds(now) {
        if live {
            capture(client, meeting, &mut item);
        } else {
            item["status"] = json!("capture-due");
        }
    } else if now >= meeting.span.end {
        item["status"] = json!("ended");
    }
    if let Some(transcripts) = settings.transcripts.as_ref().filter(|_| live && now >= window.start) {
        match transcript::progress(client, cpt, transcripts, meeting, &settings.compartment) {
            Ok(done) => {
                if done.complete && transcripts.publish {
                    match transcript::publish(client, &settings.source, &done, meeting) {
                        Ok(put) => item["intake"] = put,
                        Err(e) => item["intake"] = json!({ "status": "not-published", "reason": e.message }),
                    }
                }
                item["transcript"] = done.report();
            }
            Err(e) => item["transcript"] = json!({ "status": "not-transcribed", "error": e.message }),
        }
    }
    Ok(item)
}

fn tick(cpt: &str, live: bool) -> Result<Value> {
    if !Path::new(cpt).is_absolute() {
        return Err("the cpt executable must be an absolute path".into());
    }
    let base = Cpt::new(cpt);
    base.require_operator("meeting orchestration")?;
    let settings = settings::read(&base)?;
    let client = base.in_dir(&settings.folder);
    // A use the person requires and cannot be had stops the tick before anything is recorded.
    if settings.transcripts.as_ref().is_some_and(|t| matches!(t.by, settings::By::Use)) {
        client.uses("meeting", transcript::USE, &settings.compartment).missing()?;
    }
    let now = cpt_client::now_unix();
    let meetings = calendar::read(&settings.snapshot, now, settings.max_age, &settings.events)?;
    let confirmed: Vec<i64> = meetings.iter().filter(|m| m.confirmed).map(|m| m.span.start).collect();
    let items =
        meetings.iter().map(|m| one(&client, cpt, &settings, m, next_start(m.span.start, confirmed.iter().copied()), now, live)).collect::<Result<Vec<_>>>()?;
    Ok(json!({ "schema": "cpt.meeting-orchestration-tick/1", "live": live, "compartment": settings.compartment, "source": settings.source, "items": items }))
}

fn run() -> Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (cpt, live) = match args.as_slice() {
        ["--help" | "-h"] => {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        [cpt, "tick"] => (cpt, false),
        [cpt, "tick", "--live"] => (cpt, true),
        _ => return Err(USAGE.into()),
    };
    println!("{}", tick(cpt, live)?);
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    cpt_client::finish("cpt-meeting", run())
}
