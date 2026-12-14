//! Bounded recording using explicitly registered input devices, through the capture media
//! seam's approved device driver (`crate::seam::media`).
mod video;
use crate::seam::media::Input;
use crate::{audit, platform, store, work};
use cpt_adapter::driver::media::wav::{Stereo, BYTES_PER_SECOND};
use cpt_services::capture::{Evidence, ScreenHistory};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    #[serde(default)]
    camera_video: bool,
    #[serde(default)]
    window_video: bool,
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
    microphone: Option<Selector>,
    loopback: Option<Selector>,
    output: PathBuf,
    segment_seconds: u32,
    camera_fps: Option<u32>,
    grants: Vec<Grant>,
    /// The person's standing grant: a live `record` rule may start audio recordings of this
    /// compartment's calendar events without a grant per event (audio only, to `output`).
    #[serde(default)]
    rule_record: bool,
    /// The person's grant of ad hoc recordings: an event no calendar scheduled and no grant
    /// names is started now (`cpt capture-audio start`, by the person or a `record` rule
    /// with `adhoc_minutes`), audio only, for at most this many minutes.
    #[serde(default)]
    adhoc_minutes: Option<u32>,
    /// The person's grant of screenshots of the event's window (`cpt capture-audio screen`).
    screen: Option<ScreenGrant>,
    /// How a segment is kept: one stereo WAV (left microphone, right loopback), or one mono
    /// WAV per track (`-mic.wav`, `-loopback.wav`), each hashed on its own.
    #[serde(default)]
    tracks: Tracks,
    /// The program the device driver's keep-awake plan runs while a segment is captured
    /// (macOS: `/usr/bin/caffeinate`; Linux: `/usr/bin/systemd-inhibit`; Windows: the path of
    /// `powershell.exe`). None: the machine may sleep as it would.
    keep_awake: Option<PathBuf>,
    /// How many days what this compartment's events recorded (audio, screenshots, window
    /// and camera pictures) is kept, counted from its slot; `cpt capture-audio expire`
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
pub const SEGMENT_SECONDS: std::ops::RangeInclusive<u32> = 3..=cpt_adapter::driver::media::SEGMENT_SECONDS_MAX;

/// `[screen]` in media.toml: which apps' windows may be taken during this
/// compartment's granted or started events, how often, and what counts as the same picture.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenGrant {
    /// The apps, as the `app-window` backend names them (bundle ids on macOS, window classes
    /// on Linux, process names on Windows). The first is taken when the caller names none.
    apps: Vec<String>,
    #[serde(default = "screen_interval")]
    interval_seconds: u32,
    /// A picture this close (bits of 64 of its fingerprint) to the last kept one is not kept.
    #[serde(default = "screen_distance")]
    dedupe_distance: u32,
    /// Screenshots of events a `record` rule started. Off unless the person says so: the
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

/// How `capture` starts an event that has no grant of its own: the caller decides, as the
/// person or a `record` rule (see `cpt::autonomy`), on the agenda entry its calendar made.
pub struct RuleHook<'a> {
    pub start: &'a dyn Fn(&str, &crate::agenda_in::Calendared) -> Result<RuleStart, crate::CptError>,
    /// Whether what the rule started may go on now (it is live, not held, not forbidden),
    /// without deciding anything: for screenshots of a recording the rule started.
    pub goes_on: &'a dyn Fn(&str, &crate::agenda_in::Calendared) -> Result<(), crate::CptError>,
    /// Whether the registration, as read for this use, is the one the person accepted (what
    /// runs on its own; see [`crate::ext::registration_accepted`]).
    pub accepted: &'a dyn Fn(&store::Registered) -> Result<(), crate::CptError>,
    /// Who starts an ad hoc recording of `minutes` (`cpt capture-audio start`): the person,
    /// or a live `record` rule with `adhoc_minutes`.
    pub adhoc: &'a dyn Fn(&str, u32) -> Result<RuleStart, crate::CptError>,
    /// Whether the ad hoc recording of `minutes` a rule started may go on now.
    pub adhoc_goes_on: &'a dyn Fn(&str, u32) -> Result<(), crate::CptError>,
    /// Set when a rule's recording opened the devices: the rule, for its breaker.
    pub started: std::cell::RefCell<Option<String>>,
}

/// An ad hoc recording as its start row says (verified audit log).
struct Adhoc {
    from: i64,
    until: i64,
    rule: Option<String>,
    by: String,
}

impl Adhoc {
    fn minutes(&self) -> u32 {
        u32::try_from((self.until - self.from + 59) / 60).unwrap_or(u32::MAX)
    }

    fn grant(&self, event: &str) -> Grant {
        Grant {
            event: event.into(),
            start_unix: self.from,
            end_unix: self.until,
            camera: false,
            camera_video: false,
            window_video: false,
            window: None,
            stream: false,
            playback: false,
            stream_tail_seconds: None,
            destinations: Vec::new(),
            replay_files: Vec::new(),
        }
    }
}

/// Who starts a calendar event's recording, and how far around its scheduled time.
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
    state.join("capture-audio").join("stopped.json")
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
/// person's grant) refuses from now until the event is over, and a segment under way
/// closes at its next check, keeping what it recorded until then. Anyone outside a session
/// may stop (it only narrows). Says which rule started it, and whether it was stopped before
/// the event's scheduled end.
///
/// `done`: the event is over (`cpt capture-audio done`), not only its recording: the same
/// stop, and the evidence of the event is final from now (`finished_unix`, `ended`), so
/// what waits for the event to end (a memo) need not wait for its scheduled end. Only
/// once the event has begun.
pub fn stop(config: &Path, state: &Path, place: &work::Place, event: &str, by: &str, done: bool) -> Result<Value, String> {
    if !crate::name::id_ok(event) {
        return Err(format!("event id: 1 to 128 ASCII letters, digits, - or _ (got {event:?})"));
    }
    let now = crate::clock::now_unix();
    let calendared = crate::agenda_in::calendared(&place.root, state, &place.compartment, event).ok();
    let granted: Vec<Value> = store::registered(config, "media")
        .ok()
        .and_then(|r| r.settings["grants"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter(|g| g["event"] == event)
        .collect();
    let granted_end = granted.iter().filter_map(|g| g["end_unix"].as_i64()).max();
    let scheduled_end = calendared.as_ref().map(|c| c.end_unix);
    let adhoc = adhoc_started(place, event)?;
    if done {
        let begun = calendared
            .as_ref()
            .map(|c| c.start_unix)
            .into_iter()
            .chain(granted.iter().filter_map(|g| g["start_unix"].as_i64()))
            .chain(adhoc.as_ref().map(|a| a.from))
            .min()
            .ok_or("no calendar event or recording grant of this event: there is no event to mark done (cpt capture-audio stop stops a recording)")?;
        if now < begun {
            return Err(format!(
                "the event begins at {}: done closes an event under way or over; to not record it, use cpt capture-audio stop",
                crate::clock::rfc3339(begun)
            ));
        }
    }
    let until = [scheduled_end.map(|e| e + i64::from(crate::autonomy::RECORD_OVERRUN_MAX) * 60), granted_end, adhoc.as_ref().map(|a| a.until)]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(now + 12 * 3600)
        .max(now + 60);
    // The rule that started this recording: the last start row of this event (a rule that
    // recorded it at an earlier time, before the calendar moved it, is not the one stopped).
    let rule = record_started(place, event)?.and_then(|(_, _, rule)| rule).or_else(|| adhoc.as_ref().and_then(|a| a.rule.clone()));
    // An ad hoc recording has no scheduled end: ending it is not the rule's mistake.
    let early = if adhoc.is_some() && scheduled_end.is_none() && granted.is_empty() { false } else { scheduled_end.is_none_or(|end| now < end) };
    let key = stop_key(place, event)?;
    platform::create_private_dir(&state.join("capture-audio")).map_err(|e| format!("{}: {e}", state.join("capture-audio").display()))?;
    // One stop at a time: two at once must not drop one of them.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("capture-audio").join(".stopped.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| format!("cannot lock the stopped recordings: {e}"))?;
    let mut all: Vec<Stopped> = stops(state)?.into_iter().filter(|s| s.until > now && s.key != key).collect();
    all.push(Stopped { key, until, at: now, by: by.into() });
    crate::channel::write_json(&stopped_path(state), &serde_json::to_value(&all).map_err(|e| e.to_string())?)?;
    let mut row = json!({"tool":"cpt capture-audio","access":"capture","event":if done {"capture-audio-done"} else {"capture-audio-stop"},"event_id":event,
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

use cpt_adapter::driver::media::StreamInput;
#[derive(Deserialize)]
struct Backend {
    #[serde(default)]
    stream_input: StreamInput,
    #[serde(default)]
    playback_output: cpt_adapter::driver::media::PlaybackOutput,
    folder: PathBuf,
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
    input.uid.as_ref().map_or_else(|| format!("label:{}", input.label), |uid| format!("uid:{uid}"))
}

fn selector_from_text(value: &str) -> Result<Selector, String> {
    let (kind, text) = value.split_once(':').ok_or("use uid:… or label:… from the device list")?;
    if text.is_empty() || text.len() > 1024 || text.chars().any(char::is_control) {
        return Err("invalid audio device selector".into());
    }
    match kind {
        "uid" => Ok(Selector { uid: Some(text.into()), label: None }),
        "label" => Ok(Selector { uid: None, label: Some(text.into()) }),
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
    io::stdin().read_line(&mut response).map_err(|e| e.to_string())?;
    let input = response.trim().parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|n| inputs.get(n)).ok_or("choose a listed device number")?;
    selector_from_text(&selector_text(input))
}

fn choose(inputs: &[Input], options: &[&str]) -> Result<(Selector, Selector), String> {
    let (microphone, loopback) = match options {
        [mic, monitor] => (selector_from_text(mic)?, selector_from_text(monitor)?),
        [] => {
            list_choices(inputs);
            (prompt_choice(inputs, "Microphone number: ")?, prompt_choice(inputs, "Speaker/loopback input number: ")?)
        }
        _ => return Err("expected select <event-id> [<microphone-selector> <loopback-selector>]".into()),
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
        selector.uid.as_ref().is_none_or(|uid| input.uid.as_ref() == Some(uid)) && selector.label.as_ref().is_none_or(|label| &input.label == label)
    });
    let input = matches.next().ok_or("configured audio input is absent")?;
    if matches.next().is_some() {
        return Err("configured audio input is ambiguous; specify its UID".into());
    }
    Ok(input)
}

fn valid_destination(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn event_window(grant: &Grant, now: i64) -> Result<(i64, i64), String> {
    if !(grant.start_unix..grant.end_unix).contains(&now) {
        return Err("the recording grant is outside its approved time window".into());
    }
    Ok((grant.start_unix, grant.end_unix))
}
fn limit(grant: &Grant, seconds: u32, now: i64) -> Result<(i64, i64), String> {
    event_window(grant, now)?;
    let slot = grant.start_unix + (now - grant.start_unix) / i64::from(seconds) * i64::from(seconds);
    Ok((slot, grant.end_unix.min(slot.saturating_add(i64::from(seconds)))))
}

pub fn run(
    config: &Path,
    state: &Path,
    place: &work::Place,
    args: &[&str],
    camera: bool,
    window: bool,
    hook: Option<&RuleHook>,
) -> Result<Value, crate::CptError> {
    let continuous_command =
        |command: &[&str]| matches!(command, ["stream", _, "--to", _] | ["stream-mono", _, _, "--to", _] | ["play-controlled" | "play-metered", _]);
    let (args, expected_authorization) = match args {
        [command @ .., "--authorization", slot, expires, revision] if !camera && !window && continuous_command(command) => (
            command,
            Some((
                slot.parse::<i64>().map_err(|_| "invalid authorized slot")?,
                expires.parse::<i64>().map_err(|_| "invalid authorization expiry")?,
                *revision,
                None,
            )),
        ),
        [command @ .., "--authorization", slot, expires, revision, invocation] if !camera && !window && continuous_command(command) => (
            command,
            Some((
                slot.parse::<i64>().map_err(|_| "invalid authorized slot")?,
                expires.parse::<i64>().map_err(|_| "invalid authorization expiry")?,
                *revision,
                Some(*invocation),
            )),
        ),
        _ => (args, None),
    };
    let reg = store::registered(config, "media")?;
    if let Some(hook) = hook {
        (hook.accepted)(&reg)?;
    }
    store::scope_ok(&reg, place.compartment.as_str(), &place.root)?;
    let crate::locate::Location::Compartment { label, .. } = crate::locate::locate(&place.dir, &place.dir)?.location else {
        return Err("capture requires a compartment".into());
    };
    crate::expiry::allows_now(&place.root, &label, crate::expiry::Use::Any).map_err(|why| format!("capture requires an active compartment: {why}"))?;
    let mut backend: Backend = serde_json::from_value(reg.settings.clone()).map_err(|e| e.to_string())?;
    let (default_input, _) = cpt_adapter::driver::media::audio_defaults(&reg.settings);
    let (native_input, native_output) = cpt_adapter::driver::media::native_audio(&reg.settings, cfg!(feature = "cpal-input"), cfg!(feature = "cpal-playback"));
    if native_input {
        backend.stream_input = StreamInput::Cpal;
    }
    if native_output {
        backend.playback_output = cpt_adapter::driver::media::PlaybackOutput::Cpal { device_id: None, volume_percent: None };
    }
    if !backend.folder.is_absolute() || backend.folder.canonicalize().map_err(|e| format!("{}: {e}", backend.folder.display()))? != place.dir {
        return Err("capture settings need the current compartment folder".into());
    }
    if !camera && !window && args == ["outputs"] {
        return Ok(crate::seam::media::CaptureDevices::playback_outputs()?);
    }
    // The programs the device driver's plans run, each under its tool's name.
    let controlled_playback = matches!(args, ["play-controlled" | "play-metered", _]);
    let playing = controlled_playback || matches!(args, ["play", _]);
    let native = !camera && !window && backend.stream_input == StreamInput::Cpal;
    let native_selection = native && matches!(args, ["select", _, "--stream", ..]);
    let native_stream = native && matches!(args, ["stream" | "stream-mono", ..]);
    let inputs_only = !camera && !window && args == ["inputs"];
    let stream_probe = native && (matches!(args, ["probe", _, "--stream"]) || (default_input && matches!(args, ["probe", _])));
    let recording = match args {
        ["record", _] if window || camera => Some(None),
        ["record", _, "--seconds", seconds] if window || camera => Some(Some(
            seconds
                .parse::<u32>()
                .ok()
                .filter(|s| (1..=cpt_adapter::driver::media::LIVE_SECONDS_MAX).contains(s))
                .ok_or("video duration must be 1 to 43200 seconds")?,
        )),
        ["record", ..] => return Err("expected capture-camera|capture-window record <event> [--seconds <n>]".into()),
        _ => None,
    };
    let needs_inventory = matches!(args.first(), Some(&("devices" | "select" | "probe" | "capture" | "stream" | "stream-mono")))
        && !(native_selection || native_stream || stream_probe || window);
    let programs = if needs_inventory { crate::seam::media::programs(&reg.settings)? } else { crate::seam::media::registered_programs(&reg.settings) };
    let seams = crate::seam::Config::load(Some(config))?;
    let devices = || crate::seam::media::CaptureDevices::here(config, seams.media.as_ref(), &programs, camera);
    if window && recording.is_none() && !matches!(args, ["capture", _] | ["capture", _, "--window", _, _]) {
        return Err("expected capture-window capture <event-id> or record <event-id> [--seconds <n>]".into());
    }
    if args == ["devices"] || inputs_only {
        let inputs = if inputs_only { devices()?.native_inputs()? } else { devices()?.devices(camera)? };
        let items: Vec<Value> = inputs
            .iter()
            .map(|input| {
                let selector = selector_text(input);
                let selectable = selector_from_text(&selector).is_ok_and(|choice| select(&inputs, &choice).is_ok());
                json!({"index":input.index,"label":input.label,"uid":input.uid,
                "selector":selector,"selectable":selectable})
            })
            .collect();
        return Ok(json!({"items":items}));
    }
    let mut own = reg.settings;
    if let Some(o) = own.as_object_mut() {
        o.remove("playback_output");
        o.remove("stream_input");
        for tool in crate::seam::media::program_settings() {
            o.remove(&tool);
        }
    }
    let settings: Settings = serde_json::from_value(own).map_err(|e| e.to_string())?;
    if !SEGMENT_SECONDS.contains(&settings.segment_seconds) {
        return Err(format!("capture segments must be {}–{} seconds", SEGMENT_SECONDS.start(), SEGMENT_SECONDS.end()).into());
    }
    if settings.keep_awake.as_deref().is_some_and(|p| !p.is_absolute() || !p.is_file()) {
        return Err("keep_awake must be the absolute path of the program that keeps the machine awake".into());
    }
    if settings.camera_fps.is_some_and(|fps| !(1..=120).contains(&fps)) {
        return Err("camera_fps must be between 1 and 120".into());
    }
    if let Some(screen) = &settings.screen {
        if !SCREEN_INTERVAL.contains(&screen.interval_seconds) {
            return Err(format!("[screen] interval_seconds must be {}–{} seconds", SCREEN_INTERVAL.start(), SCREEN_INTERVAL.end()).into());
        }
        if screen.title.as_deref().is_some_and(|t| t.trim().is_empty() || !window_text_ok(t)) {
            return Err("[screen] title is the text the event's window title holds: not blank, at most 256 characters, without control characters".into());
        }
        if screen.dedupe_distance > SCREEN_DISTANCE_MAX {
            return Err(format!("[screen] dedupe_distance must be 0–{SCREEN_DISTANCE_MAX}").into());
        }
        if screen.apps.is_empty() || screen.apps.iter().any(|a| a.trim().is_empty() || !window_text_ok(a)) {
            return Err(
                "[screen] apps lists the apps (their ids: bundle ids on macOS, window classes on Linux, process names on Windows) whose windows may be taken"
                    .into(),
            );
        }
    }
    if settings.keep_days.is_some_and(|d| !(1..=KEEP_DAYS_MAX).contains(&d)) {
        return Err(format!("keep_days is 1 to {KEEP_DAYS_MAX} days").into());
    }
    if settings.adhoc_minutes.is_some_and(|m| !(1..=crate::autonomy::RECORD_ADHOC_MAX).contains(&m)) {
        return Err(format!("adhoc_minutes is 1 to {} minutes", crate::autonomy::RECORD_ADHOC_MAX).into());
    }
    if args == ["expire"] && !camera && !window {
        return Ok(expire(place, &settings, crate::clock::now_unix())?);
    }
    if args == ["recordings"] && !camera && !window {
        return Ok(adhoc_recordings(state, place, crate::clock::now_unix())?);
    }
    let streaming = matches!(args, ["stream" | "stream-mono", ..]);
    let mono = match args {
        ["stream-mono", _, track] | ["stream-mono", _, track, "--to", _] => match *track {
            "microphone" | "loopback" => Some(*track),
            _ => return Err("stream-mono track must be microphone or loopback".into()),
        },
        _ => None,
    };
    let checking = matches!(args, ["begin-stream" | "check-stream" | "check-replay" | "begin-replay", ..]);
    let requested_invocation = match args {
        ["check-stream", _, "--to", _, "--invocation", id] => Some(*id),
        ["check-replay", _, "--to", _, "--file", _, "--invocation", id] => Some(*id),
        _ => None,
    };
    let replay = match args {
        ["check-replay" | "begin-replay", _, "--to", _, "--file", path] => Some(Path::new(path)),
        ["check-replay", _, "--to", _, "--file", path, "--invocation", _] => Some(Path::new(path)),
        _ => None,
    };
    let after_window = match args {
        ["capture", _, "--window", _, _, "--after-window", slot] if !camera && !window => Some(slot.parse::<i64>().map_err(|_| "invalid window capture slot")?),
        _ => None,
    };
    let (event, selection_options, probe, destination) = match args {
        ["capture" | "stream" | "play" | "play-controlled" | "play-metered" | "evidence", event] => {
            (*event, None, false, None)
        }
        ["record", event, ..] if recording.is_some() => (*event,None,false,None),
        ["screen", event, ..] if !camera && !window => (*event, None, false, None),
        ["capture", event, "--window", _, _] => (*event, None, false, None),
        ["capture", event, "--window", _, _, "--after-window", _] if after_window.is_some() => {
            (*event, None, false, None)
        }
        ["check-stream", event, "--track", "auto" | "microphone" | "loopback"] | ["check-stream", event] if !camera && !window => (*event, None, false, None),
        ["stream" | "begin-stream" | "check-stream", event, "--to", host] => (*event, None, false, Some(*host)),
        ["check-stream", event, "--to", host, "--invocation", _] => (*event, None, false, Some(*host)),
        ["stream-mono", event, _] => (*event, None, false, None),
        ["stream-mono", event, _, "--to", host] => (*event, None, false, Some(*host)),
        ["check-replay" | "begin-replay", event, "--to", host, "--file", _] => {
            (*event, None, false, Some(*host))
        }
        ["check-replay", event, "--to", host, "--file", _, "--invocation", _] => {
            (*event, None, false, Some(*host))
        }
        ["probe", event, "--stream"] if stream_probe => (*event, None, true, None),
        ["probe", event] => (*event, None, true, None),
        ["select", event, options @ ..] => (*event, Some(options), false, None),
        ["start", event] | ["start", event, "--minutes", _] if !camera && !window => (*event, None, false, None),
        _ => return Err("expected devices | inputs | outputs | recordings | start <event> [--minutes <n>] | select <event> [--stream <mic> [<loopback>]] | probe <event> [--stream] | capture <event> | check-stream <event> | stream <event> | stream-mono <event> <track> | play <event> | stop <event> | done <event> | screen <event> | evidence <event> (cpt help capture-audio)".into()),
    };
    if !crate::name::id_ok(event) {
        return Err(format!("event id: 1 to 128 ASCII letters, digits, - or _ (got {event:?})").into());
    }
    let mut grants = settings.grants.iter().filter(|grant| grant.event == event);
    // An event without a grant of its own: a calendar event the person or a `record`
    // rule starts, under the person's standing grant (`rule_record`), audio only.
    let synthesized;
    let mut ruled: Option<RuleStart> = None;
    let mut screen_rule: Option<String> = None;
    // What keeps a rule's recording going while a segment runs (see `running`).
    let mut rule_check: Option<Box<dyn Fn() -> Result<(), crate::CptError> + '_>> = None;
    if let ["start", _, rest @ ..] = args {
        return start_adhoc(state, place, &settings, &reg.sha256, event, rest, hook);
    }
    let adhoc = adhoc_started(place, event)?;
    let grant = match (grants.next(), hook) {
        (Some(grant), _) => grant,
        // The next segment of an ad hoc recording: while the person's ad hoc grant stands,
        // until its end, not after a stop; one a rule started, while the rule may go on.
        (None, Some(hook)) if adhoc.is_some() && !camera && !window && matches!(args, ["capture", _] | ["select", ..]) => {
            let a = adhoc.as_ref().ok_or("no ad hoc recording")?;
            if settings.adhoc_minutes.is_none() {
                return Err("media.toml no longer grants ad hoc recordings (adhoc_minutes)".into());
            }
            if stopped(state, place, event)? {
                return Err(format!("recording of {event} was stopped (cpt capture-audio stop or done)").into());
            }
            if a.rule.is_some() {
                let minutes = a.minutes();
                (hook.adhoc_goes_on)(event, minutes)?;
                rule_check = Some(Box::new(move || (hook.adhoc_goes_on)(event, minutes)));
            }
            ruled = Some(RuleStart { by: a.by.clone(), rule: a.rule.clone(), fresh: false, lead: 0, overrun: 0, policy_sha256: None });
            synthesized = a.grant(event);
            &synthesized
        }
        (None, Some(hook)) if !camera && !window && matches!(args, ["capture", _]) => {
            if !settings.rule_record {
                return Err("no recording grant for this event, and media.toml gives no standing grant for rules (rule_record = true)".into());
            }
            if stopped(state, place, event)? {
                return Err(format!("recording of {event} was stopped (cpt capture-audio stop or done); it stays stopped until the event is over").into());
            }
            // Held to its start row (see `starts_lock`).
            let _lock = starts_lock(state)?;
            if let Some((other, until)) = running_now(state, place, &settings.grants, event, crate::clock::now_unix(), false)? {
                return Err(format!(
                    "the ad hoc recording {other} runs until {}: stop it (cpt capture-audio done {other}) first",
                    crate::clock::rfc3339(until)
                )
                .into());
            }
            let calendared = crate::agenda_in::calendared(&place.root, state, &place.compartment, event)?;
            // Two events are never one recording: a lead starts only once the event
            // before it is over (as scheduled, and as recorded), an overrun stops at the
            // next one's scheduled start. Refused before deciding, so no rule decides early.
            let floor = calendared
                .start_unix
                .min(calendared.before_end.into_iter().chain(recorded_until_before(place, event, calendared.start_unix)?).max().unwrap_or(i64::MIN));
            if crate::clock::now_unix() < floor {
                return Err(format!(
                    "the event before it is scheduled or recorded until {}: this one is not recorded before then",
                    crate::clock::rfc3339(floor)
                )
                .into());
            }
            // A span no recording can have is refused before deciding: a rule's decision
            // (and `daily`) is never spent on an event that cannot be recorded.
            let most = 12 * 3600 - i64::from(crate::autonomy::RECORD_LEAD_MAX + crate::autonomy::RECORD_OVERRUN_MAX) * 60;
            if calendared.end_unix <= calendared.start_unix || calendared.end_unix - calendared.start_unix > most {
                return Err(format!(
                    "the calendar gives {event} a span cpt does not record ({} to {}): it must end after it starts and last at most {} h {} min",
                    crate::clock::rfc3339(calendared.start_unix),
                    crate::clock::rfc3339(calendared.end_unix),
                    most / 3600,
                    most % 3600 / 60
                )
                .into());
            }
            let start = (hook.start)(event, &calendared)?;
            let ceiling = calendared.after_start.map_or(i64::MAX, |next| next.max(calendared.end_unix));
            synthesized = Grant {
                event: event.into(),
                start_unix: (calendared.start_unix - start.lead).max(floor),
                end_unix: (calendared.end_unix + start.overrun).min(ceiling),
                camera: false,
                camera_video: false,
                window_video: false,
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
                    &json!({"tool":"cpt capture-audio","access":"capture","event":"capture-record-start","event_id":event,
                    "compartment":place.compartment,"entry":calendared.entry,"calendar":calendared.source,
                    "scheduled_start":calendared.start_unix,"scheduled_end":calendared.end_unix,"from":synthesized.start_unix,"until":synthesized.end_unix,
                    "rule":start.rule,"by":start.by,"policy_sha256":start.policy_sha256,"registration_sha256":reg.sha256}),
                )?;
            }
            if start.rule.is_some() {
                rule_check = Some(Box::new(move || (hook.goes_on)(event, &calendared)));
            }
            ruled = Some(start);
            &synthesized
        }
        // The evidence of an ad hoc recording: while the person's ad hoc grant stands, for
        // the span its start row says.
        (None, _) if matches!(args, ["evidence", _]) && settings.adhoc_minutes.is_some() && adhoc.is_some() => {
            synthesized = adhoc.as_ref().ok_or("no ad hoc recording")?.grant(event);
            &synthesized
        }
        // The evidence of an event started without a grant of its own: only while the
        // person's standing grant stands, and only for the span the verified audit log says
        // its start (person or live rule) recorded.
        (None, _) if matches!(args, ["evidence", _]) && settings.rule_record => {
            let (start_unix, end_unix, _) =
                record_started(place, event)?.ok_or("no recording grant for this event, and no recording of it was started under the standing grant")?;
            synthesized = Grant {
                event: event.into(),
                start_unix,
                end_unix,
                camera: false,
                camera_video: false,
                window_video: false,
                window: None,
                stream: false,
                playback: false,
                stream_tail_seconds: None,
                destinations: Vec::new(),
                replay_files: Vec::new(),
            };
            &synthesized
        }
        // Screenshots of an event without a grant of its own: only while the recording
        // started under the standing grant runs, and of one a rule started only when the
        // person's [screen] says rule_screenshots = true (the rule's grant is audio only).
        (None, _) if matches!(args, ["screen", ..]) && settings.rule_record => {
            let (start_unix, end_unix, rule) =
                record_started(place, event)?.ok_or("no recording grant for this event, and no recording of it was started under the standing grant")?;
            if let Some(rule) = &rule {
                if !settings.screen.as_ref().is_some_and(|s| s.rule_screenshots) {
                    return Err(format!(
                        "rule {rule} started this recording, and media.toml does not let rules' recordings take screenshots ([screen] rule_screenshots = true)"
                    )
                    .into());
                }
                let hook = hook.ok_or("only cpt capture-audio decides whether a rule's recording goes on")?;
                let calendared = crate::agenda_in::calendared(&place.root, state, &place.compartment, event)?;
                (hook.goes_on)(event, &calendared)?;
                screen_rule = Some(rule.clone());
            }
            synthesized = Grant {
                event: event.into(),
                start_unix,
                end_unix,
                camera: false,
                camera_video: false,
                window_video: false,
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
        let target = grant.window.as_ref().ok_or("this event does not have a window grant")?;
        if [&target.app, &target.title].iter().any(|text| text.trim().is_empty() || text.len() > 1024 || text.chars().any(char::is_control)) {
            return Err("window grant requires an exact app and title".into());
        }
        Some(target)
    } else {
        None
    };
    if let ["capture", _, "--window", start, end, ..] = args {
        if start.parse::<i64>().ok() != Some(grant.start_unix) || end.parse::<i64>().ok() != Some(grant.end_unix) {
            return Err("calendar window does not match the approved recording grant".into());
        }
    }
    if grants.next().is_some()
        || grant.start_unix < 0
        || grant.end_unix <= grant.start_unix
        || grant.end_unix - grant.start_unix > i64::from(cpt_adapter::driver::media::LIVE_SECONDS_MAX)
    {
        return Err("an event requires a unique recording grant of at most 12 hours".into());
    }
    if matches!(args, ["evidence", _]) {
        return capture_evidence(place, grant, &settings, None);
    }
    if let ["screen", _, options @ ..] = args {
        return Ok(screen(config, state, place, &reg.sha256, grant, &settings, options, screen_rule.as_deref())?);
    }

    if playing && (camera || !grant.playback) {
        return Err("this event does not have an audio playback grant".into());
    }
    if (streaming || stream_probe || (checking && replay.is_none())) && (camera || !grant.stream) {
        return Err("this event does not have an audio stream grant (set stream = true on its grant)".into());
    }
    let stream_tail = grant.stream_tail_seconds.unwrap_or(2);
    if (streaming || (checking && replay.is_none()))
        && grant.stream_tail_seconds.is_some()
        && !(2..(grant.end_unix - grant.start_unix) as u32).contains(&stream_tail)
    {
        return Err("stream_tail_seconds must be at least 2 and shorter than the event grant".into());
    }
    if camera && !grant.camera {
        return Err("this event does not have a camera grant (set camera = true on its grant)".into());
    }
    if recording.is_some() && !(if camera { grant.camera_video } else { grant.window_video }) {
        return Err(format!("continuous recording requires {}_video = true on this event grant", if camera { "camera" } else { "window" }).into());
    }
    let destination_allowed = |label: &crate::label::Label| {
        destination.is_none_or(|host| {
            valid_destination(host) && grant.destinations.iter().any(|allowed| allowed == host) && label.allow.iter().any(|allowed| allowed == host)
        })
    };
    if !destination_allowed(&label) {
        return Err("audio destination must be an exact host allowed by both the event and compartment".into());
    }
    let identity = serde_json::to_vec(&(&place.root, &place.compartment, event)).map_err(|e| e.to_string())?;
    let tag = if camera {
        "-camera"
    } else if native_selection || native_stream || stream_probe || (native && checking) {
        "-cpal"
    } else {
        ""
    };
    let selection_path = state.join("capture-audio").join(format!("{}{tag}.json", audit::sha256_hex(&identity)));
    let load_selection = || -> Result<Option<Selection>, crate::CptError> {
        Ok(match std::fs::read(&selection_path) {
            Ok(bytes) => {
                let selection: Selection = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if selection.registration != reg.sha256 {
                    return Err("recording registration changed; select the devices again".into());
                }
                Some(selection)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string().into()),
        })
    };
    if checking {
        let now = crate::clock::now_unix();
        let operation = if replay.is_some() { crate::capture_io::REPLAY } else { crate::capture_io::LIVE };
        let mut replay_file = None;
        if let Some(file) = replay {
            let relative = file.strip_prefix(&place.dir).map_err(|_| "replay file is outside the registered compartment")?;
            if camera
                || !relative.starts_with("work")
                || !relative.components().all(|part| matches!(part, std::path::Component::Normal(_)))
                || !grant.replay_files.iter().any(|allowed| allowed == relative)
                || file.canonicalize().map_err(|error| error.to_string())? != file
                || !file.is_file()
            {
                return Err("replay file must be explicitly authorized under the compartment work directory".into());
            }
            let from = crate::locate::locate(file, &place.dir)?;
            if from.location.root() != Some(place.root.as_path()) || from.location.compartment() != Some(&place.compartment) {
                return Err("replay file belongs to a different compartment".into());
            }
            replay_file = Some(relative.to_string_lossy().into_owned());
        }
        // Only saved files are split at recording boundaries. A live invocation
        // remains bound to the original event, registration and destination.
        let (slot, expires) = event_window(grant, now)?;
        if crate::autonomy::held(state, &[format!("compartment:{}", place.compartment)])?.is_some() {
            return Err("the recording compartment is held".into());
        }
        if replay.is_none() {
            if stopped(state, place, event)? {
                return Err("this audio event was stopped".into());
            }
            if requested_invocation.is_none() && expires - now <= i64::from(stream_tail) {
                return Err("the authorized audio stream is ending".into());
            }
        }
        let beginning = matches!(args.first(), Some(&"begin-stream") | Some(&"begin-replay"));
        let mut invocation = if beginning {
            Some(crate::capture_io::open(
                state,
                &place.root,
                place.compartment.as_str(),
                event,
                operation,
                destination,
                replay_file.as_deref(),
                slot,
                expires,
                &reg.sha256,
            )?)
        } else if let Some(id) = requested_invocation {
            Some(crate::capture_io::validate(
                state,
                &place.root,
                place.compartment.as_str(),
                event,
                operation,
                destination,
                replay_file.as_deref(),
                true,
                slot,
                expires,
                &reg.sha256,
                id,
            )?)
        } else {
            None
        };
        if beginning {
            if let Some(opened) = invocation.as_ref() {
                if args.first() == Some(&"begin-replay") {
                    let relative = replay_file.as_deref().ok_or("a replay invocation needs its file")?;
                    audit::append(
                        &place.root,
                        &json!({
                            "tool":"cpt capture-audio", "access":"send", "event":"capture-replay-start",
                            "event_id":event,"compartment":place.compartment,"destination":destination,
                            "file":relative,"registration_sha256":reg.sha256,"invocation":opened.id,
                            "operation":operation,"slot":slot,"expires":expires,
                        }),
                    )?;
                } else {
                    audit::append(
                        &place.root,
                        &json!({
                            "tool":"cpt capture-audio", "access":"send", "event":"capture-io-begin",
                            "event_id":event,"compartment":place.compartment,"destination":destination,
                            "invocation":opened.id,"operation":operation,"slot":slot,"expires":expires,
                            "registration_sha256":reg.sha256,
                        }),
                    )?;
                }
            }
        }
        let mut response = json!({"event":event,"destination":destination,"authorized":true,
            "slot":slot,"expires":expires,"registration_sha256":reg.sha256});
        if replay.is_none() {
            response["remaining_seconds"] = json!(expires - now);
            response["stream_input"] = json!(backend.stream_input);
            response["stream_tail_seconds"] = json!(stream_tail);
            response["playback_granted"] = json!(grant.playback);
            response["playback_backend"] = json!(backend.playback_output.backend_name());
            if let ["check-stream", _, "--track", track] = args {
                let selection = load_selection()?.ok_or(if native {
                    "select CPAL inputs with capture-audio select <event> --stream <mic> [<loopback>]"
                } else {
                    "select both audio devices with capture-audio select <event> <mic> <loopback>"
                })?;
                let inputs = if native { devices()?.native_inputs()? } else { devices()?.devices(false)? };
                if *track != "loopback" {
                    select(&inputs, selection.microphone.as_ref().ok_or("select a microphone for this event")?)?;
                }
                if *track == "loopback" || (*track == "auto" && !native) {
                    select(&inputs, selection.loopback.as_ref().ok_or("select a loopback input for this event")?)?;
                }
            }
        }
        if let Some(opened) = invocation.take() {
            response["invocation"] = json!(opened.id);
        }
        return Ok(response);
    }
    let tool = if window {
        "cpt capture-window"
    } else if camera {
        "cpt capture-camera"
    } else {
        "cpt capture-audio"
    };
    let lock_dir = state.join("capture-audio");
    platform::create_private_dir(&lock_dir).map_err(|e| format!("{}: {e}", lock_dir.display()))?;
    if let Some(options) = selection_options {
        if crate::clock::now_unix() >= grant.end_unix {
            return Err("the recording grant has already ended".into());
        }
        let inputs = if native_selection { devices()?.native_inputs()? } else { devices()?.devices(camera)? };
        let mut selected = Selection { registration: reg.sha256.clone(), microphone: None, loopback: None, camera: None };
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
        } else if native_selection {
            match options {
                ["--stream", mic] => {
                    let selector = selector_from_text(mic)?;
                    select(&inputs, &selector)?;
                    selected.microphone = Some(selector);
                }
                ["--stream", mic, monitor] => {
                    let (a, b) = choose(&inputs, &[mic, monitor])?;
                    selected.microphone = Some(a);
                    selected.loopback = Some(b);
                }
                _ => return Err("expected select <event-id> --stream <microphone> [<loopback>]".into()),
            }
            // Bind to the UID even when the person entered a unique label.
            for selector in [&mut selected.microphone, &mut selected.loopback].into_iter().flatten() {
                *selector = selector_from_text(&selector_text(select(&inputs, selector)?))?;
            }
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
            &json!({"tool":tool,"event":"capture-device-selected",
            "event_id":event,"compartment":place.compartment,"selection_sha256":audit::sha256_hex(&serde_json::to_vec(&value).map_err(|e| e.to_string())?)}),
        )?;
        crate::channel::write_json(&selection_path, &value)?;
        return Ok(response);
    }
    let lock_name = if playing {
        "playback.lock"
    } else if camera {
        "camera.lock"
    } else if window {
        "window.lock"
    } else {
        "capture.lock"
    };
    let Some(_lock) = platform::try_lock_file(&lock_dir.join(lock_name))? else {
        if recording.is_some() {
            return Err(format!("{} is busy. Wait for the current capture to finish", if camera { "camera" } else { "window capture" }).into());
        }
        if streaming || playing {
            return Err("audio device is busy".into());
        }
        return Ok(json!({"event":event,"status":"busy","usable":false}));
    };
    let now = crate::clock::now_unix();
    let (slot, end) =
        if streaming || playing || stream_probe || recording.is_some() { event_window(grant, now)? } else { limit(grant, settings.segment_seconds, now)? };
    if after_window.is_some_and(|confirmed| confirmed != slot) {
        return Ok(json!({"event":event,"status":"window-not-confirmed","slot":slot}));
    }
    if let Some((expected_slot, expected_end, expected_registration, _)) = expected_authorization {
        if (expected_slot, expected_end, expected_registration) != (slot, end, reg.sha256.as_str()) {
            return Err("capture authorization changed before the device opened".into());
        }
    }
    let continuous_invocation = expected_authorization.and_then(|(_, _, _, invocation)| invocation).map(str::to_owned);
    if let Some(id) = &continuous_invocation {
        crate::capture_io::validate(
            state,
            &place.root,
            place.compartment.as_str(),
            event,
            crate::capture_io::LIVE,
            destination,
            None,
            streaming,
            slot,
            end,
            &reg.sha256,
            id,
        )?;
    }
    let targets = if probe || streaming || playing || recording.is_some() {
        None
    } else {
        let directory = output_directory(place, &settings.output)?;
        let names: Vec<(Option<&str>, String)> = if camera {
            vec![(None, Artifact::Camera.file_name(event, slot, None))]
        } else if window {
            vec![(None, Artifact::Window.file_name(event, slot, None))]
        } else if settings.tracks == Tracks::Split {
            TRACKS.map(|track| (Some(track), Artifact::Audio.file_name(event, slot, Some(track)))).into()
        } else {
            vec![(None, Artifact::Audio.file_name(event, slot, None))]
        };
        let targets: Vec<_> = names.into_iter().map(|(track, name)| (track, directory.join(name))).collect();
        if targets.iter().any(|(_, target)| target.symlink_metadata().is_ok()) {
            return Ok(json!({"event":event,"status":"already-present","slot":slot}));
        }

        Some(targets)
    };
    let target = targets.as_ref().map(|targets| targets[0].1.clone());

    let chosen = if window || playing { None } else { load_selection()? };
    if crate::autonomy::held(state, &[format!("compartment:{}", place.compartment)])?.is_some() {
        return Err("the recording compartment is held".into());
    }
    if stopped(state, place, event)? {
        return Err(format!("recording of {event} was stopped (cpt capture-audio stop or done); it stays stopped until the event is over").into());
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
    let rule_checked = std::cell::Cell::new(None::<std::time::Instant>);
    // What keeps a segment authorized while it runs. A stop (`cpt capture-audio stop` or
    // `done`) is not among them: it closes the segment, keeping what it recorded until then.
    let running = || -> Result<(), String> {
        let current = crate::locate::locate(&place.dir, &place.dir)?;
        if current.location.root() != Some(place.root.as_path()) {
            return Err("capture tree changed".into());
        }
        let crate::locate::Location::Compartment { label, .. } = current.location else {
            return Err("capture compartment is unavailable".into());
        };
        if !crate::expiry::open_now(&place.root, &label)?
            || label.compartment != place.compartment
            || !destination_allowed(&label)
            || !(slot..end).contains(&crate::clock::now_unix())
            || crate::autonomy::held(state, &scope)?.is_some()
            || store::registered(config, "media")?.sha256 != reg.sha256
        {
            return Err("capture authorization expired or was revoked".into());
        }
        if let Some(id) = &continuous_invocation {
            crate::capture_io::validate(
                state,
                &place.root,
                place.compartment.as_str(),
                event,
                crate::capture_io::LIVE,
                destination,
                None,
                streaming,
                slot,
                end,
                &reg.sha256,
                id,
            )
            .map_err(|_| "capture authorization expired or was revoked".to_owned())?;
        }
        if let Some(check) = &rule_check {
            if rule_checked.get().is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                check()?;
                rule_checked.set(Some(std::time::Instant::now()));
            }
        }
        Ok(())
    };
    let authorize = || -> Result<(), String> {
        running()?;
        if stopped(state, place, event)? {
            return Err("capture authorization expired or was revoked".into());
        }
        Ok(())
    };
    authorize()?;
    if after_window.is_some() {
        let expected = grant.window.as_ref().ok_or("this event does not have a window grant")?;
        let evidence = capture_evidence(place, grant, &settings, Some((slot, &reg.sha256)))?;
        let verified = evidence["artifacts"].as_array().is_some_and(|artifacts| artifacts.iter().any(|artifact| artifact["status"] == "verified"));
        if !verified
            || !crate::seam::snapshot::confirm_front_window(
                &expected.app,
                &expected.title,
                Duration::from_secs(((end - crate::clock::now_unix()).max(1) as u64).min(3)),
                &authorize,
            )?
        {
            return Ok(json!({"event":event,"status":"window-not-confirmed","slot":slot}));
        }
        authorize()?;
    }
    if let Some(seconds) = recording {
        let devices = crate::seam::media::CaptureDevices::video(config, seams.media.as_ref(), &programs, camera)?;
        let selected = chosen.as_ref().and_then(|choice| choice.camera.as_ref());
        let context = video::Recording {
            place,
            grant,
            settings: &settings,
            registration: &reg.sha256,
            devices: &devices,
            window: window_target.map(|target| seams.here("app-window").map(|b| (target, b))).transpose()?,
            camera: selected,
            tool,
        };
        return context.record(seconds, &running, &|| stopped(state, place, event));
    }
    let mut start_row = json!({"tool":tool,"access":if playing {"play"} else {"capture"},"event":if playing {"capture-audio-play-start"} else if streaming {"capture-audio-stream-start"} else if probe {"capture-device-probe-start"} else if camera {"capture-camera-start"} else if window {"capture-window-start"} else {"capture-audio-start"},
        "event_id":event,"compartment":place.compartment,"slot":slot,"expires":end,"registration_sha256":reg.sha256,"destination":destination});
    if let Some(start) = &ruled {
        start_row["by"] = json!(start.by);
        start_row["rule"] = json!(start.rule);
    }
    if let Some(id) = &continuous_invocation {
        start_row["invocation"] = json!(id);
    }
    audit::append(&place.root, &start_row)?;
    if let (Some(hook), Some(RuleStart { rule: Some(rule), .. })) = (hook, &ruled) {
        *hook.started.borrow_mut() = Some(rule.clone());
    }

    let budget = end - crate::clock::now_unix();
    if budget < if playing { 1 } else { 3 } {
        return Err("the authorized recording segment is ending".into());
    }
    if streaming || playing || stream_probe {
        let mut capture = None;
        let devices = devices()?;
        authorize()?;
        let remaining = end - crate::clock::now_unix();
        let mut playback = None;
        let result = if playing {
            if remaining <= 0 {
                return Err("the authorized audio playback is ending".into());
            }
            devices.play_with(&backend.playback_output, remaining as u32, controlled_playback, matches!(args, ["play-metered", _]), authorize).map(
                |(frames, report)| {
                    playback = report;
                    frames
                },
            )
        } else {
            (|| -> Result<usize, String> {
                let inputs = if native { devices.native_inputs()? } else { devices.devices(false)? };
                let choice = chosen.as_ref().ok_or(if native {
                    "select CPAL inputs with capture-audio select <event-id> --stream <microphone> [<loopback>]"
                } else {
                    "select both audio devices for this event first"
                })?;
                authorize()?;
                let seconds = if stream_probe { 1 } else { end - crate::clock::now_unix() - i64::from(stream_tail) };
                if seconds <= 0 {
                    return Err("the authorized audio stream is ending".into());
                }
                let input = |track| {
                    let selector = if track == "loopback" { &choice.loopback } else { &choice.microphone };
                    let missing = if native && track == "loopback" {
                        "no loopback selected. Use stream-mono <event-id> microphone or select <event-id> --stream <mic> <loopback>"
                    } else {
                        "no input selected for the requested track"
                    };
                    select(&inputs, selector.as_ref().ok_or(missing)?)
                };
                let first = input(mono.unwrap_or("microphone"))?;
                let second = if mono.is_none() && (!stream_probe || choice.loopback.is_some()) { Some(input("loopback")?) } else { None };
                devices.stream_selected(native, first, second, seconds as u32, stream_probe, authorize).map(|(frames, stats)| {
                    capture = stats;
                    frames
                })
            })()
        };
        if stream_probe {
            authorize()?;
            let mut report = match result {
                Ok(frames) => {
                    let mut details = capture.ok_or("missing input statistics")?;
                    let mut usable = true;
                    for (i, label) in ["microphone", "loopback"].into_iter().enumerate() {
                        if let Some(peak) = details["tracks"][i]["peak_pcm"].as_u64() {
                            details["peak_pcm"][label] = json!(peak);
                            details["signal_detected"][label] = json!(peak > 0);
                            usable &= peak > 0;
                        }
                    }
                    details["frames"] = json!(frames);
                    details["usable"] = json!(usable);
                    details["status"] = json!(if usable { "ready" } else { "no-signal" });
                    details
                }
                Err(reason) => json!({"status":"unavailable","usable":false,"reason":reason}),
            };
            report["event"] = json!(event);
            report["slot"] = json!(slot);
            audit::append(
                &place.root,
                &json!({"tool":tool,"access":"capture","event":"capture-device-probe",
                "event_id":event,"compartment":place.compartment,"slot":slot,"status":report["status"],"saved":false,"stream_input":"cpal"}),
            )?;
            return Ok(report);
        }
        let mut row = json!({
                "tool": tool, "access": if playing {"play"} else {"capture"}, "event": if playing {"capture-audio-play-end"} else {"capture-audio-stream-end"},
                "event_id": event, "compartment": place.compartment, "ok": result.is_ok(),
                "frames": result.as_ref().ok(), "input_track": mono, "invocation": continuous_invocation,
        });
        if streaming {
            row["stream_input"] = json!(backend.stream_input);
        }
        if let Some(stats) = capture {
            row["capture"] = stats;
        }
        if let Err(error) = &result {
            row["failure"] = json!(match error.as_str() {
                "CPAL input device failed"
                | "CPAL input queue overflow"
                | "CPAL input stalled"
                | "CPAL output consumer stalled"
                | "CPAL input start skew exceeds buffer"
                | "capture authorization expired or was revoked" => error.as_str(),
                _ => "stream failed",
            });
        }
        if let Some(report) = &playback {
            row["playback"] = report.clone();
        }
        audit::append(&place.root, &row)?;
        let mut report = json!({"frames": result?});
        if let Some(stats) = playback {
            report["playback"] = stats;
        }
        return Ok(report);
    }
    let timeout = Duration::from_secs((budget - 1) as u64);
    if let Some(expected) = window_target {
        let shot = crate::seam::snapshot::capture_front_window(&expected.app, &expected.title, timeout.min(Duration::from_secs(6)), &authorize)?;
        let Some(shot) = shot else {
            return Ok(json!({"event":event,"status":"window-mismatch","slot":slot}));
        };
        authorize()?;
        if shot.ext != "png" {
            return Err("app window capture was not a PNG".into());
        }
        let target = target.ok_or("missing capture destination")?;
        let hash = audit::sha256_hex(&shot.bytes);
        platform::publish_new_work_file(&place.root, &target, &shot.bytes).map_err(|e| e.to_string())?;
        audit::append(
            &place.root,
            &json!({"tool":"cpt capture-window","access":"write","event":Artifact::Window.event(),
            "event_id":event,"compartment":place.compartment,"slot":slot,"path":target,"sha256":hash,
            "registration_sha256":reg.sha256}),
        )?;
        return Ok(json!({"event":event,"status":"recorded","slot":slot,"path":target,"sha256":hash}));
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
            let selector = chosen.as_ref().and_then(|choice| choice.camera.as_ref()).ok_or("select the camera for this event first")?;
            let source = select(&inputs, selector)?;
            let jpeg = devices.frame(source, settings.camera_fps, timeout.min(Duration::from_secs(8)), authorize)?;
            Ok((vec![(None, jpeg)], json!({"input":source.label,"format":"jpeg","frame_received":true})))
        } else {
            let (microphone, monitor) =
                if let Some(choice) = &chosen { (&choice.microphone, &choice.loopback) } else { (&settings.microphone, &settings.loopback) };
            let mic = select(&inputs, microphone.as_ref().ok_or("select the microphone for this event first")?)?;
            let loopback = select(&inputs, monitor.as_ref().ok_or("select the speaker/loopback input for this event first")?)?;
            let seconds = if probe { (budget - 2).min(2) as u32 } else { (budget - 2) as u32 };
            let capture_timeout = if probe { timeout.min(Duration::from_secs(6)) } else { timeout };
            let requested = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|error| error.to_string())?;
            if !(slot..end).contains(&(requested.as_secs() as i64)) {
                return Err("capture request fell outside the approved recording slot".into());
            }
            let requested_ms = requested.as_millis();
            let expected_bytes = seconds as usize * BYTES_PER_SECOND;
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
                            &json!({"tool":tool,"access":"capture","event":"capture-audio-keep-awake","event_id":event,
                            "compartment":place.compartment,"slot":slot,"on":on.is_some(),"status":status}),
                        )?;
                        on
                    }
                    None => None,
                };
                let pcm = devices.capture(mic, loopback, seconds, expected_bytes, capture_timeout, running, || stopped(state, place, event));
                if awake.is_some() {
                    drop(awake);
                    audit::append(
                        &place.root,
                        &json!({"tool":tool,"access":"capture","event":"capture-audio-keep-awake","event_id":event,
                        "compartment":place.compartment,"slot":slot,"on":false,"status":"off"}),
                    )?;
                }
                pcm?
            };
            // Closed early by a stop: what it recorded until then, in whole frames.
            let closed = !probe && pcm.len() < expected_bytes && stopped(state, place, event)?;
            if !probe && !closed && pcm.len() != expected_bytes {
                return Err("audio capture ended before the planned PCM length".into());
            }
            let pcm = Stereo::new(&pcm, closed)?;
            if closed && pcm.frames() == 0 {
                return Ok((Vec::new(), json!({"frames":0,"closed_early":true})));
            }
            let files: Files = if settings.tracks == Tracks::Split && !probe {
                let [mic_wav, loopback_wav] = pcm.split_wavs()?;
                vec![(Some(TRACKS[0]), mic_wav), (Some(TRACKS[1]), loopback_wav)]
            } else {
                vec![(None, pcm.wav()?)]
            };
            let (mic_peak, loopback_peak) = pcm.peaks();
            let mut details = json!({"frames":pcm.frames(),"capture_requested_unix_ms":requested_ms,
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
                let microphone_signal = details["peak_pcm"]["microphone"].as_u64().is_some_and(|peak| peak > 0);
                let loopback_signal = details["peak_pcm"]["loopback"].as_u64().is_some_and(|peak| peak > 0);
                let usable = camera || (microphone_signal && loopback_signal);
                if !camera {
                    details["signal_detected"] = json!({"microphone":microphone_signal,"loopback":loopback_signal});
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
            &json!({"tool":tool,"access":"capture","event":"capture-device-probe",
            "event_id":event,"compartment":place.compartment,"slot":slot,"status":report["status"],"saved":false}),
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
        let mut row = json!({"tool":tool,"access":"write","event":if camera {Artifact::Camera} else {Artifact::Audio}.event(),
            "event_id":event,"compartment":place.compartment,"slot":slot,"path":target,"sha256":hash});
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

/// `cpt capture-audio screen <event> [--app <id>] [--title <text>]`: one picture of the
/// event's window, in front or not, through the `app-window` seam, once per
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
    let shots = settings.screen.as_ref().ok_or("media.toml takes no screenshots: [screen] apps = [\"<app id>\"] names the apps whose windows may be taken")?;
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
        return Err(format!("{app:?} is not among the apps whose windows media.toml lets cpt take ([screen] apps)"));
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
            return Err(format!("recording of {event} was stopped (cpt capture-audio stop or done); it stays stopped until the event is over"));
        }
        if crate::clock::now_unix() >= grant.end_unix || store::registered(config, "media")?.sha256 != registration {
            return Err("capture authorization expired or was revoked".into());
        }
        Ok(())
    };
    authorize()?;
    let lock_dir = state.join("capture-audio");
    platform::create_private_dir(&lock_dir).map_err(|e| format!("{}: {e}", lock_dir.display()))?;
    let Some(_lock) = platform::try_lock_file(&lock_dir.join("screen.lock"))? else {
        return Ok(json!({"event":event,"status":"busy","slot":slot}));
    };
    let history = ScreenHistory::replay(&capture_log(place, Some(&grant.event))?, grant.start_unix..grant.end_unix, slot)?;
    if history.already_taken {
        return Ok(json!({"event":event,"status":"already-taken","slot":slot}));
    }
    let directory = output_directory(place, &settings.output)?;
    let target = directory.join(Artifact::Screen.file_name(event, slot, None));
    if target.symlink_metadata().is_ok() {
        return Ok(json!({"event":event,"status":"already-present","slot":slot}));
    }
    let wanted = audit::sha256_hex(title.as_bytes());
    audit::append(
        &place.root,
        &json!({"tool":"cpt capture-audio","access":"capture","event":"capture-screen-start","event_id":event,"any_window":any_window,
        "compartment":place.compartment,"slot":slot,"app":app,"title_sha256":wanted,"rule":rule,"registration_sha256":registration}),
    )?;
    // The window is taken inside the grant: the backend is stopped at its end (a shot taken
    // after it would be dropped below, but the screen would have been read).
    let left = grant.end_unix - crate::clock::now_unix();
    if left < 1 {
        return Err("capture authorization expired or was revoked".into());
    }
    let Some(shot) = crate::seam::snapshot::capture_app_window(app, title, Duration::from_secs(left.min(15) as u64), &authorize)? else {
        return Ok(json!({"event":event,"status":"window-mismatch","slot":slot}));
    };
    authorize()?;
    let fingerprint = cpt_document::image_fingerprint(&shot.bytes)?;
    let hash = audit::sha256_hex(&shot.bytes);
    let mut row = json!({"tool":"cpt capture-audio","event_id":event,"compartment":place.compartment,"slot":slot,
        "sha256":hash,"fingerprint":format!("{fingerprint:016x}"),"captured_unix":now,"app":app,
        "title_sha256":shot.window.as_ref().map(|w| audit::sha256_hex(w.title.as_bytes())),"rule":rule,"registration_sha256":registration});
    if let Some((kept_slot, distance)) = history.duplicate(fingerprint, shots.dedupe_distance) {
        row["access"] = json!("capture");
        row["event"] = json!("capture-screen-skipped");
        row["distance"] = json!(distance);
        row["same_as_slot"] = json!(kept_slot);
        audit::append(&place.root, &row)?;
        return Ok(json!({"event":event,"status":"unchanged","slot":slot,"same_as_slot":kept_slot,"distance":distance}));
    }
    authorize()?;
    platform::publish_new_work_file(&place.root, &target, &shot.bytes).map_err(|e| e.to_string())?;
    row["access"] = json!("write");
    row["event"] = json!(Artifact::Screen.event());
    row["path"] = json!(target);
    audit::append(&place.root, &row)?;
    Ok(json!({"event":event,"status":"recorded","slot":slot,"path":target,"sha256":hash,"captured_unix":now,"any_window":any_window}))
}

/// The lines `cpt capture-audio` wrote for this compartment's events (of `event`, or of
/// all), oldest first. From the audit log's index, which checks each line's chain as it
/// takes it in: what the person's own `cpt audit verify` would trust, without reading the
/// whole log again on every segment and screenshot.
fn capture_log(place: &work::Place, event: Option<&str>) -> Result<Vec<Value>, String> {
    crate::index::load(&place.root)?.captures(place.compartment.as_str(), event)
}

/// Remove what this compartment's events recorded longer ago than the person's
/// `keep_days`: only files cpt wrote (a `capture-*-recorded` line names them), only in the
/// recording folder, each removal audited (`capture-artifact-expired`: path, SHA-256, slot).
/// Nothing without `keep_days`. A file already gone is passed over.
fn expire(place: &work::Place, settings: &Settings, now: i64) -> Result<Value, String> {
    let Some(days) = settings.keep_days else {
        return Ok(json!({"status":"kept","removed":[],"why":"media.toml names no keep_days: what was recorded is kept"}));
    };
    let directory = output_directory(place, &settings.output)?;
    let before = now - i64::from(days) * 86_400;
    let mut removed = Vec::new();
    for row in capture_log(place, None)? {
        let recorded = row["event"].as_str().is_some_and(|e| e.starts_with("capture-") && e.ends_with("-recorded"));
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
            &json!({"tool":"cpt capture-audio","access":"write","event":"capture-artifact-expired","event_id":row["event_id"],"compartment":place.compartment,
                "slot":slot,"path":path,"sha256":row["sha256"],"keep_days":days}),
        )?;
        removed.push(json!({"event_id":row["event_id"],"slot":slot,"path":path}));
    }
    Ok(json!({"status":"expired","keep_days":days,"before_unix":before,"removed":removed}))
}

/// What a capture writes: each kind of file, the audit event that records it, and how its
/// file is named. The one table of these names: the writers and the check of what a grant
/// covers both read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Artifact {
    Audio,
    Window,
    Camera,
    CameraVideo,
    WindowVideo,
    Screen,
}

/// The tracks of a split recording.
const TRACKS: [&str; 2] = ["mic", "loopback"];

impl Artifact {
    const ALL: [Artifact; 6] = [Artifact::Audio, Artifact::Window, Artifact::Camera, Artifact::CameraVideo, Artifact::WindowVideo, Artifact::Screen];

    /// Its audit event, its kind, and the end of its file's name.
    const fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Artifact::Audio => ("capture-audio-recorded", "audio", ".wav"),
            Artifact::Window => ("capture-window-recorded", "window", "-window.png"),
            Artifact::Camera => ("capture-camera-recorded", "camera", "-camera.jpg"),
            Artifact::CameraVideo => ("capture-camera-video-recorded", "camera-video", "-camera-video.mp4"),
            Artifact::WindowVideo => ("capture-window-video-recorded", "window-video", "-window-video.mp4"),
            Artifact::Screen => ("capture-screen-recorded", "screen", "-screen.png"),
        }
    }

    /// The audit event that records a file of this kind.
    pub(crate) const fn event(self) -> &'static str {
        self.names().0
    }

    pub(crate) const fn kind(self) -> &'static str {
        self.names().1
    }

    /// The kind an audit event records, if it records a capture's file.
    pub(crate) fn of_event(event: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.event() == event)
    }

    /// The file's name: `<event id>-<slot>[-<track>]<end>`; only audio has tracks.
    pub(crate) fn file_name(self, event: &str, slot: impl std::fmt::Display, track: Option<&str>) -> String {
        match track {
            Some(t) => format!("{event}-{slot}-{t}{}", self.names().2),
            None => format!("{event}-{slot}{}", self.names().2),
        }
    }
}

/// The recording folder (`output`, under work/, no link, in this compartment).
fn output_directory(place: &work::Place, relative: &Path) -> Result<PathBuf, crate::CptError> {
    if !relative.starts_with("work") || !relative.components().all(|p| matches!(p, std::path::Component::Normal(_))) {
        return Err("output must be an existing directory under work/".into());
    }
    let directory = place.dir.join(relative);
    if directory.canonicalize().map_err(|e| format!("{}: {e}", directory.display()))? != directory || !directory.is_dir() {
        return Err(crate::CptError::refused("the recording directory may not traverse a link"));
    }
    let at = crate::locate::locate(&directory, &place.dir)?;
    if at.location.compartment() != Some(&place.compartment) || at.location.root() != Some(place.root.as_path()) {
        return Err("the recording directory must stay in the registered compartment".into());
    }
    Ok(directory)
}

/// The span the last `capture-record-start` of `event` in this compartment recorded, read
/// from the verified part of the audit log (a start under the standing grant: the person's,
/// or a live `record` rule's). None when there is none.
fn record_started(place: &work::Place, event: &str) -> Result<Option<(i64, i64, Option<String>)>, String> {
    Ok(capture_log(place, Some(event))?
        .iter()
        .rev()
        .filter(|row| row["event"] == "capture-record-start" && row["adhoc"] != true)
        .find_map(|row| Some((row["from"].as_i64()?, row["until"].as_i64()?, row["rule"].as_str().map(str::to_owned)))))
}

/// The ad hoc recording of `event`, if one was started (verified audit log).
fn adhoc_started(place: &work::Place, event: &str) -> Result<Option<Adhoc>, String> {
    Ok(capture_log(place, Some(event))?.iter().rev().filter(|row| row["event"] == "capture-record-start" && row["adhoc"] == true).find_map(|row| {
        Some(Adhoc {
            from: row["from"].as_i64()?,
            until: row["until"].as_i64()?,
            rule: row["rule"].as_str().map(str::to_owned),
            by: row["by"].as_str().unwrap_or_default().to_owned(),
        })
    }))
}

/// Another recording of this compartment that runs now (not stopped, not over), if one
/// does: an ad hoc one, or with `all`, one a calendar event or the person's grant started.
/// One microphone, one recording: an ad hoc start waits for it to stop.
fn running_now(state: &Path, place: &work::Place, grants: &[Grant], except: &str, now: i64, all: bool) -> Result<Option<(String, i64)>, String> {
    let started = capture_log(place, None)?
        .into_iter()
        .filter(|row| row["event"] == "capture-record-start" && (all || row["adhoc"] == true))
        .filter_map(|row| Some((row["event_id"].as_str()?.to_owned(), row["from"].as_i64()?, row["until"].as_i64()?)));
    let granted = grants.iter().filter(|_| all).map(|g| (g.event.clone(), g.start_unix, g.end_unix));
    for (event, from, until) in started.chain(granted) {
        if event != except && (from..until).contains(&now) && !stopped(state, place, &event)? {
            return Ok(Some((event, until)));
        }
    }
    Ok(None)
}

/// Start an ad hoc recording of `event` now (`cpt capture-audio start <event> [--minutes
/// <n>]`): an event no calendar scheduled and no grant names. Under the person's ad hoc
/// grant (media.toml `adhoc_minutes`), audio only, for at most that long; decided by the
/// person or a live `record` rule with `adhoc_minutes`. An event id is one event: one
/// already granted, on the agenda or recorded is not started again. One recording at a
/// time: refused while another of this compartment runs. Records nothing yet: each segment
/// is `cpt capture-audio capture <event>`, as for the other recordings.
fn start_adhoc(
    state: &Path,
    place: &work::Place,
    settings: &Settings,
    registration: &str,
    event: &str,
    rest: &[&str],
    hook: Option<&RuleHook>,
) -> Result<Value, crate::CptError> {
    let hook = hook.ok_or("only cpt capture-audio decides who starts an ad hoc recording")?;
    let most = settings.adhoc_minutes.ok_or(format!(
        "media.toml does not grant ad hoc recordings: the person adds adhoc_minutes = <n> (1 to {}) and accepts it",
        crate::autonomy::RECORD_ADHOC_MAX
    ))?;
    let minutes = match rest {
        [] => most,
        ["--minutes", n] => n.parse::<u32>().ok().filter(|m| (1..=most).contains(m)).ok_or(format!("--minutes is 1 to {most} (media.toml adhoc_minutes)"))?,
        _ => return Err("expected start <event-id> [--minutes <n>]".into()),
    };
    if settings.grants.iter().any(|g| g.event == event) {
        return Err(format!("{event} has a recording grant of its own: record it with cpt capture-audio capture {event}").into());
    }
    if crate::agenda_in::calendared(&place.root, state, &place.compartment, event).is_ok() {
        return Err(format!("{event} is on the agenda from its calendar: record it with cpt capture-audio capture {event}").into());
    }
    // One start at a time: two at once must not both pass the checks below.
    let _lock = starts_lock(state)?;
    if capture_log(place, Some(event))?.iter().any(|row| row["event"] == "capture-record-start") {
        return Err(format!("{event} was recorded already: an ad hoc recording takes an event id of its own").into());
    }
    let now = crate::clock::now_unix();
    if let Some((other, until)) = running_now(state, place, &settings.grants, event, now, true)? {
        return Err(format!("{other} is being recorded until {}: end it first (cpt capture-audio done {other})", crate::clock::rfc3339(until)).into());
    }
    let start = (hook.adhoc)(event, minutes)?;
    let until = now + i64::from(minutes) * 60;
    audit::append(
        &place.root,
        &json!({"tool":"cpt capture-audio","access":"capture","event":"capture-record-start","event_id":event,"compartment":place.compartment,
        "adhoc":true,"from":now,"until":until,"minutes":minutes,"rule":start.rule,"by":start.by,"policy_sha256":start.policy_sha256,
        "registration_sha256":registration}),
    )?;
    Ok(json!({"event":event,"status":"started","adhoc":true,"from":now,"until":until,"rule":start.rule,"by":start.by,
        "next":format!("each segment: cpt capture-audio capture {event} (a tick does it); the event is over: cpt capture-audio done {event}")}))
}

/// The lock a recording's start holds from its checks to its start row: an ad hoc start and
/// a calendar event's start never both see no other recording.
fn starts_lock(state: &Path) -> Result<std::fs::File, String> {
    let dir = state.join("capture-audio");
    platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(".starts.lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| format!("cannot lock the recordings' starts: {e}"))?;
    Ok(lock)
}

/// How long after its end an ad hoc recording is still listed (`cpt capture-audio
/// recordings`): what a tick may still have to write up.
pub const ADHOC_LISTED_DAYS: i64 = 7;

/// The ad hoc recordings of this compartment that run now or ended in the last
/// [`ADHOC_LISTED_DAYS`], each with its span, who started it and whether it was stopped:
/// what a tick records segment by segment, then writes up.
fn adhoc_recordings(state: &Path, place: &work::Place, now: i64) -> Result<Value, String> {
    let mut items = Vec::new();
    for row in capture_log(place, None)?.iter().filter(|row| row["event"] == "capture-record-start" && row["adhoc"] == true) {
        let (Some(event), Some(from), Some(until)) = (row["event_id"].as_str(), row["from"].as_i64(), row["until"].as_i64()) else {
            continue;
        };
        if until <= now - ADHOC_LISTED_DAYS * 86_400 {
            continue;
        }
        items.push(json!({"event":event,"from":from,"until":until,"running":(from..until).contains(&now) && !stopped(state, place, event)?,
            "stopped":stopped(state, place, event)?,"rule":row["rule"],"by":row["by"]}));
    }
    Ok(json!({"items":items}))
}

/// The latest end of what was recorded under the standing grant for the other events of
/// this compartment scheduled to start before `start` (verified audit log).
fn recorded_until_before(place: &work::Place, event: &str, start: i64) -> Result<Option<i64>, String> {
    Ok(capture_log(place, None)?
        .iter()
        .filter(|row| row["event"] == "capture-record-start" && row["event_id"] != event && row["scheduled_start"].as_i64().is_some_and(|s| s < start))
        .filter_map(|row| row["until"].as_i64())
        .max())
}

fn capture_evidence(place: &work::Place, grant: &Grant, settings: &Settings, window_slot: Option<(i64, &str)>) -> Result<Value, crate::CptError> {
    use sha2::{Digest, Sha256};
    if !settings.output.starts_with("work") || !settings.output.components().all(|p| matches!(p, std::path::Component::Normal(_))) {
        return Err("output must be an existing directory under work/".into());
    }
    let directory = place.dir.join(&settings.output);
    if directory.canonicalize().map_err(|e| format!("{}: {e}", directory.display()))? != directory {
        return Err(crate::CptError::refused("the recording directory may not traverse a link"));
    }
    let seconds = std::num::NonZeroU32::new(settings.segment_seconds).ok_or("capture segment cannot be zero")?;
    let segment = i64::from(seconds.get());
    let mut evidence = Evidence::default();
    for row in capture_log(place, Some(&grant.event))? {
        if row["event_id"] != grant.event || row["compartment"] != place.compartment.as_str() {
            continue;
        }
        evidence.observe(&row, grant.start_unix..grant.end_unix, window_slot.is_some());
        let Some(artifact) = row["event"].as_str().and_then(Artifact::of_event) else { continue };
        let track = match (artifact, row["track"].as_str()) {
            (Artifact::Audio, Some(t)) => Some(TRACKS.into_iter().find(|k| *k == t).ok_or("a recording names an unknown track")?),
            _ => None,
        };
        let kind = artifact.kind();
        let slot = row["slot"].as_i64().ok_or("capture artifact has no slot")?;
        if window_slot.is_some_and(|(expected_slot, registration)| kind != "window" || slot != expected_slot || row["registration_sha256"] != registration) {
            continue;
        }
        // Screenshots have their own cadence ([screen] interval_seconds).
        if !(grant.start_unix..grant.end_unix).contains(&slot) || (kind != "screen" && !kind.ends_with("-video") && (slot - grant.start_unix) % segment != 0) {
            continue;
        }
        let filename = artifact.file_name(&grant.event, slot, track);
        let path = directory.join(&filename);
        if row["path"].as_str().map(std::path::Path::new) != Some(path.as_path()) {
            return Err("audit path does not match the granted capture artifact".into());
        }
        let expected = row["sha256"].as_str().ok_or("capture artifact has no SHA-256")?;
        let status = match path.symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing",
            Ok(meta) if meta.is_file() && meta.len() <= 64 * 1024 * 1024 => {
                let mut hasher = Sha256::new();
                let count = io::copy(&mut work::open_artifact(&path)?.take(64 * 1024 * 1024 + 1), &mut hasher).map_err(|e| e.to_string())?;
                if count <= 64 * 1024 * 1024 && format!("{:x}", hasher.finalize()) == expected {
                    "verified"
                } else {
                    "changed"
                }
            }
            Ok(_) => "unavailable",
            Err(error) => return Err(error.to_string().into()),
        };
        let mut artifact = json!({"kind":kind,"slot":slot,"file":filename,"status":status,"sha256":expected});
        if let Some(track) = track {
            artifact["track"] = json!(track);
        }
        if row["closed_early"] == true {
            artifact["closed_early"] = json!(true);
        }
        if kind == "audio" {
            if let Some(requested) = row.get("capture_requested_unix_ms") {
                let requested_secs = requested.as_i64().ok_or("invalid capture request timestamp")? / 1000;
                let slot_end = grant.end_unix.min(slot.saturating_add(segment));
                if !(slot..slot_end).contains(&requested_secs) {
                    return Err("capture request timestamp is outside the granted slot".into());
                }
                artifact["capture_requested_unix_ms"] = requested.clone();
            }
        }
        if kind.ends_with("-video") {
            for key in ["origin_unix_us", "pts_us", "frames", "fps", "repeated_frames"] {
                artifact[key] = row[key].clone();
            }
        }
        if kind == "screen" {
            artifact["captured_unix"] = row["captured_unix"].clone();
        }
        evidence.add(slot, kind, track.unwrap_or_default(), artifact);
    }
    let missing_audio_slots = evidence.missing_audio_slots(grant.start_unix..grant.end_unix, seconds);
    let finished = evidence.finished();
    let now = crate::clock::now_unix();
    Ok(json!({"event":grant.event,"screens":evidence.screens(),"compartment":place.compartment,"work_folder":settings.output,
        "start_unix":grant.start_unix,"end_unix":grant.end_unix,"finished_unix":finished,
        "ended":now >= grant.end_unix || finished.is_some(),"folder":directory,"missing_audio_slots":missing_audio_slots,
        "artifacts":evidence.into_artifacts() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_table_names_every_capture_file_and_its_event() {
        let names: Vec<String> = Artifact::ALL.into_iter().map(|a| a.file_name("ev", 60, None)).collect();
        assert_eq!(names, ["ev-60.wav", "ev-60-window.png", "ev-60-camera.jpg", "ev-60-camera-video.mp4", "ev-60-window-video.mp4", "ev-60-screen.png"]);
        assert_eq!(TRACKS.map(|t| Artifact::Audio.file_name("ev", 60, Some(t))), ["ev-60-mic.wav", "ev-60-loopback.wav"]);
        for a in Artifact::ALL {
            assert_eq!(Artifact::of_event(a.event()), Some(a), "each event names its kind");
            assert_eq!(a.event(), format!("capture-{}-recorded", a.kind()));
        }
        assert_eq!(Artifact::of_event("capture-audio-start"), None);
    }

    /// A tree whose company-a records under media.toml `settings` (as JSON), and who starts
    /// an ad hoc recording: the person.
    fn adhoc_tree(extra: Value) -> (tempfile::TempDir, work::Place, PathBuf, Settings) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let dir = root.join("company-a");
        std::fs::create_dir_all(dir.join("work/recordings")).unwrap();
        std::fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        std::fs::write(dir.join(".label.toml"), "compartment = \"company-a\"\nallow = []\n").unwrap();
        let state = base.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let mut settings = json!({"folder": dir, "output": "work/recordings", "segment_seconds": 60, "grants": []});
        settings.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let place = work::Place { compartment: crate::CompartmentId::new("company-a").unwrap(), dir, root };
        (tmp, place, state, serde_json::from_value(settings).unwrap())
    }

    fn by_person<R>(f: impl FnOnce(&RuleHook) -> R) -> R {
        let start = |_: &str, _: &crate::agenda_in::Calendared| -> Result<RuleStart, crate::CptError> { Err("no calendar here".into()) };
        let goes_on = |_: &str, _: &crate::agenda_in::Calendared| -> Result<(), crate::CptError> { Ok(()) };
        let adhoc = |_: &str, _: u32| -> Result<RuleStart, crate::CptError> {
            Ok(RuleStart { by: "person:t".into(), rule: None, fresh: true, lead: 0, overrun: 0, policy_sha256: None })
        };
        let adhoc_goes_on = |_: &str, _: u32| -> Result<(), crate::CptError> { Ok(()) };
        let accepted = |_: &store::Registered| -> Result<(), crate::CptError> { Ok(()) };
        f(&RuleHook { start: &start, goes_on: &goes_on, adhoc: &adhoc, adhoc_goes_on: &adhoc_goes_on, accepted: &accepted, started: Default::default() })
    }

    #[test]
    fn an_ad_hoc_recording_starts_now_alone_once_per_event_id_under_the_persons_grant() {
        let (_tmp, place, state, settings) = adhoc_tree(json!({}));
        let err = by_person(|h| start_adhoc(&state, &place, &settings, "r", "standup", &[], Some(h))).unwrap_err().to_string();
        assert!(err.contains("adhoc_minutes"), "{err}");
        let (_tmp, place, state, settings) = adhoc_tree(json!({"adhoc_minutes": 30, "grants": [{"event": "granted", "start_unix": 0, "end_unix": 60}]}));
        let start = |event: &str, rest: &[&str]| by_person(|h| start_adhoc(&state, &place, &settings, "r", event, rest, Some(h)));
        assert!(start("standup", &["--minutes", "31"]).unwrap_err().to_string().contains("--minutes is 1 to 30"));
        assert!(start("standup", &["--minutes", "0"]).is_err());
        assert!(start("granted", &[]).unwrap_err().to_string().contains("a recording grant of its own"));
        let v = start("standup", &["--minutes", "20"]).unwrap();
        assert_eq!((v["status"].as_str(), v["until"].as_i64().unwrap() - v["from"].as_i64().unwrap()), (Some("started"), 20 * 60));
        let a = adhoc_started(&place, "standup").unwrap().unwrap();
        assert_eq!((a.minutes(), a.rule.as_deref(), a.by.as_str()), (20, None, "person:t"));
        // Not a calendar event's start: its evidence and screenshots do not follow it.
        assert!(record_started(&place, "standup").unwrap().is_none());
        // One at a time.
        assert!(start("retro", &[]).unwrap_err().to_string().contains("standup is being recorded"));
        let now = crate::clock::now_unix();
        assert_eq!(running_now(&state, &place, &settings.grants, "retro", now, false).unwrap().map(|(e, _)| e).as_deref(), Some("standup"));
        let listed = adhoc_recordings(&state, &place, now).unwrap();
        assert_eq!((listed["items"][0]["event"].as_str(), listed["items"][0]["running"].as_bool()), (Some("standup"), Some(true)), "{listed}");
        // Done ends it: not early (it has no scheduled end), stopped, and the next may start.
        let done = stop(&place.root, &state, &place, "standup", "person:t", true).unwrap();
        assert_eq!((done["status"].as_str(), done["early"].as_bool()), (Some("done"), Some(false)), "{done}");
        assert!(done["until"].as_i64().unwrap() >= a.until);
        assert_eq!(adhoc_recordings(&state, &place, now).unwrap()["items"][0]["running"].as_bool(), Some(false));
        assert!(running_now(&state, &place, &settings.grants, "retro", now, true).unwrap().is_none());
        assert!(start("standup", &[]).unwrap_err().to_string().contains("recorded already"));
        assert!(start("retro", &[]).is_ok());
        // Listed for a week after its end, then not.
        assert_eq!(adhoc_recordings(&state, &place, a.until + ADHOC_LISTED_DAYS * 86_400 - 1).unwrap()["items"].as_array().unwrap().len(), 2);
        assert_eq!(adhoc_recordings(&state, &place, now + 13 * 3600 + ADHOC_LISTED_DAYS * 86_400).unwrap()["items"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn select_audio_by_uid_ignoring_video_and_ambiguous_display_names() {
        use cpt_adapter::driver::media::{AvFoundation, INVENTORY};
        use cpt_adapter::driver::{Driver, Job};
        let job = Job { verb: INVENTORY.into(), ..Job::default() };
        let listing = "[av] AVFoundation video devices:
[av] [0] Camera
[av] AVFoundation audio devices:
[av] [1] BlackHole 2ch  [uid:bus] [serial:x]
[av] [2] BlackHole 2ch  [uid:other]
";
        let inputs: Vec<Input> = serde_json::from_str(&AvFoundation.read(&job, listing).unwrap()).unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(select(&inputs, &Selector { uid: Some("bus".into()), label: None }).unwrap().index, 1);
        assert!(select(&inputs, &Selector { uid: None, label: Some("BlackHole 2ch".into()) }).is_err());
    }

    #[test]
    fn a_selector_is_a_uid_or_an_exact_label_and_a_device_is_selected_once() {
        let parsed = |t: &str| selector_from_text(t).map(|s| (s.uid, s.label));
        assert_eq!(parsed("uid:bus"), Ok((Some("bus".into()), None)));
        assert_eq!(parsed("label:BlackHole 2ch:x"), Ok((None, Some("BlackHole 2ch:x".into()))));
        assert_eq!(parsed("bus"), Err("use uid:… or label:… from the device list".into()));
        assert_eq!(parsed("name:bus"), Err("use uid:… or label:… from the device list".into()));
        assert_eq!(parsed("uid:"), Err("invalid audio device selector".into()));
        assert_eq!(parsed("label:a\nb"), Err("invalid audio device selector".into()));
        assert_eq!(parsed(&format!("uid:{}", "x".repeat(1025))), Err("invalid audio device selector".into()));
        assert!(parsed(&format!("uid:{}", "x".repeat(1024))).is_ok());
        let input = |index, label: &str, uid: Option<&str>| Input { index, label: label.into(), uid: uid.map(Into::into) };
        let inputs = [input(3, "Mic", Some("m")), input(5, "Mic", None), input(7, "Loop", None)];
        assert_eq!(selector_text(&inputs[0]), "uid:m");
        assert_eq!(selector_text(&inputs[2]), "label:Loop");
        let pick =
            |uid: Option<&str>, label: Option<&str>| select(&inputs, &Selector { uid: uid.map(Into::into), label: label.map(Into::into) }).map(|i| i.index);
        assert_eq!(pick(Some("m"), None), Ok(3));
        assert_eq!(pick(Some("m"), Some("Mic")), Ok(3));
        assert_eq!(pick(None, Some("Loop")), Ok(7));
        assert_eq!(pick(None, Some("Mic")), Err("configured audio input is ambiguous; specify its UID".into()));
        assert_eq!(pick(Some("m"), Some("Loop")), Err("configured audio input is absent".into()));
        assert_eq!(pick(None, None), Err("select each audio input by UID or exact label".into()));
        assert_eq!(choose(&inputs, &["uid:m", "label:Loop"]).map(|(a, b)| (a.uid, b.label)), Ok((Some("m".into()), Some("Loop".into()))));
        assert_eq!(choose(&inputs, &["uid:m", "uid:m"]).map(|_| ()), Err("microphone and speaker/loopback must be different inputs".into()));
        assert!(choose(&inputs, &["uid:m"]).is_err());
    }

    #[test]
    fn calendar_bounds() {
        let grant = Grant {
            window: None,
            stream_tail_seconds: None,
            event: "one".into(),
            start_unix: 100,
            end_unix: 155,
            camera: false,
            camera_video: false,
            window_video: false,
            stream: false,
            playback: false,
            destinations: vec![],
            replay_files: vec![],
        };
        assert!(limit(&grant, 30, 99).is_err());
        assert_eq!(limit(&grant, 30, 140).unwrap(), (130, 155));
        assert!(limit(&grant, 30, 155).is_err());
        assert_eq!(limit(&grant, 30, 100).unwrap(), (100, 130));
        assert_eq!(limit(&grant, 30, 129).unwrap(), (100, 130));
        assert_eq!(event_window(&grant, 154).unwrap(), (100, 155));
        assert_eq!(event_window(&grant, 155), Err("the recording grant is outside its approved time window".into()));
    }
}
