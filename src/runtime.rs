//! Managed tool runtimes: Kyberion's tool-runtime registry, kept to what cpt needs.
//!
//! A tool (ffmpeg, whisper.cpp, an mlx-whisper Python environment) is described by a
//! record in Kyberion's format (`tool-runtimes/<id>.json`): which platforms it runs on,
//! how to probe it, how to install it per platform, and where its managed environment
//! lives. cpt ships some records (the distribution's list, [`cpt_adapter::driver::runtimes`])
//! and reads the operator's from `<config>/tool-runtimes/` (same `tool_id`: the operator's
//! wins), so a record written for Kyberion works here as is.
//!
//! What differs between operating systems is read from [`crate::platform::Facts`] and
//! from the record (`platforms`, `install_backend_platform_overrides`, the `{os}-{arch}`
//! artifacts of a `managed_binary`): the code that uses a tool asks for it by id and gets
//! the program for this machine.
//!
//! The lifecycle is Kyberion's, with its approvals made concrete:
//! * **trial**: the tool is found on PATH; nothing was installed.
//! * **installed**: `cpt tools install` (a person, at a terminal) put it in the managed
//!   environment under cpt's state folder (sessions cannot write there).
//! * **pinned**: `cpt tools pin` (a person) recorded the program's hash (and, for a Python
//!   environment, the installed packages); a pinned tool that has changed is not used.
//!
//! Engines name the tools they need ([`crate::perceive::Engine::tools`]); every use records
//! which program (and hash) ran on the data.

use crate::platform::{host_arch, Facts, Os};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const DIR: &str = "tool-runtimes";

pub use cpt_adapter::driver::runtimes::Backend;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedBinary {
    pub version: String,
    pub relative_path: String,
    /// tar.gz or zip (Kyberion's); `pkg` (cpt's): a signed macOS installer package, kept in
    /// the managed folder and installed by the system installer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
    /// Trusted operator-supplied command plan for an archive in this record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_driver: Option<cpt_adapter::driver::archives::ArchiveDriver>,
    /// cpt's: `relative_path` is the program's path in the archive, which is unpacked whole at the
    /// top of the managed folder (a macOS app keeps its signature). Otherwise the archive is
    /// unpacked in the program's own folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_archive: bool,
    /// For `pkg` (cpt's): text the package's first signing certificate must contain (the
    /// signer's team ID, say); the package must also be notarized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// Keyed `{os}-{arch}`: `darwin-arm64`, `linux-x64`, `win32-x64`.
    pub artifacts: BTreeMap<String, Artifact>,
}

impl ManagedBinary {
    fn driver(&self, kind: &str, os: Os) -> Result<cpt_adapter::driver::archives::ArchiveDriver, String> {
        self.archive_driver
            .clone()
            .or_else(|| cpt_adapter::driver::archives::for_format(kind, os.name()))
            .ok_or_else(|| format!("no archive driver for {kind:?}"))
    }
}

/// One tool, in Kyberion's record format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub tool_id: String,
    pub display_name: String,
    #[serde(default)]
    pub toolsets: Vec<String>,
    /// python, node or system.
    pub ecosystem: String,
    /// active, shadow or disabled.
    pub status: String,
    /// `any`, `darwin`, `linux`, `win32`.
    pub platforms: Vec<String>,
    pub supported_modes: Vec<String>,
    pub trial_backend: Backend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_backend: Option<Backend>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub install_backend_platform_overrides: BTreeMap<String, Backend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_backend: Option<Backend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healthcheck_backend: Option<Backend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_tool_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_env_subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_binary: Option<ManagedBinary>,
    /// Logical executable names mapped to paths within this managed environment.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub managed_executables: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// cpt's: run before installing, if they can (stop a service an upgrade replaces).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before_install: Vec<Backend>,
    /// cpt's: run after installing, at the person's terminal (start a service).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_install: Vec<Backend>,
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    tools: Vec<Record>,
}

impl Record {
    pub fn runs_on(&self, os: Os) -> bool {
        self.platforms.iter().any(|p| p == "any" || Os::parse(p) == os && os != Os::Unknown)
    }

    pub fn disabled(&self) -> bool {
        self.status == "disabled"
    }

    /// How this platform installs it: its override, the `any` override, or the default.
    pub fn install_backend_for(&self, os: Os) -> Option<&Backend> {
        self.install_backend_platform_overrides.get(os.name()).or_else(|| self.install_backend_platform_overrides.get("any")).or(self.install_backend.as_ref())
    }

    /// The managed binary for this OS and processor, if the record has one.
    pub fn artifact_for(&self, os: Os, arch: &str) -> Option<(&ManagedBinary, &Artifact)> {
        let mb = self.managed_binary.as_ref()?;
        mb.artifacts.get(&format!("{}-{arch}", os.name())).map(|a| (mb, a))
    }

    /// The probe that reads, never writes: the healthcheck if declared, else the trial.
    pub fn probe(&self) -> &Backend {
        self.healthcheck_backend.as_ref().or(self.installed_backend.as_ref()).unwrap_or(&self.trial_backend)
    }

    /// The program this tool is about: the probe's program, unless that is python or uv.
    pub fn program(&self) -> &str {
        let p = self.probe();
        p.command.as_str()
    }

    /// Whether a probe's answer is of the version the record pins (any version when it pins
    /// none): an older copy on the machine is no reason to skip installing.
    pub fn is_this_version(&self, probe_answer: &str) -> bool {
        self.managed_binary
            .as_ref()
            .is_none_or(|m| probe_answer.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ',').any(|w| w.trim_start_matches('v') == m.version))
    }

    fn subpath(&self) -> String {
        self.managed_env_subpath.clone().unwrap_or_else(|| format!("{DIR}/{}", self.tool_id))
    }
}

/// A relative path that stays where it is put: no root, no `..`.
fn inside(rel: &str) -> Result<&Path, String> {
    let p = Path::new(rel);
    if rel.is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{rel:?} must be a relative path without '..'"));
    }
    Ok(p)
}

pub(crate) fn valid_id(id: &str) -> bool {
    crate::name::id_ok(id)
}

fn parse(text: &str, from: &str, os: Os) -> Result<Vec<Record>, String> {
    let mut env: Envelope = serde_json::from_str(text).map_err(|e| format!("{from}: {e}"))?;
    for r in &mut env.tools {
        if !valid_id(&r.tool_id) {
            return Err(format!("{from}: tool_id {:?}: use letters, digits, '_' and '-'", r.tool_id));
        }
        inside(&r.subpath()).map_err(|e| format!("{from}: managed_env_subpath {e}"))?;
        for (name, path) in &r.managed_executables {
            if !valid_id(name) {
                return Err(format!("{from}: invalid managed executable name {name:?}"));
            }
            // Use portable relative paths, including when validating Windows records on Unix.
            if path.contains(['\\', ':', '\0']) || path.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
                return Err(format!("{from}: managed executable {name:?} needs a relative path of normal components"));
            }
            inside(path).map_err(|e| format!("{from}: managed executable {name:?}: {e}"))?;
        }
        if let Some(mb) = &mut r.managed_binary {
            inside(&mb.relative_path).map_err(|e| format!("{from}: relative_path {e}"))?;
            match mb.archive.as_deref() {
                None | Some("pkg") if mb.whole_archive => return Err(format!("{from}: whole_archive requires an archive format other than pkg")),
                None | Some("pkg") if mb.archive_driver.is_some() => return Err(format!("{from}: archive_driver requires an archive format other than pkg")),
                None => {}
                Some("pkg") if mb.signer.as_deref().is_none_or(|s| s.trim().is_empty()) => {
                    return Err(format!("{from}: a pkg installs as the administrator, so it names its signer"))
                }
                Some("pkg") => {}
                Some(kind) if !kind.trim().is_empty() => mb.driver(kind, os).and_then(|d| d.validate()).map_err(|e| format!("{from}: {e}"))?,
                Some(_) => return Err(format!("{from}: empty archive format")),
            }
            for (k, a) in &mut mb.artifacts {
                if !a.url.starts_with("https://") {
                    return Err(format!("{from}: artifact {k} must be fetched over https"));
                }
                match cpt_client::sha256_pin(&a.sha256) {
                    Some(pin) if !pin.bytes().all(|b| b == b'0') => a.sha256 = pin,
                    _ => return Err(format!("{from}: artifact {k} has no real sha256 pin (64 hex digits)")),
                }
                if let Some(rp) = &a.relative_path {
                    inside(rp).map_err(|e| format!("{from}: artifact {k} relative_path {e}"))?;
                }
            }
        }
    }
    Ok(env.tools)
}

/// What a tool's state file says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub tool_id: String,
    /// installed or pinned.
    pub status: String,
    pub installed_at: i64,
    /// managed_binary, managed_python, uv_tool, external_installer, existing_runtime.
    pub origin: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<i64>,
    /// The program pinned, and its sha256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub executable_sha256: BTreeMap<String, String>,
    /// For a Python environment: a hash of the installed packages and their versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Capture host defaults once. Tests and cross-platform planning can supply both inputs.
pub struct RuntimeEnv {
    pub path: Option<std::ffi::OsString>,
    pub python_version: String,
}
impl RuntimeEnv {
    pub fn host() -> Self {
        Self { path: std::env::var_os("PATH"), python_version: std::env::var("CPT_MANAGED_PYTHON_VERSION").unwrap_or_else(|_| "3.11".into()) }
    }
}

/// The tools of this machine: records, the managed root, the platform.
pub struct Registry {
    environment: RuntimeEnv,
    // Only host registries may consult per-agent installation paths and overrides.
    host_installations: bool,
    pub records: BTreeMap<String, Record>,
    /// `<state>/runtime`, as Kyberion's `active/shared/runtime`: managed environments (`tool-runtimes/<id>`) and their state files.
    pub root: PathBuf,
    pub facts: Facts,
    pub arch: String,
}

/// Where a tool stands on this machine.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub tool_id: String,
    pub display_name: String,
    pub toolsets: Vec<String>,
    pub ecosystem: String,
    /// unsupported, disabled, missing, trial, installed, pinned, changed.
    pub stage: String,
    /// The program that would run, if found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    pub managed_env: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One tool as an engine uses it: what ran, for the audit log.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Used {
    pub tool_id: String,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

pub use cpt_client::sha256_file;

impl Registry {
    /// The bundled records, then the operator's (`<config>/tool-runtimes/*.json`).
    pub fn load(config_dir: Option<&Path>, state_dir: &Path) -> Result<Registry, String> {
        let mut registry = Self::load_for(config_dir, state_dir, Facts::host(), host_arch())?;
        registry.host_installations = true;
        Ok(registry)
    }

    pub fn load_for(config_dir: Option<&Path>, state_dir: &Path, facts: Facts, arch: &str) -> Result<Registry, String> {
        Self::load_with(config_dir, state_dir, facts, arch, RuntimeEnv::host())
    }
    pub fn load_with(config_dir: Option<&Path>, state_dir: &Path, facts: Facts, arch: &str, environment: RuntimeEnv) -> Result<Registry, String> {
        let mut records = BTreeMap::new();
        for (i, (_, text)) in cpt_adapter::driver::runtimes::BUNDLED.iter().enumerate() {
            for r in parse(text, &format!("bundled record {i}"), facts.os)? {
                if records.contains_key(&r.tool_id) {
                    return Err(format!("duplicate bundled runtime {}", r.tool_id));
                }
                records.insert(r.tool_id.clone(), r);
            }
        }
        if let Some(dir) = config_dir.map(|d| d.join(DIR)).filter(|d| d.is_dir()) {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .filter(|p| p.file_name().is_some_and(|n| n != "index.json"))
                .collect();
            files.sort();
            let mut overrides = BTreeMap::new();
            for f in files {
                let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                for r in parse(&text, &f.display().to_string(), facts.os)? {
                    if let Some(first) = overrides.insert(r.tool_id.clone(), f.clone()) {
                        return Err(format!("duplicate runtime {} in {} and {}", r.tool_id, first.display(), f.display()));
                    }
                    records.insert(r.tool_id.clone(), r);
                }
            }
        }
        Ok(Registry { environment, host_installations: false, records, root: state_dir.join("runtime"), facts, arch: arch.to_owned() })
    }

    pub(crate) fn adapter_program(&self, a: &dyn crate::adapter::Adapter) -> Result<PathBuf, String> {
        if self.host_installations {
            crate::adapter::program_to_run_on(a, None, self.environment.path.as_deref())
        } else {
            cpt_client::platform::program_exts(&a.describe().program, self.environment.path.as_deref(), self.facts.path_exts)
        }
    }

    pub fn on_path(&self, name: &str) -> Option<PathBuf> {
        self.facts.find_on(name, self.environment.path.as_deref())
    }

    pub fn get(&self, id: &str) -> Result<&Record, String> {
        self.records.get(id).ok_or_else(|| format!("no tool runtime '{id}' (cpt tools lists them; add a record to <config>/{DIR}/{id}.json)"))
    }

    pub fn env_dir(&self, r: &Record) -> PathBuf {
        // `parse` checked the subpath has no root and no `..`.
        self.root.join(r.subpath())
    }

    fn state_path(&self, r: &Record) -> PathBuf {
        self.env_dir(r).join("state.json")
    }

    pub fn state(&self, r: &Record) -> Option<State> {
        let text = std::fs::read_to_string(self.state_path(r)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn write_state(&self, r: &Record, s: &State) -> Result<(), String> {
        let p = self.state_path(r);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| format!("{}: {e}", p.parent().unwrap().display()))?;
        cpt_client::files::replace(&p, &serde_json::to_vec_pretty(s).unwrap()).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// The folders a tool's programs are in, managed ones first: the managed binary's
    /// folder, the virtual environment's `bin`/`Scripts`, the uv tool `bin`.
    pub fn bin_dirs(&self, r: &Record) -> Vec<PathBuf> {
        let env = self.env_dir(r);
        let mut out = Vec::new();
        if let Some(p) = self.managed_binary_path(r) {
            if let Some(d) = p.parent() {
                out.push(d.to_path_buf());
            }
        }
        out.push(self.facts.venv_bin(&env));
        if !out.contains(&env.join("bin")) {
            out.push(env.join("bin"));
        }
        out.retain(|d| d.is_dir());
        out
    }

    pub fn managed_binary_path(&self, r: &Record) -> Option<PathBuf> {
        let (mb, a) = r.artifact_for(self.facts.os, &self.arch)?;
        let rel = a.relative_path.as_deref().unwrap_or(&mb.relative_path);
        Some(self.env_dir(r).join(rel))
    }

    /// The folder `r`'s archive is unpacked in, or its single file is put in.
    fn unpack_dir(&self, r: &Record, mb: &ManagedBinary, target: &Path) -> Result<PathBuf, String> {
        if mb.whole_archive {
            return Ok(self.env_dir(r));
        }
        Ok(target.parent().ok_or("no target folder")?.to_path_buf())
    }

    /// The managed environment's python, if there is one.
    pub fn python(&self, r: &Record) -> Option<PathBuf> {
        self.facts.venv_pythons(&self.env_dir(r)).into_iter().find(|p| p.is_file())
    }

    /// Resolve an explicitly declared executable without searching PATH or following a
    /// managed directory or executable symlink outside its allowed location.
    pub fn managed_executable(&self, r: &Record, name: &str) -> Result<PathBuf, String> {
        let rel = r.managed_executables.get(name).ok_or_else(|| format!("tool '{}': no managed executable {name:?} is declared", r.tool_id))?;
        let env = self.env_dir(r);
        let path = env.join(rel);
        let resolve = |p: &Path| p.canonicalize().map_err(|e| format!("tool '{}', managed executable {name:?}: {}: {e}", r.tool_id, p.display()));
        let real_root = resolve(&self.root)?;
        let real_env = resolve(&env)?;
        let real_path = resolve(&path)?;
        if real_env != real_root.join(r.subpath()) || !real_path.starts_with(&real_env) || !real_path.is_file() {
            return Err(format!("tool '{}': managed executable {name:?} must be a file inside its own environment", r.tool_id));
        }
        Ok(path)
    }

    fn executable_hashes(&self, r: &Record) -> Result<BTreeMap<String, String>, String> {
        r.managed_executables.keys().map(|name| Ok((name.clone(), sha256_file(&self.managed_executable(r, name)?)?))).collect()
    }

    /// Program `name` for tool `r`: an explicit alias, otherwise managed folders and PATH.
    pub fn find(&self, r: &Record, name: &str) -> Option<PathBuf> {
        if r.managed_executables.contains_key(name) {
            return self.managed_executable(r, name).ok();
        }
        if matches!(name, "python" | "python3") {
            if let Some(p) = self.python(r) {
                return Some(p);
            }
        }
        let exe = self.facts.exe(name);
        for d in self.bin_dirs(r) {
            let c = d.join(&exe);
            if c.is_file() {
                return Some(c);
            }
        }
        if let Some(p) = self.managed_binary_path(r).filter(|p| p.is_file()) {
            if p.file_stem().and_then(|s| s.to_str()) == Some(name) {
                return Some(p);
            }
        }
        self.facts.find_on(name, self.environment.path.as_deref())
    }

    /// Program `name` as a program *of tool `r`*, for a step a driver planned: in the tool's
    /// managed folders, or on PATH only if it is the tool's own program (its probe's). A
    /// name that is merely somewhere on PATH (`sh`) is no program of the tool.
    pub fn tool_program(&self, r: &Record, name: &str) -> Option<PathBuf> {
        if r.managed_executables.contains_key(name) {
            return self.managed_executable(r, name).ok();
        }
        if matches!(name, "python" | "python3") {
            return self.python(r);
        }
        let exe = self.facts.exe(name);
        if let Some(p) = self.bin_dirs(r).into_iter().map(|d| d.join(&exe)).find(|p| p.is_file()) {
            return Some(p);
        }
        if let Some(p) = self.managed_binary_path(r).filter(|p| p.is_file() && p.file_stem().and_then(|s| s.to_str()) == Some(name)) {
            return Some(p);
        }
        (name == r.program()).then(|| self.facts.find_on(name, self.environment.path.as_deref())).flatten()
    }

    /// A hash of a Python environment's packages: the names of its `.dist-info` folders,
    /// which carry each package's version.
    pub fn packages_digest(&self, r: &Record) -> Option<String> {
        let env = self.env_dir(r);
        let mut names = Vec::new();
        for lib in ["lib", "Lib"] {
            let Ok(rd) = std::fs::read_dir(env.join(lib)) else { continue };
            for py in rd.flatten() {
                // lib/python3.11/site-packages (POSIX) or Lib/site-packages (Windows).
                let site = if py.file_name() == "site-packages" { py.path() } else { py.path().join("site-packages") };
                if let Ok(rd) = std::fs::read_dir(site) {
                    names.extend(rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".dist-info")));
                }
            }
        }
        if names.is_empty() {
            return None;
        }
        names.sort();
        Some(crate::audit::sha256_hex(names.join("\n").as_bytes()))
    }

    /// Where `r` stands, without running anything.
    pub fn status(&self, r: &Record) -> Status {
        let mut s = Status {
            tool_id: r.tool_id.clone(),
            display_name: r.display_name.clone(),
            toolsets: r.toolsets.clone(),
            ecosystem: r.ecosystem.clone(),
            stage: String::new(),
            path: None,
            managed_env: self.env_dir(r),
            reason: None,
        };
        if r.disabled() {
            s.stage = "disabled".into();
            s.reason = Some("disabled in its record".into());
            return s;
        }
        if !r.runs_on(self.facts.os) {
            s.stage = "unsupported".into();
            s.reason = Some(format!("runs on {}, not {}", r.platforms.join(", "), self.facts.os.name()));
            return s;
        }
        let state = self.state(r);
        // A Python tool runs only in its own environment: the system python may lack the
        // package, or have another version of it.
        if r.ecosystem == "python" && self.python(r).is_none() {
            s.stage = "missing".into();
            s.reason = Some(format!("no managed Python environment; a person runs cpt tools install {}", r.tool_id));
            return s;
        }
        s.path = self.find(r, r.program());
        match (&state, &s.path) {
            (_, None) => {
                s.stage = "missing".into();
                s.reason = Some(format!("'{}' is not installed; cpt tools plan {} says how", r.program(), r.tool_id));
            }
            (Some(st), Some(p)) if st.status == "pinned" => match self.pin_differs(r, st, p) {
                Some(why) => {
                    s.stage = "changed".into();
                    s.reason = Some(format!("{why} since it was pinned; a person runs cpt tools pin {} again if the change is wanted", r.tool_id));
                }
                None => s.stage = "pinned".into(),
            },
            (Some(_), Some(_)) => s.stage = "installed".into(),
            (None, Some(_)) => s.stage = "trial".into(),
        }
        s
    }

    fn pin_differs(&self, r: &Record, st: &State, p: &Path) -> Option<String> {
        let p = &p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        if st.program.as_deref() != Some(p) {
            return Some(format!(
                "the program is now {} (pinned: {})",
                p.display(),
                st.program.as_deref().map(|x| x.display().to_string()).unwrap_or_default()
            ));
        }
        if st.sha256.as_deref() != sha256_file(p).ok().as_deref() {
            return Some(format!("{} has changed", p.display()));
        }
        match self.executable_hashes(r) {
            Ok(hashes) if hashes == st.executable_sha256 => {}
            Ok(_) => return Some("its named managed executables have changed".into()),
            Err(e) => return Some(e),
        }
        if st.packages_sha256.is_some() && st.packages_sha256 != self.packages_digest(r) {
            return Some("its Python packages have changed".into());
        }
        None
    }

    /// The tools an engine needs, ready to run, or why not.
    pub fn ready(&self, ids: &[String]) -> Result<Vec<Used>, String> {
        ids.iter()
            .map(|id| {
                let r = self.get(id)?;
                let s = self.status(r);
                match s.stage.as_str() {
                    "trial" | "installed" | "pinned" => {
                        let sha256 = s.path.as_deref().and_then(|p| sha256_file(p).ok());
                        Ok(Used { tool_id: s.tool_id, stage: s.stage, path: s.path, sha256 })
                    }
                    _ => Err(format!("tool '{id}' is {}: {}", s.stage, s.reason.unwrap_or_default())),
                }
            })
            .collect()
    }

    pub fn tool_path(&self, ids: &[String]) -> Option<std::ffi::OsString> {
        self.path_for(ids, self.environment.path.as_deref())
    }

    /// PATH for a program that uses `ids`: their managed folders, then the PATH given.
    pub fn path_for(&self, ids: &[String], path: Option<&std::ffi::OsStr>) -> Option<std::ffi::OsString> {
        let mut dirs: Vec<PathBuf> = ids.iter().filter_map(|i| self.records.get(i)).flat_map(|r| self.bin_dirs(r)).collect();
        if dirs.is_empty() {
            return path.map(|p| p.to_os_string());
        }
        dirs.extend(path.map(std::env::split_paths).into_iter().flatten());
        std::env::join_paths(dirs).ok()
    }

    /// Run `r`'s read-only probe (with its program resolved for this machine).
    pub fn check(&self, r: &Record) -> Result<String, String> {
        let s = self.status(r);
        if !matches!(s.stage.as_str(), "trial" | "installed" | "pinned") {
            return Err(format!("{} is {}: {}", r.tool_id, s.stage, s.reason.unwrap_or_default()));
        }
        self.run_probe(r)
    }

    fn run_probe(&self, r: &Record) -> Result<String, String> {
        let b = r.probe();
        let program = self.find(r, &b.command).ok_or_else(|| format!("'{}' is not found", b.command))?;
        let mut c = Command::new(&program);
        c.args(&b.args);
        if let Some(p) = self.tool_path(std::slice::from_ref(&r.tool_id)) {
            c.env("PATH", p);
        }
        let o = output_within(c, Duration::from_secs(20))?;
        let text = String::from_utf8_lossy(if o.stdout.is_empty() { &o.stderr } else { &o.stdout }).into_owned();
        let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
        if !o.status.success() {
            return Err(format!("{} {} failed ({}): {first}", program.display(), b.args.join(" "), o.status));
        }
        Ok(first)
    }

    /// What `cpt tools install` would do on this machine, as argv lists, without doing it.
    pub fn plan(&self, r: &Record) -> Result<Plan, crate::CptError> {
        let s = self.status(r);
        if matches!(s.stage.as_str(), "disabled" | "unsupported") {
            return Err(format!("{} is {}: {}", r.tool_id, s.stage, s.reason.unwrap_or_default()).into());
        }
        if !r.supported_modes.iter().any(|m| m == "approved_install" || m == "installed") {
            return Err(crate::CptError::refused(format!("{}'s record does not allow installing it", r.tool_id)));
        }
        let env = self.env_dir(r);
        if let Some((mb, a)) = r.artifact_for(self.facts.os, &self.arch) {
            let target = self.managed_binary_path(r).ok_or("no target")?;
            if mb.archive.as_deref() == Some("pkg") {
                let mut steps: Vec<Vec<String>> = r.before_install.iter().map(argv).collect();
                steps.push(vec!["download".into(), a.url.clone(), format!("sha256={}", a.sha256)]);
                steps.push(vec![
                    "check-signature".into(),
                    target.display().to_string(),
                    format!("signer contains {:?}, notarized", mb.signer.as_deref().unwrap_or_default()),
                ]);
                steps.push(crate::platform::package_install_argv(self.facts.os, &target).ok_or("this OS installs no pkg")?);
                steps.extend(r.after_install.iter().map(argv));
                return Ok(Plan {
                    origin: "signed_package".into(),
                    steps,
                    target: Some(target),
                    env: BTreeMap::new(),
                    note: Some(format!("{} {} (asks for the administrator password)", r.display_name, mb.version)),
                });
            }
            let mut steps = vec![vec!["download".into(), a.url.clone(), format!("sha256={}", a.sha256)]];
            if let Some(kind) = mb.archive.as_deref() {
                let driver = mb.driver(kind, self.facts.os)?;
                steps.push(driver.list("{download}"));
                steps.push(driver.extract("{download}", &self.unpack_dir(r, mb, &target)?.to_string_lossy()));
            }
            return Ok(Plan {
                origin: "managed_binary".into(),
                steps,
                target: self.managed_binary_path(r),
                env: BTreeMap::new(),
                note: Some(format!("{} {} for {}-{}", r.display_name, mb.version, self.facts.os.name(), self.arch)),
            });
        }
        let b = r
            .install_backend_for(self.facts.os)
            .ok_or_else(|| format!("{}'s record says nothing about installing it on {}", r.tool_id, self.facts.os.name()))?;
        Ok(cpt_adapter::driver::runtimes::install_plan(
            b,
            &env,
            &self.root,
            self.facts.venv_pythons(&env)[0].clone(),
            self.python(r).is_some(),
            &self.environment.python_version,
        ))
    }

    /// Install `r` as its plan says (a person runs this), then record it.
    pub fn install(&self, r: &Record) -> Result<State, String> {
        let before = self.status(r);
        let present = matches!(before.stage.as_str(), "trial" | "installed" | "pinned") && self.check(r).is_ok_and(|out| r.is_this_version(&out));
        let (origin, command) = if present {
            ("existing_runtime".to_owned(), Vec::new())
        } else {
            let plan = self.plan(r)?;
            std::fs::create_dir_all(self.env_dir(r)).map_err(|e| format!("{}: {e}", self.env_dir(r).display()))?;
            if plan.origin == "signed_package" {
                self.install_package(r)?;
            } else if plan.origin == "managed_binary" {
                self.fetch_binary(r)?;
            } else {
                for step in &plan.steps {
                    let program = self
                        .facts
                        .find_on(&step[0], self.environment.path.as_deref())
                        .ok_or_else(|| format!("'{}' is not installed on this machine; install it first ({})", step[0], cpt_client::platform::SEARCHED))?;
                    let mut c = Command::new(program);
                    c.args(&step[1..]).env("PATH", self.environment.path.as_deref().unwrap_or_default()).envs(&plan.env);
                    let o = output_within(c, Duration::from_secs(1800))?;
                    if !o.status.success() {
                        let err = String::from_utf8_lossy(&o.stderr);
                        return Err(format!("{} failed ({}): {}", step.join(" "), o.status, tail(&err, 600)));
                    }
                }
            }
            self.check(r).map_err(|e| format!("installed, but the probe still fails: {e}"))?;
            (plan.origin, plan.steps.into_iter().flatten().collect())
        };
        let st = State {
            tool_id: r.tool_id.clone(),
            status: "installed".into(),
            installed_at: crate::clock::now_unix(),
            origin,
            command,
            pinned_at: None,
            program: None,
            sha256: None,
            executable_sha256: BTreeMap::new(),
            packages_sha256: None,
            version: r.managed_binary.as_ref().map(|m| m.version.clone()),
        };
        self.write_state(r, &st)?;
        Ok(st)
    }

    /// A signed package: stop what it replaces, fetch it (sha256), check its signer and
    /// notarization, install it with the system installer at the person's terminal, then
    /// what follows (a service start).
    fn install_package(&self, r: &Record) -> Result<(), String> {
        let (mb, _) = r.artifact_for(self.facts.os, &self.arch).ok_or("no package for this machine")?;
        for b in &r.before_install {
            // Best effort: nothing to stop on a first install.
            if let Some(p) = self.facts.find_on(&b.command, self.environment.path.as_deref()) {
                let mut c = Command::new(p);
                c.args(&b.args);
                let _ = output_within(c, Duration::from_secs(120));
            }
        }
        self.fetch_binary(r)?;
        let pkg = self.managed_binary_path(r).ok_or("no package path")?;
        let argv = crate::platform::package_signature_argv(self.facts.os, &pkg).ok_or("this OS checks no package signature")?;
        let o = Command::new(&argv[0]).args(&argv[1..]).output().map_err(|e| format!("cannot run {}: {e}", argv[0]))?;
        let text = String::from_utf8_lossy(&o.stdout);
        crate::platform::package_signed_by(&text, mb.signer.as_deref().unwrap_or_default())
            .map_err(|e| format!("{}: {e}; nothing was installed", pkg.display()))?;
        let argv = crate::platform::package_install_argv(self.facts.os, &pkg).ok_or("this OS installs no pkg")?;
        crate::diag::note("tools.install", format!("{} (the system asks for the administrator password)", argv.join(" ")));
        let st = Command::new(&argv[0]).args(&argv[1..]).status().map_err(|e| format!("cannot run {}: {e}", argv[0]))?;
        if !st.success() {
            return Err(format!("{} failed ({st})", argv.join(" ")));
        }
        for b in &r.after_install {
            let p = self.facts.find_on(&b.command, self.environment.path.as_deref()).ok_or_else(|| format!("'{}' is not found after installing", b.command))?;
            crate::diag::note("tools.install", format!("{} {}", b.command, b.args.join(" ")));
            let st = Command::new(p).args(&b.args).status().map_err(|e| format!("cannot run {}: {e}", b.command))?;
            if !st.success() {
                return Err(format!("{} {} failed ({st})", b.command, b.args.join(" ")));
            }
        }
        Ok(())
    }

    fn fetch_binary(&self, r: &Record) -> Result<(), String> {
        let (mb, a) = r.artifact_for(self.facts.os, &self.arch).ok_or("no artifact for this machine")?;
        let target = self.managed_binary_path(r).ok_or("no target")?;
        let dir = self.unpack_dir(r, mb, &target)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Within a time: a server that answers and then says nothing does not hold the install.
        let agent: ureq::Agent =
            ureq::Agent::config_builder().timeout_connect(Some(std::time::Duration::from_secs(30))).timeout_global(Some(DOWNLOAD_WITHIN)).build().into();
        let mut body = agent
            .get(&a.url)
            .call()
            .map_err(|e| format!("{}: {e} (the download is given {} minutes; run the install again)", a.url, DOWNLOAD_WITHIN.as_secs() / 60))?
            .into_body();
        // What an install that was stopped left here (each has its own name, see below).
        remove_stale_downloads(&dir);
        let staging = dir.join(format!("{STAGING}{}", std::process::id()));
        // `install` probes the program right after: it must not be open for writing anywhere.
        stage_download(&mut body.with_config().limit(DOWNLOAD_BYTES).reader(), &staging, &a.sha256, &a.url)?;
        let result = match mb.archive.as_deref() {
            None | Some("pkg") => std::fs::rename(&staging, &target).map_err(cpt_client::files::failed("write", &target)),
            Some(kind) => mb.driver(kind, self.facts.os).and_then(|driver| extract_for(self, &driver, &staging, &dir)),
        };
        let _ = std::fs::remove_file(&staging);
        result?;
        if mb.archive.as_deref() != Some("pkg") {
            crate::platform::make_executable(&target).map_err(cpt_client::files::failed("make executable", &target))?;
        }
        Ok(())
    }

    /// Record the program's hash (and the packages of a Python environment): from now on a
    /// changed one is not used.
    pub fn pin(&self, r: &Record) -> Result<State, String> {
        // A changed pinned tool may be pinned again: that is how a person accepts the change.
        let s = self.status(r);
        if !matches!(s.stage.as_str(), "trial" | "installed" | "pinned" | "changed") {
            return Err(format!("{} is {}: {}", r.tool_id, s.stage, s.reason.unwrap_or_default()));
        }
        self.run_probe(r)?;
        let program = self.find(r, r.program()).ok_or("the program is not found")?;
        let program = program.canonicalize().unwrap_or(program);
        let now = crate::clock::now_unix();
        let mut st = self.state(r).unwrap_or(State {
            tool_id: r.tool_id.clone(),
            status: "installed".into(),
            installed_at: now,
            origin: "existing_runtime".into(),
            command: Vec::new(),
            pinned_at: None,
            program: None,
            sha256: None,
            executable_sha256: BTreeMap::new(),
            packages_sha256: None,
            version: None,
        });
        st.status = "pinned".into();
        st.pinned_at = Some(now);
        st.sha256 = Some(sha256_file(&program)?);
        st.executable_sha256 = self.executable_hashes(r)?;
        st.program = Some(program);
        st.packages_sha256 = if r.ecosystem == "python" { self.packages_digest(r) } else { None };
        self.write_state(r, &st)?;
        Ok(st)
    }

    /// Forget `r`: its managed folder (environment, binary, state) goes.
    pub fn remove(&self, r: &Record) -> Result<bool, String> {
        let env = self.env_dir(r);
        if !env.exists() {
            return Ok(false);
        }
        std::fs::remove_dir_all(&env).map_err(|e| format!("{}: {e}", env.display()))?;
        Ok(true)
    }
}

pub use cpt_adapter::driver::runtimes::Plan;

fn argv(b: &Backend) -> Vec<String> {
    let mut v = vec![b.command.clone()];
    v.extend(b.args.iter().cloned());
    v
}

fn tail(s: &str, n: usize) -> String {
    let t: Vec<char> = s.chars().collect();
    t[t.len().saturating_sub(n)..].iter().collect::<String>().trim().to_owned()
}

/// An archive's entries are checked to stay in `dir` before anything is extracted.
/// The most a managed tool's download may be.
const DOWNLOAD_BYTES: u64 = 1 << 30;

/// How the file a download is written to begins, in the folder its program goes to; the
/// rest of the name is the id of the process that writes it.
const STAGING: &str = ".download.";

/// Write what `from` reads to the new file `staging` while hashing it: the download is
/// never held in memory. Unless its SHA-256 is `pinned`, the file is removed and nothing of
/// it is used; so is one that could not be written whole.
fn stage_download(from: &mut dyn std::io::Read, staging: &Path, pinned: &str, url: &str) -> Result<(), String> {
    struct Hashing<'a>(&'a mut dyn std::io::Read, cpt_client::Sha256);
    impl std::io::Read for Hashing<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1.update(&buf[..n]);
            Ok(n)
        }
    }
    // A left-over of this process id: write_program writes a new file only.
    let _ = std::fs::remove_file(staging);
    let mut from = Hashing(from, cpt_client::Sha256::new());
    let written = cpt_client::pinned::write_program(staging, &mut from).map_err(|e| format!("{url}: {e}; nothing was installed"));
    let digest = from.1.finish_hex();
    let checked = written.and_then(|()| match digest.eq_ignore_ascii_case(pinned) {
        true => Ok(()),
        false => Err(format!("{url} has sha256 {digest}, but the record pins {pinned}; nothing was installed")),
    });
    if checked.is_err() {
        let _ = std::fs::remove_file(staging);
    }
    checked
}

/// Remove the downloads in `dir` that an install left more than a day ago (it was killed
/// before it could remove its own). One still being written is younger than that: a
/// download is given [`DOWNLOAD_WITHIN`].
fn remove_stale_downloads(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let stale =
            e.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86_400);
        if stale && e.file_name().to_string_lossy().starts_with(STAGING) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// [`remove_stale_downloads`] for every managed tool under `state_dir`, for the tidying a
/// launch does ([`crate::life::tidy`]): each tool's folder and the folders in it, where a
/// record puts its program (`bin/`). A record that keeps its program deeper, or elsewhere
/// (`managed_env_subpath`), has its left-overs removed when it is next installed.
pub fn tidy_downloads(state_dir: &Path) {
    let folders = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).take(1024).collect()
    };
    for tool in folders(&state_dir.join("runtime").join(DIR)) {
        remove_stale_downloads(&tool);
        for inner in folders(&tool) {
            remove_stale_downloads(&inner);
        }
    }
}

fn extract_for(registry: &Registry, driver: &cpt_adapter::driver::archives::ArchiveDriver, archive: &Path, dir: &Path) -> Result<(), String> {
    let path = registry.environment.path.as_deref();
    let exts = registry.facts.path_exts;
    let archive_name = archive.to_string_lossy();
    let list = driver.list(&archive_name);
    let unpack = driver.extract(&archive_name, &dir.to_string_lossy());
    let o = Command::new(cpt_client::platform::program_exts(&list[0], path, exts)?)
        .args(&list[1..])
        .output()
        .map_err(|e| format!("cannot run {}: {e}", list[0]))?;
    if !o.status.success() {
        return Err(format!("cannot list {}", archive.display()));
    }
    for entry in String::from_utf8_lossy(&o.stdout).lines() {
        let e = entry.trim_end_matches('/');
        if !e.is_empty() && e != "." && inside(e.trim_start_matches("./")).is_err() {
            return Err(format!("the archive has an entry outside its folder: {entry:?}; nothing was extracted"));
        }
    }
    let o = Command::new(cpt_client::platform::program_exts(&unpack[0], path, exts)?)
        .args(&unpack[1..])
        .output()
        .map_err(|e| format!("cannot run {}: {e}", unpack[0]))?;
    if !o.status.success() {
        return Err(format!("extracting {} failed: {}", archive.display(), tail(&String::from_utf8_lossy(&o.stderr), 400)));
    }
    Ok(())
}

/// The most of a program's output [`output_within`] keeps (per stream); the rest is read
/// and dropped.
pub const OUTPUT_LIMIT: usize = 64 << 20;

/// How long the download of one managed tool may take, from its first byte to its last.
const DOWNLOAD_WITHIN: Duration = Duration::from_secs(30 * 60);

/// How long cpt waits for a program it asks for one answer (a channel backend's
/// `cpt.channel/1` request, `cpt agent`'s `key_command`): at the deadline it is stopped with
/// what it started, and the call fails.
pub const ANSWER_DEADLINE: Duration = Duration::from_secs(60);

/// How long, after a program ends, what it started may keep its output open before it is
/// ended too (unless [`Bounds::end_leftovers`] ends it at once).
pub const LEFTOVER_GRACE: Duration = Duration::from_secs(5);

/// [`run_bounded`]'s error once cpt was interrupted ([`crate::interrupt`]).
pub const INTERRUPTED: &str = "cpt was interrupted";

/// How long a program that runs others (a `cpt` command, which ends its own agent through
/// its interrupt) is given, once asked to end (SIGTERM to its group), before it is killed:
/// the loops' timeout and cpt-eval's launches ([`Bounds::ask`]). It is longer than what
/// `cpt ask` takes to end its agent and record the end once interrupted, so a kill from
/// outside never comes before that is done.
pub const STOP_GRACE: Duration = Duration::from_secs(10);

/// What a program [`run_bounded`] runs reads on its stdin.
pub enum Stdin {
    /// Nothing: its stdin is empty.
    Null,
    /// What the caller hands it (a file, the caller's own stdin).
    From(std::process::Stdio),
    /// These bytes, then the end. A thread of its own writes them and is never waited for:
    /// a program that does not read them holds only that thread, until stopping it at the
    /// deadline breaks the pipe.
    Bytes(Vec<u8>),
}

impl From<std::process::Stdio> for Stdin {
    fn from(s: std::process::Stdio) -> Self {
        Stdin::From(s)
    }
}

/// How [`run_bounded`] runs a program.
pub struct Bounds<'a> {
    /// The longest it may run: at the deadline it is stopped with everything it started.
    /// `None`: no deadline.
    pub time: Option<Duration>,
    /// The most of each of stdout and stderr that is kept; the rest is read and dropped,
    /// and [`Ran::truncated`] says so.
    pub output: usize,
    pub stdin: Stdin,
    /// Asked before it starts and while it runs: an error stops it and is the answer.
    pub check: &'a dyn Fn() -> Result<(), String>,
    /// Make it the head of a process group of its own ([`crate::platform::isolate`]), so
    /// what it starts ends with it. `false`: it stays in cpt's group and shares cpt's stderr
    /// (and so the terminal), for a program that may ask the person there. Then nothing is
    /// stopped by group: only the program is killed at the deadline, before it is reaped,
    /// and what it started is left, as it would be after a program that heads no group.
    pub group: bool,
    /// End what it leaves running as soon as it ends (unix). Otherwise what it started may
    /// hold its output open for `grace` before it is ended.
    pub end_leftovers: bool,
    /// How long, after it ends, its output may stay open before what holds it is stopped
    /// ([`LEFTOVER_GRACE`] unless a caller with a tighter deadline sets less).
    pub grace: Duration,
    /// At the deadline, how long it is given to end once asked (SIGTERM to its group, see
    /// [`crate::platform::end`]) before it is killed. Zero (the default): killed at once, so
    /// a deadline (the gate's, a hook's) holds as it is. [`STOP_GRACE`] for a program that
    /// stops others in turn.
    pub ask: Duration,
    /// Once cpt is interrupted, return what it wrote until it was ended, with
    /// [`Ran::interrupted`], instead of the error [`INTERRUPTED`]: its output is waited for
    /// as after any end, within [`Bounds::grace`]. For a caller that keeps a run's output
    /// as a record (cpt-eval); one that decides from the output reads
    /// [`Ran::whole_stdout`], which refuses it.
    pub keep_on_interrupt: bool,
}

impl Bounds<'static> {
    /// A deadline of `limit`, at most `output` bytes kept per stream, no stdin.
    pub fn new(limit: Option<Duration>, output: usize) -> Self {
        Bounds {
            time: limit,
            output,
            stdin: Stdin::Null,
            check: &|| Ok(()),
            group: true,
            end_leftovers: false,
            grace: LEFTOVER_GRACE,
            ask: Duration::ZERO,
            keep_on_interrupt: false,
        }
    }
}

/// What [`run_bounded`] saw: the output kept, whether the deadline stopped it, and which
/// streams were cut.
pub struct Ran {
    pub output: std::process::Output,
    pub timed_out: bool,
    /// cpt was interrupted and ended it ([`Bounds::keep_on_interrupt`]): the output is what
    /// it wrote until then.
    pub interrupted: bool,
    /// The streams whose kept output is not all the program wrote: over [`Bounds::output`],
    /// or held open past [`Bounds::grace`]. A cut stream is never read as an answer.
    pub truncated: Truncated,
}

/// Which of a program's streams [`run_bounded`] did not keep whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Truncated {
    pub stdout: bool,
    pub stderr: bool,
}

impl Ran {
    /// What it wrote on stdout, if it ended on its own and all of it was kept: what a
    /// caller that decides from the output reads. Otherwise why not.
    pub fn whole_stdout(&self) -> Result<&[u8], String> {
        if self.timed_out {
            return Err("it did not end within its deadline".into());
        }
        if self.interrupted {
            return Err("it was stopped when cpt was interrupted".into());
        }
        if self.truncated.stdout {
            return Err("its output was cut (over the limit, or held open after it ended)".into());
        }
        Ok(&self.output.stdout)
    }
}

/// Run `c` within `b`: the one way cpt runs a program it waits for. At the deadline the
/// program and everything it started (its process group) are killed and what it wrote
/// until then is returned with `timed_out` (with [`Bounds::ask`], they are first asked to
/// end and given that long). Output is read while it runs (a full pipe never holds it) and
/// kept up to `b.output` bytes per stream. However it ends, the call returns within the
/// deadline, the ask and the grace after it: a program that escaped its group and keeps
/// the pipes open is not waited for. This adds no sandbox: a caller that needs one builds
/// it into `c`.
pub fn run_bounded(mut c: Command, b: Bounds<'_>) -> Result<Ran, String> {
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};
    (b.check)()?;
    // Nothing is started once cpt was interrupted (and one started after is ended below).
    if crate::interrupt::by().is_some() {
        return Err(INTERRUPTED.into());
    }
    let bytes = match b.stdin {
        Stdin::Null => {
            c.stdin(Stdio::null());
            None
        }
        Stdin::From(s) => {
            c.stdin(s);
            None
        }
        Stdin::Bytes(bytes) => {
            c.stdin(Stdio::piped());
            Some(bytes)
        }
    };
    c.stdout(Stdio::piped()).stderr(if b.group { Stdio::piped() } else { Stdio::inherit() });
    if b.group {
        crate::platform::isolate(&mut c);
    }
    let mut child = c.spawn().map_err(|e| format!("cannot run {:?}: {e}", c.get_program()))?;
    let pid = child.id();
    // Written while the output is read, so neither waits on the other; the end of the bytes
    // closes its stdin. Not joined: a program that never reads holds this thread only.
    if let (Some(bytes), Some(mut stdin)) = (bytes, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&bytes);
        });
    }
    let cap = b.output;
    // Each stream: what was kept, and whether more came than was kept.
    let read = |r: Option<Box<dyn std::io::Read + Send>>| {
        let kept: Arc<Mutex<(Vec<u8>, bool)>> = Arc::default();
        let into = kept.clone();
        let reader = std::thread::spawn(move || {
            let Some(mut r) = r else { return };
            let mut buf = [0u8; 64 * 1024];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut k = into.lock().unwrap_or_else(|e| e.into_inner());
                let room = cap.saturating_sub(k.0.len());
                k.0.extend_from_slice(&buf[..n.min(room)]);
                k.1 |= n > room;
            }
        });
        (kept, reader)
    };
    let (out, out_reader) = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let (err, err_reader) = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let deadline = b.time.map(|t| std::time::Instant::now() + t);
    let (status, timed_out, interrupted) = loop {
        // Interrupted: it is ended as at its deadline (asked first, given `b.ask`). The call
        // then ends without waiting for what it left, or, keeping the output, waits for it
        // as after any end: within the grace, so what holds the pipes cannot hold the call.
        if crate::interrupt::by().is_some() {
            let ended = crate::platform::end(&mut child, std::time::Instant::now() + b.ask);
            match ended {
                Ok(s) if b.keep_on_interrupt => break (s, false, true),
                _ => return Err(INTERRUPTED.into()),
            }
        }
        match (b.check)().and_then(|()| child.try_wait().map_err(|e| e.to_string())) {
            Ok(Some(s)) => break (s, false, false),
            Ok(None) if deadline.is_some_and(|d| std::time::Instant::now() >= d) => {
                break (crate::platform::end(&mut child, std::time::Instant::now() + b.ask).map_err(|e| e.to_string())?, true, false)
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = crate::platform::end(&mut child, std::time::Instant::now());
                return Err(e);
            }
        }
    };
    // What it left in its group ends now (a group with members keeps its id, so the pid is
    // not someone else's yet), or once it has held the pipes past the grace.
    // A program that heads no group has none by its pid, and its pid may be another's now.
    #[cfg(unix)]
    if b.end_leftovers && b.group {
        crate::platform::stop(pid, crate::platform::Stop::Tree);
    }
    let finished = || out_reader.is_finished() && err_reader.is_finished();
    let grace = std::time::Instant::now();
    while !finished() && grace.elapsed() < b.grace {
        std::thread::sleep(Duration::from_millis(20));
    }
    // A stream held open past the grace is cut: what holds it is stopped, and what it
    // would have written is not there.
    let held = (!out_reader.is_finished(), !err_reader.is_finished());
    if !finished() && b.group {
        crate::platform::stop(pid, crate::platform::Stop::Tree);
        let more = std::time::Instant::now();
        while !finished() && more.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let take = |k: &Arc<Mutex<(Vec<u8>, bool)>>, held: bool| {
        let (kept, over) = std::mem::take(&mut *k.lock().unwrap_or_else(|e| e.into_inner()));
        (kept, over || held)
    };
    let (stdout, out_cut) = take(&out, held.0);
    let (stderr, err_cut) = take(&err, held.1);
    Ok(Ran { output: std::process::Output { status, stdout, stderr }, timed_out, interrupted, truncated: Truncated { stdout: out_cut, stderr: err_cut } })
}

/// Run `c`, stopping it and what it started if it takes longer than `limit` (an error).
/// Each stream keeps at most [`OUTPUT_LIMIT`] bytes; a stdout that was cut is an error.
pub fn output_within(c: Command, limit: Duration) -> Result<std::process::Output, String> {
    output_with_stdin(c, limit, std::process::Stdio::null())
}

pub(crate) fn output_with_stdin(c: Command, limit: Duration, stdin: std::process::Stdio) -> Result<std::process::Output, String> {
    output_while(c, limit, stdin, &|| Ok(()))
}

pub(crate) fn output_while(
    c: Command,
    limit: Duration,
    stdin: std::process::Stdio,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<std::process::Output, String> {
    let program = c.get_program().to_owned();
    let ran = run_bounded(c, Bounds { time: Some(limit), stdin: Stdin::From(stdin), check, ..Bounds::new(None, OUTPUT_LIMIT) })?;
    if ran.timed_out {
        return Err(format!("{program:?} took longer than {}s and was stopped", limit.as_secs()));
    }
    // Its answer is read whole or not at all: a cut one could read as a different answer.
    if ran.truncated.stdout {
        return Err(format!("{program:?} wrote more than {} MiB, or left its output open after it ended; what it wrote is not read", OUTPUT_LIMIT >> 20));
    }
    Ok(ran.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    #[cfg(unix)]
    #[test]
    fn a_bounded_run_ends_at_its_deadline_with_what_was_written() {
        let started = std::time::Instant::now();
        let ran = run_bounded(sh("echo early; sleep 30"), Bounds::new(Some(Duration::from_millis(500)), 1024)).unwrap();
        assert!(ran.timed_out, "the deadline stopped it");
        assert!(started.elapsed() < Duration::from_secs(10), "the call ends at the deadline");
        assert_eq!(String::from_utf8_lossy(&ran.output.stdout), "early\n", "what it wrote before is kept");
        // The convenience form calls a timeout an error.
        let e = output_within(sh("sleep 30"), Duration::from_millis(300)).unwrap_err();
        assert!(e.contains("took longer than"), "{e}");
    }

    /// A download is written to its file while it is hashed, and only one with the pinned
    /// hash stays; what a stopped install left is removed after a day, also by the tidying
    /// of a launch.
    #[test]
    fn a_download_is_staged_only_with_its_pinned_hash_and_old_ones_are_removed() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("runtime").join(DIR).join("x").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let staging = bin.join(format!("{STAGING}1"));
        let data = vec![7u8; 300_000];
        let pin = crate::audit::sha256_hex(&data);
        stage_download(&mut data.as_slice(), &staging, &pin.to_uppercase(), "https://example.invalid/x").unwrap();
        assert_eq!(std::fs::read(&staging).unwrap(), data);
        // Again over a left-over of the same name, with another pin: nothing stays.
        let e = stage_download(&mut data.as_slice(), &staging, &"a".repeat(64), "https://example.invalid/x").unwrap_err();
        assert!(e.contains(&pin) && e.contains("nothing was installed"), "{e}");
        assert!(!staging.exists());
        // Cut short (the limit, the time, the connection): nothing stays either.
        struct Cut(usize);
        impl std::io::Read for Cut {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0 += 1;
                if self.0 > 2 {
                    return Err(std::io::Error::other("the connection was lost"));
                }
                buf[0] = 1;
                Ok(1)
            }
        }
        let e = stage_download(&mut Cut(0), &staging, &pin, "https://example.invalid/x").unwrap_err();
        assert!(e.contains("the connection was lost"), "{e}");
        assert!(!staging.exists());
        // Left-overs: an old one goes, a young one (an install may be writing it) and any
        // other file stay.
        let old = std::time::SystemTime::now() - Duration::from_secs(2 * 86_400);
        let aged = |p: &Path| {
            std::fs::write(p, "x").unwrap();
            std::fs::File::options().write(true).open(p).unwrap().set_modified(old).unwrap();
        };
        let (stale, deep, young, other) = (bin.join(".download.77"), bin.parent().unwrap().join(".download.78"), bin.join(".download.79"), bin.join("tool"));
        aged(&stale);
        aged(&deep);
        aged(&other);
        std::fs::write(&young, "x").unwrap();
        tidy_downloads(d.path());
        assert_eq!([stale.exists(), deep.exists(), young.exists(), other.exists()], [false, false, true, true]);
    }

    /// Once cpt is interrupted, a run that keeps its output is asked to end as at its
    /// deadline, and what it wrote (also once asked) is returned, marked interrupted and
    /// refused as an answer. The signal is cpt's own, so the test runs in a child process
    /// of the test binary: the flag it sets would stop every other test here.
    #[cfg(unix)]
    #[test]
    fn an_interrupted_run_that_keeps_its_output_returns_what_it_wrote() {
        const CHILD: &str = "CPT_TEST_INTERRUPTED_RUN";
        if std::env::var_os(CHILD).is_none() {
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["runtime::tests::an_interrupted_run_that_keeps_its_output_returns_what_it_wrote", "--exact", "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        crate::interrupt::listen();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            let _ = rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::INT);
        });
        let polite = "trap 'echo bye; exit 0' TERM; echo hi; while :; do sleep 0.05; done";
        let t = std::time::Instant::now();
        let b = Bounds { ask: Duration::from_secs(5), keep_on_interrupt: true, ..Bounds::new(Some(Duration::from_secs(30)), 1024) };
        let ran = run_bounded(sh(polite), b).unwrap();
        assert!(crate::interrupt::by().is_some());
        assert!(ran.interrupted && !ran.timed_out, "interrupted, not timed out");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(String::from_utf8_lossy(&ran.output.stdout), "hi\nbye\n", "kept, with what it said once asked");
        assert!(ran.whole_stdout().unwrap_err().contains("interrupted"));
        // Without it, the call is the error, and nothing is started once interrupted.
        let e = run_bounded(sh("echo never"), Bounds::new(Some(Duration::from_secs(5)), 1024)).err();
        assert_eq!(e.as_deref(), Some(INTERRUPTED));
    }

    #[cfg(unix)]
    #[test]
    fn at_its_deadline_a_run_is_asked_to_end_only_when_given_time_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let asked = dir.path().join("asked");
        // A program that cleans up when asked, slowly; one that never takes the request.
        let polite = format!("trap 'sleep 0.3; echo bye; : > {}; exit 0' TERM; echo hi; while :; do sleep 0.05; done", asked.display());
        let deaf = "trap '' TERM; echo hi; while :; do sleep 0.05; done";
        let deadline = Duration::from_millis(500);
        // No ask (every caller but the ones that stop others): killed at the deadline, as before.
        let t = std::time::Instant::now();
        let ran = run_bounded(sh(&polite), Bounds::new(Some(deadline), 1024)).unwrap();
        assert!(ran.timed_out && t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        assert!(!asked.exists(), "not asked");
        // Asked, it ends by itself within the ask: its own words are kept.
        let b = || Bounds { ask: Duration::from_secs(5), ..Bounds::new(Some(deadline), 1024) };
        let t = std::time::Instant::now();
        let ran = run_bounded(sh(&polite), b()).unwrap();
        assert!(ran.timed_out && t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
        assert!(asked.exists(), "asked before it was killed");
        assert_eq!(String::from_utf8_lossy(&ran.output.stdout), "hi\nbye\n");
        // One that does not end when asked is killed at the deadline and the ask.
        let b = Bounds { ask: Duration::from_millis(800), ..Bounds::new(Some(deadline), 1024) };
        let t = std::time::Instant::now();
        let ran = run_bounded(sh(deaf), b).unwrap();
        let took = t.elapsed();
        assert!(ran.timed_out && took >= Duration::from_millis(1250) && took < Duration::from_secs(5), "{took:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_bounded_run_keeps_at_most_its_output_cap_and_is_never_held_by_a_full_pipe() {
        // 1 MiB on each stream, far over a pipe's buffer, kept to 100 bytes each.
        let ran = run_bounded(sh("head -c 1048576 /dev/zero; head -c 1048576 /dev/zero >&2"), Bounds::new(Some(Duration::from_secs(20)), 100)).unwrap();
        assert!(!ran.timed_out && ran.output.status.success());
        assert_eq!((ran.output.stdout.len(), ran.output.stderr.len()), (100, 100));
        assert_eq!(ran.truncated, Truncated { stdout: true, stderr: true }, "what was dropped is said");
        assert!(ran.whole_stdout().is_err(), "a cut stdout is not an answer");
        // Exactly the cap is whole.
        let ran = run_bounded(sh("head -c 100 /dev/zero; echo x >&2"), Bounds::new(Some(Duration::from_secs(20)), 100)).unwrap();
        assert_eq!(ran.truncated, Truncated::default());
        assert_eq!(ran.whole_stdout().unwrap().len(), 100);
        // The convenience form refuses a cut stdout rather than return its first part.
        let e = output_within(sh(&format!("head -c {} /dev/zero", OUTPUT_LIMIT + 1)), Duration::from_secs(60)).unwrap_err();
        assert!(e.contains("is not read"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn bytes_on_stdin_are_written_while_the_output_is_read() {
        // Far more than a pipe holds, each way: written all before reading would wait for ever.
        let input = vec![b'x'; 1 << 20];
        let b = Bounds { stdin: Stdin::Bytes(input.clone()), ..Bounds::new(Some(Duration::from_secs(20)), 2 << 20) };
        let ran = run_bounded(sh("cat"), b).unwrap();
        assert!(!ran.timed_out && ran.output.status.success());
        assert_eq!(ran.whole_stdout().unwrap(), &input[..]);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_never_reads_its_stdin_does_not_hold_the_call() {
        let started = std::time::Instant::now();
        let b = Bounds { stdin: Stdin::Bytes(vec![b'x'; 4 << 20]), ..Bounds::new(Some(Duration::from_millis(500)), 1024) };
        let ran = run_bounded(sh("sleep 30"), b).unwrap();
        assert!(ran.timed_out);
        assert!(started.elapsed() < Duration::from_secs(10), "the stuck writer is not waited for");
    }

    #[cfg(unix)]
    #[test]
    fn an_output_a_helper_in_its_group_holds_past_the_grace_is_cut() {
        let b = || Bounds { grace: Duration::from_millis(200), ..Bounds::new(Some(Duration::from_secs(20)), 1024) };
        // Stopped after the grace, its helper wrote no more: what was read is not all of it.
        let ran = run_bounded(sh("echo answer; (sleep 30; echo more) & exit 0"), b()).unwrap();
        assert!(!ran.timed_out && ran.truncated.stdout);
        // Ended at once by the caller's choice, its output is whole.
        let ran = run_bounded(sh("echo answer; (sleep 30; echo more) & exit 0"), Bounds { end_leftovers: true, ..b() }).unwrap();
        assert_eq!(ran.whole_stdout().unwrap(), b"answer\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_output_held_open_past_the_grace_is_cut() {
        // A helper that left its group (its own session) keeps stdout open after the program
        // ended: the call returns after the grace, and what it read is not whole.
        let started = std::time::Instant::now();
        let b = Bounds { grace: Duration::from_millis(200), ..Bounds::new(Some(Duration::from_secs(20)), 1024) };
        let ran = run_bounded(sh("echo answer; setsid sleep 30 & exit 0"), b).unwrap();
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        assert!(!ran.timed_out && ran.truncated.stdout);
        assert!(ran.whole_stdout().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_bounded_run_ends_what_the_program_left_running() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("late");
        // A background child that would write after the program ended; it holds no pipe.
        let script = format!("(sleep 2; touch '{}') >/dev/null 2>&1 & echo done", marker.display());
        let b = Bounds { end_leftovers: true, ..Bounds::new(Some(Duration::from_secs(10)), 1024) };
        let ran = run_bounded(sh(&script), b).unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.output.stdout), "done\n");
        std::thread::sleep(Duration::from_secs(3));
        assert!(!marker.exists(), "what it left running ended with it");
        // A check that fails stops it, and is the answer.
        let b = Bounds { check: &|| Err("stopped by the check".into()), ..Bounds::new(None, 1024) };
        assert_eq!(run_bounded(sh("sleep 30"), b).err().as_deref(), Some("stopped by the check"));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_in_cpts_group_is_stopped_alone_at_the_deadline() {
        // A key_command that may ask at the terminal: it stays in cpt's group, its stderr is
        // cpt's, and at the deadline only it is killed.
        let b = Bounds { group: false, ..Bounds::new(Some(Duration::from_millis(300)), 1024) };
        let ran = run_bounded(sh("echo asked >&2; sleep 30"), b).unwrap();
        assert!(ran.timed_out);
        assert!(ran.output.stderr.is_empty(), "stderr went to cpt's own");
        let b = Bounds { group: false, ..Bounds::new(Some(Duration::from_secs(10)), 1024) };
        let ran = run_bounded(sh("echo key"), b).unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.output.stdout), "key\n");
        assert!(!ran.truncated.stdout);
    }

    #[cfg(unix)]
    #[test]
    fn an_operator_archive_driver_lists_before_extracting() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("archive reader");
        std::fs::write(&program, "#!/bin/sh\ncase $1 in list) cat \"$2\";; unpack) touch \"$3/extracted\";; esac\n").unwrap();
        crate::platform::make_executable(&program).unwrap();
        let mut record: serde_json::Value =
            serde_json::from_str(cpt_adapter::driver::runtimes::BUNDLED.iter().find(|(id, _)| *id == "apple_container").unwrap().1).unwrap();
        let managed = &mut record["tools"][0]["managed_binary"];
        managed["archive_driver"] = serde_json::json!({"program": program, "list":["list","{archive}"], "extract":["unpack","{archive}","{directory}"]});
        managed["archive"] = "pkg".into();
        assert!(parse(&record.to_string(), "test", Os::Darwin).unwrap_err().contains("other than pkg"));
        record["tools"][0]["managed_binary"]["archive"] = "custom".into();
        let record_dir = dir.path().join(DIR);
        std::fs::create_dir(&record_dir).unwrap();
        std::fs::write(record_dir.join("custom.json"), record.to_string()).unwrap();
        let registry = Registry::load_for(Some(dir.path()), dir.path(), Facts::of(Os::Darwin), "arm64").unwrap();
        let record = registry.get("apple_container").unwrap();
        let plan = registry.plan(record).unwrap();
        let driver = record.managed_binary.as_ref().unwrap().archive_driver.as_ref().unwrap();
        assert_eq!(plan.steps[1], driver.list("{download}"));
        assert_eq!(plan.steps[2], driver.extract("{download}", &plan.target.unwrap().parent().unwrap().to_string_lossy()));
        let archive = dir.path().join("archive file");
        std::fs::write(&archive, "../outside").unwrap();
        assert!(extract_for(&registry, driver, &archive, dir.path()).unwrap_err().contains("nothing was extracted"));
        assert!(!dir.path().join("extracted").exists());
        std::fs::write(&archive, "./entry").unwrap();
        extract_for(&registry, driver, &archive, dir.path()).unwrap();
        assert!(dir.path().join("extracted").is_file());
        // The archive program is resolved like every program cpt runs: not by a relative path.
        let up: PathBuf = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
        let relative =
            cpt_adapter::driver::archives::ArchiveDriver { program: up.join(program.strip_prefix("/").unwrap()).display().to_string(), ..driver.clone() };
        assert!(Path::new(&relative.program).is_file());
        assert!(extract_for(&registry, &relative, &archive, dir.path()).unwrap_err().contains("relative path"));
    }

    #[test]
    fn the_bundled_records_parse_and_pick_their_platform() {
        let dir = tempfile::tempdir().unwrap();
        let win = Registry::load_for(None, dir.path(), Facts::of(Os::Win32), "x64").unwrap();
        let ff = win.get("ffmpeg").unwrap();
        assert_eq!(ff.install_backend_for(Os::Win32).unwrap().command, "winget");
        assert_eq!(ff.install_backend_for(Os::Darwin).unwrap().command, "brew");
        assert!(!win.get("mlx_whisper").unwrap().runs_on(Os::Win32));
        assert!(win.get("faster_whisper").unwrap().runs_on(Os::Win32));
        let plan = win.plan(win.get("faster_whisper").unwrap()).unwrap();
        assert_eq!(plan.origin, "managed_python");
        assert!(plan.target.unwrap().ends_with(Path::new("Scripts").join("python.exe")));
    }
}
