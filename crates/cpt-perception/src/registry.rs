//! An operator's generation extension manifest (`cpt.generation-extension/1`), checked
//! and projected into an [`Engine`]. No I/O: the host reads the file within
//! [`MAX_MANIFEST`] bytes, applies the operator-engine boundary and verifies the pinned
//! program or module.
use crate::{Backend, Engine, Registration, Verb};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Component, Path};

pub const SCHEMA: &str = "cpt.generation-extension/1";
/// The largest manifest the host reads.
pub const MAX_MANIFEST: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Transport {
    Command {
        argv: Vec<String>,
        sha256: String,
    },
    Wasm {
        path: String,
        sha256: String,
        #[serde(default)]
        tools: Vec<String>,
        #[serde(default)]
        optional_tools: Vec<String>,
        #[serde(default)]
        options: BTreeMap<String, String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    id: String,
    backend: Backend,
    capability: Verb,
    estimate_microusd: Option<u64>,
    quality_rank: Option<u16>,
    network: bool,
    #[serde(default = "prompt_extensions")]
    exts: Vec<String>,
    #[serde(default)]
    platforms: Vec<String>,
    transport: Transport,
}

fn prompt_extensions() -> Vec<String> {
    vec!["txt".into(), "md".into()]
}

/// The engine `bytes` declare, and its backend. `origin` (the file) prefixes a JSON error.
/// The engine carries the manifest's SHA-256 and, for a command, the program's pin.
pub fn parse(bytes: &[u8], origin: &str) -> Result<(Engine, Backend), String> {
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|e| format!("{origin}: {e}"))?;
    if manifest.schema != SCHEMA || !cpt_client::name::ok(&manifest.id) || !manifest.capability.generates() {
        return Err("expected cpt.generation-extension/1, a lowercase ID, and an image, video or music capability".into());
    }
    if manifest.exts.is_empty()
        || manifest.exts.iter().any(|ext| ext.is_empty() || ext.len() > 16 || !ext.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
    {
        return Err("exts must contain lowercase prompt file extensions".into());
    }
    if manifest.platforms.iter().any(|os| !matches!(os.as_str(), "darwin" | "linux" | "win32")) {
        return Err("platforms accepts darwin, linux and win32".into());
    }
    if manifest.backend.requires_network() && !manifest.network {
        return Err("http-api requires explicit network: true".into());
    }
    let mut engine = Engine {
        name: manifest.id,
        verb: manifest.capability,
        exts: manifest.exts,
        platforms: manifest.platforms,
        network: manifest.network,
        hosts: vec![],
        builtin: false,
        roles: vec![],
        command: vec![],
        needs: vec![],
        tools: vec![],
        optional_tools: vec![],
        driver: None,
        driver_sha256: None,
        options: BTreeMap::new(),
        model_ref: None,
        estimate_microusd: manifest.estimate_microusd,
        quality_rank: manifest.quality_rank,
        generation_model: None,
        generation_registration: Some(Registration { manifest_sha256: cpt_client::sha256_hex(bytes), command_sha256: None }),
    };

    match manifest.transport {
        Transport::Command { argv, sha256: pin } => {
            let pin = cpt_client::sha256_pin(&pin).unwrap_or_default();
            if pin.is_empty()
                || !argv.first().is_some_and(|p| Path::new(p).is_absolute() && !p.contains(['{', '}']))
                || argv.iter().any(|arg| arg.chars().any(char::is_control))
                || !argv.iter().skip(1).any(|arg| arg.contains("{in}"))
                || !argv.iter().skip(1).any(|arg| arg.contains("{out}"))
            {
                return Err("command requires an absolute program, executable SHA-256, and {in}/{out} arguments".into());
            }
            for arg in argv.iter().skip(1) {
                if arg.replace("{in}", "").replace("{out}", "").replace("{tmp}", "").contains(['{', '}']) {
                    return Err("command placeholders are {in}, {out}, and {tmp}".into());
                }
            }
            engine.command = argv;
            engine.generation_registration.as_mut().expect("registered engine").command_sha256 = Some(pin);
        }
        Transport::Wasm { path, sha256: pin, tools, optional_tools, options } => {
            let pin = cpt_client::sha256_pin(&pin).unwrap_or_default();
            if path.is_empty()
                || !Path::new(&path).components().all(|part| matches!(part, Component::Normal(_)))
                || pin.is_empty()
                || tools.iter().any(|id| !cpt_client::name::id_ok(id))
                || optional_tools.iter().any(|id| !cpt_client::name::id_ok(id))
            {
                return Err("WASM transport requires a relative module path, SHA-256, and valid tool IDs".into());
            }
            if tools.is_empty() && optional_tools.is_empty() {
                return Err("WASM transport requires at least one required or optional tool".into());
            }
            engine.driver = Some(path);
            engine.driver_sha256 = Some(pin);
            engine.tools = tools;
            engine.optional_tools = optional_tools;
            engine.options = options;
        }
    }
    Ok((engine, manifest.backend))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_projects_its_engine_and_backend() {
        // An absolute program on every OS (`/bin/x` is not absolute on Windows).
        let program = std::env::temp_dir().join("x").display().to_string();
        let text = serde_json::json!({"schema": SCHEMA, "id": "x", "backend": "model-tool", "capability": "music", "network": false,
            "transport": {"kind": "command", "argv": [program, "{in}", "{out}"], "sha256": "c".repeat(64)}})
        .to_string();
        let (engine, backend) = parse(text.as_bytes(), "x.json").unwrap();
        assert!(matches!(backend, Backend::ModelTool));
        assert_eq!((engine.verb, engine.exts.len()), (Verb::Music, 2));
        assert_eq!(engine.command, [program.as_str(), "{in}", "{out}"]);
        assert_eq!(engine.generation_registration.unwrap().manifest_sha256, cpt_client::sha256_hex(text.as_bytes()));
        assert!(parse(b"{", "x.json").err().unwrap().starts_with("x.json: "));
    }
}
