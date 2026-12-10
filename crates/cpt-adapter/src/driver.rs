//! The seam between cpt and the programs that perceive: an engine's **driver**.
//!
//! A tool (ffmpeg, whisper.cpp, an OCR program) is a native program cpt runs; it cannot
//! be WebAssembly. What differs from tool to tool is how it is called and how its output
//! is read. A driver says exactly that and nothing more:
//! * [`Driver::describe`]: its name, the verbs and extensions it serves, the tools it calls;
//! * [`Driver::plan`]: for one job (the input, the output, a scratch folder, the machine's
//!   facts, the tools' managed folders), the programs to run, in order ([`Plan`]);
//! * [`Driver::read`]: what the result means (the text of a transcript, say).
//!
//! Like an adapter, a driver does no I/O: it reads no file and starts nothing. cpt runs the
//! steps, and checks them first: a step may run only a program of a tool the engine
//! declares (found where cpt finds that tool, pinned if it is pinned), and every path in
//! its arguments must be the input, the output, the scratch folder, a tool's managed
//! folder or a value the operator gave the engine. A driver can be a WebAssembly module
//! ([`export_driver!`](crate::export_driver)), loaded like an adapter: pinned by hash,
//! importing nothing, fresh for every call.

pub mod archives;
pub mod devices;
pub mod engines;
pub mod media;
pub mod process;
pub mod runtimes;
pub mod sandboxes;
pub mod schedulers;
pub mod solvers;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// What a driver is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriverDescribe {
    pub name: String,
    /// read, listen, speak.
    pub verbs: Vec<String>,
    pub exts: Vec<String>,
    /// The tool runtimes its steps call (`cpt tools`).
    pub tools: Vec<String>,
    /// Where it works (`darwin`, `linux`, `win32`); none: everywhere.
    #[serde(default)]
    pub platforms: Vec<String>,
}

/// The machine, as far as a driver needs it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Host {
    /// darwin, linux, win32.
    pub os: String,
    /// arm64, x64.
    pub arch: String,
    /// The separator of paths (`/`, `\`).
    pub sep: String,
    /// The uncompressed audio the system speaks into (aiff, wav).
    pub lossless_audio: String,
}

/// A tool as a driver sees it: where its managed folder is, its python if it has one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolView {
    pub stage: String,
    pub env: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python: Option<String>,
}

/// One thing to perceive.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub verb: String,
    pub input: String,
    /// The file to write (speak).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    /// A folder of cpt's for this job only: steps run in it, and it is removed afterwards.
    pub scratch: String,
    pub host: Host,
    pub tools: BTreeMap<String, ToolView>,
    /// What the operator set for the engine (a model file, a language).
    pub options: BTreeMap<String, String>,
}

/// One program to run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// The tool whose program it is.
    pub tool: String,
    /// The program's name (no folder: cpt finds it for this machine).
    pub program: String,
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// The programs for one job, and where the result is: `stdout` (of the last step) or a
/// file in the scratch folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub result: String,
}

pub const STDOUT: &str = "stdout";

pub trait Driver {
    fn describe(&self) -> DriverDescribe;
    fn plan(&self, job: &Job) -> Result<Plan, String>;
    /// The text the result stands for. By default, the result as it is.
    fn read(&self, _job: &Job, raw: &str) -> Result<String, String> {
        Ok(raw.to_owned())
    }
    /// Options a built-in driver takes from cpt's environment when the operator leaves them
    /// unset: option -> variable (`model` -> `CPT_WHISPER_MODEL`). cpt reads them, and
    /// `cpt run` passes them on to sessions. Not on the wire: a module never reads cpt's
    /// environment.
    fn env_options(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }
}

/// Join `name` to `dir` with the job's separator.
pub fn join(job: &Job, dir: &str, name: &str) -> String {
    if dir.ends_with(&job.host.sep) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{}{name}", job.host.sep)
    }
}

// ---- the wire -------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum DriverRequest {
    DriverDescribe,
    Plan { job: Box<Job> },
    Read { job: Box<Job>, raw: String },
}

/// Answer one request: the guest side.
pub fn serve(driver: &dyn Driver, request: &[u8]) -> Vec<u8> {
    let answer = match serde_json::from_slice::<DriverRequest>(request) {
        Err(e) => Err(format!("bad request: {e}")),
        Ok(DriverRequest::DriverDescribe) => Ok(json!(driver.describe())),
        Ok(DriverRequest::Plan { job }) => driver.plan(&job).map(|p| json!(p)),
        Ok(DriverRequest::Read { job, raw }) => driver.read(&job, &raw).map(Value::String),
    };
    let v = match answer {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    };
    serde_json::to_vec(&v).unwrap_or_else(|_| br#"{"err":"cannot write the answer"}"#.to_vec())
}

/// The exports of a driver module, for `$driver` (an expression of a type that implements
/// [`Driver`]). The same three functions as an adapter module ([`crate::wire`]).
#[macro_export]
macro_rules! export_driver {
    ($driver:expr) => {
        #[no_mangle]
        pub extern "C" fn cpt_abi_version() -> u32 {
            $crate::wire::ABI_VERSION
        }

        #[no_mangle]
        pub extern "C" fn cpt_alloc(len: u32) -> u32 {
            let mut v = ::std::vec::Vec::<u8>::with_capacity(len as usize);
            let p = v.as_mut_ptr();
            ::std::mem::forget(v);
            p as u32
        }

        #[no_mangle]
        pub extern "C" fn cpt_call(ptr: u32, len: u32) -> u64 {
            // SAFETY: `ptr` came from `cpt_alloc(len)` and the host filled `len` bytes.
            let request = unsafe { ::std::vec::Vec::from_raw_parts(ptr as *mut u8, len as usize, len as usize) };
            let out = $crate::driver::serve(&$driver, &request).into_boxed_slice();
            let n = out.len() as u64;
            let p = ::std::boxed::Box::into_raw(out) as *mut u8 as u32 as u64;
            (p << 32) | n
        }
    };
}

// ---- built-in drivers -----------------------------------------------------------------

pub mod builtin {
    use super::*;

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
                    },
                    Step {
                        tool: "whisper_cpp".into(),
                        program: "whisper-cli".into(),
                        args: ["-m", model, "-l", &language, "-nt", "-np", "-f", &wav].iter().map(|s| (*s).to_owned()).collect(),
                        env: BTreeMap::new(),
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
}
