//! Adapters as WebAssembly modules (see [`cpt_adapter::wire`]).
//!
//! An operator adds one in `connections.toml`:
//!
//! ```toml
//! [gemini]
//! kind = "llm"
//! adapter = "adapters/gemini.wasm"      # relative to cpt's config folder
//! adapter_sha256 = "<64 hex digits>"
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
use wasmi::{CompilationMode, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Memory a module may grow to.
pub const MEMORY_BYTES: usize = 64 << 20;
/// Work a call may do. A launch of the Devin adapter takes a few million under wasmi 2's
/// stable fuel costs, so this leaves ample room while still ending a loop promptly.
pub const FUEL: u64 = 50_000_000;
/// The most places a module may name for its program (each is started to ask its version).
const INSTALL_PATHS_MAX: usize = 16;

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

    pub(super) fn verified_bytes(path: &Path, sha256: &str, what: &str) -> Result<Vec<u8>, String> {
        let bytes = cpt_client::files::read_file_at_most(path, MEMORY_BYTES as u64).map_err(|e| format!("cannot read {what} {}: {e}", path.display()))?;
        let got = crate::audit::sha256_hex(&bytes);
        if !got.eq_ignore_ascii_case(sha256) {
            return Err(format!("{what} {} has sha256 {got}, not the {sha256} its connection pins", path.display()));
        }
        Ok(bytes)
    }

    /// Load a module speaking `expected_abi` (the adapter and driver wires version separately).
    fn load_abi(path: &Path, sha256: &str, what: &'static str, expected_abi: u32) -> Result<Self, String> {
        let bytes = Self::verified_bytes(path, sha256, what)?;
        let mut config = Config::default();
        config.consume_fuel(true);
        // Compile while loading as wasmi 0.40 did; lazy translation would make the
        // first call pay a different amount of fuel from later calls.
        config.compilation_mode(CompilationMode::Eager);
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
        let mut store =
            Store::new(&self.engine, StoreLimitsBuilder::new().memory_size(MEMORY_BYTES).memories(1).tables(4).table_elements(65_536).instances(1).build());
        store.limiter(|l| l);
        store.set_fuel(FUEL).map_err(|e| e.to_string())?;
        let linker = <Linker<StoreLimits>>::new(&self.engine);
        let inst = linker.instantiate_and_start(&mut store, &self.module).map_err(|e| format!("{} {}: {e}", self.what, self.path.display()))?;
        f(&mut store, &inst)
    }

    /// One request (JSON), in a fresh instance; the answer's `ok`, shaped as `T`.
    pub fn call<T: DeserializeOwned>(&self, request: &impl serde::Serialize) -> Result<T, String> {
        self.call_kind(request).map_err(|f| f.message)
    }

    /// [`WasmModule::call`], an error answer with the kind the module gave it.
    fn call_kind<T: DeserializeOwned>(&self, request: &impl serde::Serialize) -> Result<T, wire::Failed> {
        let plain = |message: String| wire::Failed { message, kind: None };
        let req = serde_json::to_vec(request).map_err(|e| plain(e.to_string()))?;
        let read = self.with_instance(|store, inst| {
            let fail = |what: &str, e: &dyn std::fmt::Display| format!("{} {}: {what}: {e}", self.what, self.path.display());
            let memory = inst.get_memory(&*store, "memory").ok_or_else(|| fail("no memory", &"missing export"))?;
            let alloc = inst.get_typed_func::<i32, i32>(&*store, "cpt_alloc").map_err(|e| fail("cpt_alloc", &e))?;
            let call = inst.get_typed_func::<(i32, i32), i64>(&*store, "cpt_call").map_err(|e| fail("cpt_call", &e))?;
            let len = i32::try_from(req.len()).map_err(|e| fail("request", &e))?;
            let ptr = alloc.call(&mut *store, len).map_err(|e| fail("cpt_alloc", &e))?;
            memory.write(&mut *store, ptr as u32 as usize, &req).map_err(|e| fail("writing the request", &e))?;
            let at = call.call(&mut *store, (ptr, len)).map_err(|e| fail("cpt_call", &e))? as u64;
            let (p, n) = ((at >> 32) as usize, (at & 0xffff_ffff) as usize);
            // Validate the whole slice in guest memory before decoding. Never allocate
            // a host buffer based on an unchecked guest length.
            if n > MEMORY_BYTES {
                return Err(fail("reading the answer", &"response exceeds the memory limit"));
            }
            let bytes = p
                .checked_add(n)
                .and_then(|end| memory.data(&*store).get(p..end))
                .ok_or_else(|| fail("reading the answer", &"response outside guest memory"))?;
            Ok(wire::read(bytes))
        });
        let v = read.map_err(plain)?.map_err(|f| wire::Failed { message: format!("{} {}: {}", self.what, self.path.display(), f.message), kind: f.kind })?;
        serde_json::from_value(v).map_err(|e| plain(format!("{} {} answered out of shape: {e}", self.what, self.path.display())))
    }
}

/// Whether a module built before `capabilities` (2026-12-16) says it has no such request.
/// Such a module cannot say it by kind, only in the words of the JSON reader compiled into
/// it. Those words are part of its pinned bytes and do not change with cpt or its
/// dependencies; a module built since reports `capabilities` and is never read this way.
fn said_unknown_before_capabilities(e: &str, variant: &str) -> bool {
    e.contains(&format!("bad request: unknown variant `{variant}`"))
}

/// What an optional request came to.
enum Optional<T> {
    Answered(T),
    /// The module does not have the request: not sent, or (a module without `capabilities`)
    /// answered as unknown.
    NotHad,
    /// The module has the request and it failed (a trap, no fuel left, an answer out of shape).
    Failed(String),
}

pub struct WasmAdapter {
    m: WasmModule,
    describe: Describe,
    capabilities: Option<Vec<String>>,
    /// The optional requests that failed where cpt goes on as if the module had nothing to
    /// say, each said once ([`WasmAdapter::read_as_nothing`]).
    said: std::sync::Mutex<Vec<&'static str>>,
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
        let mut value: Value = m.call(&Request::Describe)?;
        let capabilities = value
            .as_object_mut()
            .and_then(|o| o.remove("capabilities"))
            .map(serde_json::from_value::<Vec<String>>)
            .transpose()
            .map_err(|e| format!("invalid adapter capabilities: {e}"))?;
        let describe = serde_json::from_value(value).map_err(|e| format!("adapter {} answered out of shape: {e}", path.display()))?;
        Ok(Self { m, describe, capabilities, said: Default::default() })
    }

    /// Whether the module has the request `name`, by what it reports: the one decision.
    /// `None` for a module built before `capabilities`, which is asked and answers for itself.
    fn has(&self, name: &str) -> Option<bool> {
        let listed = self.capabilities.as_ref()?;
        Some(wire::REQUIRED.contains(&name) || wire::BEFORE_THE_LIST.contains(&name) || listed.iter().any(|c| c == name))
    }

    /// The optional requests this module has and cpt may ask it (for `cpt ext check`).
    pub fn optional_requests(&self) -> Vec<&'static str> {
        wire::CAPABILITIES.iter().copied().filter(|name| self.has(name) == Some(true)).collect()
    }

    /// Ask an optional request.
    fn optional<T: DeserializeOwned>(&self, request: &Request) -> Optional<T> {
        let name = request.name();
        let before_capabilities = match self.has(name) {
            Some(false) => return Optional::NotHad,
            Some(true) => false,
            None => true,
        };
        match self.m.call_kind::<T>(request) {
            Ok(answer) => Optional::Answered(answer),
            Err(f) if before_capabilities && (f.kind.as_deref() == Some(wire::UNKNOWN_REQUEST) || said_unknown_before_capabilities(&f.message, name)) => {
                Optional::NotHad
            }
            Err(f) => Optional::Failed(f.message),
        }
    }

    /// An optional request whose failure cpt can go on without (there is nothing to refuse):
    /// its answer, or `None`. A failure is not "nothing to say": it is written once per
    /// request to this process's diagnostics, and `cpt ext check` reports it.
    fn read_as_nothing<T: DeserializeOwned>(&self, request: &Request) -> Option<T> {
        match self.optional(request) {
            Optional::Answered(answer) => Some(answer),
            Optional::NotHad => None,
            Optional::Failed(e) => {
                self.say_failed(request.name(), &e);
                None
            }
        }
    }

    fn say_failed(&self, name: &'static str, e: &str) {
        let mut said = self.said.lock().unwrap_or_else(|p| p.into_inner());
        if !said.contains(&name) {
            said.push(name);
            crate::diag::warn(
                "adapter.failed",
                format!("the adapter's {name} failed and is read as nothing to say: {e}. Check the module with `cpt ext check`"),
            );
        }
    }

    /// Why cpt does not look at the install paths the module answered: it starts what it
    /// finds there, so they name the module's own program and nothing else.
    fn check_install_paths(&self, paths: &[String]) -> Result<(), String> {
        if paths.len() > INSTALL_PATHS_MAX {
            return Err(format!("it names {} places; at most {INSTALL_PATHS_MAX}", paths.len()));
        }
        let program = Path::new(&self.describe.program).file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let own = |p: &&String| {
            let file = Path::new(p).file_name().and_then(|n| n.to_str()).unwrap_or_default();
            file == program || cpt_client::platform::PATH_EXTS.iter().any(|ext| file == format!("{program}{ext}"))
        };
        match paths.iter().find(|p| !own(p)) {
            Some(bad) => Err(format!("{bad:?} is not its program {program:?}: every install path ends with the name `describe` gives as `program`")),
            None => Ok(()),
        }
    }

    /// Ask each optional request the module has once, with a small input, and say which
    /// fail: what `cpt ext check` shows the module's author before a session meets it.
    /// Only requests that answer "nothing" for an input they do not know are asked.
    pub fn failing_optional_requests(&self) -> Vec<String> {
        let probes = [
            Request::ExplainFailure { error: String::new() },
            Request::UsageLimit { error: String::new() },
            Request::SpilledResult { text: String::new() },
            Request::TranslateHook { payload: serde_json::json!({}) },
            Request::Hosted,
            Request::InstallPaths,
            Request::HostedAllow { wanted: String::new() },
            Request::RenderAllow { reason: String::new() },
            Request::Detect,
        ];
        let mut out = Vec::new();
        for probe in probes {
            if let Optional::Failed(e) = self.optional::<Value>(&probe) {
                out.push(format!("{}: {e}", probe.name()));
            }
        }
        if let Optional::Answered(paths) = self.optional::<Vec<String>>(&Request::InstallPaths) {
            out.extend(self.check_install_paths(&paths).err().map(|e| format!("install_paths: {e}")));
        }
        out
    }

    fn legacy_answer(&self, event: &str, answer: &cpt_adapter::HookEventAnswer) -> HookOut {
        let mut out = cpt_adapter::fallback_event_answer(answer);
        self.translate_answer(event, &mut out);
        out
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
                HookOut { stdout: Some(cpt_adapter::fallback_deny(&reason)), stderr: Some(reason), exit: 2 }
            }
        }
    }
    fn render_allow(&self, reason: &str) -> Option<HookOut> {
        match self.optional(&Request::RenderAllow { reason: reason.into() }) {
            Optional::Answered(answer) => answer,
            Optional::NotHad => None,
            Optional::Failed(e) => {
                let why = format!("the adapter failed to render approval, refusing: {e}");
                Some(HookOut { stdout: Some(cpt_adapter::fallback_deny(&why)), stderr: Some(why), exit: 2 })
            }
        }
    }
    fn render_event(&self, event: &str, answer: &cpt_adapter::HookEventAnswer) -> HookOut {
        match self.optional::<HookOut>(&Request::RenderEvent { event: event.to_owned(), answer: answer.clone() }) {
            Optional::Answered(out) => out,
            // Only the request's absence means a module built before RenderEvent; a failure
            // is the module failing, not a reason to write the answer for it.
            Optional::NotHad => self.legacy_answer(event, answer),
            Optional::Failed(e) => {
                HookOut { stderr: Some(format!("the adapter failed to answer the hook event, refusing: {e}")), exit: 2, ..HookOut::default() }
            }
        }
    }
    fn ask(&self, resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        self.read_as_nothing::<Option<(Vec<String>, AskProtocol)>>(&Request::Ask { resume: resume.map(str::to_owned) }).flatten()
    }
    fn usage(&self, source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        self.call(&Request::Usage { source, file: file.to_owned(), records: records.to_vec() })
    }
    fn explain_failure(&self, error: &str) -> Option<String> {
        self.read_as_nothing::<Option<String>>(&Request::ExplainFailure { error: error.to_owned() }).flatten()
    }
    fn usage_limit(&self, error: &str) -> Option<cpt_adapter::UsageLimit> {
        self.read_as_nothing::<Option<cpt_adapter::UsageLimit>>(&Request::UsageLimit { error: error.to_owned() }).flatten()
    }
    fn spilled_result(&self, text: &str) -> Option<String> {
        self.read_as_nothing::<Option<String>>(&Request::SpilledResult { text: text.to_owned() }).flatten()
    }
    fn translate_hook(&self, payload: &mut Value) {
        // Left as it came, the hook refuses a payload it cannot read: nothing passes unread.
        if let Some(translated) = self.read_as_nothing::<Value>(&Request::TranslateHook { payload: payload.clone() }) {
            *payload = translated;
        }
    }
    fn translate_answer(&self, event: &str, out: &mut HookOut) {
        match self.optional::<HookOut>(&Request::TranslateAnswer { event: event.to_owned(), out: out.clone() }) {
            Optional::Answered(translated) => *out = translated,
            Optional::NotHad => {}
            Optional::Failed(e) if out.exit != 0 || out.stdout.is_some() => {
                let reason = format!("the adapter failed to answer the hook event, refusing: {e}");
                *out = HookOut { stdout: Some(cpt_adapter::fallback_deny(&reason)), stderr: Some(reason), exit: 2 };
            }
            Optional::Failed(_) => {}
        }
    }
    fn install_paths(&self) -> Vec<String> {
        let paths: Vec<String> = self.read_as_nothing(&Request::InstallPaths).unwrap_or_default();
        match self.check_install_paths(&paths) {
            Ok(()) => paths,
            Err(e) => {
                self.say_failed(Request::InstallPaths.name(), &e);
                Vec::new()
            }
        }
    }
    fn detect(&self) -> Vec<cpt_adapter::detect::Sign> {
        self.read_as_nothing(&Request::Detect).unwrap_or_default()
    }
    fn hosted(&self) -> Option<cpt_adapter::hosted::Hosted> {
        self.read_as_nothing::<Option<cpt_adapter::hosted::Hosted>>(&Request::Hosted).flatten()
    }
    fn hosted_step(&self, op: &cpt_adapter::hosted::Op, so_far: &[Value], run_dir: &str) -> Result<cpt_adapter::hosted::Step, String> {
        self.call(&Request::HostedStep { op: Box::new(op.clone()), so_far: so_far.to_vec(), run_dir: run_dir.to_owned() })
    }
    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        self.read_as_nothing::<Option<String>>(&Request::HostedAllow { wanted: wanted.to_owned() }).flatten()
    }
    fn program_version(&self, line: &str) -> Result<(), String> {
        // A module without this request cannot say; the built-in adapters can.
        match self.optional::<()>(&Request::ProgramVersion { line: line.to_owned() }) {
            Optional::Answered(()) | Optional::NotHad => Ok(()),
            Optional::Failed(e) => Err(e),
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

#[cfg(test)]
mod unknown_request_tests {
    #[test]
    fn only_the_missing_wire_request_is_compatibility() {
        use super::said_unknown_before_capabilities as unknown;
        assert!(unknown("adapter /x.wasm: bad request: unknown variant `program_version`, expected one of `describe` at line 1 column 27", "program_version"));
        assert!(!unknown("adapter /x.wasm: bad request: invalid type: string, expected unit", "program_version"));
        assert!(!unknown("adapter /x.wasm: bad request inside the adapter", "program_version"));
        assert!(!unknown("adapter /x.wasm: bad request: unknown variant `render_event`", "program_version"));
    }
}
