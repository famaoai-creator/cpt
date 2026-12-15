//! Bridge for the bundled document reader. The host retains authorization,
//! scratch storage and auditing, including URL and OCR reads.
use super::*;

pub type Metadata = cpt_document::DocumentRead;
impl Perceived {
    pub(super) fn set_document(&mut self, document: Metadata) {
        self.set_payload(document.schema.clone(), serde_json::to_value(&document).expect("document metadata serializes"));
        self.document = Some(document);
    }
}
pub(super) fn read_ooxml(input: &Path) -> Result<EngineOutput, String> {
    cpt_document::read_ooxml_text(input).map(EngineOutput::text)
}
pub(super) fn read(input: &Path, out: Option<&Path>, env: &Env, reg: &Registry, root: Option<&Path>) -> Result<EngineOutput, String> {
    match cpt_document::read_path(input) {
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
            Ok(crate::label::read(&dir)?.allow.iter().any(|n| crate::label::covers(n, "web")))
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
pub(super) fn read_fetched(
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
