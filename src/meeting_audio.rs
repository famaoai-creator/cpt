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
    if pcm.is_empty() || !pcm.len().is_multiple_of(4) {
        return Err("audio backend returned incomplete stereo PCM".into());
    }
    let size = u32::try_from(pcm.len()).map_err(|e| e.to_string())?;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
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
) -> Result<Value, String> {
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
    if !(3..=60).contains(&settings.segment_seconds) {
        return Err("meeting audio segments must be 3–60 seconds".into());
    }
    if settings
        .camera_fps
        .is_some_and(|fps| !(1..=120).contains(&fps))
    {
        return Err("camera_fps must be between 1 and 120".into());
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
        _ => return Err("expected devices, select, probe, capture, stream, or play".into()),
    };
    if event.is_empty()
        || event.len() > 64
        || !event
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err("expected a stable meeting event identifier".into());
    }
    let mut grants = settings.grants.iter().filter(|grant| grant.event == event);
    let grant = grants.next().ok_or("no recording grant for this event")?;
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
    let target = if probe || streaming || playing {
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

        let target = directory.join(if camera {
            format!("{event}-{slot}-camera.jpg")
        } else if window {
            format!("{event}-{slot}-window.png")
        } else {
            format!("{event}-{slot}.wav")
        });
        if target.symlink_metadata().is_ok() {
            return Ok(json!({"event":event,"status":"already-present","slot":slot}));
        }

        Some(target)
    };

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
    let now = crate::clock::now_unix();
    let remaining = end - now;
    if remaining < if playing { 1 } else { 3 } || now < slot {
        return Err("not enough time remains in this authorized recording segment".into());
    }
    let scope = [format!("compartment:{}", place.compartment)];
    let authorize = || -> Result<(), String> {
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
    audit::append(
        &place.root,
        &json!({"tool":tool,"access":if playing {"play"} else {"capture"},"event":if playing {"meeting-audio-play-start"} else if streaming {"meeting-audio-stream-start"} else if probe {"meeting-device-probe-start"} else if camera {"meeting-camera-start"} else if window {"meeting-window-start"} else {"meeting-audio-start"},
        "meeting":event,"compartment":place.compartment,"slot":slot,"expires":end,"registration_sha256":reg.sha256,"destination":destination}),
    )?;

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
    let sample = (|| -> Result<(Vec<u8>, Value), String> {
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
                jpeg,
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
            let pcm = devices.capture(
                mic,
                loopback,
                seconds,
                expected_bytes,
                capture_timeout,
                authorize,
            )?;
            if !probe && pcm.len() != expected_bytes {
                return Err("audio capture ended before the planned PCM length".into());
            }
            let wav = stereo_wav(&pcm)?;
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
            Ok((
                wav,
                json!({"frames":pcm.len()/4,"capture_requested_unix_ms":requested_ms,"channels":{"left":"microphone","right":"loopback"},
            "inputs":{"microphone":mic.label,"loopback":loopback.label},
            "peak_pcm":{"microphone":mic_peak,"loopback":loopback_peak}}),
            ))
        }
    })();
    authorize()?;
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
    let (bytes, mut details) = sample?;
    let target = target.ok_or("missing capture destination")?;
    let hash = audit::sha256_hex(&bytes);
    platform::publish_new_work_file(&place.root, &target, &bytes).map_err(|e| e.to_string())?;
    let mut row = json!({"tool":tool,"access":"write","event":if camera {"meeting-camera-recorded"} else {"meeting-audio-recorded"},
        "meeting":event,"compartment":place.compartment,"slot":slot,"path":target,"sha256":hash});
    if !camera {
        row["capture_requested_unix_ms"] = details["capture_requested_unix_ms"].clone();
    }
    audit::append(&place.root, &row)?;
    details["event"] = json!(event);
    details["status"] = json!("recorded");
    details["slot"] = json!(slot);
    details["path"] = json!(target);
    details["sha256"] = json!(hash);
    Ok(details)
}

fn meeting_evidence(
    place: &work::Place,
    grant: &Grant,
    settings: &Settings,
    window_slot: Option<(i64, &str)>,
) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    let verified = audit::verify(&place.root)?;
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
    audit::scan(&place.root, 0, &mut |seq, line| {
        if seq >= verified.lines {
            return Ok(false);
        }
        let row: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        if row["meeting"] != grant.event || row["compartment"] != place.compartment.as_str() {
            return Ok(true);
        }
        let (kind, suffix) = match row["event"].as_str() {
            Some("meeting-audio-recorded") => ("audio", ".wav"),
            Some("meeting-window-recorded") => ("window", "-window.png"),
            Some("meeting-camera-recorded") => ("camera", "-camera.jpg"),
            _ => return Ok(true),
        };
        let slot = row["slot"].as_i64().ok_or("meeting artifact has no slot")?;
        if window_slot.is_some_and(|(expected_slot, registration)| {
            kind != "window" || slot != expected_slot || row["registration_sha256"] != registration
        }) {
            return Ok(true);
        }
        if !(grant.start_unix..grant.end_unix).contains(&slot)
            || (slot - grant.start_unix) % segment != 0
        {
            return Ok(true);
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
        artifacts.insert((slot, kind), artifact);
        Ok(true)
    })?;
    let missing_audio_slots = (grant.start_unix..grant.end_unix)
        .step_by(segment as usize)
        .filter(|slot| {
            artifacts
                .get(&(*slot, "audio"))
                .is_none_or(|item| item["status"] != "verified")
        })
        .collect::<Vec<_>>();
    let now = crate::clock::now_unix();
    Ok(
        json!({"event":grant.event,"compartment":place.compartment,"work_folder":settings.output,
        "start_unix":grant.start_unix,"end_unix":grant.end_unix,
        "ended":now >= grant.end_unix,"folder":directory,"missing_audio_slots":missing_audio_slots,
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
}
