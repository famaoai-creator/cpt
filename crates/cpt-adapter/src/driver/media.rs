//! The meeting media device drivers, one approved profile per system: AVFoundation
//! (macOS), PulseAudio and Video4Linux2 (Linux: PipeWire too, through its PulseAudio
//! server) and DirectShow (Windows). The host runs and bounds their plans.
//!
//! An inventory lists each input with its index (its place in the list), its label and its
//! uid, the name the system opens it by: AVFoundation's unique id, PulseAudio's source
//! name, the Video4Linux2 device file, DirectShow's alternative name. The host passes the
//! chosen input's uid with its index (`microphone_uid`, `loopback_uid`, `input_uid`,
//! `camera_uid`); a driver that opens inputs by name plans with it, AVFoundation does not.
use super::{Driver, DriverDescribe, Job, Plan, Step, STDOUT};
use serde::{Deserialize, Serialize};

mod failure;
pub mod mp4;
pub mod mpjpeg;
pub mod wav;

pub use failure::{diagnose, Diagnosis, STDERR_BYTES};

pub const INVENTORY: &str = "meeting-audio-inventory";
pub const CAPTURE: &str = "meeting-audio-capture";
pub const CAPTURE_MONO: &str = "meeting-audio-capture-mono";
pub const CAMERAS: &str = "meeting-camera-inventory";
pub const PLAY: &str = "meeting-audio-playback";
pub const CAMERA_VIDEO: &str = "camera-video";
pub const ENCODE_VIDEO: &str = "encode-video";
pub const FRAME: &str = "meeting-camera-frame";
/// Declares that the capture verbs take 3–300 s at once (`SEGMENT_SECONDS_MAX`). A driver
/// built before it plans at most `SEGMENT_SECONDS_LEGACY` s; the host refuses longer
/// segments with it instead of asking.
pub const SEGMENTS_300: &str = "meeting-audio-segments-300";
/// Keep the machine from idle sleep while a capture runs: a program that holds the
/// assertion until the host ends it or the process `pid` exits (macOS: `caffeinate`).
pub const KEEP_AWAKE: &str = "meeting-audio-keep-awake";
pub const SEGMENT_SECONDS_MAX: u32 = 300;
pub const LIVE_SECONDS_MAX: u32 = 12 * 3600;
pub const SEGMENT_SECONDS_LEGACY: u32 = 60;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub index: u32,
    pub label: String,
    pub uid: Option<String>,
}

/// Only the registered host settings select the output. A driver cannot request
/// a native device or change the permitted command line.
#[derive(Debug, Default, Deserialize)]
#[serde(tag = "backend", rename_all = "lowercase", deny_unknown_fields)]
pub enum PlaybackOutput {
    #[default]
    Ffplay,
    Cpal {
        device_id: Option<String>,
        volume_percent: Option<u8>,
    },
}

impl PlaybackOutput {
    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Cpal { .. } => "cpal",
            Self::Ffplay => "ffplay",
        }
    }
}

#[derive(Deserialize, Serialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum StreamInput {
    #[default]
    Ffmpeg,
    Cpal,
}

/// Explicit backend selection wins. Preserve pre-existing external registrations.
pub fn audio_defaults(settings: &serde_json::Value) -> (bool, bool) {
    (settings.get("ffmpeg").is_none(), settings.get("ffplay").is_none())
}

/// Whether a media registration's live input and its playback fall to the native (CPAL)
/// device driver: where this cpt was built with it (`cpal_input`, `cpal_playback`) and the
/// registration chooses neither a backend (`stream_input`, `playback_output`) nor the
/// external program it would run (see [`audio_defaults`]). Otherwise what it says applies.
pub fn native_audio(settings: &serde_json::Value, cpal_input: bool, cpal_playback: bool) -> (bool, bool) {
    let (input, output) = audio_defaults(settings);
    (cpal_input && input && settings.get("stream_input").is_none(), cpal_playback && output && settings.get("playback_output").is_none())
}

pub struct AvFoundation;

/// Linux: audio through PulseAudio (or PipeWire's PulseAudio server), whose monitor
/// sources carry what the machine plays (the loopback); cameras through Video4Linux2.
pub struct Pulse;

/// Windows: audio and cameras through DirectShow. What the machine plays is an input only
/// through a loopback device ("Stereo Mix", a virtual cable).
pub struct DirectShow;

/// The meeting media profile approved for the system `os` (darwin, linux, win32): the
/// driver whose plans the host runs. A loaded driver must declare the same tools (or the
/// first of them) and propose exactly the same plans. None: no profile for that system.
pub fn approved(os: &str) -> Option<Box<dyn Driver>> {
    match os {
        "darwin" => Some(Box::new(AvFoundation)),
        "linux" => Some(Box::new(Pulse)),
        "win32" => Some(Box::new(DirectShow)),
        _ => None,
    }
}

/// The longest uid a name-addressed input may have.
const UID_MAX: usize = 512;

/// The name the input `field` (microphone, loopback, input, camera) is opened by: its uid
/// as the inventory gave it. `ok`: what the system's demuxer can take without reading
/// more into it.
fn uid<'a>(job: &'a Job, field: &str, ok: impl Fn(&str) -> bool) -> Result<&'a str, String> {
    let name = job.options.get(&format!("{field}_uid")).map(String::as_str).ok_or_else(|| format!("{field} has no system name (uid) to open it by"))?;
    if name.is_empty() || name.len() > UID_MAX || name.starts_with('-') || name.chars().any(char::is_control) || !ok(name) {
        return Err(format!("{field}: {name:?} is not a name this system's devices can be opened by"));
    }
    Ok(name)
}

fn number(job: &Job, field: &str) -> Result<u32, String> {
    job.options.get(field).and_then(|value| value.parse::<u32>().ok()).ok_or_else(|| format!("audio planning requires {field}"))
}

fn seconds(job: &Job) -> Result<u32, String> {
    let maximum = if job.options.get("live").is_some_and(|v| v == "true") { LIVE_SECONDS_MAX } else { SEGMENT_SECONDS_MAX };
    job.options
        .get("seconds")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|seconds| (1..=maximum).contains(seconds))
        .ok_or_else(|| format!("a capture takes 1 to {maximum} seconds"))
}

/// The optional frame rate of a camera (1–120).
fn fps(job: &Job) -> Result<Option<u32>, String> {
    let fps = job.options.get("camera_fps").map(|value| value.parse::<u32>().map_err(|_| "invalid camera frame rate")).transpose()?;
    if fps.is_some_and(|fps| !(1..=120).contains(&fps)) {
        return Err("camera frame rate must be between 1 and 120".into());
    }
    Ok(fps)
}

/// How long a capture lasts: `Timed` by its timestamps (`-t`: AVFoundation's, whose
/// timestamps are the samples'), or `Counted` in samples (`atrim=end_sample`: PulseAudio's
/// and DirectShow's timestamps are the wall clock's, which runs ahead of the samples and
/// would end a capture short of its planned length).
#[derive(Clone, Copy)]
enum Length {
    Timed(u32),
    Counted(u32),
}

impl Length {
    /// The filter that ends the stream at the planned length, if it is counted.
    fn trim(self) -> Option<String> {
        match self {
            Length::Timed(_) => None,
            Length::Counted(seconds) => Some(format!("atrim=end_sample={}", u64::from(seconds) * 16_000)),
        }
    }

    fn timed(self) -> Vec<String> {
        match self {
            Length::Timed(seconds) => strings(&["-t", &seconds.to_string()]),
            Length::Counted(_) => Vec::new(),
        }
    }
}

/// The two-track capture: `inputs` are the demuxer arguments of the microphone and the
/// loopback; left the microphone, right the loopback, 16 kHz PCM on stdout.
fn stereo(inputs: [Vec<String>; 2], length: Length) -> Vec<String> {
    let mut graph = "[0:a]aresample=16000,aformat=channel_layouts=mono[mic];[1:a]aresample=16000,aformat=channel_layouts=mono[loop];[mic][loop]join=inputs=2:channel_layout=stereo:map=0.0-FL|1.0-FR".to_owned();
    if let Some(trim) = length.trim() {
        graph.push(',');
        graph.push_str(&trim);
    }
    graph.push_str("[mix]");
    let mut args = strings(&["-hide_banner", "-loglevel", "error", "-nostdin"]);
    for input in inputs {
        args.extend(input);
    }
    args.extend(strings(&["-filter_complex", &graph, "-map", "[mix]"]));
    args.extend(length.timed());
    args.extend(strings(&["-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"]));
    args
}

/// One input to mono 16 kHz PCM on stdout.
fn mono(input: Vec<String>, length: Length) -> Vec<String> {
    let mut args = strings(&["-hide_banner", "-loglevel", "error", "-nostdin"]);
    args.extend(input);
    if let Some(trim) = length.trim() {
        // Counted after the resampling: 16 kHz samples.
        args.extend(strings(&["-af", &format!("aresample=16000,aformat=channel_layouts=mono,{trim}")]));
    }
    args.extend(length.timed());
    args.extend(strings(&["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"]));
    args
}

/// Optional video output preset (`480p`, `720p` default, `1080p`).
fn video_preset(job: &Job) -> Result<(u32, u32), String> {
    match job.options.get("video_preset").map(String::as_str) {
        None | Some("720p") => Ok((1280, 720)),
        Some("480p") => Ok((854, 480)),
        Some("1080p") => Ok((1920, 1080)),
        Some(other) => Err(format!("video_preset {other:?}: use 480p, 720p or 1080p")),
    }
}

/// Optional camera video fps (`1..=30`, default `15`). Window video stays at `5`.
fn video_fps(job: &Job, source: &str) -> Result<u32, String> {
    if source == "window" {
        return Ok(5);
    }
    match job.options.get("video_fps") {
        None => Ok(15),
        Some(raw) => {
            let fps = raw.parse::<u32>().map_err(|_| "invalid video frame rate")?;
            if !(1..=30).contains(&fps) {
                return Err("video_fps must be between 1 and 30".into());
            }
            Ok(fps)
        }
    }
}

/// Optional max width for still camera frames (`320..=3840`).
fn still_max_width(job: &Job) -> Result<Option<u32>, String> {
    let width = job.options.get("still_max_width").map(|raw| raw.parse::<u32>().map_err(|_| "invalid still_max_width")).transpose()?;
    if width.is_some_and(|w| !(320..=3840).contains(&w)) {
        return Err("still_max_width must be between 320 and 3840".into());
    }
    Ok(width)
}

/// The host feeds only verified, time-sampled images. No device, pathname or audio input.
fn encode_video(job: &Job) -> Result<Vec<String>, String> {
    let (source, codec) = match job.options.get("source").map(String::as_str) {
        Some("camera") => ("camera", "mjpeg"),
        Some("window") => ("window", "png"),
        _ => return Err("unknown video source".into()),
    };
    let (width, height) = video_preset(job)?;
    let rate = video_fps(job, source)?.to_string();
    let vf = format!("scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2");
    Ok(strings(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-xerror",
        "-f",
        "image2pipe",
        "-framerate",
        &rate,
        "-c:v",
        codec,
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        &vf,
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-tune",
        "zerolatency",
        "-maxrate",
        "1200k",
        "-bufsize",
        "2400k",
        "-movflags",
        "+frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ]))
}

/// Single JPEG or a length-delimited stream from one open camera.
fn frame(job: &Job, input: Vec<String>) -> Result<Vec<String>, String> {
    let mut args = strings(&["-hide_banner", "-loglevel", "error", "-nostdin"]);
    args.extend(input);
    if job.verb == CAMERA_VIDEO {
        let (width, _) = video_preset(job)?;
        let rate = video_fps(job, "camera")?;
        let vf = format!("fps={rate},scale=w='min({width},iw)':h=-2");
        args.extend(strings(&["-map", "0:v:0", "-an", "-t", &seconds(job)?.to_string(), "-vf", &vf, "-c:v", "mjpeg", "-f", "mpjpeg", "pipe:1"]));
    } else {
        args.extend(strings(&["-map", "0:v:0", "-frames:v", "1", "-an"]));
        if let Some(max_width) = still_max_width(job)? {
            args.extend(strings(&["-vf", &format!("scale=w='min({max_width},iw)':h=-2")]));
        }
        args.extend(strings(&["-c:v", "mjpeg", "-f", "image2pipe", "pipe:1"]));
    }
    Ok(args)
}

fn play() -> Vec<String> {
    strings(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nodisp",
        "-autoexit",
        "-f",
        "s16le",
        "-ar",
        "16000",
        "-ch_layout",
        "mono",
        "-probesize",
        "32",
        "-analyzeduration",
        "1",
        "-i",
        "pipe:0",
    ])
}

fn pid(job: &Job) -> Result<u32, String> {
    job.options
        .get("pid")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|pid| *pid > 0)
        .ok_or_else(|| "keeping awake requires the capturing process id".to_owned())
}

fn one(tool: &str, program: &str, args: Vec<String>) -> Plan {
    Plan { steps: vec![Step { tool: tool.into(), program: program.into(), args, env: Default::default(), optional: false }], result: STDOUT.into() }
}

/// The verbs every profile serves.
fn verbs() -> Vec<String> {
    [INVENTORY, CAPTURE, CAPTURE_MONO, CAMERAS, FRAME, CAMERA_VIDEO, ENCODE_VIDEO, PLAY, SEGMENTS_300, KEEP_AWAKE]
        .iter()
        .map(|verb| (*verb).to_owned())
        .collect()
}

/// A listing of `ffmpeg -sources <device>`: after its `Auto-detected sources for` line,
/// one input a line, `* name [description]` for the default and `  name [description]`
/// for the others. The name is the uid, the description the label.
fn sources(raw: &str) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut active = false;
    for line in raw.lines() {
        if line.starts_with("Auto-detected sources for ") {
            active = true;
            continue;
        }
        if !active {
            continue;
        }
        let Some(rest) = line.strip_prefix("* ").or_else(|| line.strip_prefix("  ")) else {
            active = false;
            continue;
        };
        let (name, label) = match rest.split_once(" [") {
            // FFmpeg 6.1 and later write the media types after it: `name [description] (audio)`.
            Some((name, tail)) => (name.trim(), tail.rfind(']').map_or(tail, |end| &tail[..end]).trim()),
            None => (rest.trim(), rest.trim()),
        };
        if name.is_empty() {
            continue;
        }
        let label = if label.is_empty() { name } else { label };
        inputs.push(Input { index: inputs.len() as u32, label: label.to_owned(), uid: Some(name.to_owned()) });
    }
    inputs
}

impl Driver for Pulse {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "pulse-meeting".into(),
            verbs: verbs(),
            tools: vec!["ffmpeg".into(), "ffplay".into()],
            platforms: vec!["linux".into()],
            ..DriverDescribe::default()
        }
    }

    fn plan(&self, job: &Job) -> Result<Plan, String> {
        if job.host.os != "linux" {
            return Err("PulseAudio and Video4Linux2 are Linux's".into());
        }
        // A PulseAudio source name: letters, digits and . _ - : (a Bluetooth address).
        let source = |name: &str| name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '@' | '+'));
        let pulse = |field: &str| -> Result<Vec<String>, String> { Ok(strings(&["-f", "pulse", "-i", uid(job, field, source)?])) };
        let args = match job.verb.as_str() {
            INVENTORY => strings(&["-hide_banner", "-sources", "pulse"]),
            CAMERAS => strings(&["-hide_banner", "-sources", "v4l2"]),
            CAPTURE => {
                let (microphone, loopback) = (number(job, "microphone")?, number(job, "loopback")?);
                let seconds = seconds(job)?;
                if microphone == loopback {
                    return Err("audio planning needs distinct devices".into());
                }
                stereo([pulse("microphone")?, pulse("loopback")?], Length::Counted(seconds))
            }
            CAPTURE_MONO => mono(pulse("input")?, Length::Counted(seconds(job)?)),
            PLAY => play(),
            ENCODE_VIDEO => encode_video(job)?,
            FRAME | CAMERA_VIDEO => {
                let device = uid(job, "camera", |name| {
                    name.strip_prefix("/dev/")
                        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | ':')))
                        && !name.contains("..")
                })?;
                let mut input = strings(&["-f", "v4l2"]);
                if let Some(fps) = fps(job)? {
                    input.extend(strings(&["-framerate", &fps.to_string()]));
                }
                input.extend(strings(&["-i", device]));
                frame(job, input)?
            }
            KEEP_AWAKE => {
                // An inhibitor of idle and sleep held as long as the capturing process lives.
                return Ok(one(
                    "systemd-inhibit",
                    "systemd-inhibit",
                    strings(&["--what=idle:sleep", "--who=cpt", "--why=recording", "--mode=block", "tail", &format!("--pid={}", pid(job)?), "-f", "/dev/null"]),
                ));
            }
            _ => return Err("unsupported meeting audio verb".into()),
        };
        let tool = if job.verb == PLAY { "ffplay" } else { "ffmpeg" };
        Ok(one(tool, tool, args))
    }

    fn read(&self, job: &Job, raw: &str) -> Result<String, String> {
        if !matches!(job.verb.as_str(), INVENTORY | CAMERAS) {
            return Err("only device inventories are decoded by the driver".into());
        }
        let inputs = sources(raw);
        if inputs.is_empty() && raw.contains("Cannot list sources") {
            return Err(if job.verb == INVENTORY {
                "FFmpeg could not list PulseAudio's sources: is a PulseAudio (or PipeWire's pipewire-pulse) server running for this user?".into()
            } else {
                "FFmpeg could not list the Video4Linux2 cameras".into()
            });
        }
        serde_json::to_string(&inputs).map_err(|e| e.to_string())
    }
}

impl Driver for DirectShow {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "dshow-meeting".into(),
            verbs: verbs(),
            tools: vec!["ffmpeg".into(), "ffplay".into()],
            platforms: vec!["win32".into()],
            ..DriverDescribe::default()
        }
    }

    fn plan(&self, job: &Job) -> Result<Plan, String> {
        if job.host.os != "win32" {
            return Err("DirectShow is Windows'".into());
        }
        // DirectShow reads `video=<a>:audio=<b>`: a name with ':' or '"' would name another.
        let name = |name: &str| !name.contains([':', '"']);
        let dshow =
            |kind: &str, field: &str| -> Result<Vec<String>, String> { Ok(strings(&["-f", "dshow", "-i", &format!("{kind}={}", uid(job, field, name)?)])) };
        let args = match job.verb.as_str() {
            INVENTORY | CAMERAS => strings(&["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]),
            CAPTURE => {
                let (microphone, loopback) = (number(job, "microphone")?, number(job, "loopback")?);
                let seconds = seconds(job)?;
                if microphone == loopback {
                    return Err("audio planning needs distinct devices".into());
                }
                stereo([dshow("audio", "microphone")?, dshow("audio", "loopback")?], Length::Counted(seconds))
            }
            CAPTURE_MONO => mono(dshow("audio", "input")?, Length::Counted(seconds(job)?)),
            PLAY => play(),
            ENCODE_VIDEO => encode_video(job)?,
            FRAME | CAMERA_VIDEO => {
                let mut input = strings(&["-f", "dshow"]);
                if let Some(fps) = fps(job)? {
                    input.extend(strings(&["-framerate", &fps.to_string()]));
                }
                input.extend(strings(&["-i", &format!("video={}", uid(job, "camera", name)?)]));
                frame(job, input)?
            }
            KEEP_AWAKE => {
                // SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) on the thread
                // that then waits for the capturing process: released when it exits or ends.
                let script = format!(
                    "$k=Add-Type -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint f);' -Name Awake -Namespace Cpt -PassThru; [void]$k::SetThreadExecutionState(2147483649); Wait-Process -Id {} -ErrorAction SilentlyContinue",
                    pid(job)?
                );
                return Ok(one("powershell", "powershell", strings(&["-NoProfile", "-NonInteractive", "-Command", &script])));
            }
            _ => return Err("unsupported meeting audio verb".into()),
        };
        let tool = if job.verb == PLAY { "ffplay" } else { "ffmpeg" };
        Ok(one(tool, tool, args))
    }

    fn read(&self, job: &Job, raw: &str) -> Result<String, String> {
        let want = match job.verb.as_str() {
            CAMERAS => "video",
            INVENTORY => "audio",
            _ => return Err("only device inventories are decoded by the driver".into()),
        };
        serde_json::to_string(&dshow_devices(raw, want)).map_err(|e| e.to_string())
    }
}

/// The DirectShow devices of `kind` (audio, video) in `ffmpeg -list_devices true -f dshow`'s
/// listing: `"Name" (audio)` lines (FFmpeg 4.4 and later) or `"Name"` lines under a
/// `DirectShow audio devices` heading (earlier), each with its `Alternative name "..."` (the
/// uid) on the next line.
fn dshow_devices(raw: &str, kind: &str) -> Vec<Input> {
    let mut inputs: Vec<Input> = Vec::new();
    let mut section: Option<String> = None;
    let mut last_ours = false;
    for line in raw.lines() {
        let text = line.split_once("] ").map_or(line, |(_, rest)| rest).trim();
        if let Some(rest) = text.strip_prefix("DirectShow ") {
            section = rest.split_whitespace().next().map(str::to_owned);
            last_ours = false;
            continue;
        }
        if let Some(rest) = text.strip_prefix("Alternative name \"") {
            if last_ours {
                if let (Some(alt), Some(input)) = (rest.strip_suffix('"'), inputs.last_mut()) {
                    input.uid = Some(alt.to_owned());
                }
            }
            last_ours = false;
            continue;
        }
        let Some(rest) = text.strip_prefix('"') else {
            last_ours = false;
            continue;
        };
        let Some((label, tail)) = rest.split_once('"') else { continue };
        let tail = tail.trim();
        let ours = if let Some(kinds) = tail.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            kinds.split(',').any(|k| k.trim() == kind)
        } else {
            tail.is_empty() && section.as_deref() == Some(kind)
        };
        last_ours = ours;
        if ours && !label.is_empty() {
            inputs.push(Input { index: inputs.len() as u32, label: label.to_owned(), uid: None });
        }
    }
    // Without an alternative name a device is opened by its name.
    for input in &mut inputs {
        input.uid.get_or_insert_with(|| input.label.clone());
    }
    inputs
}

impl Driver for AvFoundation {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "avfoundation-meeting".into(),
            verbs: verbs(),
            tools: vec!["ffmpeg".into(), "ffplay".into()],
            platforms: vec!["darwin".into()],
            ..DriverDescribe::default()
        }
    }

    fn plan(&self, job: &Job) -> Result<Plan, String> {
        if job.host.os != "darwin" {
            return Err("AVFoundation requires macOS".into());
        }
        let avfoundation = |input: String| strings(&["-f", "avfoundation", "-i", &input]);
        let args = match job.verb.as_str() {
            INVENTORY | CAMERAS => strings(&["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""]),
            CAPTURE => {
                let (microphone, loopback) = (number(job, "microphone")?, number(job, "loopback")?);
                let seconds = seconds(job)?;
                if microphone == loopback {
                    return Err("audio planning needs distinct devices".into());
                }
                stereo([avfoundation(format!(":{microphone}")), avfoundation(format!(":{loopback}"))], Length::Timed(seconds))
            }
            CAPTURE_MONO => {
                let input = job.options.get("input").and_then(|value| value.parse::<u32>().ok()).ok_or("mono capture requires an input device")?;
                mono(avfoundation(format!(":{input}")), Length::Timed(seconds(job)?))
            }
            PLAY => play(),
            ENCODE_VIDEO => encode_video(job)?,
            FRAME | CAMERA_VIDEO => {
                let index = job.options.get("camera").and_then(|value| value.parse::<u32>().ok()).ok_or("camera planning requires a device index")?;
                let fps = fps(job)?.unwrap_or(30);
                frame(job, strings(&["-f", "avfoundation", "-framerate", &fps.to_string(), "-i", &format!("{index}:none")]))?
            }
            // -i: no idle sleep; -w: only while that process lives.
            KEEP_AWAKE => return Ok(one("caffeinate", "caffeinate", strings(&["-i", "-w", &pid(job)?.to_string()]))),
            _ => return Err("unsupported meeting audio verb".into()),
        };
        let tool = if job.verb == PLAY { "ffplay" } else { "ffmpeg" };
        Ok(one(tool, tool, args))
    }

    fn read(&self, job: &Job, raw: &str) -> Result<String, String> {
        let camera = match job.verb.as_str() {
            CAMERAS => true,
            INVENTORY => false,
            _ => return Err("only device inventories are decoded by the driver".into()),
        };
        let mut active = false;
        let mut inputs = Vec::new();
        for line in raw.lines() {
            if line.contains("AVFoundation video devices:") {
                active = camera;
                continue;
            }
            if line.contains("AVFoundation audio devices:") {
                active = !camera;
                continue;
            }
            if !active {
                continue;
            }
            let Some(rest) = line.split_once("] [").map(|(_, rest)| rest) else {
                continue;
            };
            let Some((index, text)) = rest.split_once("] ") else {
                continue;
            };
            let Ok(index) = index.parse() else { continue };
            let (label, uid) = match text.split_once(" [uid:") {
                Some((name, tail)) => (name.trim(), tail.split_once(']').map(|(id, _)| id.to_owned())),
                None => (text.trim(), None),
            };
            if camera && label.strip_prefix("Capture screen ").is_some_and(|index| index.parse::<u32>().is_ok()) {
                continue;
            }
            inputs.push(Input { index, label: label.to_owned(), uid });
        }
        serde_json::to_string(&inputs).map_err(|e| e.to_string())
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|word| (*word).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(verb: &str, options: &[(&str, &str)]) -> Job {
        let mut job = Job { verb: verb.into(), ..Job::default() };
        job.host.os = "darwin".into();
        job.options.extend(options.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        job
    }

    #[test]
    fn native_defaults_preserve_registered_external_tools_independently() {
        assert_eq!(audio_defaults(&serde_json::json!({})), (true, true));
        assert_eq!(audio_defaults(&serde_json::json!({"ffmpeg":"path"})), (false, true));
        assert_eq!(audio_defaults(&serde_json::json!({"ffplay":"path"})), (true, false));
    }

    #[test]
    fn native_audio_needs_the_build_and_yields_to_any_explicit_choice() {
        assert_eq!(native_audio(&serde_json::json!({}), true, true), (true, true));
        assert_eq!(native_audio(&serde_json::json!({}), false, true), (false, true));
        assert_eq!(native_audio(&serde_json::json!({}), true, false), (true, false));
        assert_eq!(native_audio(&serde_json::json!({"ffmpeg":"path"}), true, true), (false, true));
        assert_eq!(native_audio(&serde_json::json!({"ffplay":"path"}), true, true), (true, false));
        assert_eq!(native_audio(&serde_json::json!({"stream_input":"ffmpeg"}), true, true), (false, true));
        assert_eq!(native_audio(&serde_json::json!({"stream_input":"cpal"}), true, true), (false, true), "explicit: deserialized as said");
        assert_eq!(native_audio(&serde_json::json!({"playback_output":{"backend":"ffplay"}}), true, true), (true, false));
    }

    #[test]
    fn a_capture_plans_up_to_300_seconds_and_refuses_301() {
        for verb in [CAPTURE, CAPTURE_MONO] {
            let plan = |seconds: &str| AvFoundation.plan(&job(verb, &[("microphone", "0"), ("loopback", "1"), ("input", "0"), ("seconds", seconds)]));
            let args = plan("300").unwrap().steps[0].args.clone();
            assert!(args.windows(2).any(|w| w == ["-t", "300"]), "{verb}: {args:?}");
            assert!(plan("301").is_err() && plan("0").is_err(), "{verb}");
        }
        assert!(AvFoundation.describe().verbs.iter().any(|v| v == SEGMENTS_300));
    }

    #[test]
    fn camera_video_is_silent_bounded_and_independent_of_the_encoder() {
        for (os, uid) in [("darwin", "cam"), ("linux", "/dev/video0"), ("win32", "Camera")] {
            let driver = approved(os).unwrap();
            let mut job = on(os, CAMERA_VIDEO, &[("camera", "0"), ("camera_uid", uid), ("live", "true"), ("seconds", "43200")]);
            let plan = driver.plan(&job).unwrap();
            let args = &plan.steps[0].args;
            assert!(args.iter().any(|s| s == "mpjpeg") && args.iter().any(|s| s == "-an"));
            assert_eq!(args.last().unwrap(), "pipe:1");
            job.options.insert("seconds".into(), "43201".into());
            assert!(driver.plan(&job).is_err());
            let encoder = driver.plan(&on(os, ENCODE_VIDEO, &[("source", "window")])).unwrap();
            assert!(encoder.steps[0].args.iter().any(|s| s == "pipe:0"));
            assert!(driver.plan(&on(os, ENCODE_VIDEO, &[("source", "screen")])).is_err());
        }
    }

    fn on(os: &str, verb: &str, options: &[(&str, &str)]) -> Job {
        let mut job = job(verb, options);
        job.host.os = os.into();
        job
    }

    fn args(driver: &dyn Driver, job: &Job) -> String {
        let plan = driver.plan(job).unwrap();
        format!("{} {}", plan.steps[0].program, plan.steps[0].args.join(" "))
    }

    /// AVFoundation's plans are the ones drivers built before the other systems' plan: a
    /// loaded driver must propose exactly them.
    #[test]
    fn avfoundation_plans_are_unchanged() {
        let graph = "[0:a]aresample=16000,aformat=channel_layouts=mono[mic];[1:a]aresample=16000,aformat=channel_layouts=mono[loop];[mic][loop]join=inputs=2:channel_layout=stereo:map=0.0-FL|1.0-FR[mix]";
        assert_eq!(
            args(&AvFoundation, &job(CAPTURE, &[("microphone", "0"), ("loopback", "1"), ("seconds", "60"), ("microphone_uid", "m")])),
            format!("ffmpeg -hide_banner -loglevel error -nostdin -f avfoundation -i :0 -f avfoundation -i :1 -filter_complex {graph} -map [mix] -t 60 -c:a pcm_s16le -f s16le pipe:1")
        );
        assert_eq!(
            args(&AvFoundation, &job(CAPTURE_MONO, &[("input", "2"), ("seconds", "5")])),
            "ffmpeg -hide_banner -loglevel error -nostdin -f avfoundation -i :2 -t 5 -ar 16000 -ac 1 -c:a pcm_s16le -f s16le pipe:1"
        );
        assert_eq!(
            args(&AvFoundation, &job(FRAME, &[("camera", "1")])),
            "ffmpeg -hide_banner -loglevel error -nostdin -f avfoundation -framerate 30 -i 1:none -map 0:v:0 -frames:v 1 -an -c:v mjpeg -f image2pipe pipe:1"
        );
        assert_eq!(
            args(&AvFoundation, &job(PLAY, &[])),
            "ffplay -hide_banner -loglevel error -nodisp -autoexit -f s16le -ar 16000 -ch_layout mono -probesize 32 -analyzeduration 1 -i pipe:0"
        );
        assert_eq!(args(&AvFoundation, &job(INVENTORY, &[])), "ffmpeg -hide_banner -f avfoundation -list_devices true -i ");
    }

    #[test]
    fn each_system_has_its_profile_and_plans_only_for_itself() {
        for (os, name) in [("darwin", "avfoundation-meeting"), ("linux", "pulse-meeting"), ("win32", "dshow-meeting")] {
            let driver = approved(os).unwrap();
            assert_eq!(driver.describe().name, name);
            assert_eq!(driver.describe().platforms, [os]);
            assert_eq!(driver.describe().tools, ["ffmpeg", "ffplay"]);
            for other in ["darwin", "linux", "win32"].into_iter().filter(|o| *o != os) {
                assert!(driver.plan(&on(other, INVENTORY, &[])).is_err(), "{name} on {other}");
            }
        }
        assert!(approved("plan9").is_none());
    }

    #[test]
    fn pulse_lists_sources_and_opens_them_by_name() {
        let raw = "Auto-detected sources for pulse:\n  alsa_output.pci-0000_00_1f.3.analog-stereo.monitor [Monitor of Built-in Audio Analog Stereo]\n* alsa_input.pci-0000_00_1f.3.analog-stereo [Built-in Audio Analog Stereo]\n  bluez_input.00:11:22:33:44:55.0 [Headset]\n";
        let inputs: Vec<Input> = serde_json::from_str(&Pulse.read(&on("linux", INVENTORY, &[]), raw).unwrap()).unwrap();
        assert_eq!(inputs.len(), 3);
        assert_eq!((inputs[0].index, inputs[0].label.as_str()), (0, "Monitor of Built-in Audio Analog Stereo"));
        assert_eq!(inputs[1].uid.as_deref(), Some("alsa_input.pci-0000_00_1f.3.analog-stereo"));
        assert_eq!(inputs[2].uid.as_deref(), Some("bluez_input.00:11:22:33:44:55.0"));
        assert!(Pulse.read(&on("linux", INVENTORY, &[]), "Auto-detected sources for pulse:\nCannot list sources: Generic error\n").is_err());
        // FFmpeg 6.1's listing (a PulseAudio server with a null sink and a sine source).
        let ffmpeg7 = "Auto-detected sources for pulse:\n  room.monitor [Monitor of Null Output] (none)\n* voice [Sine source at 440 Hz] (none)\n";
        let inputs: Vec<Input> = serde_json::from_str(&Pulse.read(&on("linux", INVENTORY, &[]), ffmpeg7).unwrap()).unwrap();
        assert_eq!(
            inputs.iter().map(|i| (i.label.as_str(), i.uid.as_deref().unwrap())).collect::<Vec<_>>(),
            [("Monitor of Null Output", "room.monitor"), ("Sine source at 440 Hz", "voice")]
        );
        let capture = args(
            &Pulse,
            &on(
                "linux",
                CAPTURE,
                &[("microphone", "1"), ("loopback", "0"), ("seconds", "300"), ("microphone_uid", "alsa_input.x"), ("loopback_uid", "alsa_output.x.monitor")],
            ),
        );
        assert!(capture.contains("-f pulse -i alsa_input.x -f pulse -i alsa_output.x.monitor -filter_complex"), "{capture}");
        // Counted in samples, not timed: PulseAudio's timestamps run ahead of its samples.
        assert!(capture.ends_with("map=0.0-FL|1.0-FR,atrim=end_sample=4800000[mix] -map [mix] -c:a pcm_s16le -f s16le pipe:1"), "{capture}");
        assert!(!capture.contains(" -t "), "{capture}");
        let mono = args(&Pulse, &on("linux", CAPTURE_MONO, &[("input", "2"), ("seconds", "5"), ("input_uid", "bluez_input.00:11:22:33:44:55.0")]));
        assert_eq!(mono, "ffmpeg -hide_banner -loglevel error -nostdin -f pulse -i bluez_input.00:11:22:33:44:55.0 -af aresample=16000,aformat=channel_layouts=mono,atrim=end_sample=80000 -ar 16000 -ac 1 -c:a pcm_s16le -f s16le pipe:1");
        // Without a name, or a name the demuxer would read more into, nothing is planned.
        for bad in ["", "-ar", "a b", "a\nb", "x;y", "file:/etc/passwd/../x"] {
            assert!(Pulse.plan(&on("linux", CAPTURE_MONO, &[("input", "0"), ("seconds", "5"), ("input_uid", bad)])).is_err(), "{bad:?}");
        }
        assert!(Pulse.plan(&on("linux", CAPTURE_MONO, &[("input", "0"), ("seconds", "5")])).is_err());
        let live = |duration| Pulse.plan(&on("linux", CAPTURE_MONO, &[("input", "0"), ("seconds", duration), ("live", "true"), ("input_uid", "a")]));
        assert!(live("301").is_ok() && live("43200").is_ok() && live("43201").is_err());
        assert!(Pulse.plan(&on("linux", CAPTURE_MONO, &[("input", "0"), ("seconds", "301"), ("input_uid", "a")])).is_err());
    }

    #[test]
    fn video4linux2_lists_cameras_and_takes_one_frame_of_a_device_file() {
        let raw = "Auto-detected sources for video4linux2,v4l2:\n* /dev/video0 [Integrated Camera: Integrated C]\n  /dev/video2 [USB Camera]\n";
        let cameras: Vec<Input> = serde_json::from_str(&Pulse.read(&on("linux", CAMERAS, &[]), raw).unwrap()).unwrap();
        assert_eq!(cameras.iter().map(|c| c.uid.clone().unwrap()).collect::<Vec<_>>(), ["/dev/video0", "/dev/video2"]);
        assert_eq!(cameras[0].label, "Integrated Camera: Integrated C");
        assert_eq!(
            args(&Pulse, &on("linux", FRAME, &[("camera", "0"), ("camera_uid", "/dev/video0"), ("camera_fps", "15")])),
            "ffmpeg -hide_banner -loglevel error -nostdin -f v4l2 -framerate 15 -i /dev/video0 -map 0:v:0 -frames:v 1 -an -c:v mjpeg -f image2pipe pipe:1"
        );
        for bad in ["/etc/passwd/../../dev/video0", "video0", "/dev/../etc/shadow", "/dev/"] {
            assert!(Pulse.plan(&on("linux", FRAME, &[("camera", "0"), ("camera_uid", bad)])).is_err(), "{bad}");
        }
    }

    #[test]
    fn directshow_lists_both_listing_styles_and_opens_devices_by_their_alternative_name() {
        let new = "[dshow @ 0000020c] \"Integrated Camera\" (video)\n[dshow @ 0000020c]   Alternative name \"@device_pnp_\\\\?\\usb#vid_04f2&pid_b6d9#{65e8773d}\\global\"\n[dshow @ 0000020c] \"Microphone Array (Realtek(R) Audio)\" (audio)\n[dshow @ 0000020c]   Alternative name \"@device_cm_{33D9A762}\\wave_{A1}\"\n[dshow @ 0000020c] \"Stereo Mix (Realtek(R) Audio)\" (audio)\n[dshow @ 0000020c]   Alternative name \"@device_cm_{33D9A762}\\wave_{B2}\"\ndummy: Immediate exit requested\n";
        let old = "[dshow @ 01] DirectShow video devices (some may be both video and audio devices)\n[dshow @ 01]  \"Integrated Camera\"\n[dshow @ 01]     Alternative name \"@device_pnp_cam\"\n[dshow @ 01] DirectShow audio devices\n[dshow @ 01]  \"Microphone (USB)\"\n[dshow @ 01]     Alternative name \"@device_cm_mic\"\n[dshow @ 01]  \"CABLE Output (VB-Audio Virtual Cable)\"\n";
        let read = |verb: &str, raw: &str| -> Vec<Input> { serde_json::from_str(&DirectShow.read(&on("win32", verb, &[]), raw).unwrap()).unwrap() };
        let audio = read(INVENTORY, new);
        assert_eq!(
            audio.iter().map(|i| (i.index, i.label.as_str())).collect::<Vec<_>>(),
            [(0, "Microphone Array (Realtek(R) Audio)"), (1, "Stereo Mix (Realtek(R) Audio)")]
        );
        assert_eq!(audio[1].uid.as_deref(), Some("@device_cm_{33D9A762}\\wave_{B2}"));
        assert_eq!(read(CAMERAS, new)[0].uid.as_deref(), Some("@device_pnp_\\\\?\\usb#vid_04f2&pid_b6d9#{65e8773d}\\global"));
        let audio = read(INVENTORY, old);
        assert_eq!(audio.len(), 2);
        assert_eq!(audio[0].uid.as_deref(), Some("@device_cm_mic"));
        // No alternative name: opened by its name.
        assert_eq!(audio[1].uid.as_deref(), Some("CABLE Output (VB-Audio Virtual Cable)"));
        assert_eq!(read(CAMERAS, old)[0].uid.as_deref(), Some("@device_pnp_cam"));
        let capture = args(
            &DirectShow,
            &on(
                "win32",
                CAPTURE,
                &[("microphone", "0"), ("loopback", "1"), ("seconds", "60"), ("microphone_uid", "@device_cm_mic"), ("loopback_uid", "Stereo Mix (Realtek)")],
            ),
        );
        assert!(capture.contains("-f dshow -i audio=@device_cm_mic -f dshow -i audio=Stereo Mix (Realtek) -filter_complex"), "{capture}");
        assert_eq!(
            args(&DirectShow, &on("win32", FRAME, &[("camera", "0"), ("camera_uid", "@device_pnp_cam")])),
            "ffmpeg -hide_banner -loglevel error -nostdin -f dshow -i video=@device_pnp_cam -map 0:v:0 -frames:v 1 -an -c:v mjpeg -f image2pipe pipe:1"
        );
        // A name with ':' would name a second device (video=a:audio=b).
        assert!(DirectShow.plan(&on("win32", CAPTURE_MONO, &[("input", "0"), ("seconds", "5"), ("input_uid", "a:video=b")])).is_err());
    }

    #[test]
    fn every_system_keeps_awake_only_while_the_capturing_process_lives() {
        assert_eq!(
            args(&Pulse, &on("linux", KEEP_AWAKE, &[("pid", "42")])),
            "systemd-inhibit --what=idle:sleep --who=cpt --why=recording --mode=block tail --pid=42 -f /dev/null"
        );
        let windows = args(&DirectShow, &on("win32", KEEP_AWAKE, &[("pid", "42")]));
        assert!(
            windows.starts_with("powershell -NoProfile -NonInteractive -Command ") && windows.ends_with("Wait-Process -Id 42 -ErrorAction SilentlyContinue"),
            "{windows}"
        );
        for (driver, os) in [(&Pulse as &dyn Driver, "linux"), (&DirectShow, "win32")] {
            assert!(driver.plan(&on(os, KEEP_AWAKE, &[])).is_err() && driver.plan(&on(os, KEEP_AWAKE, &[("pid", "0")])).is_err());
        }
    }

    #[test]
    fn keeping_awake_is_bound_to_the_capturing_process() {
        let plan = AvFoundation.plan(&job(KEEP_AWAKE, &[("pid", "4242")])).unwrap();
        assert_eq!(plan.steps[0].args, ["-i", "-w", "4242"]);
        assert!(AvFoundation.plan(&job(KEEP_AWAKE, &[])).is_err());
        assert!(AvFoundation.plan(&job(KEEP_AWAKE, &[("pid", "0")])).is_err());
    }

    #[test]
    fn video_presets_fps_and_still_width_are_bounded() {
        let cam_480 =
            args(&AvFoundation, &job(CAMERA_VIDEO, &[("camera", "0"), ("live", "true"), ("seconds", "10"), ("video_preset", "480p"), ("video_fps", "10")]));
        assert!(cam_480.contains("fps=10,scale=w='min(854,iw)':h=-2"), "{cam_480}");
        let enc_1080 = args(&AvFoundation, &job(ENCODE_VIDEO, &[("source", "camera"), ("video_preset", "1080p"), ("video_fps", "30")]));
        assert!(enc_1080.contains("-framerate 30") && enc_1080.contains("scale=1920:1080:"), "{enc_1080}");
        let still = args(&AvFoundation, &job(FRAME, &[("camera", "0"), ("still_max_width", "1280")]));
        assert!(still.contains("-vf scale=w='min(1280,iw)':h=-2"), "{still}");
        assert!(AvFoundation.plan(&job(ENCODE_VIDEO, &[("source", "camera"), ("video_preset", "4k")])).is_err());
        assert!(AvFoundation.plan(&job(ENCODE_VIDEO, &[("source", "camera"), ("video_fps", "0")])).is_err());
        assert!(AvFoundation.plan(&job(ENCODE_VIDEO, &[("source", "camera"), ("video_fps", "31")])).is_err());
        assert!(AvFoundation.plan(&job(FRAME, &[("camera", "0"), ("still_max_width", "100")])).is_err());
        assert!(AvFoundation.plan(&job(FRAME, &[("camera", "0"), ("still_max_width", "5000")])).is_err());
    }
}
