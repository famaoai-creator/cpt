//! AVFoundation's meeting media device driver. The host runs and bounds its plans.
use super::{Driver, DriverDescribe, Job, Plan, Step, STDOUT};
use serde::{Deserialize, Serialize};

pub const INVENTORY: &str = "meeting-audio-inventory";
pub const CAPTURE: &str = "meeting-audio-capture";
pub const CAPTURE_MONO: &str = "meeting-audio-capture-mono";
pub const CAMERAS: &str = "meeting-camera-inventory";
pub const PLAY: &str = "meeting-audio-playback";
pub const FRAME: &str = "meeting-camera-frame";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub index: u32,
    pub label: String,
    pub uid: Option<String>,
}

pub struct AvFoundation;

impl Driver for AvFoundation {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "avfoundation-meeting".into(),
            verbs: vec![
                INVENTORY.into(),
                CAPTURE.into(),
                CAPTURE_MONO.into(),
                CAMERAS.into(),
                FRAME.into(),
                PLAY.into(),
            ],
            tools: vec!["ffmpeg".into(), "ffplay".into()],
            platforms: vec!["darwin".into()],
            ..DriverDescribe::default()
        }
    }

    fn plan(&self, job: &Job) -> Result<Plan, String> {
        if job.host.os != "darwin" {
            return Err("AVFoundation requires macOS".into());
        }
        let args = match job.verb.as_str() {
            INVENTORY | CAMERAS => strings(&[
                "-hide_banner",
                "-f",
                "avfoundation",
                "-list_devices",
                "true",
                "-i",
                "",
            ]),
            CAPTURE => {
                let number = |field: &str| {
                    job.options
                        .get(field)
                        .and_then(|value| value.parse::<u32>().ok())
                        .ok_or_else(|| format!("audio planning requires {field}"))
                };
                let microphone = number("microphone")?;
                let loopback = number("loopback")?;
                let seconds = number("seconds")?;
                if microphone == loopback || !(1..=60).contains(&seconds) {
                    return Err("audio planning needs distinct devices and 1–60 seconds".into());
                }
                let graph = "[0:a]aresample=16000,aformat=channel_layouts=mono[mic];[1:a]aresample=16000,aformat=channel_layouts=mono[loop];[mic][loop]join=inputs=2:channel_layout=stereo:map=0.0-FL|1.0-FR[mix]";
                strings(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-f",
                    "avfoundation",
                    "-i",
                    &format!(":{microphone}"),
                    "-f",
                    "avfoundation",
                    "-i",
                    &format!(":{loopback}"),
                    "-filter_complex",
                    graph,
                    "-map",
                    "[mix]",
                    "-t",
                    &seconds.to_string(),
                    "-c:a",
                    "pcm_s16le",
                    "-f",
                    "s16le",
                    "pipe:1",
                ])
            }
            CAPTURE_MONO => {
                let input = job
                    .options
                    .get("input")
                    .and_then(|value| value.parse::<u32>().ok())
                    .ok_or("mono capture requires an input device")?;
                let seconds = job
                    .options
                    .get("seconds")
                    .and_then(|value| value.parse::<u32>().ok())
                    .filter(|seconds| (1..=60).contains(seconds))
                    .ok_or("mono capture requires 1–60 seconds")?;
                strings(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-f",
                    "avfoundation",
                    "-i",
                    &format!(":{input}"),
                    "-t",
                    &seconds.to_string(),
                    "-ar",
                    "16000",
                    "-ac",
                    "1",
                    "-c:a",
                    "pcm_s16le",
                    "-f",
                    "s16le",
                    "pipe:1",
                ])
            }
            PLAY => strings(&[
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
            ]),
            FRAME => {
                let index = job
                    .options
                    .get("camera")
                    .and_then(|value| value.parse::<u32>().ok())
                    .ok_or("camera planning requires a device index")?;
                let fps = job
                    .options
                    .get("camera_fps")
                    .map(|value| {
                        value
                            .parse::<u32>()
                            .map_err(|_| "invalid camera frame rate")
                    })
                    .transpose()?
                    .unwrap_or(30);
                if !(1..=120).contains(&fps) {
                    return Err("camera frame rate must be between 1 and 120".into());
                }
                strings(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-f",
                    "avfoundation",
                    "-framerate",
                    &fps.to_string(),
                    "-i",
                    &format!("{index}:none"),
                    "-map",
                    "0:v:0",
                    "-frames:v",
                    "1",
                    "-an",
                    "-c:v",
                    "mjpeg",
                    "-f",
                    "image2pipe",
                    "pipe:1",
                ])
            }
            _ => return Err("unsupported meeting audio verb".into()),
        };
        let tool = if job.verb == PLAY { "ffplay" } else { "ffmpeg" };
        Ok(Plan {
            steps: vec![Step {
                tool: tool.into(),
                program: tool.into(),
                args,
                env: Default::default(),
            }],
            result: STDOUT.into(),
        })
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
                Some((name, tail)) => (
                    name.trim(),
                    tail.split_once(']').map(|(id, _)| id.to_owned()),
                ),
                None => (text.trim(), None),
            };
            if camera
                && label
                    .strip_prefix("Capture screen ")
                    .is_some_and(|index| index.parse::<u32>().is_ok())
            {
                continue;
            }
            inputs.push(Input {
                index,
                label: label.to_owned(),
                uid,
            });
        }
        serde_json::to_string(&inputs).map_err(|e| e.to_string())
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|word| (*word).to_owned()).collect()
}
