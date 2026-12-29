//! The seam between cpt and the programs that perceive: an engine's **driver**.
//!
//! A tool (ffmpeg, whisper.cpp, an OCR program) is a native program cpt runs; it cannot
//! be WebAssembly. What differs from tool to tool is how it is called and how its output
//! is read. A driver says exactly that and nothing more:
//! * [`Driver::describe`]: its name, the verbs and extensions it serves, the tools it calls;
//! * [`Driver::next`]: the next round of programs to run after seeing earlier round
//!   results, or `None` to stop ([`Plan`]);
//! * [`Driver::read_result`]: what all rounds mean (the text of a transcript, say, and an
//!   optional extension-owned structured payload).
//!
//! [`Driver::plan`] and [`Driver::read`] remain the single-round building block: their
//! default `next` / `read_result` adapters serve simple perception drivers and device
//! drivers. There is no silent protocol downgrade for a WebAssembly module; driver modules
//! speak [`DRIVER_ABI_VERSION`].
//!
//! Like an adapter, a driver does no I/O: it reads no file and starts nothing. cpt runs the
//! steps, and checks them first: a step may run only a program of a tool the engine
//! declares (found where cpt finds that tool, pinned if it is pinned), and every path in
//! its arguments must be the input, the output, the scratch folder, a tool's managed
//! folder or a value the operator gave the engine. A driver can be a WebAssembly module
//! ([`export_driver!`](crate::export_driver)), loaded like an adapter: pinned by hash,
//! importing nothing, fresh for every call.

pub mod archives;
pub mod calendar;
pub mod devices;
pub mod media;
pub mod packages;
pub mod process;
pub mod prompts;
pub mod runtimes;
pub mod sandboxes;
pub mod schedulers;
pub mod secrets;
pub mod solvers;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The operating-system record name engine and driver platform lists use. `macos` and
/// `windows` are accepted aliases of the records' canonical names.
pub fn os_name(name: &str) -> &str {
    match name {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// What a driver is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriverDescribe {
    pub name: String,
    /// read, listen, speak.
    pub verbs: Vec<String>,
    pub exts: Vec<String>,
    /// The tool runtimes its steps must have (`cpt tools`). The engine does not run when
    /// one is absent.
    pub tools: Vec<String>,
    /// Tool runtimes it may use when the host has them. The host puts only the available
    /// ones in the job; a driver must look at `job.tools` before planning their steps.
    #[serde(default)]
    pub optional_tools: Vec<String>,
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
    /// A step whose process fails (it does not start, exits nonzero or times out) is a
    /// warning of its round, not the job's failure. If the round's result is absent after
    /// an optional step failed, that absence is a warning too; without such a failure, a
    /// missing result still fails the job. cpt
    /// still checks its tool, program, paths and environment before running it; a plan
    /// outside the contract is refused, not degraded.
    #[serde(default)]
    pub optional: bool,
}

/// The programs for one job, and where the result is: `stdout` (of the last step) or a
/// file in the scratch folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub result: String,
}

pub const STDOUT: &str = "stdout";

/// The host's bounds for one driver job. They are part of the ABI: a driver may not plan
/// past them, and the host refuses a plan that does. Time bounds are wall-clock bounds of
/// the programs cpt runs, not of the driver's own pure computation (which the module fuel
/// limit already bounds).
pub const ROUNDS_MAX: usize = 8;
pub const STEPS_PER_ROUND_MAX: usize = 8;
pub const STEPS_PER_JOB_MAX: usize = 32;
pub const ROUND_RESULT_BYTES_MAX: usize = 64 << 20;
pub const JOB_RESULT_BYTES_MAX: usize = 128 << 20;
/// Serialized bytes of one structured payload. It matches the core response envelope's
/// payload budget, so a driver payload cpt accepts can be carried without omission.
pub const PAYLOAD_BYTES_MAX: usize = 1 << 20;
pub const STEP_SECONDS_MAX: u64 = 1800;
pub const ROUND_SECONDS_MAX: u64 = 3600;
pub const JOB_SECONDS_MAX: u64 = 7200;

/// What one executed round gave the driver. `raw` is the round's stdout or result file,
/// as [`Plan::result`] names it. Warnings are host-observed degraded steps (an optional
/// step failed, or its optional result is absent); cpt does not interpret them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RoundResult {
    pub raw: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What a driver makes of the rounds. `payload` is extension-owned structured output; when
/// present it is a JSON object with a `schema` string. cpt checks that envelope shape and
/// its size, never the extension's fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriverOutput {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

/// The version of the driver wire protocol. It is separate from the adapter wire: driver
/// requests changed to multi-round while adapter requests did not.
pub const DRIVER_ABI_VERSION: u32 = 2;

pub trait Driver {
    fn describe(&self) -> DriverDescribe;
    /// The one round of a simple driver. Multi-round drivers override [`Driver::next`]
    /// instead; this remains the device-driver and single-round building block.
    fn plan(&self, _job: &Job) -> Result<Plan, String> {
        Err("the driver plans through next".to_owned())
    }
    /// The next round, after `rounds` rounds have run. `None` ends the job. The default
    /// is the simple driver's one [`Driver::plan`] as round 1.
    fn next(&self, job: &Job, rounds: &[RoundResult]) -> Result<Option<Plan>, String> {
        if rounds.is_empty() {
            self.plan(job).map(Some)
        } else {
            Ok(None)
        }
    }
    /// The text the result stands for. By default, the result as it is.
    fn read(&self, _job: &Job, raw: &str) -> Result<String, String> {
        Ok(raw.to_owned())
    }
    /// What the whole job means. The default is the simple driver's [`Driver::read`] of
    /// the last round, without a structured payload.
    fn read_result(&self, job: &Job, rounds: &[RoundResult]) -> Result<DriverOutput, String> {
        let raw = rounds.last().map(|round| round.raw.as_str()).ok_or_else(|| "the driver ended without a round".to_owned())?;
        Ok(DriverOutput { text: self.read(job, raw)?, payload: None })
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
    /// Single-round planning, kept as a first-class request for device drivers. Perception
    /// jobs use `Next` and `ReadResult`; there is no silent downgrade to this request.
    Plan {
        job: Box<Job>,
    },
    Read {
        job: Box<Job>,
        raw: String,
    },
    Next {
        job: Box<Job>,
        rounds: Vec<RoundResult>,
    },
    ReadResult {
        job: Box<Job>,
        rounds: Vec<RoundResult>,
    },
}

/// Answer one request: the guest side.
pub fn serve(driver: &dyn Driver, request: &[u8]) -> Vec<u8> {
    let answer = match serde_json::from_slice::<DriverRequest>(request) {
        Err(e) => Err(format!("bad request: {e}")),
        Ok(DriverRequest::DriverDescribe) => Ok(json!(driver.describe())),
        Ok(DriverRequest::Plan { job }) => driver.plan(&job).map(|p| json!(p)),
        Ok(DriverRequest::Read { job, raw }) => driver.read(&job, &raw).map(Value::String),
        Ok(DriverRequest::Next { job, rounds }) => driver.next(&job, &rounds).map(|plan| json!(plan)),
        Ok(DriverRequest::ReadResult { job, rounds }) => driver.read_result(&job, &rounds).map(|output| json!(output)),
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
            $crate::driver::DRIVER_ABI_VERSION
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
