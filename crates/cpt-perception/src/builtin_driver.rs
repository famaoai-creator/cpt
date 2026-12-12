//! The built-in perception drivers that ship with cpt.
//!
//! They implement the driver ABI from `cpt-adapter`; the implementation itself belongs to
//! this bundled perception extension, not to the ABI crate.

use cpt_adapter::driver::{join, Driver, DriverDescribe, Job, Plan, Step, STDOUT};
use std::collections::BTreeMap;

/// whisper.cpp: ffmpeg turns any audio or video into 16 kHz mono WAV in the scratch
/// folder, then `whisper-cli` transcribes it with the model the operator named
/// (`model`; `language`, default auto).
pub struct WhisperCpp;

pub const AUDIO_VIDEO: &[&str] = &["wav", "aiff", "aif", "caf", "mp3", "m4a", "aac", "flac", "ogg", "opus", "mp4", "mov", "m4v", "mkv", "webm"];

impl Driver for WhisperCpp {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "whisper.cpp".into(),
            verbs: vec!["listen".into()],
            exts: AUDIO_VIDEO.iter().map(|s| (*s).into()).collect(),
            tools: vec!["ffmpeg".into(), "whisper_cpp".into()],
            optional_tools: vec![],
            platforms: vec!["darwin".into(), "linux".into(), "win32".into()],
        }
    }

    fn plan(&self, job: &Job) -> Result<Plan, String> {
        let model = job
            .options
            .get("model")
            .filter(|m| !m.is_empty())
            .ok_or("whisper.cpp needs a model: set CPT_WHISPER_MODEL to a ggml model file (or the engine's options.model)")?;
        let wav = join(job, &job.scratch, "audio.wav");
        let language = job.options.get("language").cloned().unwrap_or_else(|| "auto".into());
        Ok(Plan {
            steps: vec![
                Step {
                    tool: "ffmpeg".into(),
                    program: "ffmpeg".into(),
                    args: ["-nostdin", "-loglevel", "error", "-y", "-i", &job.input, "-ar", "16000", "-ac", "1", &wav]
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect(),
                    env: BTreeMap::new(),
                    optional: false,
                },
                Step {
                    tool: "whisper_cpp".into(),
                    program: "whisper-cli".into(),
                    args: ["-m", model, "-l", &language, "-nt", "-np", "-f", &wav].iter().map(|s| (*s).to_owned()).collect(),
                    env: BTreeMap::new(),
                    optional: false,
                },
            ],
            result: STDOUT.into(),
        })
    }

    fn read(&self, _job: &Job, raw: &str) -> Result<String, String> {
        // One segment per line, with the spaces whisper puts before each.
        Ok(raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"))
    }

    fn env_options(&self) -> BTreeMap<String, String> {
        BTreeMap::from([("model".into(), "CPT_WHISPER_MODEL".into())])
    }
}

/// The built-in drivers' names: each is also a built-in engine of its own name.
pub const NAMES: &[&str] = &["whisper.cpp"];

/// The built-in driver called `name`.
pub fn by_name(name: &str) -> Option<Box<dyn Driver>> {
    match name {
        "whisper.cpp" => Some(Box::new(WhisperCpp)),
        _ => None,
    }
}

/// The variables of cpt's environment the built-in drivers read (to pass on to sessions).
pub fn env_vars() -> Vec<String> {
    let mut v: Vec<String> = NAMES.iter().filter_map(|n| by_name(n)).flat_map(|d| d.env_options().into_values()).collect();
    v.sort();
    v.dedup();
    v
}
