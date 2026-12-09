//! Operator-registered generation extensions projected into the existing Engine seam.
use crate::perceive::{Engine, Verb};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};

pub const DIR: &str = "generation-extensions";
const SCHEMA: &str = "cpt.generation-extension/1";
const MAX_MANIFEST: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Registration {
    pub manifest_sha256: String,
    pub command_sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Backend {
    Comfyui,
    ModelTool,
    HttpApi,
}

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
        tools: Vec<String>,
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

fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text.as_bytes()[0].is_ascii_alphanumeric()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub struct Entry {
    pub engine: Engine,
    backend: Backend,
    bytes: Vec<u8>,
}

impl Entry {
    fn read(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut bytes = Vec::new();
        file.take(MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_MANIFEST {
            return Err("generation extension manifest exceeds 64 KiB".into());
        }
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if manifest.schema != SCHEMA
            || !identifier(&manifest.id)
            || !manifest.capability.generates()
        {
            return Err("expected cpt.generation-extension/1, a lowercase ID, and an image, video or music capability".into());
        }
        if manifest.exts.is_empty()
            || manifest.exts.iter().any(|ext| {
                ext.is_empty()
                    || ext.len() > 16
                    || !ext
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            })
        {
            return Err("exts must contain lowercase prompt file extensions".into());
        }
        if manifest
            .platforms
            .iter()
            .any(|os| !matches!(os.as_str(), "darwin" | "linux" | "win32"))
        {
            return Err("platforms accepts darwin, linux and win32".into());
        }
        if matches!(manifest.backend, Backend::HttpApi) && !manifest.network {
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
            driver: None,
            driver_sha256: None,
            options: BTreeMap::new(),
            generation_registration: Some(Registration {
                manifest_sha256: crate::audit::sha256_hex(&bytes),
                command_sha256: None,
            }),
        };

        match manifest.transport {
            Transport::Command { argv, sha256: pin } => {
                if !sha256(&pin)
                    || !argv
                        .first()
                        .is_some_and(|p| Path::new(p).is_absolute() && !p.contains(['{', '}']))
                    || argv.iter().any(|arg| arg.chars().any(char::is_control))
                    || !argv.iter().skip(1).any(|arg| arg.contains("{in}"))
                    || !argv.iter().skip(1).any(|arg| arg.contains("{out}"))
                {
                    return Err("command requires an absolute program, executable SHA-256, and {in}/{out} arguments".into());
                }
                for arg in argv.iter().skip(1) {
                    if arg
                        .replace("{in}", "")
                        .replace("{out}", "")
                        .replace("{tmp}", "")
                        .contains(['{', '}'])
                    {
                        return Err("command placeholders are {in}, {out}, and {tmp}".into());
                    }
                }
                engine.command = argv;
                engine
                    .generation_registration
                    .as_mut()
                    .expect("registered engine")
                    .command_sha256 = Some(pin);
            }
            Transport::Wasm {
                path,
                sha256: pin,
                tools,
                options,
            } => {
                if path.is_empty()
                    || !Path::new(&path)
                        .components()
                        .all(|part| matches!(part, Component::Normal(_)))
                    || !sha256(&pin)
                    || tools.is_empty()
                    || tools.iter().any(|id| {
                        id.is_empty()
                            || id.len() > 64
                            || !id
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    })
                {
                    return Err("WASM transport requires a relative module path, SHA-256, and declared tools".into());
                }
                engine.driver = Some(path);
                engine.driver_sha256 = Some(pin);
                engine.tools = tools;
                engine.options = options;
            }
        }
        engine.check()?;
        Ok(Self {
            engine,
            backend: manifest.backend,
            bytes,
        })
    }

    pub fn describe(&self) -> Value {
        let registration = self
            .engine
            .generation_registration
            .as_ref()
            .expect("registered engine");
        json!({"id":self.engine.name,"backend":self.backend,"capability":self.engine.verb,
            "network":self.engine.network,"sha256":registration.manifest_sha256,
            "transport":if self.engine.driver.is_some() {"wasm"} else {"command"}})
    }

    fn verify_artifact(&self, config: &Path) -> Result<(), crate::CptError> {
        if let Some(driver) = &self.engine.driver {
            let directory = config.canonicalize().map_err(|e| e.to_string())?;
            let path = directory.join(driver);
            if path.canonicalize().map_err(|e| e.to_string())? != path {
                return Err(crate::CptError::refused("the generation WASM module may not traverse links"));
            }
            let pin = self
                .engine
                .driver_sha256
                .as_deref()
                .ok_or("missing WASM pin")?;
            use cpt_adapter::driver::Driver;
            let described = crate::adapter::wasm::WasmDriver::load(&path, pin)?.describe();
            let verb = format!("{:?}", self.engine.verb).to_lowercase();
            if !described.verbs.contains(&verb)
                || described
                    .tools
                    .iter()
                    .any(|tool| !self.engine.tools.contains(tool))
            {
                return Err("WASM driver capability or tools do not match the manifest".into());
            }
        } else {
            let pin = self
                .engine
                .generation_registration
                .as_ref()
                .and_then(|r| r.command_sha256.as_deref())
                .ok_or("missing executable pin")?;
            crate::ext::pin_holds(&self.engine.command[0], pin)?;
        }
        Ok(())
    }
}

pub fn load(config: &Path) -> Result<Vec<Entry>, String> {
    let dir = config.join(DIR);
    if dir.is_symlink() {
        return Err("generation-extensions must be a directory inside CPT config".into());
    }
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut entries = BTreeMap::new();
    for file in files {
        let file = file.map_err(|e| e.to_string())?;
        let path = file.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if !file.file_type().map_err(|e| e.to_string())?.is_file() {
            return Err(format!(
                "{}: registration must be a regular file",
                path.display()
            ));
        }
        let entry = Entry::read(&path)?;
        if path.file_stem().and_then(|name| name.to_str()) != Some(&entry.engine.name) {
            return Err(format!(
                "{}: filename must match the generation extension ID",
                path.display()
            ));
        }
        entries.insert(entry.engine.name.clone(), entry);
    }
    Ok(entries.into_values().collect())
}

pub fn check(config: &Path, path: &Path) -> Result<Value, String> {
    let entry = Entry::read(path)?;
    entry.verify_artifact(config)?;
    Ok(entry.describe())
}

pub fn register(
    root: Option<&Path>,
    config: &Path,
    state: &Path,
    path: &Path,
    expected: &str,
) -> Result<Value, crate::CptError> {
    let entry = Entry::read(path)?;
    let registration = entry
        .engine
        .generation_registration
        .as_ref()
        .expect("registered engine");
    if expected != registration.manifest_sha256 {
        return Err("generation extension manifest changed; review a fresh check result".into());
    }
    entry.verify_artifact(config)?;
    let dir = config.join(DIR);
    if dir.is_symlink() {
        return Err("generation-extensions must be a directory inside CPT config".into());
    }
    crate::platform::create_private_dir(&dir).map_err(|e| e.to_string())?;
    let lock_path = dir.join(".register.lock");
    if lock_path.is_symlink() {
        return Err(crate::CptError::refused("generation registry lock may not be a link"));
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let target = dir.join(format!("{}.json", entry.engine.name));
    if target.symlink_metadata().is_ok() {
        if target.is_symlink() || Entry::read(&target)?.bytes != entry.bytes {
            return Err(
                "the generation extension ID is already registered with different content".into(),
            );
        }
        return Ok(json!({"status":"already-registered","extension":entry.describe()}));
    }
    let installed = crate::connect::Connections::load(config)?;
    if installed.kind(&entry.engine.name).is_some()
        || crate::perceive::builtin()
            .iter()
            .any(|e| e.name == entry.engine.name)
    {
        return Err(
            "the generation extension ID is already used by another connection or engine".into(),
        );
    }
    crate::ext::standing(root, config, state)?;
    crate::intake::write_new(&target, &entry.bytes)?;
    Ok(json!({"status":"pending-acceptance","extension":entry.describe()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_registration_checks_the_pinned_driver_capability() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("wasm-image.json");
        let module = dir.path().join("fixture.wasm");
        let description = br#"{"ok":{"name":"fixture","verbs":["image"],"exts":["txt"],"tools":["generator"],"platforms":[]}}"#;
        let data: String = description
            .iter()
            .map(|byte| format!("\\{byte:02x}"))
            .collect();
        let result = (1024u64 << 32) | description.len() as u64;
        let bytes = wat::parse_str(format!(
            r#"(module
                 (memory (export "memory") 1)
                 (data (i32.const 1024) "{data}")
                 (func (export "cpt_abi_version") (result i32) i32.const 1)
                 (func (export "cpt_alloc") (param i32) (result i32) i32.const 4096)
                 (func (export "cpt_call") (param i32 i32) (result i64) i64.const {result})
               )"#
        ))
        .unwrap();
        std::fs::write(&module, &bytes).unwrap();
        let mut definition = json!({
            "schema": SCHEMA, "id": "wasm-image", "backend": "comfyui", "capability": "image",
            "network": true, "transport": {
                "kind":"wasm", "path":"fixture.wasm", "tools":["generator"],
                "sha256":crate::audit::sha256_hex(&bytes),
            }
        });
        let write = |value: &Value| std::fs::write(&manifest, value.to_string()).unwrap();
        write(&definition);
        assert_eq!(check(dir.path(), &manifest).unwrap()["transport"], "wasm");
        definition["capability"] = json!("video");
        write(&definition);
        assert!(check(dir.path(), &manifest)
            .unwrap_err()
            .contains("capability"));
        definition["capability"] = json!("image");
        definition["transport"]["sha256"] = json!("0".repeat(64));
        write(&definition);
        assert!(check(dir.path(), &manifest).unwrap_err().contains("sha256"));
    }
}
