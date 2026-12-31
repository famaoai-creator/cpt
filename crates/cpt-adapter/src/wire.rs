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
//! A request is a [`Request`]; the answer is `{"ok": <result>}` or `{"err": "<why>"}` (with
//! `"kind": "unknown_request"` when the module has no such request). The `describe` answer
//! carries `capabilities`: the requests beyond [`REQUIRED`] that the module answers.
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

/// The requests every module answers: the wire's first ones.
pub const REQUIRED: &[&str] = &["describe", "launch", "classify", "render", "ask", "usage"];

/// Every request beyond [`REQUIRED`] that this dispatcher answers, by its `call` name. A
/// module says them in the `capabilities` of its `describe` answer, and the host goes by
/// that list alone: a request it does not name is not sent, and one it names and fails is
/// a failure, never "not supported". This says what the module can be asked, never what
/// it may do.
pub const CAPABILITIES: &[&str] = &[
    "render_event",
    "program_version",
    "usage_limit",
    "render_allow",
    "explain_failure",
    "spilled_result",
    "translate_hook",
    "hosted",
    "install_paths",
    "hosted_step",
    "hosted_allow",
    "hosted_guard",
    "translate_answer",
    "detect",
];

/// The requests that were on the wire before `capabilities` named more than its first
/// entries: every module that reports `capabilities` answers them, listed or not (a module
/// built before this list was complete names only some of [`CAPABILITIES`]).
pub const BEFORE_THE_LIST: &[&str] =
    &["explain_failure", "spilled_result", "translate_hook", "hosted", "install_paths", "hosted_step", "hosted_allow", "hosted_guard", "translate_answer"];

/// The `kind` of an error answer to a request the module's dispatcher does not have: the
/// machine-readable form of "not supported", apart from a request that ran and failed.
pub const UNKNOWN_REQUEST: &str = "unknown_request";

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
    /// A module that does not list it gets the legacy event form plus `TranslateAnswer`.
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
    /// A module without it has nothing to explain.
    ExplainFailure {
        error: String,
    },
    /// A module that does not list it names no usage limit.
    UsageLimit {
        error: String,
    },
    SpilledResult {
        text: String,
    },
    TranslateHook {
        payload: Value,
    },
    /// A module without these reaches no hosted connectors.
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
    /// A module without it leaves the answer as it was.
    TranslateAnswer {
        event: String,
        out: crate::HookOut,
    },
    /// A module that does not list it accepts the program.
    ProgramVersion {
        line: String,
    },
    /// A module without it declares no signs for `cpt llms`.
    Detect,
}

impl Request {
    /// The request's `call` name on the wire.
    pub fn name(&self) -> &'static str {
        match self {
            Request::Describe => "describe",
            Request::Launch { .. } => "launch",
            Request::Classify { .. } => "classify",
            Request::RenderAllow { .. } => "render_allow",
            Request::Render { .. } => "render",
            Request::RenderEvent { .. } => "render_event",
            Request::Ask { .. } => "ask",
            Request::Usage { .. } => "usage",
            Request::ExplainFailure { .. } => "explain_failure",
            Request::UsageLimit { .. } => "usage_limit",
            Request::SpilledResult { .. } => "spilled_result",
            Request::TranslateHook { .. } => "translate_hook",
            Request::Hosted => "hosted",
            Request::InstallPaths => "install_paths",
            Request::HostedStep { .. } => "hosted_step",
            Request::HostedAllow { .. } => "hosted_allow",
            Request::HostedGuard { .. } => "hosted_guard",
            Request::TranslateAnswer { .. } => "translate_answer",
            Request::ProgramVersion { .. } => "program_version",
            Request::Detect => "detect",
        }
    }
}

/// Answer one request: the guest side of the protocol.
pub fn serve(adapter: &dyn Adapter, request: &[u8]) -> Vec<u8> {
    // A request this dispatcher does not have is said by kind, so the host never reads
    // the words of an error to tell "not supported" from "failed".
    if let Ok(v) = serde_json::from_slice::<Value>(request) {
        if let Some(call) = v.get("call").and_then(Value::as_str) {
            if !REQUIRED.contains(&call) && !CAPABILITIES.contains(&call) {
                let v = json!({ "err": format!("bad request: this adapter has no request {call:?}"), "kind": UNKNOWN_REQUEST });
                return serde_json::to_vec(&v).unwrap_or_else(|_| br#"{"err":"cannot write the answer"}"#.to_vec());
            }
        }
    }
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
        Ok(Request::Detect) => Ok(json!(adapter.detect())),
    };
    let v = match answer {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    };
    serde_json::to_vec(&v).unwrap_or_else(|_| br#"{"err":"cannot write the answer"}"#.to_vec())
}

/// An error answer: its words, and its `kind` when the module gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub message: String,
    /// [`UNKNOWN_REQUEST`], or none (a module built before kinds, or a request that failed).
    pub kind: Option<String>,
}

/// Read an answer: the host side of the protocol.
pub fn read(bytes: &[u8]) -> Result<Value, Failed> {
    let fail = |message: String| Failed { message, kind: None };
    let mut v: Value = serde_json::from_slice(bytes).map_err(|e| fail(format!("the adapter answered no JSON: {e}")))?;
    if let Some(e) = v.get("err") {
        let kind = v.get("kind").and_then(Value::as_str).map(str::to_owned);
        return Err(Failed { message: e.as_str().unwrap_or("the adapter failed").to_owned(), kind });
    }
    v.get_mut("ok").map(Value::take).ok_or_else(|| fail("the adapter answered neither ok nor err".to_owned()))
}

/// [`read`], an error as its words only.
pub fn answer(bytes: &[u8]) -> Result<Value, String> {
    read(bytes).map_err(|f| f.message)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_is_required_or_a_capability_and_named_as_it_is_sent() {
        let rules = Box::<Rules>::default();
        let all = [
            Request::Describe,
            Request::Launch { rules },
            Request::Classify { tool: String::new(), input: Value::Null, cwd: String::new() },
            Request::RenderAllow { reason: String::new() },
            Request::Render { deny: None },
            Request::RenderEvent { event: String::new(), answer: HookEventAnswer::TellBeforeStop { reason: String::new() } },
            Request::Ask { resume: None },
            Request::Usage { source: 0, file: String::new(), records: Vec::new() },
            Request::ExplainFailure { error: String::new() },
            Request::UsageLimit { error: String::new() },
            Request::SpilledResult { text: String::new() },
            Request::TranslateHook { payload: Value::Null },
            Request::Hosted,
            Request::InstallPaths,
            Request::HostedAllow { wanted: String::new() },
            Request::HostedGuard { name: String::new(), path: String::new(), home: String::new(), text: String::new() },
            Request::TranslateAnswer { event: String::new(), out: crate::HookOut::default() },
            Request::ProgramVersion { line: String::new() },
            Request::Detect,
        ];
        let mut named: Vec<&str> = all.iter().map(Request::name).collect();
        // HostedStep's `op` has no empty value to write here; its name is checked below.
        named.push("hosted_step");
        for r in &all {
            assert_eq!(json!(r)["call"], r.name(), "the name is the wire's tag");
        }
        let mut listed: Vec<&str> = REQUIRED.iter().chain(CAPABILITIES).copied().collect();
        named.sort_unstable();
        listed.sort_unstable();
        assert_eq!(named, listed, "a request is in REQUIRED or CAPABILITIES, once");
        assert!(BEFORE_THE_LIST.iter().all(|r| CAPABILITIES.contains(r)));
        // Every listed name is one the dispatcher reads (its fields may be missing, its name is known).
        for call in listed {
            let said = String::from_utf8(serve(&crate::builtin::claude::Claude, json!({ "call": call }).to_string().as_bytes())).unwrap();
            assert!(!said.contains(UNKNOWN_REQUEST), "{call}: {said}");
        }
    }

    #[test]
    fn a_request_the_module_does_not_have_is_said_by_kind() {
        let said = serve(&crate::builtin::claude::Claude, br#"{"call":"a_later_request","x":1}"#);
        let failed = read(&said).unwrap_err();
        assert_eq!(failed.kind.as_deref(), Some(UNKNOWN_REQUEST));
        // A request that is known and out of shape is a failure, not "unknown".
        let failed = read(&serve(&crate::builtin::claude::Claude, br#"{"call":"classify"}"#)).unwrap_err();
        assert_eq!(failed.kind, None, "{failed:?}");
        assert_eq!(read(br#"{"err":"x"}"#).unwrap_err(), Failed { message: "x".into(), kind: None });
        assert_eq!(answer(br#"{"ok":1}"#).unwrap(), json!(1));
    }
}
