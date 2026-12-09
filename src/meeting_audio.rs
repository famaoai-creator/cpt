//! Bounded recording using explicitly registered AVFoundation input devices.
use crate::seam::audio::Input;
use crate::{audit, platform, store, work};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RATE: usize = 16000;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selector {
    uid: Option<String>,
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    event: String,
    start_unix: i64,
    end_unix: i64,
    #[serde(default)]
    camera: bool,
    window: Option<WindowTarget>,
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    playback: bool,
    stream_tail_seconds: Option<u32>,
    #[serde(default)]
    destinations: Vec<String>,
    #[serde(default)]
    replay_files: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowTarget {
    app: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(rename = "folder")]
    _folder: PathBuf,
    #[serde(rename = "ffmpeg")]
    _ffmpeg: PathBuf,
    ffplay: Option<PathBuf>,
    microphone: Option<Selector>,
    loopback: Option<Selector>,
    output: PathBuf,
    segment_seconds: u32,
    camera_fps: Option<u32>,
    grants: Vec<Grant>,
    /// The person's standing grant: a live `record` rule may start audio recordings of this
    /// compartment's calendar meetings without a grant per event (audio only, to `output`).
    #[serde(default)]
    rule_record: bool,
    /// The person's grant of screenshots of the meeting's window (`cpt meeting-audio screen`).
    screen: Option<ScreenGrant>,
    /// How a segment is kept: one stereo WAV (left microphone, right loopback), or one mono
    /// WAV per track (`-mic.wav`, `-loopback.wav`), each hashed on its own.
    #[serde(default)]
    tracks: Tracks,
    /// The program the device driver's keep-awake plan runs while a segment is captured
    /// (macOS: `/usr/bin/caffeinate`). None: the machine may sleep as it would.
    keep_awake: Option<PathBuf>,
    /// How many days what this compartment's meetings recorded (audio, screenshots, window
    /// and camera pictures) is kept, counted from its slot; `cpt meeting-audio expire`
    /// removes what is older. None: kept until someone removes it.
    keep_days: Option<u32>,
}

/// The most days `keep_days` may say (ten years).
pub const KEEP_DAYS_MAX: u32 = 3650;

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Tracks {
    #[default]
    Stereo,
    Split,
}

/// The length of a recording segment (`segment_seconds`).
pub const SEGMENT_SECONDS: std::ops::RangeInclusive<u32> =
    3..=cpt_adapter::driver::meeting_audio::SEGMENT_SECONDS_MAX;

/// `[screen]` in meeting-audio.toml: which apps' windows may be taken during this
/// compartment's granted or started meetings, how often, and what counts as the same picture.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenGrant {
    /// The apps (bundle ids on macOS). The first is taken when the caller names none.
    apps: Vec<String>,
    #[serde(default = "screen_interval")]
    interval_seconds: u32,
    /// A picture this close (bits of 64 of its fingerprint) to the last kept one is not kept.
    #[serde(default = "screen_distance")]
    dedupe_distance: u32,
    /// Screenshots of meetings a `record` rule started. Off unless the person says so: the
    /// rule's grant (`rule_record`) is audio only.
    #[serde(default)]
    rule_screenshots: bool,
    /// The text the window's title must hold when the caller names none (`--title`). With
    /// neither, any window of the app is taken (its largest, or the one in front), and the
    /// report and the audit log say so (`any_window`).
    #[serde(default)]
    title: Option<String>,
}

fn screen_interval() -> u32 {
    60
}

fn screen_distance() -> u32 {
    4
}

/// The bounds of `[screen]`.
pub const SCREEN_INTERVAL: std::ops::RangeInclusive<u32> = 10..=600;
pub const SCREEN_DISTANCE_MAX: u32 = 16;

fn window_text_ok(text: &str) -> bool {
    text.len() <= 256 && !text.chars().any(char::is_control)
}

/// How `capture` starts a meeting that has no grant of its own: the caller decides, as the
/// person or a `record` rule (see `cpt::autonomy`), on the agenda entry its calendar made.
pub struct RuleHook<'a> {
    pub start: &'a dyn Fn(&str, &crate::agenda_in::Calendared) -> Result<RuleStart, String>,
    /// Whether what the rule started may go on now (it is live, not held, not forbidden),
    /// without deciding anything: for screenshots of a recording the rule started.
    pub goes_on: &'a dyn Fn(&str, &crate::agenda_in::Calendared) -> Result<(), String>,
    /// Whether the registration, as read for this use, is the one the person accepted (what
    /// runs on its own; see [`crate::ext::registration_accepted`]).
    pub accepted: &'a dyn Fn(&store::Registered) -> Result<(), String>,
    /// Set when a rule's recording opened the devices: the rule, for its breaker.
    pub started: std::cell::RefCell<Option<String>>,
}

/// Who starts a calendar meeting's recording, and how far around its scheduled time.
pub struct RuleStart {
    pub by: String,
    /// The rule (None: the person).
    pub rule: Option<String>,
    /// This call started it (the rule's decision was taken now), not a later segment.
    pub fresh: bool,
    /// Seconds before the scheduled start, and past the scheduled end, it may record.
    pub lead: i64,
    pub overrun: i64,
    pub policy_sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Stopped {
    key: String,
    until: i64,
    at: i64,
    by: String,
}

fn stopped_path(state: &Path) -> PathBuf {
    state.join("meeting-audio").join("stopped.json")
}

fn stop_key(place: &work::Place, event: &str) -> Result<String, String> {
    Ok(audit::sha256_hex(&serde_json::to_vec(&(&place.root, &place.compartment, event)).map_err(|e| e.to_string())?))
}

fn stops(state: &Path) -> Result<Vec<Stopped>, String> {
    match std::fs::read(stopped_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", stopped_path(state).display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Whether recording `event` in this compartment was stopped (and the stop still stands).
fn stopped(state: &Path, place: &work::Place, event: &str) -> Result<bool, String> {
    let key = stop_key(place, event)?;
    let now = crate::clock::now_unix();
    Ok(stops(state)?.iter().any(|s| s.key == key && now < s.until))
}

/// Stop recording `event` in this compartment: what records it (a rule's segments, or the
/// person's grant) refuses from now until the meeting is over, and a segment under way
/// closes at its next check, keeping what it recorded until then. Anyone outside a session
/// may stop (it only narrows). Says which rule started it, and whether it was stopped before
/// the meeting's scheduled end.
///
/// `done`: the meeting is over (`cpt meeting-audio done`), not only its recording: the same
/// stop, and the evidence of the meeting is final from now (`finished_unix`, `ended`), so
/// what waits for the meeting to end (a memo) need not wait for its scheduled end. Only
/// once the meeting has begun.
pub fn stop(config: &Path, state: &Path, place: &work::Place, event: &str, by: &str, done: bool) -> Result<Value, String> {
    if event.is_empty() || event.len() > 64 || !event.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(format!("event id: 1 to 64 ASCII letters, digits, - or _ (got {event:?})"));
    }
    let now = crate::clock::now_unix();
    let calendared = crate::agenda_in::calendared(&place.root, state, &place.compartment, event).ok();
    let granted: Vec<Value> = store::registered(config, "meeting-audio")
        .ok()
        .and_then(|r| r.settings["grants"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter(|g| g["event"] == event)
        .collect();
    let granted_end = granted.iter().filter_map(|g| g["end_unix"].as_i64()).max();
    let scheduled_end = calendared.as_ref().map(|c| c.end_unix);
    if done {
        let begun = calendared
            .as_ref()
            .map(|c| c.start_unix)
            .into_iter()
            .chain(granted.iter().filter_map(|g| g["start_unix"].as_i64()))
            .min()
            .ok_or("no calendar meeting or recording grant of this event: there is no meeting to mark done (cpt meeting-audio stop stops a recording)")?;
        if now < begun {
            return Err(format!("the meeting begins at {}: done closes a meeting under way or over; to not record it, use cpt meeting-audio stop", crate::clock::rfc3339(begun)));
        }
    }
    let until = [scheduled_end.map(|e| e + i64::from(crate::autonomy::RECORD_OVERRUN_MAX) * 60), granted_end]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(now + 12 * 3600)
        .max(now + 60);
    // The rule that started this recording: the last start row of this meeting (a rule that
    // recorded it at an earlier time, before the calendar moved it, is not the one stopped).
    let rule = record_started(place, event)?.and_then(|(_, _, rule)| rule);
    let early = scheduled_end.is_none_or(|end| now < end);
    let key = stop_key(place, event)?;
    platform::create_private_dir(&state.join("meeting-audio")).map_err(|e| e.to_string())?;
    // One stop at a time: two at once must not drop one of them.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("meeting-audio").join(".stopped.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| format!("cannot lock the stopped recordings: {e}"))?;
    let mut all: Vec<Stopped> = stops(state)?.into_iter().filter(|s| s.until > now && s.key != key).collect();
    all.push(Stopped { key, until, at: now, by: by.into() });
    crate::channel::write_json(&stopped_path(state), &serde_json::to_value(&all).map_err(|e| e.to_string())?)?;
    let mut row = json!({"tool":"cpt meeting-audio","access":"capture","event":if done {"meeting-audio-done"} else {"meeting-audio-stop"},"meeting":event,
        "compartment":place.compartment,"until":until,"rule":rule,"early":early,"by":by});
    if done {
        row["finished_unix"] = json!(now);
    }
    audit::append(&place.root, &row)?;
    let mut report = json!({"event":event,"status":if done {"done"} else {"stopped"},"until":until,"rule":rule,"early":early});
    if done {
        report["finished_unix"] = json!(now);
    }
    Ok(report)
}

#[derive(Deserialize)]
struct Backend {
    folder: PathBuf,
    ffmpeg: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    registration: String,
    microphone: Option<Selector>,
    loopback: Option<Selector>,
    camera: Option<Selector>,
}

fn selector_text(input: &Input) -> String {
    input.uid.as_ref().map_or_else(
        || format!("label:{}", input.label),
        |uid| format!("uid:{uid}"),
    )
}

fn selector_from_text(value: &str) -> Result<Selector, String> {
    let (kind, text) = value
        .split_once(':')
        .ok_or("use uid:… or label:… from the device list")?;
    if text.is_empty() || text.len() > 1024 || text.chars().any(char::is_control) {
        return Err("invalid audio device selector".into());
    }
    match kind {
        "uid" => Ok(Selector {
            uid: Some(text.into()),
            label: None,
        }),
        "label" => Ok(Selector {
            uid: None,
            label: Some(text.into()),
        }),
        _ => Err("use uid:… or label:… from the device list".into()),
    }
}

fn list_choices(inputs: &[Input]) {
    for (position, input) in inputs.iter().enumerate() {
        eprintln!("{}  {:?}", position + 1, input.label);
    }
}

fn prompt_choice(inputs: &[Input], prompt: &str) -> Result<Selector, String> {
    eprint!("{prompt}");
    io::stderr().flush().map_err(|e| e.to_string())?;
    let mut response = String::new();
    io::stdin()
        .read_line(&mut response)
        .map_err(|e| e.to_string())?;
    let input = response
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| inputs.get(n))
        .ok_or("choose a listed device number")?;
    selector_from_text(&selector_text(input))
}

fn choose(inputs: &[Input], options: &[&str]) -> Result<(Selector, Selector), String> {
    let (microphone, loopback) = match options {
        [mic, monitor] => (selector_from_text(mic)?, selector_from_text(monitor)?),
        [] => {
            list_choices(inputs);
            (
                prompt_choice(inputs, "Microphone number: ")?,
                prompt_choice(inputs, "Speaker/loopback input number: ")?,
            )
        }
        _ => {
            return Err(
                "expected select <event-id> [<microphone-selector> <loopback-selector>]".into(),
            )
        }
    };
    if select(inputs, &microphone)?.index == select(inputs, &loopback)?.index {
        return Err("microphone and speaker/loopback must be different inputs".into());
    }
    Ok((microphone, loopback))
}

fn select<'a>(inputs: &'a [Input], selector: &Selector) -> Result<&'a Input, String> {
    if selector.uid.is_none() && selector.label.is_none() {
        return Err("select each audio input by UID or exact label".into());
    }
    let mut matches = inputs.iter().filter(|input| {
        selector
            .uid
            .as_ref()
            .is_none_or(|uid| input.uid.as_ref() == Some(uid))
            && selector
                .label
                .as_ref()
                .is_none_or(|label| &input.label == label)
    });
    let input = matches.next().ok_or("configured audio input is absent")?;
    if matches.next().is_some() {
        return Err("configured audio input is ambiguous; specify its UID".into());
    }
    Ok(input)
}

fn stereo_wav(pcm: &[u8]) -> Result<Vec<u8>, String> {
    pcm_wav(pcm, 2)
}

/// Each track of stereo PCM (left microphone, right loopback) as its own mono WAV.
fn split_wavs(pcm: &[u8]) -> Result<[Vec<u8>; 2], String> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(4) {
        return Err("audio backend returned incomplete stereo PCM".into());
    }
    let (mut mic, mut loopback) = (Vec::with_capacity(pcm.len() / 2), Vec::with_capacity(pcm.len() / 2));
    for frame in pcm.as_chunks::<4>().0 {
        mic.extend(&frame[..2]);
        loopback.extend(&frame[2..]);
    }
    Ok([pcm_wav(&mic, 1)?, pcm_wav(&loopback, 1)?])
}

fn pcm_wav(pcm: &[u8], channels: u16) -> Result<Vec<u8>, String> {
    let align = 2 * channels;
    if pcm.is_empty() || !pcm.len().is_multiple_of(usize::from(align)) {
        return Err("audio backend returned incomplete PCM".into());
    }
    let size = u32::try_from(pcm.len()).map_err(|e| e.to_string())?;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * u32::from(align)).to_le_bytes());
    wav.extend(align.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(pcm);
    Ok(wav)
}

fn valid_destination(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn limit(grant: &Grant, seconds: u32, now: i64) -> Result<(i64, i64), String> {
    if !(grant.start_unix..grant.end_unix).contains(&now) {
        return Err("the recording grant is outside its approved time window".into());
    }
    let slot =
        grant.start_unix + (now - grant.start_unix) / i64::from(seconds) * i64::from(seconds);
    Ok((
        slot,
        grant.end_unix.min(slot.saturating_add(i64::from(seconds))),
    ))
}

pub fn run(
    config: &Path,
    state: &Path,
    place: &work::Place,
    args: &[&str],
    camera: bool,
    window: bool,
    hook: Option<&RuleHook>,
) -> Result<Value, String> {
    // Continuous I/O is session-bound: `stream`, `stream-mono` and `play-controlled` take
    // `--session <handle>` (anywhere in the arguments). The handle grants nothing — the
    // grants and labels below still decide — but while the device is open the host
    // re-checks it, and a closed, revoked or expired session ends the I/O from the host's
    // side (`cpt handle open --kind meeting-audio`).
    let mut session_handle: Option<String> = None;
    let mut without_session = Vec::with_capacity(args.len());
    let mut at = 0;
    while at < args.len() {
        if args[at] == "--session" {
            let Some(value) = args.get(at + 1) else {
                return Err("--session needs a handle (cpt handle open --kind meeting-audio ...)".into());
            };
            if session_handle.replace((*value).to_owned()).is_some() {
                return Err("one --session per command".into());
            }
            at += 2;
        } else {
            without_session.push(args[at]);
            at += 1;
        }
    }
    let args: &[&str] = &without_session;
    let continuous = matches!(
        args,
        ["stream", ..] | ["stream-mono", ..] | ["play-controlled", ..]
    ) && !matches!(args, ["check-stream" | "check-replay" | "begin-replay", ..]);
    if continuous && session_handle.is_none() {
        return Err(
            "continuous I/O requires a session handle: cpt handle open --kind meeting-audio --seconds <n> --purpose <event>, then --session <handle>"
                .into(),
        );
    }
    if session_handle.is_some() && !continuous {
        return Err("--session is for stream, stream-mono and play-controlled".into());
    }
    let (args, expected_authorization) = match args {
        [command @ .., "--authorization", slot, expires, revision]
            if !camera
                && !window
                && matches!(
                    command,
                    ["stream", _, "--to", _]
                        | ["stream-mono", _, _, "--to", _]
                        | ["play-controlled", _]
                ) =>
        {
            (
                command,
                Some((
                    slot.parse::<i64>().map_err(|_| "invalid authorized slot")?,
                    expires
                        .parse::<i64>()
                        .map_err(|_| "invalid authorization expiry")?,
                    *revision,
                )),
            )
        }
        _ => (args, None),
    };
    let reg = store::registered(config, "meeting-audio")?;
    if let Some(hook) = hook {
        (hook.accepted)(&reg)?;
    }
    store::scope_ok(&reg, place.compartment.as_str(), &place.root)?;
    let crate::locate::Location::Compartment { label, .. } =
        crate::locate::locate(&place.dir, &place.dir)?.location
    else {
        return Err("meeting audio requires a compartment".into());
    };
    if label.status != crate::label::Status::Active {
        return Err("meeting audio requires an active compartment".into());
    }
    let backend: Backend =
        serde_json::from_value(reg.settings.clone()).map_err(|e| e.to_string())?;
    if !backend.folder.is_absolute()
        || backend.folder.canonicalize().map_err(|e| e.to_string())? != place.dir
        || !backend.ffmpeg.is_absolute()
        || !backend.ffmpeg.is_file()
    {
        return Err("meeting audio settings need the current compartment folder and an absolute FFmpeg path".into());
    }
    let seams = crate::seam::Config::load(Some(config))?;
    let devices = || {
        crate::seam::audio::MeetingDevices::here(
            config,
            seams.meeting_audio.as_ref(),
            &backend.ffmpeg,
            camera,
        )
    };
    if window && !matches!(args, ["capture", _] | ["capture", _, "--window", _, _]) {
        return Err("expected meeting-window capture <event-id>".into());
    }
    if args == ["devices"] {
        let inputs = devices()?.devices(camera)?;
        let items: Vec<Value> = inputs
            .iter()
            .map(|input| {
                let selector = selector_text(input);
                let selectable = selector_from_text(&selector)
                    .is_ok_and(|choice| select(&inputs, &choice).is_ok());
                json!({"index":input.index,"label":input.label,"uid":input.uid,
                "selector":selector,"selectable":selectable})
            })
            .collect();
        return Ok(json!({"items":items}));
    }
    let settings: Settings = serde_json::from_value(reg.settings).map_err(|e| e.to_string())?;
    if !SEGMENT_SECONDS.contains(&settings.segment_seconds) {
        return Err(format!("meeting audio segments must be {}–{} seconds", SEGMENT_SECONDS.start(), SEGMENT_SECONDS.end()));
    }
    if settings.keep_awake.as_deref().is_some_and(|p| !p.is_absolute() || !p.is_file()) {
        return Err("keep_awake must be the absolute path of the program that keeps the machine awake".into());
    }
    if settings
        .camera_fps
        .is_some_and(|fps| !(1..=120).contains(&fps))
    {
        return Err("camera_fps must be between 1 and 120".into());
    }
    if let Some(screen) = &settings.screen {
        if !SCREEN_INTERVAL.contains(&screen.interval_seconds) {
            return Err(format!("[screen] interval_seconds must be {}–{} seconds", SCREEN_INTERVAL.start(), SCREEN_INTERVAL.end()));
        }
        if screen.title.as_deref().is_some_and(|t| t.trim().is_empty() || !window_text_ok(t)) {
            return Err("[screen] title is the text the meeting's window title holds: not blank, at most 256 characters, without control characters".into());
        }
        if screen.dedupe_distance > SCREEN_DISTANCE_MAX {
            return Err(format!("[screen] dedupe_distance must be 0–{SCREEN_DISTANCE_MAX}"));
        }
        if screen.apps.is_empty() || screen.apps.iter().any(|a| a.trim().is_empty() || !window_text_ok(a)) {
            return Err("[screen] apps lists the apps (their ids: bundle ids on macOS) whose windows may be taken".into());
        }
    }
    if settings.keep_days.is_some_and(|d| !(1..=KEEP_DAYS_MAX).contains(&d)) {
        return Err(format!("keep_days is 1 to {KEEP_DAYS_MAX} days"));
    }
    if args == ["expire"] && !camera && !window {
        return expire(place, &settings, crate::clock::now_unix());
    }
    let controlled_playback = matches!(args, ["play-controlled", _]);
    let playing = controlled_playback || matches!(args, ["play", _]);
    let streaming = matches!(args, ["stream" | "stream-mono", ..]);
    let mono = match args {
        ["stream-mono", _, track] | ["stream-mono", _, track, "--to", _] => match *track {
            "microphone" | "loopback" => Some(*track),
            _ => return Err("stream-mono track must be microphone or loopback".into()),
        },
        _ => None,
    };
    let checking = matches!(args, ["check-stream" | "check-replay" | "begin-replay", ..]);
    let replay = match args {
        ["check-replay" | "begin-replay", _, "--to", _, "--file", path] => Some(Path::new(path)),
        _ => None,
    };
    let after_window = match args {
        ["capture", _, "--window", _, _, "--after-window", slot] if !camera && !window => Some(
            slot.parse::<i64>()
                .map_err(|_| "invalid window capture slot")?,
        ),
        _ => None,
    };
    let (event, selection_options, probe, destination) = match args {
        ["capture" | "stream" | "play" | "play-controlled" | "evidence", event] => {
            (*event, None, false, None)
        }
        ["screen", event, ..] if !camera && !window => (*event, None, false, None),
        ["capture", event, "--window", _, _] => (*event, None, false, None),
        ["capture", event, "--window", _, _, "--after-window", _] if after_window.is_some() => {
            (*event, None, false, None)
        }
        ["stream" | "check-stream", event, "--to", host] => (*event, None, false, Some(*host)),
        ["stream-mono", event, _] => (*event, None, false, None),
        ["stream-mono", event, _, "--to", host] => (*event, None, false, Some(*host)),
        ["check-replay" | "begin-replay", event, "--to", host, "--file", _] => {
            (*event, None, false, Some(*host))
        }
        ["probe", event] => (*event, None, true, None),
        ["select", event, options @ ..] => (*event, Some(options), false, None),
        _ => return Err("expected devices | select <event> | probe <event> | capture <event> | stream <event> | play <event> | stop <event> | done <event> | screen <event> | evidence <event> (cpt help meeting-audio)".into()),
    };
    if event.is_empty()
        || event.len() > 64
        || !event
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(format!("event id: 1 to 64 ASCII letters, digits, - or _ (got {event:?})"));
    }
    let mut grants = settings.grants.iter().filter(|grant| grant.event == event);
    // A meeting without a grant of its own: a calendar meeting the person or a `record`
    // rule starts, under the person's standing grant (`rule_record`), audio only.
    let synthesized;
    let mut ruled: Option<RuleStart> = None;
    // The calendar entry a rule's recording follows: its segment stops when the rule may
    // no longer go on (see `running`).
    let mut ruled_calendared: Option<crate::agenda_in::Calendared> = None;
    let mut screen_rule: Option<String> = None;
    let grant = match (grants.next(), hook) {
        (Some(grant), _) => grant,
        (None, Some(hook)) if !camera && !window && matches!(args, ["capture", _]) => {
            if !settings.rule_record {
                return Err("no recording grant for this event, and meeting-audio.toml gives no standing grant for rules (rule_record = true)".into());
            }
            if stopped(state, place, event)? {
                return Err(format!("recording of {event} was stopped (cpt meeting-audio stop or done); it stays stopped until the meeting is over"));
            }
            let calendared =
                crate::agenda_in::calendared(&place.root, state, &place.compartment, event)?;
            // Two meetings are never one recording: a lead starts only once the meeting
            // before it is over (as scheduled, and as recorded), an overrun stops at the
            // next one's scheduled start. Refused before deciding, so no rule decides early.
            let floor = calendared.start_unix.min(
                calendared
                    .before_end
                    .into_iter()
                    .chain(recorded_until_before(place, event, calendared.start_unix)?)
                    .max()
                    .unwrap_or(i64::MIN),
            );
            if crate::clock::now_unix() < floor {
                return Err(format!("the meeting before it is scheduled or recorded until {}: this one is not recorded before then", crate::clock::rfc3339(floor)));
            }
            // A span no recording can have is refused before deciding: a rule's decision
            // (and `daily`) is never spent on a meeting that cannot be recorded.
            let most = 12 * 3600 - i64::from(crate::autonomy::RECORD_LEAD_MAX + crate::autonomy::RECORD_OVERRUN_MAX) * 60;
            if calendared.end_unix <= calendared.start_unix || calendared.end_unix - calendared.start_unix > most {
                return Err(format!(
                    "the calendar gives {event} a span cpt does not record ({} to {}): it must end after it starts and last at most {} h {} min",
                    crate::clock::rfc3339(calendared.start_unix),
                    crate::clock::rfc3339(calendared.end_unix),
                    most / 3600,
                    most % 3600 / 60
                ));
            }
            let start = (hook.start)(event, &calendared)?;
            let ceiling = calendared
                .after_start
                .map_or(i64::MAX, |next| next.max(calendared.end_unix));
            synthesized = Grant {
                event: event.into(),
                start_unix: (calendared.start_unix - start.lead).max(floor),
                end_unix: (calendared.end_unix + start.overrun).min(ceiling),
                camera: false,
                window: None,
                stream: false,
                playback: false,
                stream_tail_seconds: None,
                destinations: Vec::new(),
                replay_files: Vec::new(),
            };
            if start.fresh {
                // What started it, when it was decided: then each segment's start row as the
                // person's recordings have, with who started it.
                audit::append(
                    &place.root,
                    &json!({"tool":"cpt meeting-audio","access":"capture","event":"meeting-record-start","meeting":event,
                    "compartment":place.compartment,"entry":calendared.entry,"calendar":calendared.source,
                    "scheduled_start":calendared.start_unix,"scheduled_end":calendared.end_unix,"from":synthesized.start_unix,"until":synthesized.end_unix,
                    "rule":start.rule,"by":start.by,"policy_sha256":start.policy_sha256,"registration_sha256":reg.sha256}),
                )?;
            }
            if start.rule.is_some() {
                ruled_calendared = Some(calendared);
            }
            ruled = Some(start);
            &synthesized
        }
        // The evidence of a meeting started without a grant of its own: only while the
        // person's standing grant stands, and only for the span the verified audit log says
        // its start (person or live rule) recorded.
        (None, _) if matches!(args, ["evidence", _]) && settings.rule_record => {
            let (start_unix, end_unix, _) = record_started(place, event)?
                .ok_or("no recording grant for this event, and no recording of it was started under the standing grant")?;
            synthesized = Grant {
                event: event.into(),
                start_unix,
                end_unix,
                camera: false,
                window: None,
                stream: false,
                playback: false,
                stream_tail_seconds: None,
                destinations: Vec::new(),
                replay_files: Vec::new(),
            };
            &synthesized
        }
        // Screenshots of a meeting without a grant of its own: only while the recording
        // started under the standing grant runs, and of one a rule started only when the
        // person's [screen] says rule_screenshots = true (the rule's grant is audio only).
        (None, _) if matches!(args, ["screen", ..]) && settings.rule_record => {
            let (start_unix, end_unix, rule) = record_started(place, event)?
                .ok_or("no recording grant for this event, and no recording of it was started under the standing grant")?;
            if let Some(rule) = &rule {
                if !settings.screen.as_ref().is_some_and(|s| s.rule_screenshots) {
                    return Err(format!("rule {rule} started this recording, and meeting-audio.toml does not let rules' recordings take screenshots ([screen] rule_screenshots = true)"));
                }
                let hook = hook.ok_or("only cpt meeting-audio decides whether a rule's recording goes on")?;
                let calendared = crate::agenda_in::calendared(&place.root, state, &place.compartment, event)?;
                (hook.goes_on)(event, &calendared)?;
                screen_rule = Some(rule.clone());
            }
            synthesized = Grant {
                event: event.into(),
                start_unix,
                end_unix,
                camera: false,
                window: None,
                stream: false,
                playback: false,
                stream_tail_seconds: None,
                destinations: Vec::new(),
                replay_files: Vec::new(),
            };
            &synthesized
        }
        (None, _) => return Err("no recording grant for this event".into()),
    };
    let window_target = if window {
        let target = grant
            .window
            .as_ref()
            .ok_or("this event does not have a window grant")?;
        if [&target.app, &target.title].iter().any(|text| {
            text.trim().is_empty() || text.len() > 1024 || text.chars().any(char::is_control)
        }) {
            return Err("window grant requires an exact app and title".into());
        }
        Some(target)
    } else {
        None
    };
    if let ["capture", _, "--window", start, end, ..] = args {
        if start.parse::<i64>().ok() != Some(grant.start_unix)
            || end.parse::<i64>().ok() != Some(grant.end_unix)
        {
            return Err("calendar window does not match the approved recording grant".into());
        }
    }
    if grants.next().is_some()
        || grant.start_unix < 0
        || grant.end_unix <= grant.start_unix
        || grant.end_unix - grant.start_unix > 12 * 3600
    {
        return Err("an event requires a unique recording grant of at most 12 hours".into());
    }
    if matches!(args, ["evidence", _]) {
        return meeting_evidence(place, grant, &settings, None);
    }
    if let ["screen", _, options @ ..] = args {
        return screen(config, state, place, &reg.sha256, grant, &settings, options, screen_rule.as_deref());
    }

    if playing && (camera || !grant.playback) {
        return Err("this event does not have an audio playback grant".into());
    }
    if (streaming || (checking && replay.is_none())) && (camera || !grant.stream) {
        return Err(
            "this event does not have an audio stream grant (set stream = true on its grant)"
                .into(),
        );
    }
    let stream_tail = grant.stream_tail_seconds.unwrap_or(2);
    if (streaming || (checking && replay.is_none()))
        && grant.stream_tail_seconds.is_some()
        && !(2..settings.segment_seconds).contains(&stream_tail)
    {
        return Err("stream_tail_seconds must be at least 2 and shorter than the segment".into());
    }
    if camera && !grant.camera {
        return Err(
            "this event does not have a camera grant (set camera = true on its grant)".into(),
        );
    }
    let destination_allowed = |label: &crate::label::Label| {
        destination.is_none_or(|host| {
            valid_destination(host)
                && grant.destinations.iter().any(|allowed| allowed == host)
                && label.allow.iter().any(|allowed| allowed == host)
        })
    };
    if !destination_allowed(&label) {
        return Err(
            "audio destination must be an exact host allowed by both the event and compartment"
                .into(),
        );
    }
    if checking {
        let (slot, expires) = limit(grant, settings.segment_seconds, crate::clock::now_unix())?;
        if crate::autonomy::held(state, &[format!("compartment:{}", place.compartment)])?.is_some() {
            return Err("the recording compartment is held".into());
        }
        if let Some(file) = replay {
            let relative = file
                .strip_prefix(&place.dir)
                .map_err(|_| "replay file is outside the registered compartment")?;
            if camera
                || !relative.starts_with("work")
                || !relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
                || !grant.replay_files.iter().any(|allowed| allowed == relative)
                || file.canonicalize().map_err(|error| error.to_string())? != file
                || !file.is_file()
            {
                return Err("replay file must be explicitly authorized under the compartment work directory".into());
            }
            let from = crate::locate::locate(file, &place.dir)?;
            if from.location.root() != Some(place.root.as_path())
                || from.location.compartment() != Some(&place.compartment)
            {
                return Err("replay file belongs to a different compartment".into());
            }
            if args.first() == Some(&"begin-replay") {
                audit::append(
                    &place.root,
                    &json!({
                        "tool":"cpt meeting-audio", "access":"send", "event":"voice-replay-start",
                        "meeting":event,"compartment":place.compartment,"destination":destination,
                        "file":relative,"registration_sha256":reg.sha256,
                    }),
                )?;
            }
        }
        return Ok(
            json!({"event":event,"destination":destination,"authorized":true,
            "slot":slot,"expires":expires,"registration_sha256":reg.sha256}),
        );
    }
    let tool = if window {
        "cpt meeting-window"
    } else if camera {
        "cpt meeting-camera"
    } else {
        "cpt meeting-audio"
    };
    let lock_dir = state.join("meeting-audio");
    platform::create_private_dir(&lock_dir).map_err(|e| e.to_string())?;
    let identity =
        serde_json::to_vec(&(&place.root, &place.compartment, event)).map_err(|e| e.to_string())?;
    let tag = if camera { "-camera" } else { "" };
    let selection_path = lock_dir.join(format!("{}{tag}.json", audit::sha256_hex(&identity)));
    if let Some(options) = selection_options {
        if crate::clock::now_unix() >= grant.end_unix {
            return Err("the recording grant has already ended".into());
        }
        let inputs = devices()?.devices(camera)?;
        let mut selected = Selection {
            registration: reg.sha256.clone(),
            microphone: None,
            loopback: None,
            camera: None,
        };
        if camera {
            let lens = match options {
                [] => {
                    list_choices(&inputs);
                    prompt_choice(&inputs, "Camera number: ")?
                }
                [choice] => selector_from_text(choice)?,
                _ => return Err("expected select <event-id> [<camera-selector>]".into()),
            };
            select(&inputs, &lens)?;
            selected.camera = Some(lens);
        } else {
            let (microphone, loopback) = choose(&inputs, options)?;
            selected.microphone = Some(microphone);
            selected.loopback = Some(loopback);
        }
        if crate::clock::now_unix() >= grant.end_unix {
            return Err("the recording grant ended during device selection".into());
        }
        let value = serde_json::to_value(selected).map_err(|e| e.to_string())?;
        let mut response = json!({"event":event,"status":"selected"});
        if camera {
            response["camera"] = value["camera"].clone();
        } else {
            response["microphone"] = value["microphone"].clone();
            response["loopback"] = value["loopback"].clone();
        }
        audit::append(
            &place.root,
            &json!({"tool":tool,"event":"meeting-device-selected",
            "meeting":event,"compartment":place.compartment,"selection_sha256":audit::sha256_hex(&serde_json::to_vec(&value).map_err(|e| e.to_string())?)}),
        )?;
        crate::channel::write_json(&selection_path, &value)?;
        return Ok(response);
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_dir.join(if playing {
            "playback.lock"
        } else if camera {
            "camera.lock"
        } else if window {
            "window.lock"
        } else {
            "capture.lock"
        }))
        .map_err(|e| e.to_string())?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) if streaming || playing => {
            return Err("audio device is busy".into())
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            return Ok(json!({"event":event,"status":"busy","usable":false}))
        }
        Err(e) => return Err(e.to_string()),
    }
    let (slot, end) = limit(grant, settings.segment_seconds, crate::clock::now_unix())?;
    if after_window.is_some_and(|confirmed| confirmed != slot) {
        return Ok(json!({"event":event,"status":"window-not-confirmed","slot":slot}));
    }
    if expected_authorization.is_some_and(|expected| expected != (slot, end, reg.sha256.as_str())) {
        return Err("meeting audio authorization changed before the device opened".into());
    }
    let targets = if probe || streaming || playing {
        None
    } else {
        let relative = &settings.output;
        if !relative.starts_with("work")
            || !relative
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
        {
            return Err("output must be an existing directory under work/".into());
        }
        let directory = place.dir.join(relative);
        if directory.canonicalize().map_err(|e| e.to_string())? != directory || !directory.is_dir()
        {
            return Err("the recording directory may not traverse a link".into());
        }
        let destination = crate::locate::locate(&directory, &place.dir)?;
        if destination.location.compartment() != Some(&place.compartment)
            || destination.location.root() != Some(place.root.as_path())
        {
            return Err("the recording directory must stay in the registered compartment".into());
        }

        let names: Vec<(Option<&str>, String)> = if camera {
            vec![(None, format!("{event}-{slot}-camera.jpg"))]
        } else if window {
            vec![(None, format!("{event}-{slot}-window.png"))]
        } else if settings.tracks == Tracks::Split {
            ["mic", "loopback"].map(|track| (Some(track), format!("{event}-{slot}-{track}.wav"))).into()
        } else {
            vec![(None, format!("{event}-{slot}.wav"))]
        };
        let targets: Vec<_> = names.into_iter().map(|(track, name)| (track, directory.join(name))).collect();
        if targets.iter().any(|(_, target)| target.symlink_metadata().is_ok()) {
            return Ok(json!({"event":event,"status":"already-present","slot":slot}));
        }

        Some(targets)
    };
    let target = targets.as_ref().map(|targets| targets[0].1.clone());

    let chosen = if window {
        None
    } else {
        match std::fs::read(&selection_path) {
            Ok(bytes) => {
                let selection: Selection =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if selection.registration != reg.sha256 {
                    return Err("recording registration changed; select the devices again".into());
                }
                Some(selection)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        }
    };
    if crate::autonomy::held(state, &[format!("compartment:{}", place.compartment)])?.is_some() {
        return Err("the recording compartment is held".into());
    }
    if stopped(state, place, event)? {
        return Err(format!("recording of {event} was stopped (cpt meeting-audio stop or done); it stays stopped until the meeting is over"));
    }
    let now = crate::clock::now_unix();
    let remaining = end - now;
    if remaining < if playing { 1 } else { 3 } || now < slot {
        return Err("not enough time remains in this authorized recording segment".into());
    }
    let scope = [format!("compartment:{}", place.compartment)];
    // A rule's recording goes on only while the rule may (live, no hold on it, its decision
    // or its source, no Cedar forbid): checked as at a segment's start, at most once a second
    // (it reads the policy), so a hold or a forbid stops the segment, not only the next one.
    let rule_goes_on = hook.zip(ruled_calendared.as_ref());
    let rule_checked = std::cell::Cell::new(None::<std::time::Instant>);
    // What keeps a segment authorized while it runs. A stop (`cpt meeting-audio stop` or
    // `done`) is not among them: it closes the segment, keeping what it recorded until then.
    let running = || -> Result<(), String> {
        let current = crate::locate::locate(&place.dir, &place.dir)?;
        if current.location.root() != Some(place.root.as_path()) {
            return Err("meeting capture tree changed".into());
        }
        let crate::locate::Location::Compartment { label, .. } = current.location else {
            return Err("audio compartment is unavailable".into());
        };
        if label.status != crate::label::Status::Active
            || label.compartment != place.compartment
            || !destination_allowed(&label)
            || !(slot..end).contains(&crate::clock::now_unix())
            || crate::autonomy::held(state, &scope)?.is_some()
            || store::registered(config, "meeting-audio")?.sha256 != reg.sha256
        {
            return Err("meeting capture authorization expired or was revoked".into());
        }
        if let Some((hook, calendared)) = rule_goes_on {
            if rule_checked.get().is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                (hook.goes_on)(event, calendared)?;
                rule_checked.set(Some(std::time::Instant::now()));
            }
        }
        Ok(())
    };
    let authorize = || -> Result<(), String> {
        running()?;
        if stopped(state, place, event)? {
            return Err("meeting capture authorization expired or was revoked".into());
        }
        if let Some(handle) = &session_handle {
            let session = crate::session::valid(state, handle, place.compartment.as_str(), "meeting-audio")?;
            if session.root != place.root.canonicalize().map_err(|e| e.to_string())? {
                return Err("the session belongs to a different tree".into());
            }
        }
        Ok(())
    };
    authorize()?;
    if after_window.is_some() {
        let expected = grant
            .window
            .as_ref()
            .ok_or("this event does not have a window grant")?;
        let evidence = meeting_evidence(place, grant, &settings, Some((slot, &reg.sha256)))?;
        let verified = evidence["artifacts"].as_array().is_some_and(|artifacts| {
            artifacts
                .iter()
                .any(|artifact| artifact["status"] == "verified")
        });
        if !verified
            || !crate::intake::confirm_meeting_window(
                &expected.app,
                &expected.title,
                Duration::from_secs(((end - crate::clock::now_unix()).max(1) as u64).min(3)),
            )?
        {
            return Ok(json!({"event":event,"status":"window-not-confirmed","slot":slot}));
        }
        authorize()?;
    }
    let mut start_row = json!({"tool":tool,"access":if playing {"play"} else {"capture"},"event":if playing {"meeting-audio-play-start"} else if streaming {"meeting-audio-stream-start"} else if probe {"meeting-device-probe-start"} else if camera {"meeting-camera-start"} else if window {"meeting-window-start"} else {"meeting-audio-start"},
        "meeting":event,"compartment":place.compartment,"slot":slot,"expires":end,"registration_sha256":reg.sha256,"destination":destination,
        "session":session_handle.as_deref().and_then(|h| h.split_once('-').map(|(id, _)| id))});
    if let Some(start) = &ruled {
        start_row["by"] = json!(start.by);
        start_row["rule"] = json!(start.rule);
    }
    audit::append(&place.root, &start_row)?;
    if let (Some(hook), Some(RuleStart { rule: Some(rule), .. })) = (hook, &ruled) {
        *hook.started.borrow_mut() = Some(rule.clone());
    }

    let budget = end - crate::clock::now_unix();
    if budget < if playing { 1 } else { 3 } {
        return Err("the authorized recording segment is ending".into());
    }
    if streaming || playing {
        #[cfg(not(unix))]
        {
            // Read only by the Unix branch.
            let _ = (mono, &settings.ffplay);
            return Err("streaming audio requires the Unix PCM host seam".into());
        }
        #[cfg(unix)]
        {
            let devices = devices()?;
            authorize()?;
            let remaining = end - crate::clock::now_unix();
            let result = if playing {
                let executable = settings
                    .ffplay
                    .as_deref()
                    .filter(|p| p.is_absolute() && p.is_file())
                    .ok_or("playback requires an absolute ffplay executable")?;
                if remaining <= 0 {
                    return Err("the authorized audio playback is ending".into());
                }
                devices.play(executable, remaining as u32, controlled_playback, authorize)
            } else {
                let inputs = devices.devices(false)?;
                let choice = chosen
                    .as_ref()
                    .ok_or("select both audio devices for this event first")?;
                authorize()?;
                let seconds = end - crate::clock::now_unix() - i64::from(stream_tail);
                if seconds <= 0 {
                    return Err("the authorized audio stream is ending".into());
                }
                let input = |track| {
                    let selector = if track == "loopback" {
                        &choice.loopback
                    } else {
                        &choice.microphone
                    };
                    select(
                        &inputs,
                        selector
                            .as_ref()
                            .ok_or("no input selected for the requested track")?,
                    )
                };
                if let Some(track) = mono {
                    devices.stream_mono(input(track)?, seconds as u32, authorize)
                } else {
                    devices.stream(
                        input("microphone")?,
                        input("loopback")?,
                        seconds as u32,
                        authorize,
                    )
                }
            };
            audit::append(
                &place.root,
                &json!({
                    "tool": tool, "access": if playing {"play"} else {"capture"}, "event": if playing {"meeting-audio-play-end"} else {"meeting-audio-stream-end"},
                    "meeting": event, "compartment": place.compartment, "ok": result.is_ok(),
                    "frames": result.as_ref().ok(), "input_track": mono,
                    "session": session_handle.as_deref().and_then(|h| h.split_once('-').map(|(id, _)| id)),
                }),
            )?;
            return result.map(|frames| json!({"frames": frames}));
        }
    }
    let timeout = Duration::from_secs((budget - 1) as u64);
    if let Some(expected) = window_target {
        let shot = crate::intake::capture_meeting_window(
            &expected.app,
            &expected.title,
            timeout.min(Duration::from_secs(6)),
        )?;
        let Some(shot) = shot else {
            return Ok(json!({"event":event,"status":"window-mismatch","slot":slot}));
        };
        authorize()?;
        if shot.ext != "png" {
            return Err("meeting window capture was not a PNG".into());
        }
        let target = target.ok_or("missing capture destination")?;
        let hash = audit::sha256_hex(&shot.bytes);
        platform::publish_new_work_file(&place.root, &target, &shot.bytes)
            .map_err(|e| e.to_string())?;
        audit::append(
            &place.root,
            &json!({"tool":"cpt meeting-window","access":"write","event":"meeting-window-recorded",
            "meeting":event,"compartment":place.compartment,"slot":slot,"path":target,"sha256":hash,
            "registration_sha256":reg.sha256}),
        )?;
        return Ok(
            json!({"event":event,"status":"recorded","slot":slot,"path":target,"sha256":hash}),
        );
    }
    // What a segment keeps: its files (the track each holds, if one) and what it reports.
    type Files = Vec<(Option<&'static str>, Vec<u8>)>;
    let sample = (|| -> Result<(Files, Value), String> {
        let devices = devices()?;
        let inputs = devices.devices(camera)?;
        let budget = end - crate::clock::now_unix();
        if budget < 3 {
            return Err("the authorized recording segment is ending".into());
        }
        let timeout = timeout.min(Duration::from_secs((budget - 1) as u64));
        if camera {
            let selector = chosen
                .as_ref()
                .and_then(|choice| choice.camera.as_ref())
                .ok_or("select the camera for this event first")?;
            let source = select(&inputs, selector)?;
            let jpeg = devices.frame(
                source,
                settings.camera_fps,
                timeout.min(Duration::from_secs(8)),
                authorize,
            )?;
            Ok((
                vec![(None, jpeg)],
                json!({"input":source.label,"format":"jpeg","frame_received":true}),
            ))
        } else {
            let (microphone, monitor) = if let Some(choice) = &chosen {
                (&choice.microphone, &choice.loopback)
            } else {
                (&settings.microphone, &settings.loopback)
            };
            let mic = select(
                &inputs,
                microphone
                    .as_ref()
                    .ok_or("select the microphone for this event first")?,
            )?;
            let loopback = select(
                &inputs,
                monitor
                    .as_ref()
                    .ok_or("select the speaker/loopback input for this event first")?,
            )?;
            let seconds = if probe {
                (budget - 2).min(2) as u32
            } else {
                (budget - 2) as u32
            };
            let capture_timeout = if probe {
                timeout.min(Duration::from_secs(6))
            } else {
                timeout
            };
            let requested = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?;
            if !(slot..end).contains(&(requested.as_secs() as i64)) {
                return Err("capture request fell outside the approved recording slot".into());
            }
            let requested_ms = requested.as_millis();
            let expected_bytes = seconds as usize * RATE * 4;
            let pcm = if probe {
                devices.capture(mic, loopback, seconds, expected_bytes, capture_timeout, authorize, || Ok(false))?
            } else {
                // The machine stays awake while the segment is captured, if the person asks.
                let awake = match &settings.keep_awake {
                    Some(program) => {
                        let (on, status) = match devices.keep_awake(program) {
                            Ok(Some(guard)) => (Some(guard), "on"),
                            Ok(None) => (None, "unavailable"),
                            Err(_) => (None, "failed"),
                        };
                        audit::append(
                            &place.root,
                            &json!({"tool":tool,"access":"capture","event":"meeting-audio-keep-awake","meeting":event,
                            "compartment":place.compartment,"slot":slot,"on":on.is_some(),"status":status}),
                        )?;
                        on
                    }
                    None => None,
                };
                let pcm = devices.capture(mic, loopback, seconds, expected_bytes, capture_timeout, running, || {
                    stopped(state, place, event)
                });
                if awake.is_some() {
                    drop(awake);
                    audit::append(
                        &place.root,
                        &json!({"tool":tool,"access":"capture","event":"meeting-audio-keep-awake","meeting":event,
                        "compartment":place.compartment,"slot":slot,"on":false,"status":"off"}),
                    )?;
                }
                pcm?
            };
            // Closed early by a stop: what it recorded until then, in whole frames.
            let closed = !probe && pcm.len() < expected_bytes && stopped(state, place, event)?;
            let pcm = if closed { &pcm[..pcm.len() / 4 * 4] } else { &pcm[..] };
            if !probe && !closed && pcm.len() != expected_bytes {
                return Err("audio capture ended before the planned PCM length".into());
            }
            if closed && pcm.is_empty() {
                return Ok((Vec::new(), json!({"frames":0,"closed_early":true})));
            }
            let files: Files = if settings.tracks == Tracks::Split && !probe {
                let [mic_wav, loopback_wav] = split_wavs(pcm)?;
                vec![(Some("mic"), mic_wav), (Some("loopback"), loopback_wav)]
            } else {
                vec![(None, stereo_wav(pcm)?)]
            };
            let (mic_peak, loopback_peak) =
                pcm.as_chunks::<4>()
                    .0
                    .iter()
                    .fold((0, 0), |(mic, loopback), frame| {
                        (
                            mic.max(i16::from_le_bytes([frame[0], frame[1]]).unsigned_abs()),
                            loopback.max(i16::from_le_bytes([frame[2], frame[3]]).unsigned_abs()),
                        )
                    });
            let mut details = json!({"frames":pcm.len()/4,"capture_requested_unix_ms":requested_ms,
            "inputs":{"microphone":mic.label,"loopback":loopback.label},
            "peak_pcm":{"microphone":mic_peak,"loopback":loopback_peak}});
            details["channels"] = if settings.tracks == Tracks::Split && !probe {
                json!({"mic":"microphone","loopback":"loopback"})
            } else {
                json!({"left":"microphone","right":"loopback"})
            };
            if closed {
                details["closed_early"] = json!(true);
            }
            Ok((files, details))
        }
    })();
    // A segment closed early by a stop is kept: only a revocation discards it.
    if sample.as_ref().is_ok_and(|(_, details)| details["closed_early"] == true) {
        running()?;
    } else {
        authorize()?;
    }
    if probe {
        let mut report = match sample {
            Ok((_, mut details)) => {
                let microphone_signal = details["peak_pcm"]["microphone"]
                    .as_u64()
                    .is_some_and(|peak| peak > 0);
                let loopback_signal = details["peak_pcm"]["loopback"]
                    .as_u64()
                    .is_some_and(|peak| peak > 0);
                let usable = camera || (microphone_signal && loopback_signal);
                if !camera {
                    details["signal_detected"] =
                        json!({"microphone":microphone_signal,"loopback":loopback_signal});
                }
                details["status"] = json!(if usable { "ready" } else { "no-signal" });
                details["usable"] = json!(usable);
                details
            }
            Err(reason) => json!({"status":"unavailable","usable":false,"reason":reason}),
        };
        report["event"] = json!(event);
        report["slot"] = json!(slot);
        audit::append(
            &place.root,
            &json!({"tool":tool,"access":"capture","event":"meeting-device-probe",
            "meeting":event,"compartment":place.compartment,"slot":slot,"status":report["status"],"saved":false}),
        )?;
        return Ok(report);
    }
    let (files, mut details) = sample?;
    details["event"] = json!(event);
    details["slot"] = json!(slot);
    if files.is_empty() {
        // Stopped before a whole frame was recorded: nothing to keep.
        details["status"] = json!("stopped");
        return Ok(details);
    }
    let targets = targets.ok_or("missing capture destination")?;
    if targets.len() != files.len() {
        return Err("the capture's files do not match its destinations".into());
    }
    let mut kept = Vec::new();
    for ((track, bytes), (_, target)) in files.iter().zip(&targets) {
        let hash = audit::sha256_hex(bytes);
        platform::publish_new_work_file(&place.root, target, bytes).map_err(|e| e.to_string())?;
        let mut row = json!({"tool":tool,"access":"write","event":if camera {"meeting-camera-recorded"} else {"meeting-audio-recorded"},
            "meeting":event,"compartment":place.compartment,"slot":slot,"path":target,"sha256":hash});
        if !camera {
            row["capture_requested_unix_ms"] = details["capture_requested_unix_ms"].clone();
            row["frames"] = details["frames"].clone();
            if details["closed_early"] == true {
                row["closed_early"] = json!(true);
            }
        }
        if let Some(track) = track {
            row["track"] = json!(track);
        }
        audit::append(&place.root, &row)?;
        kept.push(json!({"track":track,"path":target,"sha256":hash}));
    }
    details["status"] = json!("recorded");
    if let [only] = kept.as_slice() {
        details["path"] = only["path"].clone();
        details["sha256"] = only["sha256"].clone();
    } else {
        details["files"] = json!(kept);
    }
    Ok(details)
}

/// `cpt meeting-audio screen <event> [--app <id>] [--title <text>]`: one picture of the
/// meeting's window, in front or not, through the `app-window` seam, once per
/// `[screen] interval_seconds` slot of the grant's span. A picture near-identical to the last
/// one kept is not kept (`unchanged`); the audit log has its SHA-256 and fingerprint, never
/// the picture. `rule`: the `record` rule that started the recording, if one did.
#[allow(clippy::too_many_arguments)]
fn screen(
    config: &Path,
    state: &Path,
    place: &work::Place,
    registration: &str,
    grant: &Grant,
    settings: &Settings,
    options: &[&str],
    rule: Option<&str>,
) -> Result<Value, String> {
    let shots = settings.screen.as_ref().ok_or(
        "meeting-audio.toml takes no screenshots: [screen] apps = [\"<app id>\"] names the apps whose windows may be taken",
    )?;
    let (mut app, mut title, mut rest) = (None, "", options);
    loop {
        match rest {
            ["--app", a, tail @ ..] if app.is_none() => (app, rest) = (Some(*a), tail),
            ["--title", t, tail @ ..] if title.is_empty() => (title, rest) = (*t, tail),
            [] => break,
            _ => return Err("expected screen <event-id> [--app <app-id>] [--title <text>]".into()),
        }
    }
    if title.is_empty() {
        title = shots.title.as_deref().unwrap_or_default();
    }
    let any_window = title.is_empty();
    let app = app.unwrap_or(shots.apps[0].as_str());
    if !shots.apps.iter().any(|allowed| allowed == app) {
        return Err(format!("{app:?} is not among the apps whose windows meeting-audio.toml lets cpt take ([screen] apps)"));
    }
    if !window_text_ok(title) {
        return Err("the window title to look for is at most 256 characters, without control characters".into());
    }
    let event = grant.event.as_str();
    let now = crate::clock::now_unix();
    if !(grant.start_unix..grant.end_unix).contains(&now) {
        return Err("the recording grant is outside its approved time window".into());
    }
    let interval = i64::from(shots.interval_seconds);
    let slot = grant.start_unix + (now - grant.start_unix) / interval * interval;
    let scope = [format!("compartment:{}", place.compartment)];
    let authorize = || -> Result<(), String> {
        if crate::autonomy::held(state, &scope)?.is_some() {
            return Err("the recording compartment is held".into());
        }
        if stopped(state, place, event)? {
            return Err(format!("recording of {event} was stopped (cpt meeting-audio stop or done); it stays stopped until the meeting is over"));
        }
        if crate::clock::now_unix() >= grant.end_unix || store::registered(config, "meeting-audio")?.sha256 != registration {
            return Err("meeting capture authorization expired or was revoked".into());
        }
        Ok(())
    };
    authorize()?;
    let lock_dir = state.join("meeting-audio");
    platform::create_private_dir(&lock_dir).map_err(|e| e.to_string())?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_dir.join("screen.lock"))
        .map_err(|e| e.to_string())?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(json!({"event":event,"status":"busy","slot":slot})),
        Err(e) => return Err(e.to_string()),
    }
    let (taken, last) = screen_history(place, grant)?;
    if taken.contains(&slot) {
        return Ok(json!({"event":event,"status":"already-taken","slot":slot}));
    }
    let directory = output_directory(place, &settings.output)?;
    let target = directory.join(format!("{event}-{slot}-screen.png"));
    if target.symlink_metadata().is_ok() {
        return Ok(json!({"event":event,"status":"already-present","slot":slot}));
    }
    let wanted = audit::sha256_hex(title.as_bytes());
    audit::append(
        &place.root,
        &json!({"tool":"cpt meeting-audio","access":"capture","event":"meeting-screen-start","meeting":event,"any_window":any_window,
        "compartment":place.compartment,"slot":slot,"app":app,"title_sha256":wanted,"rule":rule,"registration_sha256":registration}),
    )?;
    // The window is taken inside the grant: the backend is stopped at its end (a shot taken
    // after it would be dropped below, but the screen would have been read).
    let left = grant.end_unix - crate::clock::now_unix();
    if left < 1 {
        return Err("meeting capture authorization expired or was revoked".into());
    }
    let Some(shot) = crate::intake::capture_app_window(app, title, Duration::from_secs(left.min(15) as u64))? else {
        return Ok(json!({"event":event,"status":"window-mismatch","slot":slot}));
    };
    authorize()?;
    let fingerprint = cpt_document::image_fingerprint(&shot.bytes)?;
    let hash = audit::sha256_hex(&shot.bytes);
    let mut row = json!({"tool":"cpt meeting-audio","meeting":event,"compartment":place.compartment,"slot":slot,
        "sha256":hash,"fingerprint":format!("{fingerprint:016x}"),"captured_unix":now,"app":app,
        "title_sha256":shot.window.as_ref().map(|w| audit::sha256_hex(w.title.as_bytes())),"rule":rule,"registration_sha256":registration});
    if let Some((kept_slot, previous)) = last {
        let distance = (previous ^ fingerprint).count_ones();
        if distance <= shots.dedupe_distance {
            row["access"] = json!("capture");
            row["event"] = json!("meeting-screen-skipped");
            row["distance"] = json!(distance);
            row["same_as_slot"] = json!(kept_slot);
            audit::append(&place.root, &row)?;
            return Ok(json!({"event":event,"status":"unchanged","slot":slot,"same_as_slot":kept_slot,"distance":distance}));
        }
    }
    platform::publish_new_work_file(&place.root, &target, &shot.bytes).map_err(|e| e.to_string())?;
    row["access"] = json!("write");
    row["event"] = json!("meeting-screen-recorded");
    row["path"] = json!(target);
    audit::append(&place.root, &row)?;
    Ok(json!({"event":event,"status":"recorded","slot":slot,"path":target,"sha256":hash,"captured_unix":now,"any_window":any_window}))
}

/// The lines `cpt meeting-audio` wrote for this compartment's meetings (of `event`, or of
/// all), oldest first. From the audit log's index, which checks each line's chain as it
/// takes it in: what the person's own `cpt audit verify` would trust, without reading the
/// whole log again on every segment and screenshot.
fn meeting_log(place: &work::Place, event: Option<&str>) -> Result<Vec<Value>, String> {
    crate::index::load(&place.root)?.meetings(place.compartment.as_str(), event)
}

/// Remove what this compartment's meetings recorded longer ago than the person's
/// `keep_days`: only files cpt wrote (a `meeting-*-recorded` line names them), only in the
/// recording folder, each removal audited (`meeting-artifact-expired`: path, SHA-256, slot).
/// Nothing without `keep_days`. A file already gone is passed over.
fn expire(place: &work::Place, settings: &Settings, now: i64) -> Result<Value, String> {
    let Some(days) = settings.keep_days else {
        return Ok(json!({"status":"kept","removed":[],"why":"meeting-audio.toml names no keep_days: what was recorded is kept"}));
    };
    let directory = output_directory(place, &settings.output)?;
    let before = now - i64::from(days) * 86_400;
    let mut removed = Vec::new();
    for row in meeting_log(place, None)? {
        let recorded = row["event"].as_str().is_some_and(|e| e.starts_with("meeting-") && e.ends_with("-recorded"));
        let (Some(slot), Some(path)) = (row["slot"].as_i64(), row["path"].as_str().map(Path::new)) else { continue };
        if !recorded || slot >= before || path.parent() != Some(directory.as_path()) {
            continue;
        }
        match path.symlink_metadata() {
            Ok(m) if m.is_file() => {}
            _ => continue,
        }
        std::fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
        audit::append(
            &place.root,
            &json!({"tool":"cpt meeting-audio","access":"write","event":"meeting-artifact-expired","meeting":row["meeting"],"compartment":place.compartment,
                "slot":slot,"path":path,"sha256":row["sha256"],"keep_days":days}),
        )?;
        removed.push(json!({"meeting":row["meeting"],"slot":slot,"path":path}));
    }
    Ok(json!({"status":"expired","keep_days":days,"before_unix":before,"removed":removed}))
}

/// Slots already decided, and the (slot, fingerprint) of the last picture kept.
type ScreenHistory = (Vec<i64>, Option<(i64, u64)>);

/// The screenshot slots of this grant's span already decided (kept or skipped), and the
/// slot and fingerprint of the last picture kept.
fn screen_history(place: &work::Place, grant: &Grant) -> Result<ScreenHistory, String> {
    let (mut taken, mut last) = (Vec::new(), None);
    for row in meeting_log(place, Some(&grant.event))? {
        let kept = row["event"] == "meeting-screen-recorded";
        if !kept && row["event"] != "meeting-screen-skipped" {
            continue;
        }
        let Some(slot) = row["slot"].as_i64().filter(|s| (grant.start_unix..grant.end_unix).contains(s)) else { continue };
        taken.push(slot);
        if kept {
            let fingerprint = row["fingerprint"].as_str().and_then(|f| u64::from_str_radix(f, 16).ok()).ok_or("a kept screenshot has no fingerprint")?;
            last = Some((slot, fingerprint));
        }
    }
    Ok((taken, last))
}

/// The recording folder (`output`, under work/, no link, in this compartment).
fn output_directory(place: &work::Place, relative: &Path) -> Result<PathBuf, String> {
    if !relative.starts_with("work") || !relative.components().all(|p| matches!(p, std::path::Component::Normal(_))) {
        return Err("output must be an existing directory under work/".into());
    }
    let directory = place.dir.join(relative);
    if directory.canonicalize().map_err(|e| e.to_string())? != directory || !directory.is_dir() {
        return Err("the recording directory may not traverse a link".into());
    }
    let at = crate::locate::locate(&directory, &place.dir)?;
    if at.location.compartment() != Some(&place.compartment) || at.location.root() != Some(place.root.as_path()) {
        return Err("the recording directory must stay in the registered compartment".into());
    }
    Ok(directory)
}

/// The span the last `meeting-record-start` of `event` in this compartment recorded, read
/// from the verified part of the audit log (a start under the standing grant: the person's,
/// or a live `record` rule's). None when there is none.
fn record_started(place: &work::Place, event: &str) -> Result<Option<(i64, i64, Option<String>)>, String> {
    Ok(meeting_log(place, Some(event))?
        .iter()
        .rev()
        .filter(|row| row["event"] == "meeting-record-start")
        .find_map(|row| Some((row["from"].as_i64()?, row["until"].as_i64()?, row["rule"].as_str().map(str::to_owned)))))
}

/// The latest end of what was recorded under the standing grant for the other meetings of
/// this compartment scheduled to start before `start` (verified audit log).
fn recorded_until_before(place: &work::Place, event: &str, start: i64) -> Result<Option<i64>, String> {
    Ok(meeting_log(place, None)?
        .iter()
        .filter(|row| row["event"] == "meeting-record-start" && row["meeting"] != event && row["scheduled_start"].as_i64().is_some_and(|s| s < start))
        .filter_map(|row| row["until"].as_i64())
        .max())
}

fn meeting_evidence(
    place: &work::Place,
    grant: &Grant,
    settings: &Settings,
    window_slot: Option<(i64, &str)>,
) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    if !settings.output.starts_with("work")
        || !settings
            .output
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
    {
        return Err("output must be an existing directory under work/".into());
    }
    let directory = place.dir.join(&settings.output);
    if directory.canonicalize().map_err(|e| e.to_string())? != directory {
        return Err("the recording directory may not traverse a link".into());
    }
    let segment = i64::from(settings.segment_seconds);
    let mut artifacts = std::collections::BTreeMap::new();
    let mut screens_skipped = 0u64;
    // When the person (or anyone outside a session) said the meeting was over (`done`).
    let mut finished: Option<i64> = None;
    for row in meeting_log(place, Some(&grant.event))? {
        if row["meeting"] != grant.event || row["compartment"] != place.compartment.as_str() {
            continue;
        }
        let track = match (row["event"].as_str(), row["track"].as_str()) {
            (Some("meeting-audio-done"), _) => {
                if let Some(at) = row["finished_unix"].as_i64().filter(|at| (grant.start_unix..grant.end_unix).contains(at)) {
                    finished = Some(at);
                }
                continue;
            }
            (Some("meeting-audio-recorded"), Some("mic")) => "mic",
            (Some("meeting-audio-recorded"), Some("loopback")) => "loopback",
            (Some("meeting-audio-recorded"), Some(_)) => return Err("a meeting recording names an unknown track".into()),
            _ => "",
        };
        let (kind, suffix) = match row["event"].as_str() {
            Some("meeting-audio-recorded") if track.is_empty() => ("audio", ".wav".to_owned()),
            Some("meeting-audio-recorded") => ("audio", format!("-{track}.wav")),
            Some("meeting-window-recorded") => ("window", "-window.png".into()),
            Some("meeting-camera-recorded") => ("camera", "-camera.jpg".into()),
            Some("meeting-screen-recorded") => ("screen", "-screen.png".into()),
            Some("meeting-screen-skipped") => {
                if window_slot.is_none() && row["slot"].as_i64().is_some_and(|s| (grant.start_unix..grant.end_unix).contains(&s)) {
                    screens_skipped += 1;
                }
                continue;
            }
            _ => continue,
        };
        let slot = row["slot"].as_i64().ok_or("meeting artifact has no slot")?;
        if window_slot.is_some_and(|(expected_slot, registration)| {
            kind != "window" || slot != expected_slot || row["registration_sha256"] != registration
        }) {
            continue;
        }
        // Screenshots have their own cadence ([screen] interval_seconds).
        if !(grant.start_unix..grant.end_unix).contains(&slot)
            || (kind != "screen" && (slot - grant.start_unix) % segment != 0)
        {
            continue;
        }
        let filename = format!("{}-{slot}{suffix}", grant.event);
        let path = directory.join(&filename);
        if row["path"].as_str().map(std::path::Path::new) != Some(path.as_path()) {
            return Err("audit path does not match the granted meeting artifact".into());
        }
        let expected = row["sha256"]
            .as_str()
            .ok_or("meeting artifact has no SHA-256")?;
        let status = match path.symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing",
            Ok(meta) if meta.is_file() && meta.len() <= 64 * 1024 * 1024 => {
                let mut hasher = Sha256::new();
                let count = io::copy(
                    &mut work::open_artifact(&path)?.take(64 * 1024 * 1024 + 1),
                    &mut hasher,
                )
                .map_err(|e| e.to_string())?;
                if count <= 64 * 1024 * 1024 && format!("{:x}", hasher.finalize()) == expected {
                    "verified"
                } else {
                    "changed"
                }
            }
            Ok(_) => "unavailable",
            Err(error) => return Err(error.to_string()),
        };
        let mut artifact =
            json!({"kind":kind,"slot":slot,"file":filename,"status":status,"sha256":expected});
        if !track.is_empty() {
            artifact["track"] = json!(track);
        }
        if row["closed_early"] == true {
            artifact["closed_early"] = json!(true);
        }
        if kind == "audio" {
            if let Some(requested) = row.get("capture_requested_unix_ms") {
                let requested_secs = requested
                    .as_i64()
                    .ok_or("invalid capture request timestamp")?
                    / 1000;
                let slot_end = grant.end_unix.min(slot.saturating_add(segment));
                if !(slot..slot_end).contains(&requested_secs) {
                    return Err("capture request timestamp is outside the granted slot".into());
                }
                artifact["capture_requested_unix_ms"] = requested.clone();
            }
        }
        if kind == "screen" {
            artifact["captured_unix"] = row["captured_unix"].clone();
        }
        artifacts.insert((slot, kind, track), artifact);
    }
    // A slot is recorded when its stereo file, or both its track files, are verified. Slots
    // after the meeting was marked done are not missing.
    let verified_at = |slot: i64, track: &'static str| {
        artifacts
            .get(&(slot, "audio", track))
            .is_some_and(|item| item["status"] == "verified")
    };
    let missing_audio_slots = (grant.start_unix..finished.map_or(grant.end_unix, |at| at.min(grant.end_unix)))
        .step_by(segment as usize)
        .filter(|slot| !verified_at(*slot, "") && !(verified_at(*slot, "mic") && verified_at(*slot, "loopback")))
        .collect::<Vec<_>>();
    let screens_kept = artifacts.keys().filter(|(_, kind, _)| *kind == "screen").count();
    let now = crate::clock::now_unix();
    Ok(
        json!({"event":grant.event,"screens":{"kept":screens_kept,"skipped":screens_skipped},"compartment":place.compartment,"work_folder":settings.output,
        "start_unix":grant.start_unix,"end_unix":grant.end_unix,"finished_unix":finished,
        "ended":now >= grant.end_unix || finished.is_some(),"folder":directory,"missing_audio_slots":missing_audio_slots,
        "artifacts":artifacts.into_values().collect::<Vec<_>>() }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_audio_by_uid_ignoring_video_and_ambiguous_display_names() {
        use cpt_adapter::driver::meeting_audio::{AvFoundation, INVENTORY};
        use cpt_adapter::driver::{Driver, Job};
        let job = Job {
            verb: INVENTORY.into(),
            ..Job::default()
        };
        let listing = "[av] AVFoundation video devices:
[av] [0] Camera
[av] AVFoundation audio devices:
[av] [1] BlackHole 2ch  [uid:bus] [serial:x]
[av] [2] BlackHole 2ch  [uid:other]
";
        let inputs: Vec<Input> =
            serde_json::from_str(&AvFoundation.read(&job, listing).unwrap()).unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(
            select(
                &inputs,
                &Selector {
                    uid: Some("bus".into()),
                    label: None
                }
            )
            .unwrap()
            .index,
            1
        );
        assert!(select(
            &inputs,
            &Selector {
                uid: None,
                label: Some("BlackHole 2ch".into())
            }
        )
        .is_err());
    }

    #[test]
    fn calendar_bounds_and_wav_tracks() {
        let grant = Grant {
            window: None,
            stream_tail_seconds: None,
            event: "one".into(),
            start_unix: 100,
            end_unix: 155,
            camera: false,
            stream: false,
            playback: false,
            destinations: vec![],
            replay_files: vec![],
        };
        assert!(limit(&grant, 30, 99).is_err());
        assert_eq!(limit(&grant, 30, 140).unwrap(), (130, 155));
        assert!(limit(&grant, 30, 155).is_err());
        let wav = stereo_wav(&[1, 0, 2, 0]).unwrap();
        assert_eq!(&wav[22..24], &[2, 0]);
        assert_eq!(&wav[44..], &[1, 0, 2, 0]);
    }

    #[test]
    fn split_tracks_are_one_mono_wav_each() {
        let [mic, loopback] = split_wavs(&[1, 0, 2, 0, 3, 0, 4, 0]).unwrap();
        for (wav, samples) in [(&mic, [1, 0, 3, 0]), (&loopback, [2, 0, 4, 0])] {
            assert_eq!(&wav[22..24], &[1, 0], "mono");
            assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32000, "bytes per second");
            assert_eq!(&wav[44..], &samples);
        }
        assert!(split_wavs(&[1, 0, 2]).is_err());
    }
}
