use crate::model::{DocumentRead, DocumentSection, ReadOutput};
use std::path::Path;

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn elements(xml: &str, tag: &str) -> Vec<String> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !after.starts_with('>') && !after.starts_with(' ') {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(unescape(&body[..end]));
        rest = &body[end..];
    }
    out
}

fn entries(path: &Path) -> Result<Vec<(String, String)>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{} is not a readable zip package: {e}", path.display()))?;
    let mut out = Vec::new();
    let mut remaining = crate::ops::MAX_OP_INPUT_BYTES;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if !(name.starts_with("ppt/slides/slide") || name.starts_with("xl/worksheets/sheet") || name == "xl/sharedStrings.xml") || !name.ends_with(".xml") {
            continue;
        }
        let limit = remaining.min(16 * 1024 * 1024);
        let data = cpt_client::files::read_at_most(entry, limit as u64).map_err(|e| {
            if cpt_client::files::too_large(&e).is_some() {
                format!("{name}: OOXML text exceeds the fallback reader limit. Split the document into smaller parts")
            } else {
                format!("{name}: {e}")
            }
        })?;
        remaining -= data.len();
        out.push((name, String::from_utf8_lossy(&data).into_owned()));
    }
    Ok(out)
}

fn numbered<'a>(entries: &'a [(String, String)], prefix: &str) -> Vec<(usize, &'a str)> {
    let mut out: Vec<(usize, &str)> = entries
        .iter()
        .filter_map(|(name, data)| {
            let number = name.strip_prefix(prefix)?.strip_suffix(".xml")?.parse().ok()?;
            Some((number, data.as_str()))
        })
        .collect();
    out.sort();
    out
}

/// Best-effort reader for the minimal/incomplete OOXML zip packages cpt's
/// original internal reader accepted. Real malformed packages still fail in
/// office_oxide first; this path is explicitly marked as incomplete.
pub fn read_incomplete_ooxml(path: &Path, ext: &str) -> Result<ReadOutput, String> {
    read_parts(path, ext, false)
}

pub(super) fn legacy_text(path: &Path) -> Result<String, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    read_parts(path, &ext, true).map(|r| r.markdown)
}

fn read_parts(path: &Path, ext: &str, contiguous: bool) -> Result<ReadOutput, String> {
    let entries = entries(path)?;
    let mut markdown = String::new();
    let mut result = DocumentRead::new(ext);
    result.warnings.push("office package is incomplete; text extracted best-effort".into());
    if ext == "pptx" {
        let slides = numbered(&entries, "ppt/slides/slide");
        if slides.is_empty() {
            return Err("incomplete pptx has no slide parts".into());
        }
        for (index, (number, xml)) in slides.into_iter().enumerate() {
            let position = if contiguous { index + 1 } else { number };
            markdown.push_str(&format!("## slide {position}\n"));
            for para in xml.split("</a:p>") {
                let line: String = elements(para, "a:t").concat();
                if !line.trim().is_empty() {
                    markdown.push_str(line.trim());
                    markdown.push('\n');
                }
            }
            result.sections.push(DocumentSection { kind: "slide".into(), index: position, title: None, hidden: false, has_notes: false });
        }
    } else if matches!(ext, "xlsx" | "xlsm") {
        let shared_xml = entries.iter().find(|(name, _)| name == "xl/sharedStrings.xml").map(|(_, data)| data.as_str()).unwrap_or("");
        let shared: Vec<String> = shared_xml.split("</si>").map(|si| elements(si, "t").concat()).collect();
        let sheets = numbered(&entries, "xl/worksheets/sheet");
        if sheets.is_empty() {
            return Err("incomplete xlsx has no worksheet parts".into());
        }
        for (index, (number, xml)) in sheets.into_iter().enumerate() {
            let position = if contiguous { index + 1 } else { number };
            markdown.push_str(&format!("## sheet {position}\n"));
            for row in xml.split("</row>") {
                let mut cells = Vec::new();
                for c in row.split("<c ").skip(1) {
                    let head = &c[..c.find('>').unwrap_or(c.len())];
                    let v = elements(c, "v").concat();
                    let text = if head.contains("t=\"s\"") {
                        v.parse::<usize>().ok().and_then(|n| shared.get(n).cloned()).unwrap_or_default()
                    } else if head.contains("t=\"inlineStr\"") {
                        elements(c, "t").concat()
                    } else {
                        v
                    };
                    cells.push(text);
                }
                if cells.iter().any(|c| !c.is_empty()) {
                    markdown.push_str(&cells.join("\t"));
                    markdown.push('\n');
                }
            }
            result.sections.push(DocumentSection { kind: "sheet".into(), index: position, title: None, hidden: false, has_notes: false });
        }
    } else {
        return Err(format!("no incomplete-package fallback for .{ext}"));
    }
    Ok(ReadOutput { markdown, document: result })
}
