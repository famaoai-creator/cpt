//! Adapters as WebAssembly modules (see [`cpt_adapter::wire`]).
//!
//! An operator adds one in `connections.toml`:
//!
//! ```toml
//! [gemini]
//! kind = "llm"
//! adapter = "adapters/gemini.wasm"      # relative to cpt's config folder
//! adapter_sha256 = "<64 lowercase hex digits>"
//! ```
//!
//! cpt loads it only when its bytes have that hash, it imports nothing (no WASI: no files,
//! no network, no clock) and it speaks this ABI version. Each call runs in a fresh
//! instance, with a memory cap and a fuel budget, so a module keeps no state between
//! calls and a loop or a leak ends the call, not cpt. A module that traps or answers
//! nonsense fails the call; the hook refuses then.

use super::{Adapter, AskProtocol, Describe, HookOut, Launch, Reach, Rules, Usage};
use cpt_adapter::wire::{self, Request, ABI_VERSION};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::{Path, PathBuf};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Memory a module may grow to.
const MEMORY_BYTES: usize = 64 << 20;
/// Work a call may do (wasmi fuel: about one per instruction). A launch of the Devin
/// adapter takes a few million; a module that loops stops in well under a second.
const FUEL: u64 = 200_000_000;

/// A loaded module of either kind (adapter or driver): pinned, importing nothing, and
/// run in a fresh instance for every call.
pub struct WasmModule {
    path: PathBuf,
    /// "adapter" or "driver", for messages.
    what: &'static str,
    engine: Engine,
    module: Module,
}

impl WasmModule {
    /// Load the module at `path`, if its bytes hash to `sha256`, it imports nothing and it
    /// speaks the adapter ABI.
    pub fn load(path: &Path, sha256: &str, what: &'static str) -> Result<Self, String> {
        Self::load_abi(path, sha256, what, ABI_VERSION)
    }

    /// Load a module speaking `expected_abi` (the adapter and driver wires version separately).
    fn load_abi(path: &Path, sha256: &str, what: &'static str, expected_abi: u32) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {what} {}: {e}", path.display()))?;
        let got = crate::audit::sha256_hex(&bytes);
        if !got.eq_ignore_ascii_case(sha256) {
            return Err(format!("{what} {} has sha256 {got}, not the {sha256} its connection pins", path.display()));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, &bytes).map_err(|e| format!("{what} {} is no WebAssembly module: {e}", path.display()))?;
        if let Some(i) = module.imports().next() {
            return Err(format!("{what} {} imports {}::{}; {what}s import nothing", path.display(), i.module(), i.name()));
        }
        let m = Self { path: path.to_path_buf(), what, engine, module };
        let version: i32 = m.with_instance(|store, inst| {
            let f = inst.get_typed_func::<(), i32>(&*store, "cpt_abi_version").map_err(|e| format!("no cpt_abi_version: {e}"))?;
            f.call(store, ()).map_err(|e| format!("cpt_abi_version failed: {e}"))
        })?;
        if version != expected_abi as i32 {
            return Err(format!("{what} {} speaks ABI {version}; cpt speaks {expected_abi}", path.display()));
        }
        Ok(m)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn with_instance<R>(&self, f: impl FnOnce(&mut Store<StoreLimits>, &wasmi::Instance) -> Result<R, String>) -> Result<R, String> {
        let mut store = Store::new(&self.engine, StoreLimitsBuilder::new().memory_size(MEMORY_BYTES).build());
        store.limiter(|l| l);
        store.set_fuel(FUEL).map_err(|e| e.to_string())?;
        let linker = <Linker<StoreLimits>>::new(&self.engine);
        let inst = linker
            .instantiate(&mut store, &self.module)
            .and_then(|pre| pre.start(&mut store))
            .map_err(|e| format!("{} {}: {e}", self.what, self.path.display()))?;
        f(&mut store, &inst)
    }

    /// One request (JSON), in a fresh instance; the answer's `ok`, shaped as `T`.
    pub fn call<T: DeserializeOwned>(&self, request: &impl serde::Serialize) -> Result<T, String> {
        let req = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        let bytes = self.with_instance(|store, inst| {
            let fail = |what: &str, e: &dyn std::fmt::Display| format!("{} {}: {what}: {e}", self.what, self.path.display());
            let memory = inst.get_memory(&*store, "memory").ok_or_else(|| fail("no memory", &"missing export"))?;
            let alloc = inst.get_typed_func::<i32, i32>(&*store, "cpt_alloc").map_err(|e| fail("cpt_alloc", &e))?;
            let call = inst.get_typed_func::<(i32, i32), i64>(&*store, "cpt_call").map_err(|e| fail("cpt_call", &e))?;
            let len = i32::try_from(req.len()).map_err(|e| fail("request", &e))?;
            let ptr = alloc.call(&mut *store, len).map_err(|e| fail("cpt_alloc", &e))?;
            memory.write(&mut *store, ptr as u32 as usize, &req).map_err(|e| fail("writing the request", &e))?;
            let at = call.call(&mut *store, (ptr, len)).map_err(|e| fail("cpt_call", &e))? as u64;
            let (p, n) = ((at >> 32) as usize, (at & 0xffff_ffff) as usize);
            let mut out = vec![0u8; n];
            memory.read(&*store, p, &mut out).map_err(|e| fail("reading the answer", &e))?;
            Ok(out)
        })?;
        let v = wire::answer(&bytes).map_err(|e| format!("{} {}: {e}", self.what, self.path.display()))?;
        serde_json::from_value(v).map_err(|e| format!("{} {} answered out of shape: {e}", self.what, self.path.display()))
    }
}

pub struct WasmAdapter {
    m: WasmModule,
    describe: Describe,
}

impl std::fmt::Debug for WasmAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WasmAdapter({}, {})", self.describe.name, self.m.path.display())
    }
}

impl WasmAdapter {
    /// Load the module at `path`, if its bytes hash to `sha256`.
    pub fn load(path: &Path, sha256: &str) -> Result<Self, String> {
        let m = WasmModule::load(path, sha256, "adapter")?;
        let describe = m.call(&Request::Describe)?;
        Ok(Self { m, describe })
    }

    fn call<T: DeserializeOwned>(&self, request: &Request) -> Result<T, String> {
        self.m.call(request)
    }
}

impl Adapter for WasmAdapter {
    fn describe(&self) -> Describe {
        self.describe.clone()
    }
    fn launch(&self, rules: &Rules) -> Result<Launch, String> {
        self.call(&Request::Launch { rules: Box::new(rules.clone()) })
    }
    fn classify(&self, tool: &str, input: &Value, cwd: &Path) -> Result<Reach, String> {
        self.call(&Request::Classify { tool: tool.to_owned(), input: input.clone(), cwd: cwd.to_string_lossy().into_owned() })
    }
    fn render(&self, deny: Option<&str>) -> HookOut {
        let out = self.call::<HookOut>(&Request::Render { deny: deny.map(str::to_owned) });
        match (out, deny) {
            (Ok(o), _) => o,
            // cpt allowed the call; silence lets it go on.
            (Err(_), None) => HookOut::default(),
            // The adapter cannot say no: say it the way most agents understand (a Claude
            // Code-style JSON and exit code 2). Silence would let the call through.
            (Err(e), Some(_)) => {
                let reason = format!("{}; {e}", deny.unwrap_or("the adapter failed, refusing"));
                HookOut { stdout: Some(cpt_adapter::claude_deny(&reason)), stderr: Some(reason), exit: 2 }
            }
        }
    }
    fn ask(&self, resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        self.call(&Request::Ask { resume: resume.map(str::to_owned) }).ok().flatten()
    }
    fn usage(&self, source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        self.call(&Request::Usage { source, file: file.to_owned(), records: records.to_vec() })
    }
    fn explain_failure(&self, error: &str) -> Option<String> {
        self.call(&Request::ExplainFailure { error: error.to_owned() }).ok().flatten()
    }
    fn usage_limit(&self, error: &str) -> Option<cpt_adapter::UsageLimit> {
        self.call(&Request::UsageLimit { error: error.to_owned() }).ok().flatten()
    }
    fn spilled_result(&self, text: &str) -> Option<String> {
        self.call(&Request::SpilledResult { text: text.to_owned() }).ok().flatten()
    }
    fn translate_hook(&self, payload: &mut Value) {
        if let Ok(translated) = self.call::<Value>(&Request::TranslateHook { payload: payload.clone() }) {
            *payload = translated;
        }
    }
    fn translate_answer(&self, event: &str, out: &mut HookOut) {
        if let Ok(translated) = self.call::<HookOut>(&Request::TranslateAnswer { event: event.to_owned(), out: out.clone() }) {
            *out = translated;
        }
    }
    fn install_paths(&self) -> Vec<String> {
        self.call(&Request::InstallPaths).unwrap_or_default()
    }
    fn hosted(&self) -> Option<cpt_adapter::hosted::Hosted> {
        self.call(&Request::Hosted).ok().flatten()
    }
    fn hosted_step(&self, op: &cpt_adapter::hosted::Op, so_far: &[Value], run_dir: &str) -> Result<cpt_adapter::hosted::Step, String> {
        self.call(&Request::HostedStep { op: Box::new(op.clone()), so_far: so_far.to_vec(), run_dir: run_dir.to_owned() })
    }
    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        self.call(&Request::HostedAllow { wanted: wanted.to_owned() }).ok().flatten()
    }
    fn program_version(&self, line: &str) -> Result<(), String> {
        // A module built before this request cannot say; the built-in adapters can.
        match self.call::<()>(&Request::ProgramVersion { line: line.to_owned() }) {
            Ok(()) => Ok(()),
            Err(e) if e.contains("bad request") => Ok(()),
            Err(e) => Err(e),
        }
    }
    fn hosted_guard(&self, name: &str, path: &str, home: &str, text: &str) -> Option<String> {
        // A module that cannot answer does not let the program start.
        self.call::<Option<String>>(&Request::HostedGuard { name: name.into(), path: path.into(), home: home.into(), text: text.into() })
            .unwrap_or_else(|e| Some(format!("the adapter could not check {path}: {e}")))
    }
}

/// An engine's driver as a WebAssembly module (see [`cpt_adapter::driver`]).
pub struct WasmDriver {
    m: WasmModule,
    describe: cpt_adapter::driver::DriverDescribe,
    sha256: String,
}

impl WasmDriver {
    pub fn load(path: &Path, sha256: &str) -> Result<Self, String> {
        let m = WasmModule::load_abi(path, sha256, "driver", cpt_adapter::driver::DRIVER_ABI_VERSION)?;
        let describe = m.call(&cpt_adapter::driver::DriverRequest::DriverDescribe)?;
        Ok(Self { m, describe, sha256: sha256.to_ascii_lowercase() })
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl cpt_adapter::driver::Driver for WasmDriver {
    fn describe(&self) -> cpt_adapter::driver::DriverDescribe {
        self.describe.clone()
    }
    fn plan(&self, job: &cpt_adapter::driver::Job) -> Result<cpt_adapter::driver::Plan, String> {
        self.m.call(&cpt_adapter::driver::DriverRequest::Plan { job: Box::new(job.clone()) })
    }
    fn read(&self, job: &cpt_adapter::driver::Job, raw: &str) -> Result<String, String> {
        self.m.call(&cpt_adapter::driver::DriverRequest::Read { job: Box::new(job.clone()), raw: raw.to_owned() })
    }

    fn next(&self, job: &cpt_adapter::driver::Job, rounds: &[cpt_adapter::driver::RoundResult]) -> Result<Option<cpt_adapter::driver::Plan>, String> {
        self.m.call(&cpt_adapter::driver::DriverRequest::Next { job: Box::new(job.clone()), rounds: rounds.to_vec() })
    }

    fn read_result(&self, job: &cpt_adapter::driver::Job, rounds: &[cpt_adapter::driver::RoundResult]) -> Result<cpt_adapter::driver::DriverOutput, String> {
        self.m.call(&cpt_adapter::driver::DriverRequest::ReadResult { job: Box::new(job.clone()), rounds: rounds.to_vec() })
    }
}
