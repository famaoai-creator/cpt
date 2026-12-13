//! `cpt document` and the perceiving verbs (`cpt read`, `cpt listen`, `cpt speak`).

use crate::*;

/// `cpt document digest|patch|pdf ...` — write operations judged, audited and atomic
/// (see cpt::document). Every receipt is `cpt.document-op/1`.
pub(crate) fn document_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    let session = hook::session_for(env_session, cwd)?;
    let run = std::env::var("CPT_RUN").ok();
    let who = who_for(session.as_ref(), run.as_deref());

    let mut positional: Vec<&str> = Vec::new();
    let mut out: Option<&str> = None;
    let mut pages: Option<&str> = None;
    let mut degrees: Option<&str> = None;
    let mut force = false;
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut cells: Vec<cpt_document::ops::CellSet> = Vec::new();
    let mut sets: Vec<(String, String)> = Vec::new();
    let (mut image_path, mut slides_spec, mut font_path, mut to_target) = (None, None, None, None);
    let (mut password, mut owner_password) = (None, None);
    let (mut x, mut y, mut width, mut height) = (None, None, None, None);
    let (mut text, mut size, mut opacity) = (None, None, None);
    let args = &rest[1..];
    // pdf's sub-operation is positional too (extract/rotate/...).
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().copied().ok_or(format!("{a} needs a value"));
        match *a {
            "-o" | "--out" => out = Some(val()?),
            "--pages" => pages = Some(val()?),
            "--degrees" => degrees = Some(val()?),
            "--force" => force = true,
            "--replace" => {
                let v = val()?;
                let (find, replace) = v.split_once('=').ok_or("--replace wants find=replace")?;
                pairs.push((find.to_string(), replace.to_string()));
            }
            "--set-cell" => {
                let v = val()?;
                let (sheet_cell, value) = v.split_once('=').ok_or("--set-cell wants sheet:cell=value")?;
                let (sheet, cell) = sheet_cell.split_once(':').ok_or("--set-cell wants sheet:cell=value")?;
                let sheet = sheet.parse::<usize>().map_err(|_| "--set-cell sheet is a number".to_string())?;
                cells.push(cpt_document::ops::CellSet { sheet, cell: cell.to_string(), value: value.to_string() });
            }
            "--set" => {
                let v = val()?;
                let (key, value) = v.split_once('=').ok_or("--set wants key=value")?;
                sets.push((key.to_string(), value.to_string()));
            }
            "--to" => to_target = Some(val()?),
            "--password" => password = Some(val()?),
            "--owner-password" => owner_password = Some(val()?),
            "--image" => image_path = Some(val()?),
            "--remove" | "--slides" => slides_spec = Some(val()?),
            "--font" => font_path = Some(val()?),
            "--x" => x = Some(val()?),
            "--y" => y = Some(val()?),
            "--width" => width = Some(val()?),
            "--height" => height = Some(val()?),
            "--text" => text = Some(val()?),
            "--size" => size = Some(val()?),
            "--opacity" => opacity = Some(val()?),
            w if !w.starts_with('-') => positional.push(w),
            _ => return Err(usage_of(&["document"])),
        }
    }

    let need_out = |positional: &[&str]| -> Result<PathBuf, String> {
        let _ = positional;
        Ok(cwd.join(out.ok_or("the operation needs an output file (-o)")?))
    };

    match rest[0] {
        "digest" => {
            if !pairs.is_empty() || !cells.is_empty() || !sets.is_empty() || pages.is_some() || degrees.is_some() || out.is_some() {
                return Err("cpt document digest takes only a file".into());
            }
            let file = positional.first().ok_or_else(|| usage_of(&["document"]))?;
            let digest = cpt::document::digest(Path::new(file), cwd, &who)?;
            print_json("", &digest);
        }
        "check" => {
            if out.is_some() || pages.is_some() || degrees.is_some() || !pairs.is_empty() || !cells.is_empty() || !sets.is_empty() {
                return Err("cpt document check takes only a file".into());
            }
            let file = positional.first().ok_or_else(|| usage_of(&["document"]))?;
            let result = cpt::document::check(Path::new(file), cwd, &who)?;
            print_json("", &result);
        }
        "diff" => {
            if out.is_some() || pages.is_some() || degrees.is_some() || !pairs.is_empty() || !cells.is_empty() || !sets.is_empty() {
                return Err("cpt document diff takes only two files".into());
            }
            let before = positional.first().ok_or_else(|| usage_of(&["document"]))?;
            let after = positional.get(1).ok_or("cpt document diff takes a before and an after file")?;
            let diff = cpt::document::diff(Path::new(before), Path::new(after), cwd, &who)?;
            print_json("", &diff);
        }
        "pptx" => {
            let sub = positional.first().copied().ok_or_else(|| usage_of(&["document", "pptx"]))?;
            if sub != "filter" {
                return Err(usage_of(&["document", "pptx"]));
            }
            let input = positional.get(1).ok_or("cpt document pptx filter needs an input file")?.to_string();
            let spec = slides_spec.ok_or("--remove 2,4 names the slides to remove (1-based, presentation order)")?;
            let output = need_out(&[])?;
            let inputs = [Path::new(&input)];
            let request = cpt::document::OpRequest { op: "pptx-filter", inputs: &[inputs[0]], output: &output, force };
            let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                let (out_bytes, report) = cpt_document::ops::pptx_filter(bytes[0], spec)?;
                Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
            })?;
            print_json("", &cpt::document::receipt(receipt));
        }
        "render" => {
            let input = positional.first().ok_or("cpt document render needs a markdown input file")?.to_string();
            let to = to_target.map(str::to_string);
            let output = need_out(&[])?;
            let target = cpt_document::RenderTarget::parse(to.as_deref().ok_or("--to pptx|docx|xlsx|pdf is required")?)?;
            // The markdown source is the input; a font, when given, is an audited input too.
            let inputs_vec: Vec<&Path> = if let Some(f) = font_path { vec![Path::new(&input), Path::new(f)] } else { vec![Path::new(&input)] };
            let is_design = Path::new(&input).extension().and_then(|x| x.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let request = cpt::document::OpRequest { op: "render", inputs: &inputs_vec, output: &output, force };
            let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                let markdown = String::from_utf8(bytes[0].to_vec()).map_err(|_| "the render input is not valid UTF-8".to_string())?;
                let fonts: Vec<(String, Vec<u8>)> = if bytes.len() > 1 {
                    let name = font_path.and_then(|f| Path::new(f).file_name()).and_then(|n| n.to_str()).unwrap_or("custom").to_string();
                    vec![(name, bytes[1].to_vec())]
                } else {
                    Vec::new()
                };
                // A .json input is a design document (cpt.document-design/1, with the
                // Kyberion shapes accepted by the adapter); anything else is Markdown.
                let (out, report) = if is_design {
                    let design = cpt_document::parse_design(&markdown)?;
                    cpt_document::render_design(&design, target, &fonts)?
                } else {
                    cpt_document::render_markdown(&markdown, target, &fonts)?
                };
                Ok(cpt::document::OpResult {
                    bytes: out,
                    detail: serde_json::json!({ "target": target.extension(), "input": if is_design { "design" } else { "markdown" }, "notes": report.notes }),
                })
            })?;
            print_json("", &cpt::document::receipt(receipt));
        }
        "patch" => {
            let input = positional.first().ok_or_else(|| usage_of(&["document"]))?.to_string();
            let output = need_out(&[])?;
            let ext = Path::new(&input).extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            let format = cpt_document::ops::patchable_format(&ext).ok_or_else(|| format!("patch works on pptx/docx/xlsx, not .{ext}"))?;
            if format == "xlsx" && (!pairs.is_empty() || cells.is_empty()) {
                return Err("patching an xlsx takes --set-cell sheet:cell=value".into());
            }
            if format != "xlsx" && (!cells.is_empty() || pairs.is_empty()) {
                return Err("patching a pptx/docx takes --replace find=replace".into());
            }
            let inputs = [Path::new(&input)];
            let format = format.to_string();
            let request = cpt::document::OpRequest { op: "patch", inputs: &[inputs[0]], output: &output, force };
            let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                let (out_bytes, report) = if format == "xlsx" {
                    cpt_document::ops::xlsx_set_cells(bytes[0], &cells)?
                } else {
                    cpt_document::ops::office_replace_text(bytes[0], &format, &pairs)?
                };
                Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
            })?;
            print_json("", &cpt::document::receipt(receipt));
        }
        "pdf" => {
            let sub = positional.first().copied().ok_or_else(|| usage_of(&["document", "pdf"]))?;
            match sub {
                "extract" | "delete" | "reorder" => {
                    let input = positional.get(1).ok_or("cpt document pdf needs an input file")?.to_string();
                    let spec = pages.ok_or("--pages 1-3,5 names what the operation keeps, drops or orders")?;
                    let output = need_out(&[])?;
                    let op = sub.to_string();
                    let is_delete = op == "delete";
                    let what: &'static str = if op == "reorder" { "reorder" } else { "extract" };
                    let inputs = [Path::new(&input)];
                    let request = cpt::document::OpRequest { op: &op, inputs: &[inputs[0]], output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let count = cpt_document::ops::pdf_page_count(bytes[0])?;
                        let spec_pages = cpt_document::ops::parse_page_spec(spec, count)?;
                        let (out_bytes, report) = if is_delete {
                            cpt_document::ops::pdf_delete(bytes[0], &spec_pages)?
                        } else {
                            cpt_document::ops::pdf_select(bytes[0], &spec_pages, what)?
                        };
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "rotate" => {
                    let input = positional.get(1).ok_or("cpt document pdf rotate needs an input file")?.to_string();
                    let degrees: i32 = degrees.ok_or("--degrees 90|180|270")?.parse().map_err(|_| "--degrees is a number".to_string())?;
                    let output = need_out(&[])?;
                    let inputs = [Path::new(&input)];
                    let request = cpt::document::OpRequest { op: "rotate", inputs: &[inputs[0]], output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let spec_pages = match pages {
                            Some(spec) => Some(cpt_document::ops::parse_page_spec(spec, cpt_document::ops::pdf_page_count(bytes[0])?)?),
                            None => None,
                        };
                        let (out_bytes, report) = cpt_document::ops::pdf_rotate(bytes[0], degrees, spec_pages.as_deref())?;
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "merge" => {
                    let files: Vec<PathBuf> = positional[1..].iter().map(PathBuf::from).collect();
                    if files.len() < 2 {
                        return Err("cpt document pdf merge needs at least two input files".into());
                    }
                    let output = need_out(&[])?;
                    let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
                    let request = cpt::document::OpRequest { op: "merge", inputs: &refs, output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let inputs: Vec<&[u8]> = bytes.to_vec();
                        let (out_bytes, report) = cpt_document::ops::pdf_merge(&inputs)?;
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "metadata" => {
                    let input = positional.get(1).ok_or("cpt document pdf metadata needs an input file")?.to_string();
                    if sets.is_empty() {
                        return Err("pdf metadata takes --set title=... (author, subject, keywords, producer)".into());
                    }
                    let output = need_out(&[])?;
                    let inputs = [Path::new(&input)];
                    let request = cpt::document::OpRequest { op: "metadata", inputs: &[inputs[0]], output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let (out_bytes, report) = cpt_document::ops::pdf_metadata(bytes[0], &sets)?;
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "encrypt" | "decrypt" => {
                    let input = positional.get(1).ok_or("the operation needs an input file")?.to_string();
                    let output = need_out(&[])?;
                    let inputs = [Path::new(&input)];
                    let encrypting = sub == "encrypt";
                    let request = cpt::document::OpRequest { op: sub, inputs: &inputs, output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let (out_bytes, report) = if encrypting {
                            let user = password
                                .map(str::to_string)
                                .or_else(|| std::env::var("CPT_DOCUMENT_PASSWORD").ok())
                                .ok_or("pdf encrypt needs --password or CPT_DOCUMENT_PASSWORD (the env var keeps the password out of the process list)")?;
                            cpt_document::ops::pdf_encrypt(bytes[0], &user, owner_password.unwrap_or(""))?
                        } else {
                            let user = password.map(str::to_string).or_else(|| std::env::var("CPT_DOCUMENT_PASSWORD").ok());
                            cpt_document::ops::pdf_decrypt_with_password(bytes[0], user.as_deref())?
                        };
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "replace-text" => {
                    let input = positional.get(1).ok_or("cpt document pdf replace-text needs an input file")?.to_string();
                    if pairs.is_empty() {
                        return Err("pdf replace-text takes --replace find=replace".into());
                    }
                    let output = need_out(&[])?;
                    let inputs = [Path::new(&input)];
                    let request = cpt::document::OpRequest { op: "replace-text", inputs: &inputs, output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let spec_pages = match pages {
                            Some(spec) => Some(cpt_document::ops::parse_page_spec(spec, cpt_document::ops::pdf_page_count(bytes[0])?)?),
                            None => None,
                        };
                        let (out_bytes, report) = cpt_document::ops::pdf_replace_text(bytes[0], &pairs, spec_pages.as_deref())?;
                        let mut detail = report.changed;
                        detail["warnings"] = json!(report.warnings);
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "watermark" => {
                    let input = positional.get(1).ok_or("cpt document pdf watermark needs an input file")?.to_string();
                    let text = text.ok_or("--text is required")?.to_string();
                    let font = font_path.ok_or("--font <ttf|otf> is required")?.to_string();
                    let output = need_out(&[])?;
                    let num = |v: Option<&str>, default: f32, name: &str| -> Result<f32, String> {
                        v.map(|s| s.parse::<f32>().map_err(|_| format!("{name} is a number"))).transpose().map(|x| x.unwrap_or(default))
                    };
                    let size = num(size, 48.0, "--size")?;
                    let opacity = num(opacity, 0.2, "--opacity")?;
                    let degrees = num(degrees, 45.0, "--degrees")?;
                    let inputs = [Path::new(&input), Path::new(&font)];
                    let request = cpt::document::OpRequest { op: "watermark", inputs: &inputs, output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let spec_pages = match pages {
                            Some(spec) => Some(cpt_document::ops::parse_page_spec(spec, cpt_document::ops::pdf_page_count(bytes[0])?)?),
                            None => None,
                        };
                        let (out_bytes, report) =
                            cpt_document::ops::pdf_watermark_text(bytes[0], &text, bytes[1], size, opacity, degrees, spec_pages.as_deref())?;
                        let mut detail = report.changed;
                        detail["warnings"] = json!(report.warnings);
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                "stamp" => {
                    let input = positional.get(1).ok_or("cpt document pdf stamp needs an input file")?.to_string();
                    let image = image_path.ok_or("--image <png> is required")?.to_string();
                    let output = need_out(&[])?;
                    // The stamp image is an input of the operation: it is read and logged too.
                    let inputs = [Path::new(&input), Path::new(&image)];
                    let num = |v: Option<&str>, default: f32| -> Result<f32, String> {
                        v.map(|s| s.parse::<f32>().map_err(|_| "coordinates are numbers".to_string())).transpose().map(|x| x.unwrap_or(default))
                    };
                    let (x, y, width, height) = (num(x, 36.0)?, num(y, 36.0)?, num(width, 144.0)?, num(height, 0.0)?);
                    let request = cpt::document::OpRequest { op: "stamp", inputs: &inputs, output: &output, force };
                    let receipt = cpt::document::run_op(&request, cwd, &who, move |bytes| {
                        let (pdf, png) = (bytes[0], bytes[1]);
                        let height = if height > 0.0 {
                            height
                        } else {
                            let (pw, ph) = cpt_document::ops::png_dimensions(png).ok_or("the stamp image is not a readable PNG")?;
                            width * ph as f32 / pw as f32
                        };
                        let spec_pages = match pages {
                            Some(spec) => Some(cpt_document::ops::parse_page_spec(spec, cpt_document::ops::pdf_page_count(pdf)?)?),
                            None => None,
                        };
                        let (out_bytes, report) = cpt_document::ops::pdf_stamp_png(pdf, png, x, y, width, height, spec_pages.as_deref())?;
                        Ok(cpt::document::OpResult { bytes: out_bytes, detail: report.changed })
                    })?;
                    print_json("", &cpt::document::receipt(receipt));
                }
                _ => return Err(usage_of(&["document", "pdf"])),
            }
        }
        _ => return Err(usage_of(&["document"])),
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt read|listen|watch|speak <file>` and `cpt generate image|video|music <prompt>`, with
/// `-o <file>`, `--engine <a,b>` and `--try first|chain|all`.
pub(crate) fn perceive_cmd(verb: &str, rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    let verb: cpt::perceive::Verb = verb.parse()?;
    let (mut file, mut out, mut engines, mut strategy) = (None, None, None, None);
    let (mut local_only, mut into) = (false, None);
    let (mut images_dir, mut ocr) = (None, false);
    let mut generation = cpt::perceive::GenerationOptions::default();
    let (mut submit, mut poll, mut resume) = (false, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().copied().ok_or(format!("{a} needs a value"));
        match *a {
            "-o" | "--out" => out = Some(val()?),
            "--engine" => engines = Some(val()?),
            "--try" => strategy = Some(val()?),
            "--source-video" if verb.generates() && generation.source_video.is_none() => generation.source_video = Some(PathBuf::from(val()?)),
            "--submit" if verb.generates() && !submit => submit = true,
            "--poll" if verb.generates() && poll.is_none() => poll = Some(val()?),
            "--resume" if verb.generates() && resume.is_none() => resume = Some(val()?),
            "--reference" if verb.generates() && generation.reference.is_none() => generation.reference = Some(PathBuf::from(val()?)),
            "--prefer" if verb.generates() => generation.prefer = val()?.parse()?,
            "--local" if verb.generates() => generation.local = true,
            "--max-estimate-microusd" if verb.generates() && generation.max_estimate_microusd.is_none() => {
                generation.max_estimate_microusd = Some(val()?.parse().map_err(|_| "expected a nonnegative integer in micro-USD")?);
            }
            // The answer is always JSON; --json is still taken, as before.
            "--json" => {}
            "--into" if verb == cpt::perceive::Verb::Read => into = Some(val()?),
            "--local" if verb == cpt::perceive::Verb::Read => local_only = true,
            "--images" if verb == cpt::perceive::Verb::Read => images_dir = Some(val()?),
            "--ocr" if verb == cpt::perceive::Verb::Read => ocr = true,
            w if !w.starts_with('-') && file.is_none() => file = Some(w),
            _ => return Err(usage_of(&[if verb.generates() { "generate" } else { verb.name() }])),
        }
    }
    let file = file.ok_or_else(|| usage_of(&[if verb.generates() { "generate" } else { verb.name() }]))?;
    generation.action = cpt::generation_jobs::Action::parse(submit, poll, resume)?;
    let pick = cpt::perceive::Pick::parse(engines, strategy)?;
    if verb.generates() && engines.is_some() && pick.engines.is_empty() {
        return Err("specify at least one engine".into());
    }
    let session = hook::session_for(env_session, cwd)?;
    let run = std::env::var("CPT_RUN").ok();
    let state = state_dir().ok_or("HOME is not set")?;
    let config = config_dir();
    let env = cpt::perceive::Env { config_dir: config.as_deref(), state_dir: &state };
    let who = who_for(session.as_ref(), run.as_deref());
    if let Some(path) = into {
        if images_dir.is_some() {
            return Err("cpt read --into and --images are separate extraction modes".into());
        }
        if !local_only || out.is_some() || env_session.is_some() || under_a_session() {
            return Err("cpt read --into requires --local and an operator process".into());
        }
        let receipt = cpt::perceive::read_local_into(Path::new(file), Path::new(path), cwd, &who, &env, &pick, &caller())?;
        print_json("cpt.document-artifact/1", &receipt);
        return Ok(ExitCode::SUCCESS);
    }
    let is_url = file.starts_with("https://") || file.starts_with("http://");
    if is_url && (verb != cpt::perceive::Verb::Read || out.is_some() || images_dir.is_some() || ocr || into.is_some() || local_only) {
        return Err("cpt read of a URL takes no -o/--images/--ocr/--into/--local (yet); fetch is read-only".into());
    }
    let mut a = if is_url {
        cpt::perceive::read_url(file, cwd, &who, &env)?
    } else if verb.generates() {
        cpt::perceive::generate(verb, Path::new(file), out.map(Path::new), cwd, &who, &env, &pick, generation)?
    } else if local_only {
        if env_session.is_some() || under_a_session() {
            return Err(cpt::CptError::people_only("cpt read --local is for an operator process"));
        }
        cpt::perceive::read_local(Path::new(file), cwd, &who, &env, &pick)?
    } else {
        cpt::perceive::act(verb, Path::new(file), out.map(Path::new), cwd, &who, &env, &pick)?
    };
    if ocr {
        cpt::perceive::apply_read_ocr(&mut a, Path::new(file), &who, &env)?;
    }
    if let Some(dir) = images_dir {
        let written = cpt::perceive::write_extracted_images(Path::new(file), Path::new(dir), cwd, &who)?;
        if let Some(first) = a.results.first_mut() {
            first.extracted_images = written;
        }
    }
    // Always the JSON answer (the text is in results[].text): one shape for every caller.
    for f in &a.failed {
        eprintln!("cpt: engine {} failed: {}", f.engine, f.why);
    }
    print_json("cpt.act/1", &serde_json::to_value(&a).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}
