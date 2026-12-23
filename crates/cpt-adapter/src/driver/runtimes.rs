//! The tool-runtime records cpt ships (`cpt tools`): Kyberion's, plus whisper.cpp for the
//! listen engine. Each is data in Kyberion's format, which cpt's core reads
//! (`tool-runtimes/<id>.json`); which records ship is the distribution's to say, here. The
//! operator's `<config>/tool-runtimes/` adds to them (same `tool_id`: the operator's wins).

/// The bundled records, in the order they are read: (file name without `.json`, text).
pub const BUNDLED: &[(&str, &str)] = &[
    ("ffmpeg", include_str!("../../tool-runtimes/ffmpeg.json")),
    ("poppler", include_str!("../../tool-runtimes/poppler.json")),
    ("tesseract", include_str!("../../tool-runtimes/tesseract.json")),
    ("espeak_ng", include_str!("../../tool-runtimes/espeak_ng.json")),
    ("mlx_whisper", include_str!("../../tool-runtimes/mlx_whisper.json")),
    ("faster_whisper", include_str!("../../tool-runtimes/faster_whisper.json")),
    ("whisper_cpp", include_str!("../../tool-runtimes/whisper_cpp.json")),
    ("apple_container", include_str!("../../tool-runtimes/apple_container.json")),
    ("cua_driver", include_str!("../../tool-runtimes/cua_driver.json")),
];

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backend {
    pub kind: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// What an install would run.
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub origin: String,
    pub steps: Vec<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<PathBuf>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Plan with the configured executable, including wrappers declaring the installer kind.
pub fn install_plan(b: &Backend, env: &Path, root: &Path, py: PathBuf, has_python: bool, version: &str) -> Plan {
    let mut cmd = vec![b.command.clone()];
    cmd.extend(b.args.iter().cloned());
    let mut env_vars = BTreeMap::new();
    let cache = root.join("cache");
    if (b.kind == "uv" || b.command == "uv") && b.args.first().map(String::as_str) == Some("pip") && b.args.get(1).map(String::as_str) == Some("install") {
        env_vars.insert("UV_CACHE_DIR".into(), cache.join("uv").display().to_string());
        let mut install = vec![b.command.clone(), "pip".into(), "install".into(), "--python".into(), py.display().to_string()];
        install.extend(b.args[2..].iter().cloned());
        let mut steps = Vec::new();
        if !has_python {
            steps.push(vec![b.command.clone(), "venv".into(), "--python".into(), version.to_owned(), env.display().to_string()]);
        }
        steps.push(install);
        return Plan { origin: "managed_python".into(), steps, target: Some(py), env: env_vars, note: b.description.clone() };
    }
    if (b.kind == "uv" || b.command == "uv") && b.args.first().map(String::as_str) == Some("tool") {
        env_vars.insert("UV_TOOL_DIR".into(), env.join("tools").display().to_string());
        env_vars.insert("UV_TOOL_BIN_DIR".into(), env.join("bin").display().to_string());
        env_vars.insert("UV_CACHE_DIR".into(), cache.join("uv").display().to_string());
        return Plan { origin: "uv_tool".into(), steps: vec![cmd], target: Some(env.join("bin")), env: env_vars, note: b.description.clone() };
    }
    // brew, winget, apt...: the tool lands on the host; the managed folder keeps the record.
    Plan { origin: "external_installer".into(), steps: vec![cmd], target: None, env: env_vars, note: b.description.clone() }
}
