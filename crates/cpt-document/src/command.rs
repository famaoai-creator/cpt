//! Format-specific write syntax and pure transforms. The host supplies all file access.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub struct OpRequest<'a> {
    pub op: &'a str,
    pub inputs: &'a [&'a Path],
    pub output: &'a Path,
    pub force: bool,
}

/// What an operation needs written, beyond its bytes: the op-specific detail of the
/// receipt (pages, replacements, cells).
pub struct OpResult {
    pub bytes: Vec<u8>,
    pub detail: Value,
}

pub trait Host {
    type Error: From<String> + From<&'static str>;
    /// Optional operator-provided fallback for encrypted PDFs.
    fn document_password(&self) -> Option<String> {
        None
    }
    fn usage(&self, words: &[&str]) -> Self::Error;
    fn run(&self, request: &OpRequest, transform: impl FnOnce(&[&[u8]]) -> Result<OpResult, String>) -> Result<Value, Self::Error>;
}

pub fn write<H: Host>(host: &H, rest: &[&str], cwd: &Path) -> Result<Value, H::Error> {
    let Some((_, args)) = rest.split_first() else { return Err(host.usage(&["document"])) };
    let mut positional: Vec<&str> = Vec::new();
    let mut out: Option<&str> = None;
    let mut pages: Option<&str> = None;
    let mut degrees: Option<&str> = None;
    let mut force = false;
    let mut flags = Vec::new();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut cells: Vec<crate::ops::CellSet> = Vec::new();
    let mut sets: Vec<(String, String)> = Vec::new();
    let (mut image_path, mut slides_spec, mut font_path, mut to_target) = (None, None, None, None);
    let (mut password, mut owner_password) = (None, None);
    let (mut x, mut y, mut width, mut height) = (None, None, None, None);
    let (mut text, mut size, mut opacity) = (None, None, None);
    // pdf's sub-operation is positional too (extract/rotate/...).
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if rest[0] == "pdf" && a.starts_with('-') {
            flags.push(*a);
        }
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
                cells.push(crate::ops::CellSet { sheet, cell: cell.to_string(), value: value.to_string() });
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
            _ => return Err(host.usage(&["document"])),
        }
    }

    let need_out = || -> Result<PathBuf, String> { Ok(cwd.join(out.ok_or("the operation needs an output file (-o)")?)) };

    match rest[0] {
        "pptx" => {
            let sub = positional.first().copied().ok_or_else(|| host.usage(&["document", "pptx"]))?;
            if sub != "filter" {
                return Err(host.usage(&["document", "pptx"]));
            }
            let input = positional.get(1).ok_or("cpt document pptx filter needs an input file")?.to_string();
            let spec = slides_spec.ok_or("--remove 2,4 names the slides to remove (1-based, presentation order)")?;
            let output = need_out()?;
            let inputs = [Path::new(&input)];
            let request = OpRequest { op: "pptx-filter", inputs: &[inputs[0]], output: &output, force };
            host.run(&request, move |bytes| {
                let (out_bytes, report) = crate::ops::pptx_filter(bytes[0], spec)?;
                Ok(OpResult { bytes: out_bytes, detail: report.changed })
            })
        }
        "render" => {
            let input = positional.first().ok_or("cpt document render needs a markdown input file")?.to_string();
            let to = to_target.map(str::to_string);
            let output = need_out()?;
            let target = crate::RenderTarget::parse(to.as_deref().ok_or("--to pptx|docx|xlsx|pdf is required")?)?;
            // The markdown source is the input; a font, when given, is an audited input too.
            let inputs_vec: Vec<&Path> = if let Some(f) = font_path { vec![Path::new(&input), Path::new(f)] } else { vec![Path::new(&input)] };
            let is_design = Path::new(&input).extension().and_then(|x| x.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let request = OpRequest { op: "render", inputs: &inputs_vec, output: &output, force };
            host.run(&request, move |bytes| {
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
                    let design = crate::parse_design(&markdown)?;
                    crate::render_design(&design, target, &fonts)?
                } else {
                    crate::render_markdown(&markdown, target, &fonts)?
                };
                Ok(OpResult {
                    bytes: out,
                    detail: serde_json::json!({ "target": target.extension(), "input": if is_design { "design" } else { "markdown" }, "notes": report.notes }),
                })
            })
        }
        "patch" => {
            let input = positional.first().ok_or_else(|| host.usage(&["document"]))?.to_string();
            let output = need_out()?;
            let ext = Path::new(&input).extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            let format = crate::ops::patchable_format(&ext).ok_or_else(|| format!("patch works on pptx/docx/xlsx, not .{ext}"))?;
            if format == "xlsx" && (!pairs.is_empty() || cells.is_empty()) {
                return Err("patching an xlsx takes --set-cell sheet:cell=value".into());
            }
            if format != "xlsx" && (!cells.is_empty() || pairs.is_empty()) {
                return Err("patching a pptx/docx takes --replace find=replace".into());
            }
            let inputs = [Path::new(&input)];
            let format = format.to_string();
            let request = OpRequest { op: "patch", inputs: &[inputs[0]], output: &output, force };
            host.run(&request, move |bytes| {
                let (out_bytes, report) =
                    if format == "xlsx" { crate::ops::xlsx_set_cells(bytes[0], &cells)? } else { crate::ops::office_replace_text(bytes[0], &format, &pairs)? };
                Ok(OpResult { bytes: out_bytes, detail: report.changed })
            })
        }
        "pdf" => {
            let sub = positional.first().copied().ok_or_else(|| host.usage(&["document", "pdf"]))?;
            if matches!(sub, "stamp" | "watermark") {
                if positional.len() != 2 {
                    return Err(format!("cpt document pdf {sub} needs exactly one input PDF").into());
                }
                let mut seen = std::collections::HashSet::new();
                for flag in flags {
                    let flag = if flag == "-o" { "--out" } else { flag };
                    let common = matches!(flag, "--out" | "--force" | "--pages");
                    let supported = if sub == "stamp" {
                        matches!(flag, "--image" | "--x" | "--y" | "--width" | "--height")
                    } else {
                        matches!(flag, "--font" | "--text" | "--size" | "--opacity" | "--degrees")
                    };
                    if !common && !supported {
                        return Err(format!("pdf {sub} does not support {flag}").into());
                    }
                    if !seen.insert(flag) {
                        return Err(format!("pdf {sub}: specify {flag} only once").into());
                    }
                }
            }
            match sub {
                "extract" | "delete" | "reorder" => {
                    let input = positional.get(1).ok_or("cpt document pdf needs an input file")?.to_string();
                    let spec = pages.ok_or("--pages 1-3,5 names what the operation keeps, drops or orders")?;
                    let output = need_out()?;
                    let op = sub.to_string();
                    let is_delete = op == "delete";
                    let what: &'static str = if op == "reorder" { "reorder" } else { "extract" };
                    let inputs = [Path::new(&input)];
                    let request = OpRequest { op: &op, inputs: &[inputs[0]], output: &output, force };
                    host.run(&request, move |bytes| {
                        let count = crate::ops::pdf_page_count(bytes[0])?;
                        let spec_pages = crate::ops::parse_page_spec(spec, count)?;
                        let (out_bytes, report) =
                            if is_delete { crate::ops::pdf_delete(bytes[0], &spec_pages)? } else { crate::ops::pdf_select(bytes[0], &spec_pages, what)? };
                        Ok(OpResult { bytes: out_bytes, detail: report.changed })
                    })
                }
                "rotate" => {
                    let input = positional.get(1).ok_or("cpt document pdf rotate needs an input file")?.to_string();
                    let degrees: i32 = degrees.ok_or("--degrees 90|180|270")?.parse().map_err(|_| "--degrees is a number".to_string())?;
                    let output = need_out()?;
                    let inputs = [Path::new(&input)];
                    let request = OpRequest { op: "rotate", inputs: &[inputs[0]], output: &output, force };
                    host.run(&request, move |bytes| {
                        let spec_pages = crate::ops::pdf_pages(bytes[0], pages)?;
                        let (out_bytes, report) = crate::ops::pdf_rotate(bytes[0], degrees, spec_pages.as_deref())?;
                        Ok(OpResult { bytes: out_bytes, detail: report.changed })
                    })
                }
                "merge" => {
                    let files: Vec<PathBuf> = positional[1..].iter().map(PathBuf::from).collect();
                    if files.len() < 2 {
                        return Err("cpt document pdf merge needs at least two input files".into());
                    }
                    let output = need_out()?;
                    let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
                    let request = OpRequest { op: "merge", inputs: &refs, output: &output, force };
                    host.run(&request, move |bytes| {
                        let inputs: Vec<&[u8]> = bytes.to_vec();
                        let (out_bytes, report) = crate::ops::pdf_merge(&inputs)?;
                        Ok(OpResult { bytes: out_bytes, detail: report.changed })
                    })
                }
                "metadata" => {
                    let input = positional.get(1).ok_or("cpt document pdf metadata needs an input file")?.to_string();
                    if sets.is_empty() {
                        return Err("pdf metadata takes --set title=... (author, subject, keywords, producer)".into());
                    }
                    let output = need_out()?;
                    let inputs = [Path::new(&input)];
                    let request = OpRequest { op: "metadata", inputs: &[inputs[0]], output: &output, force };
                    host.run(&request, move |bytes| {
                        let (out_bytes, report) = crate::ops::pdf_metadata(bytes[0], &sets)?;
                        Ok(OpResult { bytes: out_bytes, detail: report.changed })
                    })
                }
                "encrypt" | "decrypt" => {
                    let input = positional.get(1).ok_or("the operation needs an input file")?.to_string();
                    let output = need_out()?;
                    let inputs = [Path::new(&input)];
                    let encrypting = sub == "encrypt";
                    let request = OpRequest { op: sub, inputs: &inputs, output: &output, force };
                    host.run(&request, move |bytes| {
                        let (out_bytes, report) = if encrypting {
                            let user = password
                                .map(str::to_string)
                                .or_else(|| host.document_password())
                                .ok_or("pdf encrypt needs --password or CPT_DOCUMENT_PASSWORD (the env var keeps the password out of the process list)")?;
                            crate::ops::pdf_encrypt(bytes[0], &user, owner_password.unwrap_or(""))?
                        } else {
                            let user = password.map(str::to_string).or_else(|| host.document_password());
                            crate::ops::pdf_decrypt_with_password(bytes[0], user.as_deref())?
                        };
                        Ok(OpResult { bytes: out_bytes, detail: report.changed })
                    })
                }
                "replace-text" => {
                    let input = positional.get(1).ok_or("cpt document pdf replace-text needs an input file")?.to_string();
                    if pairs.is_empty() {
                        return Err("pdf replace-text takes --replace find=replace".into());
                    }
                    let output = need_out()?;
                    let inputs = [Path::new(&input)];
                    let request = OpRequest { op: "replace-text", inputs: &inputs, output: &output, force };
                    host.run(&request, move |bytes| {
                        let spec_pages = crate::ops::pdf_pages(bytes[0], pages)?;
                        let (out_bytes, report) = crate::ops::pdf_replace_text(bytes[0], &pairs, spec_pages.as_deref())?;
                        let mut detail = report.changed;
                        detail["warnings"] = json!(report.warnings);
                        Ok(OpResult { bytes: out_bytes, detail })
                    })
                }
                "watermark" => {
                    let input = positional.get(1).ok_or("cpt document pdf watermark needs an input file")?.to_string();
                    let watermark = crate::ops::Watermark::parse(text.ok_or("--text is required")?, size, opacity, degrees)?;
                    let font = font_path.ok_or("--font <ttf|otf> is required")?;
                    let output = need_out()?;
                    let inputs = [Path::new(&input), Path::new(font)];
                    let request = OpRequest { op: "watermark", inputs: &inputs, output: &output, force };
                    host.run(&request, move |bytes| {
                        let (out_bytes, report) = watermark.apply(bytes[0], bytes[1], pages)?;
                        let mut detail = report.changed;
                        detail["warnings"] = json!(report.warnings);
                        Ok(OpResult { bytes: out_bytes, detail })
                    })
                }
                "stamp" => {
                    let input = positional.get(1).ok_or("cpt document pdf stamp needs an input file")?.to_string();
                    let image = image_path.ok_or("--image <png> is required")?.to_string();
                    let output = need_out()?;
                    // The stamp image is an input of the operation: it is read and logged too.
                    let inputs = [Path::new(&input), Path::new(&image)];
                    let stamp = crate::ops::Stamp::parse(x, y, width, height)?;
                    let request = OpRequest { op: "stamp", inputs: &inputs, output: &output, force };
                    host.run(&request, move |bytes| {
                        let (out_bytes, report) = stamp.apply(bytes[0], bytes[1], pages)?;
                        let mut detail = report.changed;
                        detail["warnings"] = json!(report.warnings);
                        Ok(OpResult { bytes: out_bytes, detail })
                    })
                }
                _ => Err(host.usage(&["document", "pdf"])),
            }
        }
        _ => Err(host.usage(&["document"])),
    }
}
