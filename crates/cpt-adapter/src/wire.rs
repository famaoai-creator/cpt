//! An adapter as a WebAssembly module.
//!
//! The module exports its memory and three functions, and imports nothing (no WASI): it
//! cannot read a file, open a socket or see the clock. cpt sends it one JSON request at a
//! time and reads one JSON answer.
//!
//! ```text
//! cpt_abi_version() -> u32                 // ABI_VERSION
//! cpt_alloc(len: u32) -> u32               // room for a request of len bytes
//! cpt_call(ptr: u32, len: u32) -> u64      // the request there; the answer at (hi, lo) = (ptr, len)
//! ```
//!
//! A request is a [`Request`]; the answer is `{"ok": <result>}` or `{"err": "<why>"}`.
//! [`export!`](crate::export) writes those functions for an [`Adapter`]:
//!
//! ```ignore
//! cpt_adapter::export!(cpt_adapter::builtin::devin::Devin);
//! ```

use crate::{Adapter, HookEventAnswer, Rules};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

/// The version of this protocol; cpt refuses a module with another.
pub const ABI_VERSION: u32 = 1;

/// Optional requests supported by this wire dispatcher. Missing on legacy guests.
/// This advertises protocol support only, never an authorization.
pub const CAPABILITIES: &[&str] = &["render_event", "program_version", "usage_limit", "render_allow"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Request {
    Describe,
    Launch {
        rules: Box<Rules>,
    },
    Classify {
        tool: String,
        input: Value,
        cwd: String,
    },
    RenderAllow {
        reason: String,
    },
    Render {
        deny: Option<String>,
    },
    /// A module built before this answers it as a bad request: the host falls back to
    /// the legacy event form plus `TranslateAnswer`.
    RenderEvent {
        event: String,
        answer: HookEventAnswer,
    },
    Ask {
        resume: Option<String>,
    },
    Usage {
        source: usize,
        file: String,
        records: Vec<String>,
    },
    /// A module built before this request answers it as a bad request: the host reads that
    /// as nothing to explain.
    ExplainFailure {
        error: String,
    },
    /// A module built before this request answers it as a bad request: the host reads that
    /// as no usage limit.
    UsageLimit {
        error: String,
    },
    SpilledResult {
        text: String,
    },
    TranslateHook {
        payload: Value,
    },
    /// Like `ExplainFailure`, a module built before these answers them as bad requests:
    /// the host reads that as no hosted connectors.
    Hosted,
    InstallPaths,
    HostedStep {
        op: Box<crate::hosted::Op>,
        so_far: Vec<Value>,
        run_dir: String,
    },
    HostedAllow {
        wanted: String,
    },
    HostedGuard {
        name: String,
        path: String,
        home: String,
        text: String,
    },
    /// A module built before this answers it as a bad request: the host keeps the answer as
    /// it was.
    TranslateAnswer {
        event: String,
        out: crate::HookOut,
    },
    /// A module built before this answers it as a bad request: the host accepts the program.
    ProgramVersion {
        line: String,
    },
}

/// Answer one request: the guest side of the protocol.
pub fn serve(adapter: &dyn Adapter, request: &[u8]) -> Vec<u8> {
    let answer = match serde_json::from_slice::<Request>(request) {
        Err(e) => Err(format!("bad request: {e}")),
        Ok(Request::Describe) => {
            let mut description = json!(adapter.describe());
            description["capabilities"] = json!(CAPABILITIES);
            Ok(description)
        }
        Ok(Request::Launch { rules }) => adapter.launch(&rules).map(|l| json!(l)),
        Ok(Request::Classify { tool, input, cwd }) => adapter.classify(&tool, &input, Path::new(&cwd)).map(|r| json!(r)),
        Ok(Request::RenderAllow { reason }) => Ok(json!(adapter.render_allow(&reason))),
        Ok(Request::Render { deny }) => Ok(json!(adapter.render(deny.as_deref()))),
        Ok(Request::RenderEvent { event, answer }) => Ok(json!(adapter.render_event(&event, &answer))),
        Ok(Request::Ask { resume }) => Ok(json!(adapter.ask(resume.as_deref()))),
        Ok(Request::Usage { source, file, records }) => adapter.usage(source, &file, &records).map(|u| json!(u)),
        Ok(Request::ExplainFailure { error }) => Ok(json!(adapter.explain_failure(&error))),
        Ok(Request::UsageLimit { error }) => Ok(json!(adapter.usage_limit(&error))),
        Ok(Request::SpilledResult { text }) => Ok(json!(adapter.spilled_result(&text))),
        Ok(Request::TranslateHook { mut payload }) => {
            adapter.translate_hook(&mut payload);
            Ok(payload)
        }
        Ok(Request::Hosted) => Ok(json!(adapter.hosted())),
        Ok(Request::InstallPaths) => Ok(json!(adapter.install_paths())),
        Ok(Request::HostedStep { op, so_far, run_dir }) => adapter.hosted_step(&op, &so_far, &run_dir).map(|s| json!(s)),
        Ok(Request::HostedAllow { wanted }) => Ok(json!(adapter.hosted_allow(&wanted))),
        Ok(Request::HostedGuard { name, path, home, text }) => Ok(json!(adapter.hosted_guard(&name, &path, &home, &text))),
        Ok(Request::TranslateAnswer { event, mut out }) => {
            adapter.translate_answer(&event, &mut out);
            Ok(json!(out))
        }
        Ok(Request::ProgramVersion { line }) => adapter.program_version(&line).map(|()| Value::Null),
    };
    let v = match answer {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    };
    serde_json::to_vec(&v).unwrap_or_else(|_| br#"{"err":"cannot write the answer"}"#.to_vec())
}

/// Read an answer: the host side of the protocol.
pub fn answer(bytes: &[u8]) -> Result<Value, String> {
    let mut v: Value = serde_json::from_slice(bytes).map_err(|e| format!("the adapter answered no JSON: {e}"))?;
    if let Some(e) = v.get("err") {
        return Err(e.as_str().unwrap_or("the adapter failed").to_owned());
    }
    v.get_mut("ok").map(Value::take).ok_or_else(|| "the adapter answered neither ok nor err".to_owned())
}

/// The exports of an adapter module, for `$adapter` (an expression of a type that
/// implements [`Adapter`]). Build with `--target wasm32-unknown-unknown` as a `cdylib`.
#[macro_export]
macro_rules! export {
    ($adapter:expr) => {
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

        /// The request is the bytes `cpt_alloc` gave room for; the answer stays in the
        /// module's memory (the instance lives for a few calls).
        #[no_mangle]
        pub extern "C" fn cpt_call(ptr: u32, len: u32) -> u64 {
            // SAFETY: `ptr` came from `cpt_alloc(len)` and the host filled `len` bytes.
            let request = unsafe { ::std::vec::Vec::from_raw_parts(ptr as *mut u8, len as usize, len as usize) };
            let out = $crate::wire::serve(&$adapter, &request).into_boxed_slice();
            let n = out.len() as u64;
            let p = ::std::boxed::Box::into_raw(out) as *mut u8 as u32 as u64;
            (p << 32) | n
        }
    };
}
