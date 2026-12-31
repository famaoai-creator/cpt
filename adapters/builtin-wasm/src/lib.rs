//! A built-in adapter, loaded by cpt as a WebAssembly module: the same one, under its own
//! name and folder (`<name>-wasm`: a loaded adapter may not take a built-in's), nothing
//! else changed. The feature picks which.
use cpt_adapter::hosted::{Hosted, Op, Step};
use cpt_adapter::{Adapter, AskProtocol, Describe, HookEventAnswer, HookOut, Launch, Reach, Rules, Usage};
use serde_json::Value;
use std::path::Path;

#[cfg(feature = "agy")]
use cpt_adapter::builtin::agy::Agy as Inner;
#[cfg(feature = "api")]
use cpt_adapter::builtin::api::Api as Inner;
#[cfg(feature = "claude")]
use cpt_adapter::builtin::claude::Claude as Inner;
#[cfg(feature = "codex")]
use cpt_adapter::builtin::codex::Codex as Inner;
#[cfg(feature = "cursor")]
use cpt_adapter::builtin::cursor::Cursor as Inner;
#[cfg(feature = "devin")]
use cpt_adapter::builtin::devin::Devin as Inner;
#[cfg(feature = "grok")]
use cpt_adapter::builtin::grok::Grok as Inner;

#[derive(Debug)]
struct Wasm;

impl Adapter for Wasm {
    fn describe(&self) -> Describe {
        let d = Inner.describe();
        Describe { name: format!("{}-wasm", d.name), home_suffix: format!(".{}-wasm", d.name), ..d }
    }
    fn launch(&self, rules: &Rules) -> Result<Launch, String> {
        Inner.launch(rules)
    }
    fn classify(&self, tool: &str, input: &Value, cwd: &Path) -> Result<Reach, String> {
        Inner.classify(tool, input, cwd)
    }
    fn render_allow(&self, reason: &str) -> Option<HookOut> {
        Inner.render_allow(reason)
    }
    fn usage_limit(&self, error: &str) -> Option<cpt_adapter::UsageLimit> {
        Inner.usage_limit(error)
    }
    fn spilled_result(&self, text: &str) -> Option<String> {
        Inner.spilled_result(text)
    }
    fn render(&self, deny: Option<&str>) -> HookOut {
        Inner.render(deny)
    }
    fn ask(&self, resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Inner.ask(resume)
    }
    fn usage(&self, source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        Inner.usage(source, file, records)
    }
    fn translate_hook(&self, payload: &mut Value) {
        Inner.translate_hook(payload);
    }
    fn render_event(&self, event: &str, answer: &HookEventAnswer) -> HookOut {
        Inner.render_event(event, answer)
    }
    fn translate_answer(&self, event: &str, out: &mut HookOut) {
        Inner.translate_answer(event, out);
    }
    fn explain_failure(&self, error: &str) -> Option<String> {
        Inner.explain_failure(error)
    }
    fn install_paths(&self) -> Vec<String> {
        Inner.install_paths()
    }
    fn detect(&self) -> Vec<cpt_adapter::detect::Sign> {
        Inner.detect()
    }
    fn hosted(&self) -> Option<Hosted> {
        Inner.hosted()
    }
    fn hosted_step(&self, op: &Op, so_far: &[Value], run_dir: &str) -> Result<Step, String> {
        Inner.hosted_step(op, so_far, run_dir)
    }
    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        Inner.hosted_allow(wanted)
    }
    fn hosted_guard(&self, name: &str, path: &str, home: &str, text: &str) -> Option<String> {
        Inner.hosted_guard(name, path, home, text)
    }
    fn program_version(&self, line: &str) -> Result<(), String> {
        Inner.program_version(line)
    }
}

cpt_adapter::export!(Wasm);
