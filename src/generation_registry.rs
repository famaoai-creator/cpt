//! Operator-registered generation extensions projected into the existing Engine seam.
use crate::perceive::{Engine, Verb};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};

pub const DIR: &str = "generation-extensions";
const SCHEMA: &str = "cpt.generation-extension/1";
const MAX_MANIFEST: u64 = 64 * 1024;

pub use cpt_perception::Registration;

use cpt_perception::Backend;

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

fn identifier(text: &str) -> bool {
    crate::name::ok(text)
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
        file.take(MAX_MANIFEST + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_MANIFEST {
            return Err("generation extension manifest exceeds 64 KiB".into());
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if manifest.schema != SCHEMA || !identifier(&manifest.id) || !manifest.capability.generates() {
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
            generation_registration: Some(Registration { manifest_sha256: crate::audit::sha256_hex(&bytes), command_sha256: None }),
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
                    || tools.iter().any(|id| !crate::name::id_ok(id))
                    || optional_tools.iter().any(|id| !crate::name::id_ok(id))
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
        crate::perceive::check_operator_engine(&engine)?;
        Ok(Self { engine, backend: manifest.backend, bytes })
    }

    pub fn describe(&self) -> Value {
        let registration = self.engine.generation_registration.as_ref().expect("registered engine");
        json!({"id":self.engine.name,"backend":self.backend,"capability":self.engine.verb,
            "network":self.engine.network,"sha256":registration.manifest_sha256,
            "transport":if self.engine.driver.is_some() {"wasm"} else {"command"}})
    }

    fn verify_artifact(&self, config: &Path) -> Result<(), crate::CptError> {
        if let Some(driver) = &self.engine.driver {
            let directory = config.canonicalize().map_err(|e| format!("{}: {e}", config.display()))?;
            let path = directory.join(driver);
            if path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))? != path {
                return Err(crate::CptError::refused("the generation WASM module may not traverse links"));
            }
            let pin = self.engine.driver_sha256.as_deref().ok_or("missing WASM pin")?;
            use cpt_adapter::driver::Driver;
            let described = crate::adapter::wasm::WasmDriver::load(&path, pin)?.describe();
            let verb = format!("{:?}", self.engine.verb).to_lowercase();
            if !described.verbs.contains(&verb) {
                return Err("WASM driver capability does not match the manifest".into());
            }
            crate::perceive::check_driver_tools(&self.engine, &described)?;
        } else {
            let pin = self.engine.generation_registration.as_ref().and_then(|r| r.command_sha256.as_deref()).ok_or("missing executable pin")?;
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
            return Err(format!("{}: registration must be a regular file", path.display()));
        }
        let entry = Entry::read(&path)?;
        if path.file_stem().and_then(|name| name.to_str()) != Some(&entry.engine.name) {
            return Err(format!("{}: filename must match the generation extension ID", path.display()));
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

pub fn register(root: Option<&Path>, config: &Path, state: &Path, path: &Path, expected: &str) -> Result<Value, crate::CptError> {
    let entry = Entry::read(path)?;
    let registration = entry.engine.generation_registration.as_ref().expect("registered engine");
    if expected != registration.manifest_sha256 {
        return Err("generation extension manifest changed; review a fresh check result".into());
    }
    entry.verify_artifact(config)?;
    let dir = config.join(DIR);
    if dir.is_symlink() {
        return Err("generation-extensions must be a directory inside CPT config".into());
    }
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock_path = dir.join(".register.lock");
    if lock_path.is_symlink() {
        return Err(crate::CptError::refused("generation registry lock may not be a link"));
    }
    let _lock = crate::platform::lock_file(&lock_path)?;
    let target = dir.join(format!("{}.json", entry.engine.name));
    if target.symlink_metadata().is_ok() {
        if target.is_symlink() || Entry::read(&target)?.bytes != entry.bytes {
            return Err("the generation extension ID is already registered with different content".into());
        }
        return Ok(json!({"status":"already-registered","extension":entry.describe()}));
    }
    let installed = crate::connect::Connections::load(config)?;
    if installed.kind(&entry.engine.name).is_some() || crate::perceive::builtin().iter().any(|e| e.name == entry.engine.name) {
        return Err("the generation extension ID is already used by another connection or engine".into());
    }
    crate::ext::standing(root, config, state)?;
    crate::intake::write_new(&target, &entry.bytes)?;
    Ok(json!({"status":"pending-acceptance","extension":entry.describe()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(manifest: &Value) -> Result<Entry, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        std::fs::write(&path, manifest.to_string()).unwrap();
        Entry::read(&path)
    }

    fn command_manifest() -> Value {
        json!({
            "schema": SCHEMA, "id": "cmd-image", "backend": "comfyui", "capability": "image",
            "network": false, "estimate_microusd": 7, "quality_rank": 3,
            "transport": {"kind": "command", "argv": ["/bin/gen", "{in}", "--out={out}", "{tmp}"], "sha256": "A".repeat(64)}
        })
    }

    #[test]
    fn a_command_manifest_projects_an_engine_with_its_pins() {
        let text = command_manifest().to_string();
        let entry = read(&command_manifest()).unwrap();
        let e = &entry.engine;
        assert_eq!((e.name.as_str(), e.verb, e.exts.clone()), ("cmd-image", Verb::Image, vec!["txt".to_string(), "md".to_string()]));
        assert_eq!(e.command, ["/bin/gen", "{in}", "--out={out}", "{tmp}"]);
        assert_eq!((e.estimate_microusd, e.quality_rank, e.network, e.builtin), (Some(7), Some(3), false, false));
        assert!(e.driver.is_none() && e.tools.is_empty() && e.hosts.is_empty() && e.generation_model.is_none());
        let registration = e.generation_registration.as_ref().unwrap();
        assert_eq!(registration.manifest_sha256, crate::audit::sha256_hex(text.as_bytes()));
        assert_eq!(registration.command_sha256.as_deref(), Some("a".repeat(64).as_str()));
        assert_eq!(entry.bytes, text.as_bytes());
        assert_eq!(
            entry.describe(),
            json!({"id":"cmd-image","backend":"comfyui","capability":"image","network":false,
                   "sha256":registration.manifest_sha256,"transport":"command"})
        );
    }

    #[test]
    fn manifests_are_refused_with_one_message_per_rule() {
        let header = "expected cpt.generation-extension/1, a lowercase ID, and an image, video or music capability";
        let command = "command requires an absolute program, executable SHA-256, and {in}/{out} arguments";
        let wasm = "WASM transport requires a relative module path, SHA-256, and valid tool IDs";
        let cases: Vec<(&str, Value, &str)> = vec![
            ("/schema", json!("cpt.generation-extension/2"), header),
            ("/id", json!("Upper"), header),
            ("/capability", json!("read"), header),
            ("/exts", json!([]), "exts must contain lowercase prompt file extensions"),
            ("/exts", json!(["TXT"]), "exts must contain lowercase prompt file extensions"),
            ("/exts", json!(["a".repeat(17)]), "exts must contain lowercase prompt file extensions"),
            ("/platforms", json!(["macos"]), "platforms accepts darwin, linux and win32"),
            ("/backend", json!("http-api"), "http-api requires explicit network: true"),
            ("/transport/sha256", json!("abc"), command),
            ("/transport/argv", json!(["gen", "{in}", "{out}"]), command),
            ("/transport/argv", json!(["/bin/{x}", "{in}", "{out}"]), command),
            ("/transport/argv", json!(["/bin/gen", "{in}"]), command),
            ("/transport/argv", json!(["/bin/gen", "{out}"]), command),
            ("/transport/argv", json!(["/bin/gen", "{in}", "{out}\n"]), command),
            ("/transport/argv", json!(["/bin/gen", "{in}", "{out}", "{other}"]), "command placeholders are {in}, {out}, and {tmp}"),
            ("/transport", json!({"kind":"wasm","path":"../x.wasm","sha256":"a".repeat(64),"tools":["t"]}), wasm),
            ("/transport", json!({"kind":"wasm","path":"/x.wasm","sha256":"a".repeat(64),"tools":["t"]}), wasm),
            ("/transport", json!({"kind":"wasm","path":"","sha256":"a".repeat(64),"tools":["t"]}), wasm),
            ("/transport", json!({"kind":"wasm","path":"x.wasm","sha256":"","tools":["t"]}), wasm),
            ("/transport", json!({"kind":"wasm","path":"x.wasm","sha256":"a".repeat(64),"tools":["t t"]}), wasm),
            ("/transport", json!({"kind":"wasm","path":"x.wasm","sha256":"a".repeat(64)}), "WASM transport requires at least one required or optional tool"),
        ];
        for (pointer, value, message) in cases {
            let mut m = command_manifest();
            match m.pointer_mut(pointer) {
                Some(slot) => *slot = value.clone(),
                None => m[&pointer[1..]] = value.clone(),
            }
            assert_eq!(read(&m).err().as_deref(), Some(message), "{pointer} = {value}");
        }
        let mut m = command_manifest();
        m["unknown"] = json!(1);
        assert!(read(&m).err().unwrap().contains("unknown field"));
        let mut m = command_manifest();
        m["platforms"] = json!(["darwin", "linux", "win32"]);
        m["backend"] = json!("http-api");
        m["network"] = json!(true);
        m["exts"] = json!(["prompt1"]);
        let e = read(&m).unwrap().engine;
        assert_eq!((e.platforms.len(), e.network, e.exts), (3, true, vec!["prompt1".to_string()]));
        let mut m = command_manifest();
        m["transport"] = json!({"kind":"wasm","path":"d/x.wasm","sha256":"B".repeat(64),"optional_tools":["t"],"options":{"k":"v"}});
        let e = read(&m).unwrap().engine;
        assert_eq!((e.driver.as_deref(), e.driver_sha256.clone(), e.command.len()), (Some("d/x.wasm"), Some("b".repeat(64)), 0));
        assert_eq!((e.optional_tools, e.options.get("k").map(String::as_str)), (vec!["t".to_string()], Some("v")));
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; MAX_MANIFEST as usize + 1]).unwrap();
        assert_eq!(Entry::read(&big).err().as_deref(), Some("generation extension manifest exceeds 64 KiB"));
    }

    #[test]
    fn wasm_registration_checks_the_pinned_driver_capability() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("wasm-image.json");
        let module = dir.path().join("fixture.wasm");
        let description = br#"{"ok":{"name":"fixture","verbs":["image"],"exts":["txt"],"tools":[],"optional_tools":["generator"],"platforms":[]}}"#;
        let data: String = description.iter().map(|byte| format!("\\{byte:02x}")).collect();
        let result = (1024u64 << 32) | description.len() as u64;
        let bytes = wat::parse_str(format!(
            r#"(module
                 (memory (export "memory") 1)
                 (data (i32.const 1024) "{data}")
                 (func (export "cpt_abi_version") (result i32) i32.const 2)
                 (func (export "cpt_alloc") (param i32) (result i32) i32.const 4096)
                 (func (export "cpt_call") (param i32 i32) (result i64) i64.const {result})
               )"#
        ))
        .unwrap();
        std::fs::write(&module, &bytes).unwrap();
        let mut definition = json!({
            "schema": SCHEMA, "id": "wasm-image", "backend": "comfyui", "capability": "image",
            "network": true, "transport": {
                "kind":"wasm", "path":"fixture.wasm", "optional_tools":["generator"],
                "sha256":crate::audit::sha256_hex(&bytes),
            }
        });
        let write = |value: &Value| std::fs::write(&manifest, value.to_string()).unwrap();
        write(&definition);
        assert_eq!(check(dir.path(), &manifest).unwrap()["transport"], "wasm");
        definition["capability"] = json!("video");
        write(&definition);
        assert!(check(dir.path(), &manifest).unwrap_err().contains("capability"));
        definition["capability"] = json!("image");
        definition["transport"]["sha256"] = json!("0".repeat(64));
        write(&definition);
        assert!(check(dir.path(), &manifest).unwrap_err().contains("sha256"));
    }
}
