//! A built-in adapter, loaded by cpt as a WebAssembly module: the same one, under its own
//! name and folder (`<name>-wasm`: a loaded adapter may not take a built-in's), nothing
//! else changed. The feature picks which.
use cpt_adapter::{Adapter, AskProtocol, Describe, HookOut, Launch, Reach, Rules, Usage};
use serde_json::Value;
use std::path::Path;

#[cfg(feature = "claude")]
use cpt_adapter::builtin::claude::Claude as Inner;
#[cfg(feature = "codex")]
use cpt_adapter::builtin::codex::Codex as Inner;
#[cfg(feature = "devin")]
use cpt_adapter::builtin::devin::Devin as Inner;
#[cfg(feature = "grok")]
use cpt_adapter::builtin::grok::Grok as Inner;
#[cfg(feature = "agy")]
use cpt_adapter::builtin::agy::Agy as Inner;
#[cfg(feature = "api")]
use cpt_adapter::builtin::api::Api as Inner;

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
    fn render(&self, deny: Option<&str>) -> HookOut {
        Inner.render(deny)
    }
    fn ask(&self, resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Inner.ask(resume)
    }
    fn usage(&self, source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        Inner.usage(source, file, records)
    }
}

cpt_adapter::export!(Wasm);
