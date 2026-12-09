//! AVFoundation's meeting media device driver. The host runs and bounds its plans.
use super::{Driver, DriverDescribe, Job, Plan, Step, STDOUT};
use serde::{Deserialize, Serialize};

pub const INVENTORY: &str = "meeting-audio-inventory";
pub const CAPTURE: &str = "meeting-audio-capture";
pub const CAPTURE_MONO: &str = "meeting-audio-capture-mono";
pub const CAMERAS: &str = "meeting-camera-inventory";
pub const PLAY: &str = "meeting-audio-playback";
pub const FRAME: &str = "meeting-camera-frame";
/// Declares that the capture verbs take 3–300 s at once (`SEGMENT_SECONDS_MAX`). A driver
/// built before it plans at most `SEGMENT_SECONDS_LEGACY` s; the host refuses longer
/// segments with it instead of asking.
pub const SEGMENTS_300: &str = "meeting-audio-segments-300";
/// Keep the machine from idle sleep while a capture runs: a program that holds the
/// assertion until the host ends it or the process `pid` exits (macOS: `caffeinate`).
pub const KEEP_AWAKE: &str = "meeting-audio-keep-awake";
pub const SEGMENT_SECONDS_MAX: u32 = 300;
pub const SEGMENT_SECONDS_LEGACY: u32 = 60;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub index: u32,
    pub label: String,
    pub uid: Option<String>,
}

pub struct AvFoundation;

/// The meeting media profile approved for the system `os` (darwin, linux, win32): the
/// driver whose plans the host runs. A loaded driver must declare the same tools (or the
/// first of them) and propose exactly the same plans. None: no profile for that system.
pub fn approved(os: &str) -> Option<Box<dyn Driver>> {
    (os == "darwin").then(|| Box::new(AvFoundation) as Box<dyn Driver>)
}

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
                SEGMENTS_300.into(),
                KEEP_AWAKE.into(),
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
                if microphone == loopback || !(1..=SEGMENT_SECONDS_MAX).contains(&seconds) {
                    return Err("audio planning needs distinct devices and 1–300 seconds".into());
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
                    .filter(|seconds| (1..=SEGMENT_SECONDS_MAX).contains(seconds))
                    .ok_or("mono capture requires 1–300 seconds")?;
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
            KEEP_AWAKE => {
                let pid = job
                    .options
                    .get("pid")
                    .and_then(|value| value.parse::<u32>().ok())
                    .filter(|pid| *pid > 0)
                    .ok_or("keeping awake requires the capturing process id")?;
                // -i: no idle sleep; -w: only while that process lives.
                return Ok(Plan {
                    steps: vec![Step {
                        tool: "caffeinate".into(),
                        program: "caffeinate".into(),
                        args: strings(&["-i", "-w", &pid.to_string()]),
                        env: Default::default(),
                    }],
                    result: STDOUT.into(),
                });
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
    fn a_capture_plans_up_to_300_seconds_and_refuses_301() {
        for verb in [CAPTURE, CAPTURE_MONO] {
            let plan = |seconds: &str| {
                AvFoundation.plan(&job(verb, &[("microphone", "0"), ("loopback", "1"), ("input", "0"), ("seconds", seconds)]))
            };
            let args = plan("300").unwrap().steps[0].args.clone();
            assert!(args.windows(2).any(|w| w == ["-t", "300"]), "{verb}: {args:?}");
            assert!(plan("301").is_err() && plan("0").is_err(), "{verb}");
        }
        assert!(AvFoundation.describe().verbs.iter().any(|v| v == SEGMENTS_300));
    }

    #[test]
    fn keeping_awake_is_bound_to_the_capturing_process() {
        let plan = AvFoundation.plan(&job(KEEP_AWAKE, &[("pid", "4242")])).unwrap();
        assert_eq!(plan.steps[0].args, ["-i", "-w", "4242"]);
        assert!(AvFoundation.plan(&job(KEEP_AWAKE, &[])).is_err());
        assert!(AvFoundation.plan(&job(KEEP_AWAKE, &[("pid", "0")])).is_err());
    }
}
