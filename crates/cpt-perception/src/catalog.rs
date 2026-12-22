//! The host-side registry and engine declarations.
use crate::{builtin_driver, engines};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    Comfyui,
    ModelTool,
    HttpApi,
}

impl Backend {
    pub fn requires_network(&self) -> bool {
        matches!(self, Self::HttpApi)
    }
}

/// The command-word prefix of the bundled implementation's in-process entry points.
pub const INTERNAL_PREFIX: &str = "internal:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Read,
    Listen,
    Speak,
    /// Kyberion's generate_image, generate_video, generate_music: a prompt (a text file)
    /// in, a file out. No engine ships with cpt; the operator adds them in
    /// `connections.toml` (`kind = "engine"`, `verb = "image"`).
    Image,
    Video,
    Music,
}

impl Verb {
    /// It writes a file (`-o`), rather than giving text.
    pub fn writes(self) -> bool {
        matches!(self, Verb::Speak | Verb::Image | Verb::Video | Verb::Music)
    }

    pub fn generates(self) -> bool {
        matches!(self, Verb::Image | Verb::Video | Verb::Music)
    }

    pub fn name(self) -> &'static str {
        match self {
            Verb::Read => "read",
            Verb::Listen => "listen",
            Verb::Speak => "speak",
            Verb::Image => "image",
            Verb::Video => "video",
            Verb::Music => "music",
        }
    }
}

// Registry entries use the serialized verb only; command-line aliases such as `watch`
// must not silently add engines the registry did not declare.
fn exact_verb(s: &str) -> Option<Verb> {
    [Verb::Read, Verb::Listen, Verb::Speak, Verb::Image, Verb::Video, Verb::Music].into_iter().find(|verb| verb.name() == s)
}

impl std::str::FromStr for Verb {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "read" => Ok(Verb::Read),
            // A video is listened to: its sound track is transcribed.
            "listen" | "watch" => Ok(Verb::Listen),
            "speak" => Ok(Verb::Speak),
            "image" | "generate_image" => Ok(Verb::Image),
            "video" | "movie" | "generate_video" | "generate_movie" => Ok(Verb::Video),
            "music" | "generate_music" => Ok(Verb::Music),
            _ => Err(format!("unknown verb {s:?}")),
        }
    }
}

/// The bundled implementation entry points an `internal:<name>` command may name.
/// The names are owned here; cpt's core executes the selected implementation and never
/// invents its own spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InternalEntry {
    Document,
    Text,
    Ooxml,
}

/// Parse an `internal:<name>` command word.
pub fn internal_entry(word: &str) -> Option<InternalEntry> {
    match word {
        "internal:document" => Some(InternalEntry::Document),
        "internal:text" => Some(InternalEntry::Text),
        "internal:ooxml" => Some(InternalEntry::Ooxml),
        _ => None,
    }
}

/// The pins a registered generation extension carries. The enforcement that uses them is
/// cpt's core; this type is part of the engine declaration the registry projects.
#[derive(Clone, Debug, PartialEq)]
pub struct Registration {
    pub manifest_sha256: String,
    pub command_sha256: Option<String>,
}

/// Resolved from an operator's API connection. Never contains credentials.
#[derive(Clone, Debug, PartialEq)]
pub struct GenerationModel {
    pub model: String,
    pub url: String,
    pub key_secret: Option<String>,
    pub api: MediaApi,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaApi {
    Gemini,
    Veo,
    Chat,
    Responses,
    Images,
    Videos,
}

/// One engine's declaration: what it reads or makes, what it calls, and where it runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engine {
    pub name: String,
    pub verb: Verb,
    pub exts: Vec<String>,
    /// Program and arguments; `internal:<name>` names a bundled implementation entry
    /// point and is forbidden in operator-supplied declarations. Empty with a `driver`.
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_ref: Option<String>,
    /// Operator estimate for one attempted generation in millionths of a USD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_microusd: Option<u64>,
    /// Operator-defined ordering only. Higher values are preferred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_rank: Option<u16>,
    #[serde(skip)]
    pub generation_model: Option<Box<GenerationModel>>,
    /// Programs that must be on PATH (default: the command's program, unless `tools` is given).
    #[serde(default)]
    pub needs: Vec<String>,
    /// Tool runtimes it must run (`cpt tools`): found in their managed folders first, then
    /// on PATH, and recorded with each use (which program, its hash).
    #[serde(default)]
    pub tools: Vec<String>,
    /// Tool runtimes its driver may use when they are ready. They are meaningful only with
    /// a driver: a fixed command cannot adapt to a tool being absent. The host presents
    /// only the available ones to the driver.
    #[serde(default)]
    pub optional_tools: Vec<String>,
    /// Where it runs (`darwin`, `linux`, `win32`); none: everywhere.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// What says how to call its tools and read their output, instead of `command`:
    /// `builtin:<name>`, or a WebAssembly module in cpt's config folder (with
    /// `driver_sha256`). See [`cpt_adapter::driver`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_sha256: Option<String>,
    /// Values for the driver (a model file, a language), set by the operator.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
    /// Its programs reach the network (an engine that sends data to a service). Every
    /// engine runs in a box; this one's box leaves the network open. Never a built-in's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub network: bool,
    /// The hosts its programs may reach, instead of `network`: the box stays closed but for
    /// one door, cpt's egress proxy, which passes these hosts (and their subdomains) only
    /// and records every passage, passed or refused, in the audit log. macOS for now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Ships with cpt and runs on this machine; otherwise a connection.
    #[serde(skip)]
    pub builtin: bool,
    /// What else cpt may use a local read command for (`ocr`, `fallback`; see
    /// [`engines::BuiltinEngine::roles`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(skip)]
    pub generation_registration: Option<Registration>,
}

impl Engine {
    fn tools(mut self, t: &[&str]) -> Self {
        self.tools = t.iter().map(|s| (*s).into()).collect();
        self
    }

    pub fn runs_on(&self, os: &str) -> bool {
        self.platforms.is_empty() || self.platforms.iter().map(|p| cpt_adapter::driver::os_name(p)).any(|p| p == cpt_adapter::driver::os_name(os))
    }

    /// A declaration's shape makes sense: a command or a driver, managed executable
    /// references that use declared tools, and a driver module that is relative and pinned.
    /// Host syntax and the job's enforcement remain cpt's core.
    pub fn check_declaration(&self) -> Result<(), String> {
        let name = &self.name;
        if !self.roles.is_empty()
            && (self.verb != Verb::Read
                || self.network
                || !self.hosts.is_empty()
                || self.driver.is_some()
                || self.model_ref.is_some()
                || self.roles.iter().any(|role| !matches!(role.as_str(), "ocr" | "fallback")))
        {
            return Err(format!("engine '{name}': roles ocr and fallback require a local read command without network or hosts"));
        }
        if (self.quality_rank.is_some() || self.estimate_microusd.is_some()) && !self.verb.generates() {
            return Err(format!("engine '{name}': quality rank and cost estimates are for generation only"));
        }
        if self.network && !self.hosts.is_empty() {
            return Err(format!("engine '{name}': hosts narrows the network to a door; drop network = true"));
        }
        for platform in &self.platforms {
            if !matches!(cpt_adapter::driver::os_name(platform), "darwin" | "linux" | "win32") {
                return Err(format!("engine '{name}': unknown platform {platform:?} (use darwin, linux or win32; macos and windows are aliases)"));
            }
        }
        if self.model_ref.is_some() {
            if !self.network
                || !matches!(self.verb, Verb::Image | Verb::Video)
                || self.driver.is_some()
                || self.driver_sha256.is_some()
                || !self.command.is_empty()
                || !self.tools.is_empty()
                || !self.optional_tools.is_empty()
                || !self.needs.is_empty()
                || !self.options.is_empty()
                || self.exts.is_empty()
                || self.exts.iter().any(|e| !matches!(e.as_str(), "txt" | "md"))
            {
                return Err(format!("engine '{name}': model_ref requires image or video, txt/md, network = true and no command, driver or tools"));
            }
            return Ok(());
        }
        if self.driver_sha256.is_some() && self.driver.as_deref().is_none_or(|d| d.starts_with("builtin:")) {
            return Err(format!("engine '{name}': driver_sha256 only pins a WebAssembly driver; remove driver_sha256 for a command or built-in driver"));
        }
        match (&self.driver, self.command.is_empty()) {
            (None, true) => return Err(format!("engine '{name}' needs a command or a driver")),
            (Some(_), false) => return Err(format!("engine '{name}': give a command or a driver, not both")),
            _ => {}
        }
        if self.tools.iter().any(|tool| self.optional_tools.contains(tool)) {
            return Err(format!("engine '{name}': a tool is either required or optional, not both"));
        }
        if self.tools.iter().collect::<std::collections::BTreeSet<_>>().len() != self.tools.len()
            || self.optional_tools.iter().collect::<std::collections::BTreeSet<_>>().len() != self.optional_tools.len()
        {
            return Err(format!("engine '{name}': tools are named once"));
        }
        if self.driver.is_none() && !self.optional_tools.is_empty() {
            return Err(format!("engine '{name}': optional_tools needs a driver; a fixed command cannot adapt to an absent tool"));
        }
        for word in &self.command {
            self.managed_reference(word)?;
        }
        if let Some(d) = &self.driver {
            if let Some(b) = d.strip_prefix("builtin:") {
                if builtin_driver::by_name(b).is_none() {
                    return Err(format!("engine '{name}': no built-in driver {d:?}"));
                }
            } else {
                let p = Path::new(d);
                if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                    return Err(format!("engine '{name}': the driver lives in cpt's config folder (a relative path without ..)"));
                }
                match &self.driver_sha256 {
                    Some(h) if cpt_client::is_sha256(h) => {}
                    _ => return Err(format!("engine '{name}': a driver module needs driver_sha256 (64 hex digits)")),
                }
            }
        }
        Ok(())
    }

    /// A `{tool:<tool-id>:<program>}` reference, checked against the declaration's tools.
    pub fn managed_reference<'a>(&self, word: &'a str) -> Result<Option<(&'a str, &'a str)>, String> {
        if !word.starts_with("{tool:") {
            return Ok(None);
        }
        let (tool, name) = word
            .strip_prefix("{tool:")
            .and_then(|word| word.strip_suffix('}'))
            .and_then(|body| body.split_once(':'))
            .filter(|(tool, name)| cpt_client::name::id_ok(tool) && cpt_client::name::id_ok(name))
            .ok_or_else(|| format!("engine '{}': expected {{tool:<tool-id>:<program>}}, got {word:?}", self.name))?;
        if !self.tools.iter().any(|id| id == tool) {
            return Err(format!("engine '{}': {word} uses undeclared tool {tool:?}", self.name));
        }
        Ok(Some((tool, name)))
    }

    /// The first command word found in the bundled implementation namespace, wherever it appears.
    pub fn internal_command(&self) -> Option<&str> {
        self.command.iter().map(String::as_str).find(|word| word.starts_with(INTERNAL_PREFIX))
    }

    /// Whether any command word is in the bundled implementation namespace.
    pub fn uses_internal_command(&self) -> bool {
        self.internal_command().is_some()
    }
}

fn e(name: &str, verb: Verb, exts: &[&str], command: &[&str], needs: &[&str]) -> Engine {
    Engine {
        name: name.into(),
        verb,
        exts: exts.iter().map(|s| (*s).into()).collect(),
        builtin: true,
        model_ref: None,
        estimate_microusd: None,
        quality_rank: None,
        generation_model: None,
        generation_registration: None,
        command: command.iter().map(|s| (*s).into()).collect(),
        needs: needs.iter().map(|s| (*s).into()).collect(),
        tools: Vec::new(),
        optional_tools: Vec::new(),
        platforms: Vec::new(),
        driver: None,
        driver_sha256: None,
        options: BTreeMap::new(),
        network: false,
        hosts: Vec::new(),
        roles: Vec::new(),
    }
}

/// The engines that ship with cpt, in registry order: cpt's own readers, then this
/// extension's table of tools, the built-in drivers among them. `os` is cpt's OS name
/// (`darwin`, `linux`, `win32`) or an operator alias (`macos`, `windows`).
pub fn builtin(os: &str) -> Vec<Engine> {
    builtin_with(os, |_| None)
}

/// The host supplies the named settings. Registry construction itself does no I/O.
pub fn builtin_with(_os: &str, setting: impl Fn(&str) -> Option<String>) -> Vec<Engine> {
    use Verb::*;
    let own = vec![
        e(
            "document",
            Read,
            &[
                "pptx", "docx", "xlsx", "xlsm", "doc", "xls", "ppt", "pdf", "html", "htm", "txt", "md", "markdown", "csv", "tsv", "json", "toml", "yaml",
                "yml", "log",
            ],
            &["internal:document"],
            &[],
        ),
        e("text", Read, &["txt", "md", "csv", "tsv", "json", "toml", "yaml", "yml", "log"], &["internal:text"], &[]),
        e("ooxml", Read, &["pptx", "xlsx"], &["internal:ooxml"], &[]),
    ];
    let mut out = own;
    for entry in engines::table() {
        match entry {
            engines::Entry::Drivers => out.extend(builtin_driver::NAMES.iter().filter_map(|n| of_builtin_driver(n, &setting))),
            engines::Entry::Tool(mut t) => {
                engines::configure(&mut t, &setting);
                let Some(verb) = exact_verb(&t.verb) else { continue };
                let exts: Vec<&str> = t.exts.iter().map(String::as_str).collect();
                let command: Vec<&str> = t.command.iter().map(String::as_str).collect();
                let needs: Vec<&str> = t.needs.iter().map(String::as_str).collect();
                out.push(Engine { tools: t.tools, platforms: t.platforms, roles: t.roles, ..e(&t.name, verb, &exts, &command, &needs) });
            }
        }
    }
    out
}

/// The engine a built-in driver is (`builtin:<name>`): what it does and calls, as it says;
/// its options, from the variables of cpt's environment it names.
fn of_builtin_driver(name: &str, setting: &impl Fn(&str) -> Option<String>) -> Option<Engine> {
    let d = builtin_driver::by_name(name)?;
    let about = d.describe();
    let verb: Verb = exact_verb(about.verbs.first()?)?;
    let exts: Vec<&str> = about.exts.iter().map(String::as_str).collect();
    let tools: Vec<&str> = about.tools.iter().map(String::as_str).collect();
    let optional_tools = about.optional_tools.clone();
    let options = d.env_options().into_iter().filter_map(|(o, var)| setting(&var).filter(|v| !v.is_empty()).map(|v| (o, v))).collect();
    Some(Engine {
        driver: Some(format!("builtin:{name}")),
        platforms: about.platforms.clone(),
        optional_tools,
        options,
        ..e(&about.name, verb, &exts, &[], &[]).tools(&tools)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_internal_namespace_is_recognized_wherever_it_appears() {
        let mut engine = e("x", Verb::Read, &["txt"], &["internal:text"], &[]);
        assert!(engine.uses_internal_command());
        assert!(engine.check_declaration().is_ok(), "the shape itself is valid");

        engine.command = vec!["cat".into(), "internal:future".into()];
        assert!(engine.uses_internal_command(), "future entry points stay inside the closed namespace");
        engine.command = vec!["cat".into(), "xinternal:text".into()];
        assert!(!engine.uses_internal_command());
    }

    #[test]
    fn registry_verbs_do_not_use_command_line_aliases() {
        assert_eq!(exact_verb("watch"), None);
        assert_eq!("watch".parse::<Verb>().ok(), Some(Verb::Listen));
        assert_eq!(exact_verb("listen"), Some(Verb::Listen));
    }

    #[test]
    fn platform_names_keep_the_operator_aliases() {
        let mut engine = e("x", Verb::Read, &["txt"], &["cat"], &[]);
        engine.platforms = vec!["macos".into(), "windows".into()];
        assert!(engine.check_declaration().is_ok());
        assert!(engine.runs_on("darwin") && engine.runs_on("win32"));
        assert!(!engine.runs_on("linux"));
        engine.platforms = vec!["plan9".into()];
        assert!(engine.check_declaration().unwrap_err().contains("unknown platform"), "a typo must not hide an engine everywhere");

        let ooxml_needs = |os| builtin(os).into_iter().find(|engine| engine.name == "ooxml").map(|engine| engine.needs);
        assert_eq!(ooxml_needs("windows"), Some(vec![]), "OOXML needs no external archive tool");
    }

    fn host_os() -> &'static str {
        if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "unknown"
        }
    }

    #[test]
    fn registry_settings_are_supplied_by_the_caller() {
        let configured = builtin_with("darwin", |key| match key {
            "CPT_OCR_VISION_LANGUAGES" => Some("fr-FR,en-US".into()),
            "CPT_OCR_TESSERACT_LANGUAGES" => Some("bad+--option".into()),
            "CPT_WHISPER_MODEL" => Some("selected-model".into()),
            _ => None,
        });
        let engine = |name: &str| configured.iter().find(|e| e.name == name).unwrap();
        assert_eq!(engine("apple-vision").command.last().unwrap(), "fr-FR,en-US");
        assert!(engines::check_settings(engine("apple-vision")).is_ok());
        assert!(engines::check_settings(engine("tesseract")).is_err());
        assert_eq!(engine("whisper.cpp").options["model"], "selected-model");
    }

    #[test]
    fn the_builtin_registry_starts_with_the_bundled_readers() {
        let all = builtin(host_os());
        let names: Vec<&str> = all.iter().take(3).map(|engine| engine.name.as_str()).collect();
        assert_eq!(names, ["document", "text", "ooxml"]);
        assert!(all.iter().take(3).all(|engine| engine.uses_internal_command()));
    }

    #[test]
    fn the_builtin_registry_is_well_formed_unique_and_resolves_what_it_names() {
        let all = builtin(host_os());
        assert!(all.len() > 3);
        let mut names = std::collections::BTreeSet::new();
        for engine in &all {
            assert!(names.insert(engine.name.as_str()), "duplicate engine '{}'; selection order would hide one", engine.name);
            engine.check_declaration().unwrap_or_else(|error| panic!("engine '{}': {error}", engine.name));
            assert!(engine.builtin && !engine.network && engine.hosts.is_empty(), "engine '{}' must stay local", engine.name);
            for role in &engine.roles {
                assert!(matches!(role.as_str(), "ocr" | "fallback"), "engine '{}': undocumented role {role:?}", engine.name);
            }
            for platform in &engine.platforms {
                assert!(matches!(platform.as_str(), "darwin" | "linux" | "win32"), "engine '{}': bundled registries use canonical OS names", engine.name);
            }
            for word in &engine.command {
                if let Some(name) = word.strip_prefix("{helper:").and_then(|word| word.strip_suffix('}')) {
                    let helper = engines::helper(name).unwrap_or_else(|| panic!("engine '{}': no helper {name:?}", engine.name));
                    assert!(helper.compile.iter().any(|arg| arg.contains("{bin}")) && helper.compile.iter().any(|arg| arg.contains("{src}")));
                }
            }
            if engine.uses_internal_command() {
                assert!(
                    engine.command.first().map(String::as_str).and_then(internal_entry).is_some(),
                    "engine '{}' names internal:* where execution will not resolve it",
                    engine.name
                );
            }
        }
    }
}
