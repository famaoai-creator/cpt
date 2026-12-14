//! Perception: `read` (documents and images to text), `listen` (audio or video to text),
//! `speak` (text to audio). Kyberion's read / listen / watch / speak, kept to the part
//! that matters here: **which engine may see the data**.
//!
//! The built-in engines are cpt's own readers and existing tools on this machine, as the
//! bundled perception extension registers them ([`cpt_perception`]):
//! data stays here, so they need no permission. An engine the
//! operator adds in `connections.toml` (`kind = "engine"`, see [`crate::connect`]) may send
//! data elsewhere, so it is a connection: it is used only when the data's label, and the
//! labels of every compartment the data was derived from, allow its name. The access itself
//! is checked and logged like a file tool's.

mod generation;
pub use generation::{accepts_reference, accepts_video, GenerationOptions, Preference};
mod generation_cli;
use crate::access::{judge, Access};
use crate::hook::{self, Who};
use crate::label::LABEL_FILE;
use crate::origin::{self, Origin, Source};
use crate::policy::{merge_traced, Merged};
use crate::runtime::{Registry, Used};
use cpt_adapter::driver::{Driver, DriverOutput, Host, Job, Plan, RoundResult, ToolView};
pub use generation_cli::check_media_sign_in;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use cpt_perception::{Engine, Registration, Verb};

/// The engine declaration's own rules, plus the host names cpt's egress door enforces.
/// Used for a bundled engine as much as for one the operator adds.
pub fn check_engine(engine: &Engine) -> Result<(), String> {
    engine.check_declaration()?;
    check_hosts(engine)
}

/// The operator-facing boundary: an operator's engine may use the bundled engine, an
/// external command or a pinned driver, never the bundled implementation's `internal:*`
/// entry points.
pub fn check_operator_engine(engine: &Engine) -> Result<(), String> {
    engine.check_declaration()?;
    if let Some(word) = engine.internal_command() {
        return Err(format!(
            "engine '{}': command word {word:?} is in the reserved internal: namespace; use the bundled engine, an external command, or a pinned driver",
            engine.name
        ));
    }
    check_hosts(engine)
}

fn check_hosts(engine: &Engine) -> Result<(), String> {
    for host in &engine.hosts {
        crate::egress::check_host(host).map_err(|e| format!("engine '{}': {e}", engine.name))?;
    }
    Ok(())
}

/// The engines that ship with cpt, declared by the bundled perception extension.
pub fn builtin() -> Vec<Engine> {
    cpt_perception::builtin(crate::platform::Os::host().name())
}

fn command_executables(engine: &Engine, reg: &Registry) -> Result<Vec<Option<PathBuf>>, String> {
    engine
        .command
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if index == 0 {
                if let Some(record) = engine.tools.iter().filter_map(|tool| reg.records.get(tool)).find(|r| r.managed_executables.contains_key(word)) {
                    return reg.managed_executable(record, word).map(Some);
                }
            }
            command_executable(engine, word, reg)
        })
        .collect()
}

fn command_executable(engine: &Engine, word: &str, reg: &Registry) -> Result<Option<PathBuf>, String> {
    if word == "{python}" {
        return engine
            .tools
            .iter()
            .filter_map(|tool| reg.records.get(tool))
            .find_map(|record| reg.python(record))
            .map(Some)
            .ok_or_else(|| format!("{}: none of its tools has a Python environment", engine.name));
    }
    engine.managed_reference(word)?.map(|(tool, name)| reg.managed_executable(reg.get(tool)?, name)).transpose()
}

/// How the engines of one action are used, when several could do it (Kyberion's seam
/// selection: the one named, any one, one after another, all of them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    /// The first usable engine (in the order given, else the operator's then the built-in
    /// ones). Its failure is the answer.
    #[default]
    First,
    /// The usable engines in order until one succeeds.
    Chain,
    /// Every usable engine; each result is kept (`<name>.<engine>.<ext>` for files).
    All,
}

impl std::str::FromStr for Strategy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "first" | "any" => Ok(Strategy::First),
            "chain" | "fallback" => Ok(Strategy::Chain),
            "all" => Ok(Strategy::All),
            _ => Err(format!("--try is first, chain or all; not {s:?}")),
        }
    }
}

/// Which engines, in what order, and how they are used.
#[derive(Debug, Clone, Default)]
pub struct Pick {
    /// Engines by name, in this order (only these); empty: every engine of the verb.
    pub engines: Vec<String>,
    pub strategy: Strategy,
}

impl Pick {
    /// `--engine a,b` and `--try <strategy>` as given.
    pub fn parse(engines: Option<&str>, strategy: Option<&str>) -> Result<Self, String> {
        let engines: Vec<String> = engines.map(|e| e.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        let strategy = match strategy {
            Some(t) => t.parse()?,
            None => Strategy::First,
        };
        Ok(Pick { engines, strategy })
    }
}

/// The built-in engines that serve `role` (see [`Engine::roles`]).
fn with_role(role: &str) -> Vec<Engine> {
    builtin().into_iter().filter(|e| e.roles.iter().any(|r| r == role)).collect()
}

/// The operator's engines first, then the built-in ones.
pub fn engines(config_dir: Option<&Path>) -> Result<Vec<Engine>, String> {
    let mut out = match config_dir {
        Some(dir) => crate::connect::Connections::load(dir)?.engines(),
        None => Vec::new(),
    };
    out.extend(builtin());
    Ok(out)
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Whether `e` can run here: its platform, its tools (through `tools`, when given), the
/// programs it needs on PATH. `Err` says why not.
pub fn usable(e: &Engine, tools: Option<&Registry>) -> Result<(), String> {
    let os = crate::platform::Os::host();
    if !e.runs_on(os.name()) {
        return Err(format!("runs on {}, not {}", e.platforms.join(", "), os.name()));
    }
    if let Some(adapter) = generation_cli::adapter(e) {
        if !cfg!(unix) {
            return Err("CLI generation requires Unix credential isolation".into());
        }
        crate::adapter::program_path(adapter).ok_or_else(|| format!("{} is not installed", adapter.describe().program))?;
    }
    if !e.tools.is_empty() {
        if let Some(reg) = tools {
            reg.ready(&e.tools)?;
            command_executables(e, reg)?;
        }
    }
    let needs: Vec<&str> = if !e.needs.is_empty() {
        e.needs.iter().map(String::as_str).collect()
    } else if e.tools.is_empty() || tools.is_none() {
        e.command.first().map(String::as_str).into_iter().filter(|p| !p.starts_with(cpt_perception::INTERNAL_PREFIX)).collect()
    } else {
        Vec::new()
    };
    match needs.iter().find(|p| !on_path(p)) {
        Some(p) => Err(format!("'{p}' is not installed")),
        None => Ok(()),
    }
}

/// The first installed engine for `verb` and `ext` that `rule` lets the data go to.
pub fn choose<'a>(all: &'a [Engine], verb: Verb, ext: &str, rule: &Merged) -> Result<&'a Engine, String> {
    choose_with(all, verb, ext, rule, None)
}

/// [`choose`], with tools found through the managed runtimes.
pub fn choose_with<'a>(all: &'a [Engine], verb: Verb, ext: &str, rule: &Merged, tools: Option<&Registry>) -> Result<&'a Engine, String> {
    Ok(candidates(all, verb, ext, rule, tools, &[])?.usable[0])
}

/// The engines that may do one action, in order, and those that may not, with why.
pub struct Candidates<'a> {
    /// Never empty.
    pub usable: Vec<&'a Engine>,
    pub excluded: Vec<Failed>,
}

/// An engine left out or failed, and why.
#[derive(Debug, Clone, Serialize)]
pub struct Failed {
    pub engine: String,
    pub why: String,
}

/// The engines for `verb` and `ext` that are installed and that `rule` lets the data go
/// to: those `named`, in that order, or else all of them (the operator's first).
pub fn candidates<'a>(all: &'a [Engine], verb: Verb, ext: &str, rule: &Merged, tools: Option<&Registry>, named: &[String]) -> Result<Candidates<'a>, String> {
    candidates_admitted(all, verb, ext, rule, tools, named, |_| Ok(()))
}

fn candidates_admitted<'a>(
    all: &'a [Engine],
    verb: Verb,
    ext: &str,
    rule: &Merged,
    tools: Option<&Registry>,
    named: &[String],
    admit: impl Fn(&Engine) -> Result<(), String>,
) -> Result<Candidates<'a>, String> {
    let fits_verb = |e: &&Engine| e.verb == verb && e.exts.iter().any(|x| x == ext);
    let fits: Vec<&Engine> = if named.is_empty() {
        all.iter().filter(fits_verb).collect()
    } else {
        let mut v = Vec::new();
        for n in named {
            let e = all.iter().filter(fits_verb).find(|e| &e.name == n).ok_or_else(|| {
                let can: Vec<&str> = all.iter().filter(fits_verb).map(|e| e.name.as_str()).collect();
                format!("no engine '{n}' can {} .{ext} files (those that can: {})", verb.name(), if can.is_empty() { "none".into() } else { can.join(", ") })
            })?;
            if !v.iter().any(|x: &&Engine| x.name == e.name) {
                v.push(e);
            }
        }
        v
    };
    if fits.is_empty() {
        return Err(if verb.generates() {
            format!(
                "no engine makes {} from .{ext} files: the operator adds one in connections.toml (kind = \"engine\", verb = \"{}\", exts = [\"txt\"], command = [..., \"{{in}}\", \"{{out}}\"])",
                match verb {
                    Verb::Image => "an image",
                    Verb::Video => "a video",
                    _ => "music",
                },
                verb.name()
            )
        } else {
            format!("no engine can {verb:?} .{ext} files").to_lowercase()
        });
    }
    let (mut ok, mut excluded) = (Vec::new(), Vec::new());
    for e in fits {
        if !e.builtin && !rule.allows(&e.name) {
            excluded.push(Failed { engine: e.name.clone(), why: "not in the data's allow list".into() });
        } else if let Some(reference) = e.model_ref.as_ref().filter(|n| !rule.allows(n)) {
            excluded.push(Failed { engine: e.name.clone(), why: format!("model_ref '{reference}' is not in the data's allow list") });
        } else if let Err(why) = admit(e).and_then(|_| usable(e, tools)) {
            excluded.push(Failed { engine: e.name.clone(), why });
        } else {
            ok.push(e);
        }
    }
    if ok.is_empty() {
        let names: Vec<String> = excluded.iter().map(|f| format!("{} ({})", f.engine, f.why)).collect();
        return Err(format!("no usable engine for .{ext}: {}", names.join(", ")));
    }
    Ok(Candidates { usable: ok, excluded })
}

/// What one action did: each engine's result, those that failed, those left out.
#[derive(Debug, Clone, Serialize)]
pub struct Acted {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_microusd: Option<u64>,
    pub verb: Verb,
    pub strategy: Strategy,
    pub input: PathBuf,
    pub compartment: Option<crate::CompartmentId>,
    pub derived_from: Origin,
    pub results: Vec<Perceived>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<Failed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<Failed>,
}

/// Where engine `name`'s file goes when every engine writes one: beside `out`.
pub fn beside(out: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "out".into());
    let name = match out.extension() {
        Some(x) => format!("{stem}.{safe}.{}", x.to_string_lossy()),
        None => format!("{stem}.{safe}"),
    };
    out.with_file_name(name)
}

/// What one perception call did.
#[derive(Debug, Clone, Serialize)]
pub struct Perceived {
    pub engine: String,
    /// The engine ships with cpt and ran on this machine.
    pub builtin: bool,
    /// Text for read and listen; the audio file for speak.
    pub text: String,
    /// Structured document metadata when the document engine read the input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<cpt_document::DocumentRead>,
    /// The extension-owned structured form of the result. For a document this is the
    /// same value as the compatibility `document` field, unless it exceeds the payload cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
    /// Why the payload is absent even though a structured result exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_omitted: Option<PayloadOmitted>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out: Option<PathBuf>,
    /// Embedded images extracted by `cpt read --images`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted_images: Vec<WrittenImage>,
    /// The tool runtimes that ran: which program, its hash.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Used>,
}

/// Largest serialized extension payload in one `cpt.act/1` result. A larger document
/// keeps the compatibility `document` field but does not duplicate it into `payload`.
const MAX_ACT_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Why an extension payload is not in the result. This is core-owned envelope metadata:
/// it says that omission happened and gives the size facts, without interpreting the payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PayloadOmitted {
    pub schema: String,
    pub reason: String,
    pub bytes: usize,
    pub limit: usize,
}

impl Perceived {
    /// Set the document's compatibility field and its payload together: the read,
    /// URL-read and OCR paths cannot drift apart. The cap is measured after serializing
    /// the payload as compact UTF-8 JSON; exactly the cap still goes out.
    fn set_document(&mut self, document: cpt_document::DocumentRead) {
        self.payload = None;
        self.payload_omitted = None;
        let bytes = serde_json::to_vec(&document).expect("DocumentRead serializes");
        if bytes.len() <= MAX_ACT_PAYLOAD_BYTES {
            self.payload = Some(serde_json::from_slice(&bytes).expect("DocumentRead payload round-trips"));
        } else {
            self.payload_omitted = Some(PayloadOmitted {
                schema: document.schema.clone(),
                reason: "payload exceeds the compact serialized UTF-8 size limit".into(),
                bytes: bytes.len(),
                limit: MAX_ACT_PAYLOAD_BYTES,
            });
        }
        self.document = Some(document);
    }
}

/// One embedded image written by `cpt read --images`.
#[derive(Debug, Clone, Serialize)]
pub struct WrittenImage {
    pub path: PathBuf,
    pub location: String,
    pub source: String,
    pub format: String,
    pub sha256: String,
    pub bytes: usize,
}

/// Extract a document's embedded raster images into `dir`, with every directory/file
/// write judged and recorded before bytes are written. Package member names are never
/// used as output paths; `cpt-document` supplies generated safe names and bounded bytes.
pub fn write_extracted_images(input: &Path, dir: &Path, cwd: &Path, who: &Who) -> Result<Vec<WrittenImage>, crate::CptError> {
    let tool = "cpt read --images";
    let extracted = cpt_document::extract_images(input)?;
    if extracted.images.is_empty() {
        return Ok(Vec::new());
    }
    let (dir_target, dir_decision) = judge(who.session, Access::Write, dir, cwd)?;
    hook::record(tool, who, Access::Write, &dir_target, &dir_decision, cwd)?;
    if !dir_decision.allowed {
        return Err(crate::CptError::refused(dir_decision.reason));
    }
    if dir_target.path.exists() && !dir_target.path.is_dir() {
        return Err(format!("{} is not a directory", dir_target.path.display()).into());
    }
    if !dir_target.path.exists() {
        std::fs::create_dir_all(&dir_target.path).map_err(|e| format!("{}: {e}", dir_target.path.display()))?;
    }
    if !dir_target.path.is_dir() {
        return Err(format!("{} is not a directory", dir_target.path.display()).into());
    }

    let mut planned = Vec::new();
    for image in &extracted.images {
        let path = dir_target.path.join(&image.suggested_name);
        let (target, decision) = judge(who.session, Access::Write, &path, cwd)?;
        if target.path != path {
            return Err("image output path did not resolve inside the requested directory".into());
        }
        if target.path.exists() {
            return Err(format!("{} already exists; image extraction does not overwrite", path.display()).into());
        }
        if !decision.allowed {
            hook::record(tool, who, Access::Write, &target, &decision, cwd)?;
            return Err(crate::CptError::refused(decision.reason));
        }
        planned.push((image, target, decision));
    }

    let mut written = Vec::new();
    for (image, target, decision) in planned {
        hook::record(tool, who, Access::Write, &target, &decision, cwd)?;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&target.path).map_err(|e| format!("{}: {e}", target.path.display()))?;
        use std::io::Write;
        file.write_all(&image.bytes).map_err(|e| format!("{}: {e}", target.path.display()))?;
        let sha256 = crate::audit::sha256_hex(&image.bytes);
        if let Some(root) = target.location.root() {
            crate::audit::append(
                root,
                &serde_json::json!({ "tool": tool, "access": "write", "event": "document-image", "path": target.path,
                    "compartment": target.location.compartment(), "input": input, "image_location": image.location,
                    "image_source": image.source, "format": image.format, "content_sha256": sha256, "bytes": image.bytes.len(),
                    "run": who.run, "session": who.session }),
            )?;
        }
        written.push(WrittenImage {
            path: target.path,
            location: image.location.clone(),
            source: image.source.clone(),
            format: image.format.clone(),
            sha256,
            bytes: image.bytes.len(),
        });
    }
    Ok(written)
}

/// Read a document straight from a public URL. The connection is a `web` connection:
/// a compartment's session may make it only when its label allows `web`, and the
/// request and what came back are audited before the document is read. The bytes land
/// in cpt's scratch (never the managed tree), are read by cpt's own document engine
/// — never an operator engine, so the fetch cannot become a quiet exfiltration path —
/// and the scratch is removed when the read ends.
pub fn read_url(url: &str, cwd: &Path, who: &Who, env: &Env) -> Result<Acted, crate::CptError> {
    use crate::locate::locate;
    let tool = "cpt read";
    let mut root = None;
    let mut compartment = None;
    if let Ok(at) = locate(cwd, cwd) {
        root = at.location.root().map(Path::to_path_buf);
        compartment = at.location.compartment().cloned();
    }
    if let Some(session) = who.session {
        // A session's fetch is the session compartment's connection: judge it by that
        // compartment's own label wherever the operator happens to run the command.
        let allowed = (|| -> Result<bool, String> {
            let root = root.clone().ok_or("the session is outside every managed tree")?;
            let (_, dir) = crate::run::compartments(&root)?
                .into_iter()
                .find(|(id, _)| id == session)
                .ok_or_else(|| format!("compartment '{session}' has no folder under {}", root.display()))?;
            let text = std::fs::read_to_string(dir.join(crate::label::LABEL_FILE)).map_err(|e| format!("cannot read label: {e}"))?;
            Ok(crate::label::Label::parse(&text)?.allow.iter().any(|n| crate::label::covers(n, "web")))
        })();
        match allowed {
            Ok(true) => {}
            verdict => {
                let reason = match verdict {
                    Ok(false) => {
                        format!("compartment '{session}' does not allow the connection 'web'. Put 'web' in the label's allow, or read a downloaded copy")
                    }
                    Err(e) => format!("the 'web' connection cannot be judged, so the fetch is refused: {e}"),
                    _ => unreachable!(),
                };
                if let Some(root) = &root {
                    let _ = crate::audit::append(
                        root,
                        &serde_json::json!({ "tool": tool, "access": "connect", "connection": "web", "allowed": false,
                            "run": who.run, "session": session, "url": url, "reason": reason }),
                    );
                }
                return Err(crate::CptError::refused(reason));
            }
        }
    }
    if let Some(root) = &root {
        crate::audit::append(
            root,
            &serde_json::json!({ "tool": tool, "access": "connect", "connection": "web", "allowed": true,
                "run": who.run, "session": who.session, "compartment": compartment, "url": url }),
        )?;
    }
    let fetched = crate::webread::fetch(url)?;
    let sha256 = crate::audit::sha256_hex(&fetched.bytes);
    if let Some(root) = &root {
        crate::audit::append(
            root,
            &serde_json::json!({ "tool": tool, "access": "connect", "event": "web-fetched", "connection": "web",
                "run": who.run, "session": who.session, "url": url, "final_url": fetched.final_url, "status": fetched.status,
                "content_type": fetched.content_type, "bytes": fetched.bytes.len(), "content_sha256": sha256,
                "redirects": fetched.redirects.len() }),
        )?;
    }
    read_fetched(url, &fetched, sha256, compartment, env)
}

/// Read already fetched bytes as a document. Split from `read_url` so the network
/// perimeter stays in `webread` while every URL document goes through the same result
/// construction as a local read.
fn read_fetched(
    url: &str,
    fetched: &crate::webread::Fetched,
    sha256: String,
    compartment: Option<crate::CompartmentId>,
    env: &Env,
) -> Result<Acted, crate::CptError> {
    let ext = crate::webread::extension_for(fetched).ok_or_else(|| {
        let media_type = if fetched.content_type.is_empty() { "missing" } else { &fetched.content_type };
        format!(
            "{}: cannot identify document format (Content-Type: {media_type}, {} bytes). \
             Use a direct document link with a supported file extension or the correct Content-Type.",
            fetched.final_url,
            fetched.bytes.len()
        )
    })?;
    let scratch = Scratch(new_scratch(env)?);
    let file = scratch.0.join(format!("url-document.{ext}"));
    std::fs::write(&file, &fetched.bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    let read = cpt_document::read_path(&file).map_err(|e| format!("{}: {e}", fetched.final_url))?;
    let mut document = read.document;
    document.warnings.push(format!("read from {} ({} bytes, sha256 prefix {})", fetched.final_url, fetched.bytes.len(), &sha256[..16]));
    let mut result = Perceived {
        engine: "document".into(),
        builtin: true,
        text: read.markdown,
        document: None,
        payload: None,
        payload_omitted: None,
        out: None,
        extracted_images: Vec::new(),
        tools: Vec::new(),
    };
    result.set_document(document);
    Ok(Acted {
        reference: None,
        estimated_microusd: None,
        verb: Verb::Read,
        strategy: Strategy::First,
        input: PathBuf::from(url),
        compartment,
        derived_from: Origin::default(),
        results: vec![result],
        failed: Vec::new(),
        excluded: Vec::new(),
    })
}

/// Re-read a document with OCR and replace the first result with what OCR found.
/// Every image — a rendered PDF page or an embedded Office image — is one audited
/// run of a local OCR engine (apple-vision or tesseract, never a network service)
/// in the same box a standalone image read would use. Nothing is written outside
/// cpt's scratch folders.
pub fn apply_read_ocr(acted: &mut Acted, input: &Path, who: &Who, env: &Env) -> Result<(), String> {
    cpt_document::check_ocr_input(input)?;
    let registry = Registry::load(env.config_dir, env.state_dir)?;
    let ocr = with_role("ocr");
    let engine = ocr.iter().find(|e| usable(e, Some(&registry)).is_ok()).cloned().ok_or_else(|| {
        let why: Vec<String> = ocr.iter().map(|e| format!("{}: {}", e.name, usable(e, Some(&registry)).err().unwrap_or_default())).collect();
        format!("--ocr needs a local OCR engine; none is available ({})", why.join("; "))
    })?;
    let root = crate::locate::find_root(input);
    let executables = command_executables(&engine, &registry)?;
    let input_owned = input.to_path_buf();
    let mut callback = |image: &cpt_document::OcrImage| -> Result<Option<String>, String> {
        let scratch = Scratch(new_scratch(env)?);
        let format: String = image.format.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
        let format = if format.is_empty() { "png".to_string() } else { format };
        let file = scratch.0.join(format!("image.{format}"));
        std::fs::write(&file, &image.bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(root) = &root {
            crate::audit::append(
                root,
                &serde_json::json!({ "tool": "cpt read --ocr", "access": "engine", "event": "document-ocr",
                    "engine": engine.name, "builtin": true, "run": who.run, "path": input_owned,
                    "image_location": image.location, "image_source": image.source,
                    "image_sha256": crate::audit::sha256_hex(&image.bytes), "box": "native", "network": engine.network, "hosts": engine.hosts }),
            )?;
        }
        let output = run_engine(&engine, &file, None, env, &registry, root.as_deref(), &executables)?;
        let text = output.text.trim().to_string();
        Ok((!text.is_empty()).then_some(text))
    };
    let read = cpt_document::read_path_with_options(input, Some(&mut callback))?;
    if let Some(first) = acted.results.first_mut() {
        first.text = read.markdown;
        first.set_document(read.document);
    }
    Ok(())
}

/// Where helper scripts and temporary files go.
pub struct Env<'a> {
    pub config_dir: Option<&'a Path>,
    pub state_dir: &'a Path,
}

/// Check, log, choose an engine, and run it. `out` is required for verbs that write.
pub fn perceive(verb: Verb, input: &Path, out: Option<&Path>, cwd: &Path, who: &Who, env: &Env) -> Result<Perceived, String> {
    let mut a = act(verb, input, out, cwd, who, env, &Pick::default())?;
    Ok(a.results.remove(0))
}

/// One action (read, listen, speak, image, video, music) with the engines `pick` says:
/// the input's read is checked and logged once; each file written is checked, tagged
/// and logged before any engine runs; each engine is recorded before it runs.
pub fn act(verb: Verb, input: &Path, out: Option<&Path>, cwd: &Path, who: &Who, env: &Env, pick: &Pick) -> Result<Acted, crate::CptError> {
    act_with(verb, input, out, cwd, who, env, ActPolicy { pick, local_only: false, generation: Default::default() })
}

/// A read restricted to built-in engines and the caller's managed tree.
pub fn read_local(input: &Path, cwd: &Path, who: &Who, env: &Env, pick: &Pick) -> Result<Acted, crate::CptError> {
    act_with(Verb::Read, input, None, cwd, who, env, ActPolicy { pick, local_only: true, generation: Default::default() })
}

/// Extract text into a new work artifact, preserving source custody in the CPT audit.
pub fn read_local_into(input: &Path, output: &Path, cwd: &Path, who: &Who, env: &Env, pick: &Pick, by: &str) -> Result<serde_json::Value, crate::CptError> {
    use crate::locate::{locate, Location};
    use serde_json::json;
    use std::path::Component;

    if !crate::platform::supports_work_file_publish() {
        return Err("creating a new extraction artifact is unavailable on this platform".into());
    }
    if pick.strategy == Strategy::All {
        return Err("artifact extraction needs a single selected result".into());
    }
    let Location::Compartment { label, label_dir, root } = locate(cwd, cwd)?.location else {
        return Err("artifact extraction requires a compartment".into());
    };
    let nominal = cwd.join(output);
    let check_target = || -> Result<PathBuf, crate::CptError> {
        let (target, decision) = judge(who.session, Access::Write, output, cwd)?;
        let work = label_dir.join(crate::life::WORK);
        if nominal.components().any(|part| part == Component::ParentDir)
            || target.path != nominal
            || target.location.root() != Some(root.as_path())
            || target.location.compartment() != Some(&label.compartment)
            || !target.path.starts_with(&work)
            || target.path == work
            || target.path.symlink_metadata().is_ok()
            || !target.path.parent().is_some_and(Path::is_dir)
        {
            return Err("choose a new file under the compartment's work/ directory".into());
        }
        if !decision.allowed {
            return Err(crate::CptError::refused(decision.reason));
        }
        Ok(target.path)
    };
    let target = check_target()?;
    let read = read_local(input, cwd, who, env, pick)?;
    let result = read.results.first().ok_or("extraction produced no result")?;
    let bytes = result.text.as_bytes();
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("extracted artifact exceeds 16 MiB".into());
    }
    if check_target()? != target {
        return Err("artifact destination changed during extraction".into());
    }
    let hash = crate::audit::sha256_hex(bytes);
    crate::audit::append(
        &root,
        &json!({
            "tool": "cpt read --into", "access": "write", "allowed": true, "event": "document-extraction",
            "path": target, "compartment": label.compartment, "content_sha256": hash,
            "derived_from": read.derived_from, "input": read.input, "engine": result.engine, "by": by,
        }),
    )?;
    crate::platform::publish_new_work_file(&root, &target, bytes).map_err(|err| err.to_string())?;
    Ok(json!({
        "artifact": { "path": target, "sha256": hash, "bytes": bytes.len(), "compartment": label.compartment },
        "source": { "path": read.input, "compartment": read.compartment, "derived_from": read.derived_from },
        "engine": result.engine, "lines": result.text.lines().count(), "words": result.text.split_whitespace().count(),
    }))
}

/// Apply generation-specific options without changing ordinary perception requests.
#[allow(clippy::too_many_arguments)]
pub fn generate(
    verb: Verb,
    input: &Path,
    out: Option<&Path>,
    cwd: &Path,
    who: &Who,
    env: &Env,
    pick: &Pick,
    generation: GenerationOptions,
) -> Result<Acted, crate::CptError> {
    if !verb.generates() {
        return Err("expected a generation verb".into());
    }
    if generation.action != crate::generation_jobs::Action::Wait && (verb != Verb::Video || pick.strategy != Strategy::First || pick.engines.len() != 1) {
        return Err("submit, poll and resume require video with one explicit --engine and first strategy".into());
    }
    if generation.source_video.is_some() && (verb != Verb::Video || generation.reference.is_some()) {
        return Err("source-video needs video and cannot be combined with a reference image".into());
    }
    if generation.reference.is_some() && verb == Verb::Music {
        return Err("reference requires image or video".into());
    }
    act_with(verb, input, out, cwd, who, env, ActPolicy { pick, local_only: false, generation })
}

struct ActPolicy<'a> {
    generation: GenerationOptions,
    pick: &'a Pick,
    local_only: bool,
}

fn act_with(verb: Verb, input: &Path, out: Option<&Path>, cwd: &Path, who: &Who, env: &Env, policy: ActPolicy<'_>) -> Result<Acted, crate::CptError> {
    let ActPolicy { pick, local_only, generation } = policy;
    let tool = format!("cpt {}", verb.name());
    let (target, d) = judge(who.session, Access::Read, input, cwd)?;
    if local_only {
        use crate::locate::{locate, Location};
        let Location::Compartment { label, root, .. } = locate(cwd, cwd)?.location else {
            return Err("local document reading requires a compartment".into());
        };
        if who.session != Some(&label.compartment) || !crate::expiry::open_now(&root, &label)? || target.location.root() != Some(root.as_path()) {
            return Err("local document reading requires an active scope in the same managed tree".into());
        }
    }
    hook::record(&tool, who, Access::Read, &target, &d, cwd)?;
    if !d.allowed {
        return Err(crate::CptError::refused(d.reason));
    }
    // cpt's MCP server runs outside the agent's sandbox: for a session it reads only what the
    // managed trees hold (whose rules are above), never other places on the machine (other
    // compartments' agent memory, credentials).
    if who.session.is_some() && matches!(target.location, crate::locate::Location::Unmanaged) {
        let d = crate::access::Decision::deny(format!(
            "{} is outside the managed tree; a compartment's session perceives only files in the tree (put a copy in your work/ folder)",
            target.path.display()
        ));
        hook::record(&tool, who, Access::Read, &target, &d, cwd)?;
        return Err(crate::CptError::refused(d.reason));
    }
    if target.path.file_name().and_then(|n| n.to_str()) == Some(LABEL_FILE) || !target.path.is_file() {
        return Err(format!("{} is not a file to {tool}", target.path.display()).into());
    }
    let mut derived_from = d.origin;
    if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
        derived_from.insert(Source { agreement, owner: owner.clone() });
    }
    let mut inputs = vec![target];
    if let Some(path) = generation.reference.as_ref().or(generation.source_video.as_ref()) {
        let (image, mut decision) = judge(who.session, Access::Read, path, cwd)?;
        if decision.allowed
            && (image.location.root() != inputs[0].location.root()
                || (who.session.is_some() && image.location.root().is_none())
                || image.path.file_name().is_some_and(|n| n == LABEL_FILE)
                || !image.path.is_file())
        {
            decision = crate::access::Decision::deny("reference must be a file in the prompt's tree");
        }
        hook::record(&tool, who, Access::Read, &image, &decision, cwd)?;
        if !decision.allowed {
            return Err(crate::CptError::refused(decision.reason));
        }
        derived_from.extend(decision.origin);
        if let (Some(agreement), Some(owner)) = (decision.agreement, image.location.compartment()) {
            derived_from.insert(Source { agreement, owner: owner.clone() });
        }
        inputs.push(image);
    }
    let merged = merge_traced(&inputs)?;
    let target = &inputs[0];
    let ext = target.path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    let all = if local_only { builtin() } else { engines(env.config_dir)? };
    let registry = Registry::load(env.config_dir, env.state_dir)?;
    let mut c = candidates_admitted(&all, verb, &ext, &merged, Some(&registry), &pick.engines, |engine| {
        generation.admit(engine)?;
        check_media_sign_in(engine, env.state_dir, who.session.or(target.location.compartment()))?;
        if let Some(registration) = &engine.generation_registration {
            crate::ext::require_accepted_file(
                env.state_dir,
                &format!("{}/{}.json", crate::generation_registry::DIR, engine.name),
                &registration.manifest_sha256,
            )?;
        }
        Ok(())
    })?;
    generation.order(&mut c.usable);
    let chosen: Vec<&Engine> = match pick.strategy {
        Strategy::First => vec![c.usable[0]],
        Strategy::Chain | Strategy::All => c.usable.clone(),
    };

    generation.check_total(&chosen)?;
    let mut deferred_write = None;
    let mut destinations = std::collections::BTreeMap::new();
    let reference = inputs.get(1).map(|r| generation::Reference::read(&r.path, generation.source_video.is_some())).transpose()?;
    // What it writes is a write by this session, tagged like any other: every file is
    // checked before an engine runs (nothing is spent on a file that may not be written).
    let outs: Vec<Option<PathBuf>> = match (verb.writes(), out) {
        (true, None) => return Err(format!("{} needs an output file (-o)", verb.name()).into()),
        (false, _) => vec![None; chosen.len()],
        (true, Some(o)) => {
            let paths: Vec<PathBuf> = match pick.strategy {
                Strategy::All if chosen.len() > 1 => chosen.iter().map(|e| beside(o, &e.name)).collect(),
                _ => vec![o.to_path_buf()],
            };
            let mut ok = Vec::new();
            for p in &paths {
                let (ot, mut od) = judge(who.session, Access::Write, p, cwd)?;
                if od.allowed {
                    if verb.generates() && (target.path == ot.path || reference.as_ref().is_some_and(|r| r.path == ot.path)) {
                        return Err("choose an output distinct from the generation inputs".into());
                    }
                    let mut tags = derived_from.clone();
                    if let (Some(key), Some(root)) = (who.run.or(who.claude_session), ot.location.root()) {
                        tags.extend(origin::of_session(root, key)?);
                    }
                    od.origin = tags;
                }
                if !od.allowed || generation.action == crate::generation_jobs::Action::Wait {
                    hook::record(&tool, who, Access::Write, &ot, &od, cwd)?;
                } else if generation.action.writes() {
                    deferred_write = Some((ot.clone(), od.clone()));
                }
                if !od.allowed {
                    return Err(crate::CptError::refused(od.reason));
                }
                if verb.generates() {
                    destinations.insert(ot.path.clone(), ot.location);
                }
                ok.push(Some(ot.path));
            }
            if ok.len() == 1 {
                vec![ok[0].clone(); chosen.len()]
            } else {
                ok
            }
        }
    };

    let (mut results, mut failed) = (Vec::new(), Vec::new());
    let mut estimated_microusd = Some(0u64);
    for (engine, o) in chosen.iter().zip(&outs) {
        if generation.action.new_request() {
            estimated_microusd = estimated_microusd.and_then(|total| total.checked_add(engine.estimate_microusd?));
        }
        let record_write = || -> Result<(), String> {
            if let Some(path) = o {
                let (current, decision) = judge(who.session, Access::Write, path, cwd)?;
                if !decision.allowed || current.path != *path || destinations.get(path) != Some(&current.location) {
                    return Err("generation output location or permission changed before delivery".into());
                }
            }
            if let Some((ot, od)) = &deferred_write {
                hook::record(&tool, who, Access::Write, ot, od, cwd)?;
            }
            Ok(())
        };
        match run_one(engine, &tool, target, o.as_deref(), who, env, &registry, reference.as_ref(), &generation.action, &derived_from, record_write) {
            Ok(p) => {
                results.push(p);
                if pick.strategy != Strategy::All {
                    break;
                }
            }
            Err(e) if pick.strategy == Strategy::First => return Err(e.into()),
            Err(e) => failed.push(Failed { engine: engine.name.clone(), why: e }),
        }
    }
    if results.is_empty() {
        let names: Vec<String> = failed.iter().map(|f| format!("{}: {}", f.engine, f.why)).collect();
        return Err(format!("every engine failed: {}", names.join("; ")).into());
    }
    let compartment = target.location.compartment().cloned();
    Ok(Acted {
        reference: reference.map(|r| r.path),
        estimated_microusd,
        verb,
        strategy: pick.strategy,
        input: target.path.clone(),
        compartment,
        derived_from,
        results,
        failed,
        excluded: c.excluded,
    })
}

/// Run one engine on the input, recorded before it runs.
#[allow(clippy::too_many_arguments)]
fn run_one(
    engine: &Engine,
    tool: &str,
    target: &crate::locate::Resolved,
    out: Option<&Path>,
    who: &Who,
    env: &Env,
    registry: &Registry,
    reference: Option<&generation::Reference>,
    action: &crate::generation_jobs::Action,
    origin: &Origin,
    record_write: impl FnOnce() -> Result<(), String>,
) -> Result<Perceived, String> {
    let prepared = match &engine.driver {
        Some(_) => Some(prepare(engine, &target.path, out, env, registry)?),
        None => None,
    };
    let mut used = match &prepared {
        Some(p) => {
            let first_round: std::collections::BTreeSet<&str> = p.ran.iter().filter_map(|step| step["tool"].as_str()).collect();
            p.used_tools.iter().filter(|tool| first_round.contains(tool.tool_id.as_str())).cloned().collect()
        }
        None => registry.ready(&engine.tools)?,
    };
    let root = target.location.root().map(Path::to_path_buf);
    let executables = if prepared.is_some() { Vec::new() } else { command_executables(engine, registry)? };
    let program = executables.first().and_then(Clone::clone).or_else(|| if prepared.is_some() { None } else { program_of(engine, registry) });
    // Which programs saw the data: recorded before they run. An engine of the operator's
    // (it may send the data elsewhere) always is.
    if let Some(root) = target.location.root() {
        if !used.is_empty() || prepared.is_some() || !engine.builtin {
            crate::audit::append(
                root,
                &serde_json::json!({ "tool": tool, "access": "engine", "event": "engine", "engine": engine.name, "builtin": engine.builtin,
                    "run": who.run, "path": target.path, "out": out, "compartment": target.location.compartment(), "tools": used,
                    "program": program, "program_sha256": program.as_deref().and_then(|p| crate::runtime::sha256_file(p).ok()),
                    "managed_executables": executables.iter().flatten().map(|p| serde_json::json!({
                        "path": p, "sha256": crate::runtime::sha256_file(p).ok()
                    })).collect::<Vec<_>>(),
                    "driver": prepared.as_ref().map(|p| &p.driver_id), "steps": prepared.as_ref().map(|p| &p.ran),
                    "reference":reference.map(|r|&r.path), "estimate_microusd":if action.new_request() { engine.estimate_microusd } else { Some(0) },
                    "model_ref": engine.model_ref, "model": engine.generation_model.as_ref().map(|m| &m.model),
                    "box": if engine.generation_model.is_some() || engine.command.first().and_then(|c| cpt_perception::internal_entry(c)).is_some() { "in cpt" } else { "native" },
                    "network": engine.network, "hosts": engine.hosts }),
            )?;
        }
    }
    let output = match prepared {
        Some(p) => {
            let driver_id = p.driver_id.clone();
            let audit_round = |round: usize, steps: &[serde_json::Value]| {
                let Some(root) = target.location.root() else { return Ok(()) };
                crate::audit::append(
                    root,
                    &serde_json::json!({ "tool": tool, "access": "engine", "event": "engine-round", "engine": engine.name, "builtin": engine.builtin,
                        "run": who.run, "path": target.path, "out": out, "compartment": target.location.compartment(), "driver": &driver_id,
                        "round": round, "steps": steps, "box": "native", "network": engine.network, "hosts": engine.hosts }),
                )
                .map(|_| ())
            };
            let (output, driver_tools) = execute(p, registry, engine, root.as_deref(), env, audit_round)?;
            used = driver_tools;
            EngineOutput { text: output.text, document: None, payload: output.payload }
        }
        None if generation_cli::adapter(engine).is_some() => generation_cli::run(
            engine,
            &target.path,
            out.ok_or("generation needs an output")?,
            env,
            registry,
            root.as_deref(),
            who.session.or(target.location.compartment()).ok_or("CLI generation requires a compartment")?,
            program.as_deref().ok_or("missing CLI executable")?,
            reference.map(|r| r.bytes.as_slice()),
            record_write,
        )?,
        None if engine.model_ref.is_some() => {
            let model = engine.generation_model.as_ref().ok_or("unresolved generation model")?;
            let out = out.ok_or("generation requires an output file")?;
            let payload = crate::generation_api::generate(
                model,
                &target.path,
                out,
                |bytes| {
                    record_write()?;
                    cpt_client::files::replace_private(out, bytes).map_err(|e| format!("{}: {e}", out.display()))
                },
                env,
                who.session.or(target.location.compartment()),
                crate::generation_api::Request {
                    action,
                    edit: reference.is_some_and(|r| r.video),
                    root: root.as_deref(),
                    engine,
                    reference: reference.map(|r| (r.path.as_path(), r.bytes.as_slice())),
                    origin,
                },
            )?;
            let text = if action.writes() { String::new() } else { payload.to_string() };
            EngineOutput { text, document: None, payload: Some(payload) }
        }
        None => run_engine(engine, &target.path, out, env, registry, root.as_deref(), &executables)?,
    };
    let out = out.filter(|_| action.writes());
    if let Some(root) = root.as_deref().filter(|_| engine.verb.generates()) {
        let payload = output.payload.as_ref().filter(|_| engine.model_ref.is_some());
        crate::audit::append(
            root,
            &serde_json::json!({
                "event":if out.is_some(){"generation-usage"}else{"generation-job"},
                "engine":engine.name,"kind":engine.verb.name(),"run":who.run,
                "compartment":who.session.or(target.location.compartment()),
                "llm":engine.model_ref,"model":engine.generation_model.as_ref().map(|m|&m.model),
                "job":payload.and_then(|v|v.get("job_id").or_else(||v.get("id"))),
                "status":payload.and_then(|v|v.get("status")),
                "usage":payload.and_then(|v|v.get("usage")),
            }),
        )?;
    }
    let text = match out {
        Some(o) => format!("wrote {}", o.display()),
        None => output.text,
    };
    let mut perceived = Perceived {
        engine: engine.name.clone(),
        builtin: engine.builtin,
        text,
        document: None,
        payload: None,
        payload_omitted: None,
        out: out.map(Path::to_path_buf),
        extracted_images: Vec::new(),
        tools: used,
    };
    if let Some(document) = output.document {
        perceived.set_document(document);
    }
    if let Some(payload) = output.payload {
        perceived.payload = Some(payload);
    }
    Ok(perceived)
}

/// A driver, built in or a module of the operator's.
fn load_driver(engine: &Engine, config_dir: Option<&Path>) -> Result<(Box<dyn Driver>, String), String> {
    let d = engine.driver.as_deref().ok_or("no driver")?;
    if let Some(name) = d.strip_prefix("builtin:") {
        let drv = cpt_perception::builtin_driver::by_name(name).ok_or_else(|| format!("no built-in driver {d:?}"))?;
        return Ok((drv, d.to_owned()));
    }
    check_engine(engine)?;
    let dir = config_dir.ok_or("a driver module is read from cpt's config folder, which is not set")?;
    let sha = engine.driver_sha256.as_deref().unwrap_or_default();
    let m = crate::adapter::wasm::WasmDriver::load(&dir.join(d), sha)?;
    let id = format!("{d} sha256:{}", m.sha256());
    Ok((Box::new(m), id))
}

/// The tools a driver may see: every required tool (or preparation fails) and every
/// declared optional tool the host has ready. Missing optional tools are not presented;
/// a step naming one is a plan error, never something cpt runs.
struct PresentedTools {
    ids: Vec<String>,
    used: Vec<Used>,
    views: BTreeMap<String, ToolView>,
}

fn presented_tools(engine: &Engine, reg: &Registry) -> Result<PresentedTools, String> {
    let mut out = PresentedTools { ids: Vec::new(), used: Vec::new(), views: BTreeMap::new() };
    for (id, required) in engine.tools.iter().map(|id| (id, true)).chain(engine.optional_tools.iter().map(|id| (id, false))) {
        let readiness = reg.ready(std::slice::from_ref(id));
        if !required && readiness.is_err() {
            continue;
        }
        let mut used = readiness?;
        let r = reg.get(id)?;
        let status = reg.status(r);
        out.views.insert(
            id.to_owned(),
            ToolView {
                stage: status.stage,
                env: reg.env_dir(r).to_string_lossy().into_owned(),
                python: reg.python(r).map(|p| p.to_string_lossy().into_owned()),
            },
        );
        out.ids.push(id.to_owned());
        out.used.append(&mut used);
    }
    Ok(out)
}

/// One round's plan after cpt's checks, with the programs it will run.
struct PlannedRound {
    plan: Plan,
    programs: Vec<PathBuf>,
    ran: Vec<serde_json::Value>,
}

/// A driver's first round, checked, with what it needs to ask for and run later rounds.
pub struct Prepared {
    driver: Box<dyn Driver>,
    pub driver_id: String,
    job: Job,
    next: Option<PlannedRound>,
    presented_tools: Vec<String>,
    used_tools: Vec<Used>,
    /// The first round's programs, for the engine audit row made before anything runs.
    pub ran: Vec<serde_json::Value>,
    scratch: PathBuf,
    /// The file the programs write in the scratch folder, and where it goes afterwards.
    deliver: Option<(PathBuf, PathBuf)>,
    steps_planned: usize,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

/// Ask the engine's driver for its first round, and check it: each step runs a program
/// of a tool the engine declares and the host presented, found as cpt finds that tool;
/// every path it names is the input, its scratch folder, a tool's managed folder or one
/// of the engine's absolute-path options. The scratch folder is owned from the moment it
/// exists, so a declaration error cannot leave it behind.
pub fn prepare(engine: &Engine, input: &Path, out: Option<&Path>, env: &Env, reg: &Registry) -> Result<Prepared, crate::CptError> {
    let (driver, driver_id) = load_driver(engine, env.config_dir)?;
    prepare_with(driver, driver_id, engine, input, out, env, reg)
}

fn duplicates(ids: &[String]) -> bool {
    ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
}

pub(crate) fn check_driver_tools(engine: &Engine, described: &cpt_adapter::driver::DriverDescribe) -> Result<(), crate::CptError> {
    if duplicates(&described.tools) || duplicates(&described.optional_tools) || described.tools.iter().any(|tool| described.optional_tools.contains(tool)) {
        return Err(format!("engine '{}': its driver names a tool twice or as both required and optional", engine.name).into());
    }
    if let Some(t) = described.tools.iter().find(|t| engine.optional_tools.contains(*t)) {
        return Err(format!("engine '{}': its driver requires tool '{t}', which the engine declares only in optional_tools", engine.name).into());
    }
    if let Some(t) = described.tools.iter().find(|t| !engine.tools.contains(t)) {
        return Err(format!("engine '{}': its driver calls tool '{t}', which the engine does not declare in tools", engine.name).into());
    }
    if let Some(t) = described.optional_tools.iter().find(|t| !engine.tools.contains(t) && !engine.optional_tools.contains(t)) {
        return Err(format!("engine '{}': its driver may call tool '{t}', which the engine declares neither in tools nor optional_tools", engine.name).into());
    }
    if let Some(t) = engine.tools.iter().chain(&engine.optional_tools).find(|t| !described.tools.contains(*t) && !described.optional_tools.contains(*t)) {
        return Err(format!("engine '{}': it declares tool '{t}', which its driver does not use", engine.name).into());
    }
    Ok(())
}

/// [`prepare`] with a driver already in hand.
pub fn prepare_with(
    driver: Box<dyn Driver>,
    driver_id: String,
    engine: &Engine,
    input: &Path,
    out: Option<&Path>,
    env: &Env,
    reg: &Registry,
) -> Result<Prepared, crate::CptError> {
    let described = driver.describe();
    let verb = format!("{:?}", engine.verb).to_lowercase();
    if !described.verbs.contains(&verb) {
        return Err(format!("engine '{}': its driver does not {verb}", engine.name).into());
    }
    check_driver_tools(engine, &described)?;
    let scratch = Scratch(new_scratch(env)?);
    // The programs write only in the scratch folder: the output is moved out afterwards.
    let deliver = out.map(|o| (scratch.0.join(format!("out.{}", o.extension().and_then(|x| x.to_str()).unwrap_or("out"))), o.to_path_buf()));
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let presented = presented_tools(engine, reg)?;
    let job = Job {
        verb,
        input: s(input),
        out: deliver.as_ref().map(|(o, _)| s(o)),
        scratch: s(&scratch.0),
        host: Host {
            os: reg.facts.os.name().into(),
            arch: reg.arch.clone(),
            sep: std::path::MAIN_SEPARATOR.to_string(),
            lossless_audio: reg.facts.lossless_audio.into(),
        },
        tools: presented.views.clone(),
        options: engine.options.clone(),
    };
    let scratch = scratch.into_path();
    let mut p = Prepared {
        driver,
        driver_id,
        job,
        next: None,
        presented_tools: presented.ids,
        used_tools: presented.used,
        ran: Vec::new(),
        scratch,
        deliver,
        steps_planned: 0,
    };
    p.next = plan_round(&*p.driver, &p.job, &[], engine, reg, &p.scratch, 0)?;
    let Some(first) = &p.next else {
        return Err(format!("engine '{}': its driver planned nothing", engine.name).into());
    };
    p.ran = first.ran.clone();
    p.steps_planned = first.plan.steps.len();
    Ok(p)
}

/// Ask what the next round is and check it against the same contract, whether it is the
/// first round during preparation or a later one chosen after seeing earlier results.
fn plan_round(
    driver: &dyn Driver,
    job: &Job,
    rounds: &[RoundResult],
    engine: &Engine,
    reg: &Registry,
    scratch: &Path,
    steps_so_far: usize,
) -> Result<Option<PlannedRound>, crate::CptError> {
    let Some(plan) = driver.next(job, rounds).map_err(|e| format!("engine '{}': {e}", engine.name))? else {
        return Ok(None);
    };
    if plan.steps.is_empty() {
        return Err(format!("engine '{}': its driver planned an empty round", engine.name).into());
    }
    if plan.steps.len() > cpt_adapter::driver::STEPS_PER_ROUND_MAX {
        return Err(format!("engine '{}': a round has at most {} steps", engine.name, cpt_adapter::driver::STEPS_PER_ROUND_MAX).into());
    }
    if steps_so_far + plan.steps.len() > cpt_adapter::driver::STEPS_PER_JOB_MAX {
        return Err(format!("engine '{}': a driver job has at most {} steps in all rounds", engine.name, cpt_adapter::driver::STEPS_PER_JOB_MAX).into());
    }

    // Read and write permission are deliberately separate roots. A program may read the
    // input, prior or current scratch files, tool installations and operator-named absolute
    // option files; it may write only inside the job scratch folder. Since a relative path
    // is interpreted with the scratch folder as the process working directory, rejecting
    // `..` keeps relative paths inside that writable root.
    let mut read_roots: Vec<PathBuf> = vec![PathBuf::from(&job.input), scratch.to_path_buf()];
    read_roots.extend(job.tools.values().map(|t| PathBuf::from(&t.env)));
    read_roots.extend(engine.options.values().map(PathBuf::from).filter(|p| p.is_absolute()));
    let write_roots = [scratch.to_path_buf()];
    let check_text = |what: &str, text: &str| -> Result<(), crate::CptError> {
        for piece in text.split(['=', ',']) {
            let path = Path::new(piece);
            if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                return Err(format!("engine '{}': {what} {text:?} climbs out with '..'", engine.name).into());
            }
            if path.is_absolute() && !read_roots.iter().any(|r| path.starts_with(r)) && !write_roots.iter().any(|r| path.starts_with(r)) {
                return Err(format!(
                    "engine '{}': {what} {text:?} names a place outside the input, the scratch folder, the tools' folders and the operator's absolute-path options",
                    engine.name
                )
                .into());
            }
        }
        Ok(())
    };

    let mut programs = Vec::new();
    let mut ran = Vec::new();
    for step in &plan.steps {
        if !job.tools.contains_key(&step.tool) {
            return Err(format!(
                "engine '{}': a step runs tool '{}', which the host did not present (undeclared, or an optional tool that is not ready)",
                engine.name, step.tool
            )
            .into());
        }
        if step.program.is_empty() || step.program.contains(['/', '\\']) || step.program.starts_with('.') {
            return Err(format!("engine '{}': a step names program {:?}; a driver names a program, cpt finds it", engine.name, step.program).into());
        }
        let program = reg.tool_program(reg.get(&step.tool)?, &step.program).ok_or_else(|| {
            format!("engine '{}': '{}' is no program of tool '{}' (not in its managed folder, nor its own program)", engine.name, step.program, step.tool)
        })?;
        for a in &step.args {
            check_text("an argument", a)?;
        }
        for (k, v) in &step.env {
            let up = k.to_ascii_uppercase();
            let moved = crate::platform::job_env_moved(reg.facts.os).iter().any(|(m, _)| m.eq_ignore_ascii_case(&up));
            if moved
                || up == "PATH"
                || up.starts_with("LD_")
                || up.starts_with("DYLD_")
                || up.starts_with("CPT_")
                || up == "PYTHONPATH"
                || up.starts_with("XDG_")
            {
                return Err(crate::CptError::refused(format!("engine '{}': a step may not set {k}", engine.name)));
            }
            check_text("an environment value", v)?;
        }
        ran.push(serde_json::json!({ "tool": step.tool, "program": program, "sha256": crate::runtime::sha256_file(&program).ok(), "optional": step.optional }));
        programs.push(program);
    }
    let result_path = Path::new(&plan.result);
    if plan.result != cpt_adapter::driver::STDOUT
        && (!result_path.starts_with(scratch) || result_path.components().any(|part| matches!(part, std::path::Component::ParentDir)))
    {
        return Err(format!("engine '{}': the result must be stdout or a file in the scratch folder", engine.name).into());
    }
    Ok(Some(PlannedRound { plan, programs, ran }))
}

fn remaining(deadline: std::time::Instant, what: &str) -> Result<std::time::Duration, String> {
    deadline
        .checked_duration_since(std::time::Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| format!("the driver job exceeded its {what} time limit"))
}

fn step_failure(step: &cpt_adapter::driver::Step, why: &str) -> String {
    format!("{} ({}) failed: {}", step.program, step.tool, why)
}

#[cfg(unix)]
fn multiply_linked(meta: &std::fs::Metadata, _real: &Path) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    Ok(meta.nlink() > 1)
}

#[cfg(windows)]
fn multiply_linked(_meta: &std::fs::Metadata, real: &Path) -> Result<bool, String> {
    let file = std::fs::File::open(real).map_err(|e| format!("{}: {e}", real.display()))?;
    let info = winapi_util::file::information(&file).map_err(|e| format!("{}: {e}", real.display()))?;
    Ok(info.number_of_links() > 1)
}

#[cfg(not(any(unix, windows)))]
fn multiply_linked(_meta: &std::fs::Metadata, _real: &Path) -> Result<bool, String> {
    Ok(false)
}

fn checked_result_removal_path(result: &Path, scratch: &Path) -> Result<Option<PathBuf>, String> {
    let parent = result.parent().ok_or_else(|| format!("{} has no parent", result.display()))?;
    let name = result.file_name().ok_or_else(|| format!("{} is not a result file inside the scratch folder", result.display()))?;
    match parent.canonicalize() {
        Ok(real) if real.starts_with(scratch) => Ok(Some(real.join(name))),
        Ok(_) => Err(format!("{} leaves the scratch folder through a link", result.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", parent.display())),
    }
}

/// Run one round's programs. Optional process failures are warnings the driver can use;
/// everything outside the checked plan still fails the job.
fn execute_round(
    p: &Prepared,
    planned: &PlannedRound,
    reg: &Registry,
    engine: &Engine,
    root: Option<&Path>,
    env: &Env,
    job_end: std::time::Instant,
) -> Result<RoundResult, String> {
    let path = reg.path_for(&p.presented_tools, std::env::var_os("PATH").as_deref());
    let mut c = job_box(engine, &p.job.input, &p.scratch, &planned.programs, JobBoxCtx { root, env, reg, tool_ids: &p.presented_tools });
    let mut vars = crate::platform::job_env(reg.facts.os, &p.scratch, path.as_deref()).map_err(|e| e.to_string())?;
    let _door = door(engine, root, &mut c, &mut vars)?;
    // A round's result is evidence of that round, not a stale file left by an earlier one.
    if planned.plan.result != cpt_adapter::driver::STDOUT {
        let result = Path::new(&planned.plan.result);
        if let Some(removal) = checked_result_removal_path(result, &p.scratch)? {
            match std::fs::remove_file(&removal) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", removal.display())),
            }
        }
    }
    let round_end = std::time::Instant::now() + std::time::Duration::from_secs(cpt_adapter::driver::ROUND_SECONDS_MAX);
    let mut warnings = Vec::new();
    let mut final_stdout = Vec::new();
    let last = planned.plan.steps.len().saturating_sub(1);
    for (index, (step, program)) in planned.plan.steps.iter().zip(&planned.programs).enumerate() {
        let mut inner = vec![program.to_string_lossy().into_owned()];
        inner.extend(step.args.iter().cloned());
        let mut c = crate::platform::confine_native(&c, &inner, net_client().as_deref())?;
        c.env_clear().envs(vars.iter().map(|(k, v)| (k, v))).envs(&step.env).current_dir(&p.scratch);
        let left = remaining(round_end, "round")?.min(remaining(job_end, "job")?).min(std::time::Duration::from_secs(cpt_adapter::driver::STEP_SECONDS_MAX));
        let result = crate::runtime::output_within(c, left);
        let failed = match result {
            Ok(o) if o.status.success() => {
                if index == last {
                    final_stdout = o.stdout;
                }
                None
            }
            Ok(o) => Some(format!("{} ({}) failed ({}): {}", step.program, step.tool, o.status, stderr_tail(&o.stderr))),
            Err(e) => Some(step_failure(step, &e)),
        };
        if let Some(why) = failed {
            if step.optional {
                warnings.push(why);
            } else {
                return Err(why);
            }
        }
    }
    let raw = if planned.plan.result == cpt_adapter::driver::STDOUT {
        String::from_utf8_lossy(&final_stdout).into_owned()
    } else {
        let f = Path::new(&planned.plan.result);
        match f.symlink_metadata() {
            Ok(meta) => {
                use std::io::Read;
                if !meta.file_type().is_file() {
                    return Err(format!("{} is not a regular result file", f.display()));
                }
                let real = f.canonicalize().map_err(|e| format!("{}: {e}", f.display()))?;
                if !real.starts_with(&p.scratch) {
                    return Err(format!("{} leaves the scratch folder through a link", f.display()));
                }
                if multiply_linked(&meta, &real)? {
                    return Err(format!("{} is a hard-linked result file", f.display()));
                }
                let mut bytes = Vec::new();
                std::fs::File::open(&real)
                    .map_err(|e| format!("{}: {e}", f.display()))?
                    .take(cpt_adapter::driver::ROUND_RESULT_BYTES_MAX as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("{}: {e}", f.display()))?;
                if bytes.len() > cpt_adapter::driver::ROUND_RESULT_BYTES_MAX {
                    return Err(format!("{} is larger than {} bytes", f.display(), cpt_adapter::driver::ROUND_RESULT_BYTES_MAX));
                }
                String::from_utf8(bytes).map_err(|e| format!("{}: {e}", f.display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !warnings.is_empty() => {
                warnings.push(format!("{} was not written after an optional step failed", f.display()));
                String::new()
            }
            Err(e) => return Err(format!("{}: {e}", f.display())),
        }
    };
    if raw.len() > cpt_adapter::driver::ROUND_RESULT_BYTES_MAX {
        return Err(format!("a round result is larger than {} bytes", cpt_adapter::driver::ROUND_RESULT_BYTES_MAX));
    }
    Ok(RoundResult { raw, warnings })
}

/// Run a prepared driver job round by round, each program in a box, and read all rounds
/// through the driver. `audit_round` runs before any round after the first: the first
/// round is already part of the engine row made before execution.
fn execute(
    mut p: Prepared,
    reg: &Registry,
    engine: &Engine,
    root: Option<&Path>,
    env: &Env,
    audit_round: impl Fn(usize, &[serde_json::Value]) -> Result<(), String>,
) -> Result<(DriverOutput, Vec<Used>), String> {
    let job_end = std::time::Instant::now() + std::time::Duration::from_secs(cpt_adapter::driver::JOB_SECONDS_MAX);
    let mut rounds: Vec<RoundResult> = Vec::new();
    let mut result_bytes = 0usize;
    let mut steps_planned = p.steps_planned;
    let mut planned_tools = std::collections::BTreeSet::new();
    loop {
        let planned = match p.next.take() {
            Some(planned) => planned,
            None => {
                let Some(planned) = plan_round(&*p.driver, &p.job, &rounds, engine, reg, &p.scratch, steps_planned)? else { break };
                if rounds.len() >= cpt_adapter::driver::ROUNDS_MAX {
                    return Err(format!("engine '{}': its driver planned more than {} rounds", engine.name, cpt_adapter::driver::ROUNDS_MAX));
                }
                steps_planned += planned.plan.steps.len();
                audit_round(rounds.len() + 1, &planned.ran)?;
                planned
            }
        };
        planned_tools.extend(planned.plan.steps.iter().map(|step| step.tool.clone()));
        let round = execute_round(&p, &planned, reg, engine, root, env, job_end)?;
        result_bytes += round.raw.len();
        if result_bytes > cpt_adapter::driver::JOB_RESULT_BYTES_MAX {
            return Err(format!("engine '{}': round results exceed {} bytes in one job", engine.name, cpt_adapter::driver::JOB_RESULT_BYTES_MAX));
        }
        rounds.push(round);
    }
    if rounds.is_empty() {
        return Err(format!("engine '{}': its driver ended without a round", engine.name));
    }
    let output = p.driver.read_result(&p.job, &rounds).map_err(|e| format!("engine '{}': {e}", engine.name))?;
    check_driver_output(engine, &output)?;
    if let Some((from, to)) = &p.deliver {
        deliver(from, to, &p.scratch)?;
    }
    let used_tools = p.used_tools.iter().filter(|used| planned_tools.contains(&used.tool_id)).cloned().collect();
    Ok((output, used_tools))
}

/// The core checks only the payload envelope: an object, a non-empty `schema` string, and
/// a bounded serialized size. The schema's fields remain the extension's own contract.
fn check_driver_output(engine: &Engine, output: &DriverOutput) -> Result<(), String> {
    let Some(payload) = &output.payload else { return Ok(()) };
    let object = payload.as_object().ok_or_else(|| format!("engine '{}': a driver payload is a JSON object", engine.name))?;
    let valid_schema = object
        .get("schema")
        .and_then(|schema| schema.as_str())
        .is_some_and(|schema| !schema.is_empty() && schema.len() <= 256 && !schema.chars().any(char::is_control));
    if !valid_schema {
        return Err(format!("engine '{}': a driver payload names its schema as a bounded string without control characters", engine.name));
    }
    let bytes = serde_json::to_vec(payload).map_err(|e| format!("engine '{}': cannot serialize its driver payload: {e}", engine.name))?.len();
    if bytes > cpt_adapter::driver::PAYLOAD_BYTES_MAX {
        return Err(format!("engine '{}': its driver payload is {bytes} bytes, over the {}-byte limit", engine.name, cpt_adapter::driver::PAYLOAD_BYTES_MAX));
    }
    Ok(())
}

fn stderr_tail(err: &[u8]) -> String {
    let err = String::from_utf8_lossy(err);
    let tail: String = err.chars().rev().take(500).collect::<Vec<_>>().into_iter().rev().collect();
    tail.trim().to_owned()
}

/// A program of cpt's own (its source and how to compile it are the bundled perception
/// extension's, [`cpt_perception::engines::helper`]), compiled once into cpt's state and run as a
/// program in the job's box: compiling needs the person's caches, running does not.
/// Named by the source's hash, so a new cpt compiles its own.
fn helper(env: &Env, name: &str) -> Result<PathBuf, String> {
    let h = cpt_perception::engines::helper(name).ok_or_else(|| format!("no helper '{name}'"))?;
    let source = h.source.as_str();
    let dir = env.state_dir.join("helpers");
    let bin = dir.join(format!("{name}-{}", &crate::audit::sha256_hex(source.as_bytes())[..16]));
    if bin.is_file() {
        return Ok(bin);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{name}-{}", std::process::id()));
    let src = tmp.with_extension(&h.ext);
    std::fs::write(&src, source).map_err(|e| format!("{}: {e}", src.display()))?;
    let argv: Vec<String> = h.compile.iter().map(|a| a.replace("{bin}", &tmp.to_string_lossy()).replace("{src}", &src.to_string_lossy())).collect();
    let (compiler, args) = argv.split_first().ok_or("the helper names no compiler")?;
    let o = Command::new(compiler).args(args).output().map_err(|e| format!("cannot run {compiler}: {e}"));
    let _ = std::fs::remove_file(&src);
    let o = o?;
    if !o.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot compile cpt's {name} helper: {}", stderr_tail(&o.stderr)));
    }
    std::fs::rename(&tmp, &bin).map_err(|e| e.to_string())?;
    Ok(bin)
}

/// A folder of cpt's for one job, removed when dropped.
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    /// Hand the folder's deletion responsibility to the prepared job.
    fn into_path(self) -> PathBuf {
        let path = self.0.clone();
        std::mem::forget(self);
        path
    }
}

fn new_scratch(env: &Env) -> Result<PathBuf, String> {
    let work = env.state_dir.join("engines");
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let d = work.join(format!(
        "job-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    ));
    std::fs::create_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    d.canonicalize().map_err(|e| {
        let _ = std::fs::remove_dir_all(&d);
        format!("{}: {e}", d.display())
    })
}

/// Move what the programs wrote in the scratch folder to where it was asked for (the
/// person's folder may be on another disk: copied, then the copy is what stays). A link is
/// never followed out of scratch: the sandbox's read boundary would mean little if cpt then
/// read the target for it.
fn deliver(from: &Path, to: &Path, scratch: &Path) -> Result<(), String> {
    let meta = match from.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(format!("the engine wrote nothing ({} is missing)", from.display())),
        Err(e) => return Err(format!("{}: {e}", from.display())),
    };
    if !meta.file_type().is_file() {
        return Err(format!("the engine's output {} is not a regular file", from.display()));
    }
    let real = from.canonicalize().map_err(|e| format!("{}: {e}", from.display()))?;
    if !real.starts_with(scratch) {
        return Err(format!("the engine's output {} leaves the scratch folder through a link", from.display()));
    }
    if multiply_linked(&meta, &real)? {
        return Err(format!("the engine's output {} is a hard-linked file", from.display()));
    }
    std::fs::copy(&real, to).map(|_| ()).map_err(|e| format!("{}: {e}", to.display()))
}

/// How this process's box probe tries the network: `cpt __netprobe`, when this is cpt.
fn net_client() -> Option<Vec<String>> {
    let exe = std::env::current_exe().ok()?;
    (exe.file_stem()? == "cpt").then(|| vec![exe.display().to_string(), "__netprobe".into()])
}

/// The box of one job. Closed: every place people keep data on this OS, the home folder,
/// the tree, cpt's configuration and state. Reopened for reading: the input, the engine's
/// tools' managed folders, the installations of the programs it runs (and of their python),
/// and the files the operator named in its options (a model). Writable: the scratch
/// folder only. No network unless the engine says so.
/// References every job box needs. Grouping them keeps the box's construction about the
/// job itself, not a long list of host facts.
struct JobBoxCtx<'a> {
    root: Option<&'a Path>,
    env: &'a Env<'a>,
    reg: &'a Registry,
    tool_ids: &'a [String],
}

fn job_box(engine: &Engine, input: &str, scratch: &Path, programs: &[PathBuf], ctx: JobBoxCtx<'_>) -> crate::platform::Confine {
    let JobBoxCtx { root, env, reg, tool_ids } = ctx;
    let real = |p: &Path| p.canonicalize().ok();
    let home = reg.facts.home_vars.iter().find_map(std::env::var_os).map(PathBuf::from);
    let mut hide: Vec<PathBuf> = crate::platform::data_roots(reg.facts.os).iter().filter_map(|d| real(Path::new(d))).collect();
    hide.extend(
        [home.clone(), root.map(Path::to_path_buf), env.config_dir.map(Path::to_path_buf), Some(env.state_dir.to_path_buf())]
            .into_iter()
            .flatten()
            .filter_map(|p| real(&p)),
    );
    hide.sort();
    hide.dedup();
    // A folder is too wide to reopen if it holds a closed place (or is one).
    let too_wide = |d: &Path| hide.iter().any(|h| h.starts_with(d));
    let install = |prog: &Path| -> Option<PathBuf> {
        let p = real(prog)?;
        let wide = [p.parent().and_then(Path::parent), p.parent()].into_iter().flatten().find(|d| !too_wide(d)).map(Path::to_path_buf);
        Some(wide.unwrap_or(p))
    };
    let mut read: Vec<PathBuf> = real(Path::new(input)).into_iter().collect();
    for r in tool_ids.iter().filter_map(|t| reg.records.get(t)) {
        read.extend(real(&reg.env_dir(r)));
        read.extend(reg.python(r).and_then(|py| install(&py)));
    }
    read.extend(programs.iter().filter_map(|p| install(p)));
    read.extend(engine.options.values().map(Path::new).filter(|p| p.is_absolute()).filter_map(real));
    read.sort();
    read.dedup();
    crate::platform::Confine {
        hide,
        read,
        write: vec![scratch.to_path_buf()],
        private: Vec::new(),
        network: engine.network,
        egress_proxy: None,
        workdir: Some(scratch.to_path_buf()),
        writes_only: false,
    }
}

/// For an engine with `hosts`: open cpt's egress proxy for this job, leave its port as the
/// box's one opening and point the job's HTTP(S) at it. The door lives as long as the
/// returned value. Passages are recorded in the tree, so a job outside one is refused.
fn door(
    engine: &Engine,
    root: Option<&Path>,
    c: &mut crate::platform::Confine,
    vars: &mut Vec<(String, std::ffi::OsString)>,
) -> Result<Option<crate::egress::Door>, String> {
    if engine.hosts.is_empty() {
        return Ok(None);
    }
    let root = root.ok_or_else(|| {
        format!("engine '{}' reaches hosts through cpt's door, whose passages are recorded in a managed tree: run it on a file inside one", engine.name)
    })?;
    let run = format!("engine:{}:{}", engine.name, crate::clock::now_unix());
    let d = crate::egress::Door::open(&engine.hosts, root, &run)?;
    c.network = false;
    c.egress_proxy = Some(d.port);
    vars.extend(d.env());
    Ok(Some(d))
}

/// The program an engine runs: from its tools' managed folders first, then PATH. The
/// programs it runs in turn are found the same way (their folders lead PATH).
fn program_of(engine: &Engine, reg: &Registry) -> Option<PathBuf> {
    if let Some(adapter) = generation_cli::adapter(engine) {
        return crate::adapter::program_path(adapter);
    }
    let first = engine.command.first().filter(|c| !c.starts_with(cpt_perception::INTERNAL_PREFIX) && !c.starts_with('{'))?;
    engine
        .tools
        .iter()
        .filter_map(|t| reg.records.get(t))
        .find_map(|r| reg.find(r, first).filter(|p| p.starts_with(&reg.root)))
        .or_else(|| reg.facts.find(first))
}

struct EngineOutput {
    text: String,
    document: Option<cpt_document::DocumentRead>,
    payload: Option<serde_json::Value>,
}

impl EngineOutput {
    fn text(text: String) -> Self {
        Self { text, document: None, payload: None }
    }
}

fn run_engine(
    engine: &Engine,
    input: &Path,
    out: Option<&Path>,
    env: &Env,
    reg: &Registry,
    root: Option<&Path>,
    executables: &[Option<PathBuf>],
) -> Result<EngineOutput, String> {
    match engine.command.first().and_then(|word| cpt_perception::internal_entry(word)) {
        Some(cpt_perception::InternalEntry::Text) => {
            return std::fs::read_to_string(input).map(EngineOutput::text).map_err(|e| format!("{}: {e}", input.display()))
        }
        Some(cpt_perception::InternalEntry::Document) => {
            return match cpt_document::read_path(input) {
                Ok(read) => Ok(EngineOutput { text: read.markdown, document: Some(read.document), payload: None }),
                Err(error) if cpt_document::may_try_fallback(input, &error) => {
                    let ext = input.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
                    let Some(fallback) = with_role("fallback").into_iter().find(|engine| engine.verb == Verb::Read && engine.exts.contains(&ext)) else {
                        return Err(error);
                    };
                    if let Some(root) = root {
                        crate::audit::append(
                            root,
                            &serde_json::json!({ "tool": "cpt read", "access": "engine", "event": "engine-fallback", "engine": fallback.name, "builtin": true,
                                "path": input, "program": program_of(&fallback, reg), "box": "native", "network": fallback.network, "hosts": fallback.hosts, "why": error.clone() }),
                        )?;
                    }
                    let executables = command_executables(&fallback, reg)?;
                    run_engine(&fallback, input, out, env, reg, root, &executables)
                        .map_err(|fallback_error| format!("{error}; {} fallback failed: {fallback_error}", fallback.name))
                }
                Err(error) => Err(error),
            }
        }
        Some(cpt_perception::InternalEntry::Ooxml) => return cpt_document::read_ooxml_text(input).map(EngineOutput::text),
        _ => {}
    }
    let scratch = Scratch(new_scratch(env)?);
    let tmp = scratch.0.join("tmp-file");
    // The programs write only in the scratch folder: the output is moved out afterwards.
    let made = out.map(|o| scratch.0.join(format!("out.{}", o.extension().and_then(|x| x.to_str()).unwrap_or("out"))));
    let mut argv = Vec::new();
    let mut extra: Vec<PathBuf> = Vec::new();
    for (a, path) in engine.command.iter().zip(executables) {
        if let Some(path) = path {
            extra.push(path.clone());
            argv.push(path.to_string_lossy().into_owned());
            continue;
        }
        let v = match a.as_str() {
            h if h.starts_with("{helper:") && h.ends_with('}') => helper(env, &h[8..h.len() - 1])?.to_string_lossy().into_owned(),
            _ => a
                .replace("{in}", &input.to_string_lossy())
                .replace("{out}", &made.as_ref().map(|o| o.to_string_lossy().into_owned()).unwrap_or_default())
                .replace("{tmp}", &tmp.to_string_lossy()),
        };
        argv.push(v);
    }
    let program = match (executables.first().and_then(Option::as_ref), engine.command.first()) {
        (Some(path), _) => path.clone(),
        (_, Some(h)) if h.starts_with("{helper:") => PathBuf::from(&argv[0]),
        _ => program_of(engine, reg).or_else(|| reg.facts.find(&argv[0])).ok_or_else(|| format!("cannot find {}", argv[0]))?,
    };
    // The sandbox launches by path. Keep the verified file alive through output_within
    // and grant the sandbox access to that exact path.
    let pinned = engine
        .generation_registration
        .as_ref()
        .and_then(|record| record.command_sha256.as_deref())
        .map(|pin| {
            cpt_client::pinned::pinned_command(&program.to_string_lossy(), pin)
                .map(|(_, guard)| guard)
                .map_err(|e| format!("generation extension '{}': executable SHA-256 changed or unavailable: {e}", engine.name))
        })
        .transpose()?;
    let program = pinned.as_ref().map_or(program, |guard| guard.program.clone());
    extra.push(program.clone());
    let path = reg.path_for(&engine.tools, std::env::var_os("PATH").as_deref());
    let mut c = job_box(engine, &input.to_string_lossy(), &scratch.0, &extra, JobBoxCtx { root, env, reg, tool_ids: &engine.tools });
    let mut vars = crate::platform::job_env(reg.facts.os, &scratch.0, path.as_deref()).map_err(|e| e.to_string())?;
    let _door = door(engine, root, &mut c, &mut vars)?;
    let mut inner = vec![program.to_string_lossy().into_owned()];
    inner.extend(argv[1..].iter().cloned());
    let mut cmd = crate::platform::confine_native(&c, &inner, net_client().as_deref())?;
    cmd.env_clear().envs(vars.iter().map(|(k, v)| (k, v))).current_dir(&scratch.0);
    let o = crate::runtime::output_within(cmd, std::time::Duration::from_secs(1800))?;
    if !o.status.success() {
        return Err(format!("{} failed ({}): {}", engine.name, o.status, stderr_tail(&o.stderr)));
    }
    if let (Some(from), Some(to)) = (&made, out) {
        deliver(from, to, &scratch.0)?;
    }
    Ok(EngineOutput::text(String::from_utf8_lossy(&o.stdout).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_with_warning_chars(chars: usize) -> cpt_document::DocumentRead {
        let mut document = cpt_document::DocumentRead::new("text");
        document.warnings.push("x".repeat(chars));
        document
    }

    fn selection_engine(name: &str, verb: &str, extra: serde_json::Value) -> Engine {
        let mut v = serde_json::json!({"name": name, "verb": verb, "exts": ["txt"], "command": ["sh", "{in}", "{out}"]});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn candidates_keep_the_named_order_and_say_why_each_is_left_out() {
        let all = vec![
            selection_engine("a", "image", serde_json::json!({})),
            selection_engine("b", "image", serde_json::json!({"model_ref": "m"})),
            selection_engine("c", "image", serde_json::json!({})),
            selection_engine("d", "image", serde_json::json!({"needs": ["cpt-no-such-program"]})),
            selection_engine("r", "read", serde_json::json!({})),
        ];
        let open = Merged { allow: None, compartments: Default::default(), unmanaged: 0, derived_from: Default::default() };
        let rule = |allow: &[&str]| Merged { allow: Some(allow.iter().map(|s| s.to_string()).collect()), ..open.clone() };
        let names = |c: &Candidates| c.usable.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        let why = |c: &Candidates| c.excluded.iter().map(|f| format!("{}: {}", f.engine, f.why)).collect::<Vec<_>>();
        let named = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let c = candidates(&all, Verb::Image, "txt", &open, None, &[]).unwrap();
        assert_eq!(names(&c), ["a", "b", "c"]);
        assert_eq!(why(&c), ["d: 'cpt-no-such-program' is not installed"]);
        let c = candidates(&all, Verb::Image, "txt", &rule(&["a", "b", "c"]), None, &named(&["c", "a", "c", "b"])).unwrap();
        assert_eq!(names(&c), ["c", "a"]);
        assert_eq!(why(&c), ["b: model_ref 'm' is not in the data's allow list"]);
        let c = candidates(&all, Verb::Image, "txt", &rule(&["b", "m"]), None, &[]).unwrap();
        assert_eq!(names(&c), ["b"]);
        assert_eq!(why(&c)[0], "a: not in the data's allow list");
        let c = candidates_admitted(&all, Verb::Image, "txt", &open, None, &[], |e| if e.name == "a" { Err("no".into()) } else { Ok(()) }).unwrap();
        assert_eq!(names(&c), ["b", "c"]);
        assert_eq!(why(&c)[0], "a: no");

        assert_eq!(
            candidates(&all, Verb::Image, "txt", &open, None, &named(&["r"])).err().unwrap(),
            "no engine 'r' can image .txt files (those that can: a, b, c, d)"
        );
        assert_eq!(
            candidates(&all, Verb::Image, "pdf", &open, None, &named(&["a"])).err().unwrap(),
            "no engine 'a' can image .pdf files (those that can: none)"
        );
        assert!(candidates(&all, Verb::Video, "txt", &open, None, &[]).err().unwrap().starts_with("no engine makes a video from .txt files: "));
        assert!(candidates(&all, Verb::Music, "txt", &open, None, &[]).err().unwrap().starts_with("no engine makes music from .txt files: "));
        assert_eq!(candidates(&all, Verb::Read, "pdf", &open, None, &[]).err().unwrap(), "no engine can read .pdf files");
        assert_eq!(
            candidates(&all, Verb::Image, "txt", &rule(&[]), None, &named(&["a", "d"])).err().unwrap(),
            "no usable engine for .txt: a (not in the data's allow list), d (not in the data's allow list)"
        );
    }

    #[test]
    fn document_payload_cap_is_inclusive_and_measured_after_serialization() {
        let empty = document_with_warning_chars(0);
        let base = serde_json::to_vec(&empty).unwrap().len();
        let exact = document_with_warning_chars(MAX_ACT_PAYLOAD_BYTES - base);
        assert_eq!(serde_json::to_vec(&exact).unwrap().len(), MAX_ACT_PAYLOAD_BYTES);

        let mut result = Perceived {
            engine: "document".into(),
            builtin: true,
            text: String::new(),
            document: None,
            payload: None,
            payload_omitted: None,
            out: None,
            extracted_images: Vec::new(),
            tools: Vec::new(),
        };
        result.set_document(exact.clone());
        assert_eq!(result.document.as_ref(), Some(&exact));
        assert_eq!(result.payload.as_ref().and_then(|p| serde_json::to_vec(p).ok()).map(|v| v.len()), Some(MAX_ACT_PAYLOAD_BYTES));
        assert_eq!(result.payload_omitted, None);

        let over = document_with_warning_chars(MAX_ACT_PAYLOAD_BYTES - base + 1);
        let over_schema = over.schema.clone();
        assert_eq!(serde_json::to_vec(&over).unwrap().len(), MAX_ACT_PAYLOAD_BYTES + 1);
        result.set_document(over.clone());
        assert_eq!(result.document.as_ref(), Some(&over), "compatibility output still succeeds");
        assert!(result.payload.is_none(), "the oversized payload is omitted rather than failing the read");
        let omitted = result.payload_omitted.as_ref().expect("the omission is explicit");
        assert_eq!(omitted.schema, over_schema);
        assert_eq!(omitted.bytes, MAX_ACT_PAYLOAD_BYTES + 1);
        assert_eq!(omitted.limit, MAX_ACT_PAYLOAD_BYTES);
        assert!(omitted.reason.contains("size limit"));
    }
    #[test]
    fn unidentified_url_document_fails_before_scratch_creation() {
        let fetched = crate::webread::Fetched {
            url: "https://example.org/start".into(),
            final_url: "https://example.org/download".into(),
            status: 200,
            content_type: String::new(),
            redirects: Vec::new(),
            bytes: vec![0, 1, 2],
        };
        let state = tempfile::tempdir().unwrap();
        let env = Env { config_dir: None, state_dir: state.path() };
        let err = read_fetched(&fetched.url, &fetched, crate::audit::sha256_hex(&fetched.bytes), None, &env).err().unwrap().to_string();
        assert!(err.contains(&fetched.final_url) && err.contains("Content-Type: missing, 3 bytes") && err.contains("direct document link"));
        assert!(!state.path().join("engines").exists());
    }

    #[test]
    fn url_read_constructs_matching_document_and_payload() {
        let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-document/tests/fixtures/japanese-table.pdf")).unwrap();
        let fetched = crate::webread::Fetched {
            url: "https://documents.example/report.pdf".into(),
            final_url: "https://documents.example/report.pdf".into(),
            status: 200,
            content_type: "application/pdf".into(),
            redirects: Vec::new(),
            bytes,
        };
        let state = tempfile::tempdir().unwrap();
        let env = Env { config_dir: None, state_dir: state.path() };
        let acted = read_fetched("https://documents.example/report.pdf", &fetched, crate::audit::sha256_hex(&fetched.bytes), None, &env).unwrap();
        let first = acted.results.first().unwrap();
        let document = first.document.as_ref().expect("URL reads return document metadata");
        let payload = first.payload.as_ref().expect("URL reads return the document payload");
        assert_eq!(*payload, serde_json::to_value(document).unwrap());
        assert!(document.warnings.iter().any(|w| w.contains("read from https://documents.example/report.pdf") && w.contains("sha256 prefix")));
    }

    #[test]
    fn delivery_does_not_follow_a_link_outside_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        let outside = dir.path().join("outside");
        std::fs::write(&outside, "outside").unwrap();
        let link = scratch.join("out.txt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&outside, &link).unwrap();
        let e = deliver(&link, &dir.path().join("delivered.txt"), &scratch).unwrap_err();
        assert!(e.contains("not a regular file"), "{e}");
        assert!(!dir.path().join("delivered.txt").exists());
    }

    #[test]
    fn delivery_refuses_a_hard_linked_output() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let outside = dir.path().join("outside");
        std::fs::write(&outside, "outside").unwrap();
        let linked = scratch.join("out.txt");
        std::fs::hard_link(&outside, &linked).unwrap();
        let e = deliver(&linked, &dir.path().join("delivered.txt"), &scratch).unwrap_err();
        assert!(e.contains("hard-linked"), "{e}");
        assert!(!dir.path().join("delivered.txt").exists());
    }

    #[test]
    fn driver_payloads_are_objects_with_a_schema_inside_the_size_limit() {
        assert_eq!(MAX_ACT_PAYLOAD_BYTES, cpt_adapter::driver::PAYLOAD_BYTES_MAX, "a payload cpt accepts fits the response envelope");
        let engine = cpt_perception::builtin(crate::platform::Os::host().name()).into_iter().next().unwrap();
        let output = |payload: serde_json::Value| DriverOutput { text: String::new(), payload: Some(payload) };
        for (payload, want) in [
            (serde_json::json!(["not", "an", "object"]), "JSON object"),
            (serde_json::json!({"answer": 1}), "schema"),
            (serde_json::json!({"schema": ""}), "schema"),
            (serde_json::json!({"schema": "bad\nname"}), "control"),
        ] {
            let e = check_driver_output(&engine, &output(payload)).unwrap_err();
            assert!(e.contains(want), "{e}");
        }

        let mut exact = serde_json::json!({"schema": "cpt.test/1", "pad": ""});
        let base = serde_json::to_vec(&exact).unwrap().len();
        exact["pad"] = serde_json::Value::String("x".repeat(cpt_adapter::driver::PAYLOAD_BYTES_MAX - base));
        assert_eq!(serde_json::to_vec(&exact).unwrap().len(), cpt_adapter::driver::PAYLOAD_BYTES_MAX);
        check_driver_output(&engine, &output(exact)).unwrap();

        let mut over = serde_json::json!({"schema": "cpt.test/1", "pad": ""});
        over["pad"] = serde_json::Value::String("x".repeat(cpt_adapter::driver::PAYLOAD_BYTES_MAX - base + 1));
        assert_eq!(serde_json::to_vec(&over).unwrap().len(), cpt_adapter::driver::PAYLOAD_BYTES_MAX + 1);
        let e = check_driver_output(&engine, &output(over)).unwrap_err();
        assert!(e.contains("over the"), "{e}");
    }
}
