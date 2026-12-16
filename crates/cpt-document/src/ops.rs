//! Document write operations as pure bytes-to-bytes transformations. Nothing here
//! touches the file system or the network: the caller (cpt) owns input/output
//! governance, audit and atomic writes. Every output is a complete document —
//! partial writes are impossible by construction.

pub(crate) mod overlay;
pub use overlay::{Stamp, Watermark};

use pdf_oxide::editor::DocumentEditor;
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// Largest document a write operation loads into memory.
pub const MAX_OP_INPUT_BYTES: usize = 256 * 1024 * 1024;

/// What a write operation did, beyond the bytes it produced.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpReport {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Replacements, pages, cells — what the operation says it changed.
    pub changed: serde_json::Value,
}

fn open_editor(bytes: &[u8]) -> Result<DocumentEditor, String> {
    let editor = DocumentEditor::from_bytes(bytes.to_vec()).map_err(|e| format!("input is not a readable PDF: {e}"))?;
    if editor.source().is_encrypted() && !editor.source().is_authenticated() {
        return Err("the pdf is password-protected. Ask the owner for a decrypted copy and transform that.".into());
    }
    Ok(editor)
}

/// Pages a 1-based spec names: `1-3,5`. Every page must exist in `page_count`.
pub fn parse_page_spec(spec: &str, page_count: usize) -> Result<Vec<usize>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<usize>().ok(), b.trim().parse::<usize>().ok()),
            None => (part.parse::<usize>().ok(), part.parse::<usize>().ok()),
        };
        let (Some(from), Some(to)) = (from, to) else {
            return Err(format!("bad page spec {part:?}: use 1-based pages like 1-3,5"));
        };
        if from == 0 || to == 0 || from > to {
            return Err(format!("bad page range {part:?}: pages are 1-based and a range is low-high"));
        }
        if to > page_count {
            return Err(format!("page {to} does not exist (document has {page_count} pages)"));
        }
        for page in from..=to {
            let zero = page - 1;
            if seen.insert(zero) {
                out.push(zero);
            }
        }
    }
    if out.is_empty() {
        return Err("the page spec names no pages".into());
    }
    Ok(out)
}

/// The PDF's page count, for validating a page spec before transforming.
pub fn pdf_page_count(bytes: &[u8]) -> Result<usize, String> {
    let mut editor = open_editor(bytes)?;
    pdf_oxide::editor::EditableDocument::page_count(&mut editor).map_err(|e| e.to_string())
}

/// Resolve a page range only when supplied. None means all pages.
pub fn pdf_pages(input: &[u8], spec: Option<&str>) -> Result<Option<Vec<usize>>, String> {
    spec.map(|spec| parse_page_spec(spec, pdf_page_count(input)?)).transpose()
}

/// The pages of the document, in an order the caller gives: extract keeps exactly
/// the spec's pages in the spec's order; delete keeps everything else in order;
/// reorder needs every page exactly once.
pub fn pdf_select(input: &[u8], pages: &[usize], what: &str) -> Result<(Vec<u8>, OpReport), String> {
    let mut editor = open_editor(input)?;
    let count = pdf_oxide::editor::EditableDocument::page_count(&mut editor).map_err(|e| e.to_string())?;
    match what {
        "reorder" => {
            let mut sorted = pages.to_vec();
            sorted.sort_unstable();
            if sorted != (0..count).collect::<Vec<_>>() {
                return Err(format!("reorder needs every page exactly once (document has {count} pages)"));
            }
        }
        "extract" => {}
        other => return Err(format!("unknown selection {other}")),
    }
    let bytes = editor.extract_pages_to_bytes(pages).map_err(|e| format!("extract: {e}"))?;
    Ok((
        bytes,
        OpReport { changed: serde_json::json!({ "pages": pages.iter().map(|p| p + 1).collect::<Vec<_>>(), "page_count": pages.len() }), ..Default::default() },
    ))
}

pub fn pdf_delete(input: &[u8], pages: &[usize]) -> Result<(Vec<u8>, OpReport), String> {
    let count = pdf_page_count(input)?;
    let keep: Vec<usize> = (0..count).filter(|p| !pages.contains(p)).collect();
    if keep.is_empty() {
        return Err("deleting those pages would leave an empty document".into());
    }
    let (bytes, _) = pdf_select(input, &keep, "extract")?;
    Ok((
        bytes,
        OpReport { changed: serde_json::json!({ "deleted": pages.iter().map(|p| p + 1).collect::<Vec<_>>(), "page_count": keep.len() }), ..Default::default() },
    ))
}

pub fn pdf_rotate(input: &[u8], degrees: i32, pages: Option<&[usize]>) -> Result<(Vec<u8>, OpReport), String> {
    if degrees % 90 != 0 {
        return Err("rotation must be a multiple of 90 degrees".into());
    }
    let mut editor = open_editor(input)?;
    match pages {
        None => editor.rotate_all_pages(degrees).map_err(|e| e.to_string())?,
        Some(pages) => {
            for &page in pages {
                editor.rotate_page_by(page, degrees).map_err(|e| format!("page {}: {e}", page + 1))?;
            }
        }
    }
    let bytes = editor.save_to_bytes().map_err(|e| e.to_string())?;
    Ok((
        bytes,
        OpReport {
            changed: serde_json::json!({ "degrees": degrees, "pages": pages.map(|p| p.iter().map(|x| x + 1).collect::<Vec<_>>()) }),
            ..Default::default()
        },
    ))
}

pub fn pdf_merge(inputs: &[&[u8]]) -> Result<(Vec<u8>, OpReport), String> {
    if inputs.len() < 2 {
        return Err("merge needs at least two input documents".into());
    }
    let mut editor = open_editor(inputs[0])?;
    let mut added = 0usize;
    for input in &inputs[1..] {
        added += editor.merge_from_bytes(input).map_err(|e| format!("merge input: {e}"))?;
    }
    let bytes = editor.save_to_bytes().map_err(|e| e.to_string())?;
    Ok((bytes, OpReport { changed: serde_json::json!({ "documents": inputs.len(), "pages_added": added }), ..Default::default() }))
}

/// Set document info fields. Keys: title, author, subject, keywords, creator, producer.
pub fn pdf_metadata(input: &[u8], sets: &[(String, String)]) -> Result<(Vec<u8>, OpReport), String> {
    if sets.is_empty() {
        return Err("no metadata fields to set".into());
    }
    let mut editor = open_editor(input)?;
    let mut keys = Vec::new();
    for (key, value) in sets {
        match key.as_str() {
            "title" => editor.set_title(value),
            "author" => editor.set_author(value),
            "subject" => editor.set_subject(value),
            "keywords" => editor.set_keywords(value),
            "producer" => editor.set_producer(value),
            other => return Err(format!("unknown metadata field {other:?} (title, author, subject, keywords, producer)")),
        }
        keys.push(key.clone());
    }
    let bytes = editor.save_to_bytes().map_err(|e| e.to_string())?;
    Ok((bytes, OpReport { changed: serde_json::json!({ "fields": keys }), ..Default::default() }))
}

/// Replace text in every `<a:t>`/`<w:t>` of a pptx/docx. Returns bytes and the
/// number of replacements. `find` may not be empty — an empty pattern would
/// rewrite every run boundary.
pub fn office_replace_text(input: &[u8], format: &str, pairs: &[(String, String)]) -> Result<(Vec<u8>, OpReport), String> {
    if pairs.is_empty() {
        return Err("no replacements given".into());
    }
    if pairs.iter().any(|(find, _)| find.is_empty()) {
        return Err("a replacement's find text may not be empty".into());
    }
    let mut total = 0usize;
    let mut cursor = Cursor::new(Vec::new());
    match format {
        "pptx" => {
            let mut doc = office_oxide::pptx::edit::EditablePptx::from_reader(Cursor::new(input)).map_err(|e| format!("input is not a readable pptx: {e}"))?;
            for (find, replace) in pairs {
                total += doc.replace_text(find, replace);
            }
            doc.write_to(&mut cursor).map_err(|e| e.to_string())?;
        }
        "docx" => {
            let mut doc = office_oxide::docx::edit::EditableDocx::from_reader(Cursor::new(input)).map_err(|e| format!("input is not a readable docx: {e}"))?;
            for (find, replace) in pairs {
                total += doc.replace_text(find, replace);
            }
            doc.write_to(&mut cursor).map_err(|e| e.to_string())?;
        }
        other => return Err(format!("text replacement is implemented for pptx and docx, not {other}")),
    }
    if total == 0 {
        return Err("the find text did not occur in the document — nothing written".into());
    }
    Ok((cursor.into_inner(), OpReport { changed: serde_json::json!({ "replacements": total }), ..Default::default() }))
}

/// One xlsx cell write: sheet is 1-based as people see it, the cell its A1 reference.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSet {
    pub sheet: usize,
    pub cell: String,
    pub value: String,
}

pub fn xlsx_set_cells(input: &[u8], sets: &[CellSet]) -> Result<(Vec<u8>, OpReport), String> {
    if sets.is_empty() {
        return Err("no cells to set".into());
    }
    let mut doc = office_oxide::xlsx::edit::EditableXlsx::from_reader(Cursor::new(input)).map_err(|e| format!("input is not a readable xlsx: {e}"))?;
    for set in sets {
        if set.sheet == 0 {
            return Err("sheets are 1-based".into());
        }
        let value = if let Ok(number) = set.value.parse::<f64>() {
            office_oxide::xlsx::edit::CellValue::Number(number)
        } else if set.value.eq_ignore_ascii_case("true") || set.value.eq_ignore_ascii_case("false") {
            office_oxide::xlsx::edit::CellValue::Boolean(set.value.eq_ignore_ascii_case("true"))
        } else {
            office_oxide::xlsx::edit::CellValue::String(set.value.clone())
        };
        doc.set_cell(set.sheet - 1, &set.cell, value).map_err(|e| format!("sheet {} cell {}: {e}", set.sheet, set.cell))?;
    }
    let mut cursor = Cursor::new(Vec::new());
    doc.write_to(&mut cursor).map_err(|e| e.to_string())?;
    Ok((cursor.into_inner(), OpReport { changed: serde_json::json!({ "cells": sets.len() }), ..Default::default() }))
}

/// The format a write operation supports for `path`'s extension.
pub fn patchable_format(ext: &str) -> Option<&'static str> {
    match ext {
        "pptx" => Some("pptx"),
        "docx" => Some("docx"),
        "xlsx" | "xlsm" => Some("xlsx"),
        _ => None,
    }
}
/// Interpret the CLI slide specification in presentation order.
pub fn pptx_filter(input: &[u8], spec: &str) -> Result<(Vec<u8>, OpReport), String> {
    let slides = parse_page_spec(spec, pptx_slide_count(input)?)?;
    let one_based: Vec<_> = slides.into_iter().map(|i| i + 1).collect();
    pptx_remove_slides(input, &one_based)
}

/// Remove slides (1-based, presentation order) from a pptx — the parts, relationships
/// and content-type overrides go with them, so a removed slide's bytes do not survive.
pub fn pptx_remove_slides(input: &[u8], slides: &[usize]) -> Result<(Vec<u8>, OpReport), String> {
    let (bytes, remaining) = crate::pptx_filter::pptx_remove_slides(input, slides)?;
    Ok((bytes, OpReport { changed: serde_json::json!({ "removed": slides, "slides": remaining }), ..Default::default() }))
}

/// Overlay a PNG on pdf pages at (x, y) in points from the bottom-left, `width`/`height`
/// in points. `pages` is 0-based; None stamps every page. The stamp is appended as
/// an incremental update, so original page content bytes are preserved.
pub fn pdf_stamp_png(input: &[u8], png: &[u8], x: f32, y: f32, width: f32, height: f32, pages: Option<&[usize]>) -> Result<(Vec<u8>, OpReport), String> {
    crate::pdf_lowlevel::pdf_stamp_png_lowlevel(input, png, x, y, width, height, overlay::Pages::Indices(pages))
}

/// The dimensions of a PNG, for aspect-preserving stamp placement.
pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 33 || !crate::Raster::Png.matches(png) {
        return None;
    }
    let ihdr_len = u32::from_be_bytes([png[8], png[9], png[10], png[11]]);
    if ihdr_len != 13 || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    (width > 0 && height > 0).then_some((width, height))
}
/// The slide count of a pptx in bytes, for validating a slide spec before transforming.
pub fn pptx_slide_count(input: &[u8]) -> Result<usize, String> {
    // One slide section per slide in the reader; reuse the package scan so corrupt
    // input errors here rather than mid-transform.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(input)).map_err(|e| format!("input is not a readable zip package: {e}"))?;
    let mut presentation = None;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.name().map_err(|e| e.to_string())? == "ppt/presentation.xml" {
            let bytes = cpt_client::files::read_at_most(entry, 16 << 20).map_err(|e| e.to_string())?;
            let text = String::from_utf8(bytes).map_err(|_| "ppt/presentation.xml is not UTF-8".to_owned())?;
            presentation = Some(text);
            break;
        }
    }
    let presentation = presentation.ok_or("no ppt/presentation.xml — not a pptx")?;
    Ok(presentation.matches("<p:sldId ").count())
}
/// Encrypt a PDF with AES-256. `user_password` is the open password; when empty
/// the file opens freely but permissions are owner-locked. Password-protected
/// input cannot be re-keyed — decrypt a copy first.
pub fn pdf_encrypt(input: &[u8], user_password: &str, owner_password: &str) -> Result<(Vec<u8>, OpReport), String> {
    if input.len() > MAX_OP_INPUT_BYTES {
        return Err("input is larger than the operation cap".into());
    }
    if user_password.is_empty() && owner_password.is_empty() {
        return Err("encrypt needs at least one of the passwords to be non-empty".into());
    }
    let mut editor = pdf_oxide::editor::DocumentEditor::from_bytes(input.to_vec()).map_err(|e| format!("cannot open the input PDF: {e}"))?;
    let owner = if owner_password.is_empty() { user_password } else { owner_password };
    let config = pdf_oxide::editor::EncryptionConfig::new(user_password, owner);
    let bytes =
        editor.save_to_bytes_with_options(pdf_oxide::editor::SaveOptions::with_encryption(config)).map_err(|e| format!("encrypting the PDF failed: {e}"))?;
    Ok((
        bytes,
        OpReport {
            changed: serde_json::json!({ "operation": "encrypt", "algorithm": "AES-256", "open_password": !user_password.is_empty() }),
            ..Default::default()
        },
    ))
}

/// Remove encryption from a PDF. Owner-locked files with an empty open
/// password work without a password; an open-password file needs `password`.
pub fn pdf_decrypt(input: &[u8]) -> Result<(Vec<u8>, OpReport), String> {
    pdf_decrypt_with_password(input, None)
}

pub fn pdf_decrypt_with_password(input: &[u8], password: Option<&str>) -> Result<(Vec<u8>, OpReport), String> {
    if input.len() > MAX_OP_INPUT_BYTES {
        return Err("input is larger than the operation cap".into());
    }
    let source = pdf_oxide::PdfDocument::from_bytes(input.to_vec()).map_err(|e| format!("cannot open the input PDF: {e}"))?;
    if source.is_encrypted() && !source.is_authenticated() {
        let Some(password) = password else {
            return Err("the PDF has an open password — pass --password or set CPT_DOCUMENT_PASSWORD".into());
        };
        let authenticated = source.authenticate(password.as_bytes()).map_err(|e| format!("cannot authenticate the PDF: {e}"))?;
        if !authenticated {
            return Err("the PDF password is incorrect".into());
        }
    }
    let mut editor = pdf_oxide::editor::DocumentEditor::from_document(source).map_err(|e| format!("cannot open the input PDF for rewriting: {e}"))?;
    let bytes = editor.save_to_bytes().map_err(|e| format!("saving the decrypted PDF failed: {e}"))?;
    Ok((bytes, OpReport { changed: serde_json::json!({ "operation": "decrypt" }), ..Default::default() }))
}

/// Limited in-place PDF text replacement. See the module documentation for the
/// span and encoding limits; failures happen before any output is produced.
pub fn pdf_replace_text(input: &[u8], pairs: &[(String, String)], pages: Option<&[usize]>) -> Result<(Vec<u8>, OpReport), String> {
    crate::pdf_edit::pdf_replace_text(input, pairs, pages)
}

/// Vector-outline text watermark using a caller-supplied TTF/OTF font. The watermark
/// is centered on selected pages and rotated counterclockwise by `degrees`.
pub fn pdf_watermark_text(
    input: &[u8],
    text: &str,
    font: &[u8],
    size: f32,
    opacity: f32,
    degrees: f32,
    pages: Option<&[usize]>,
) -> Result<(Vec<u8>, OpReport), String> {
    crate::pdf_edit::pdf_watermark_text(input, text, font, size, opacity, degrees, overlay::Pages::Indices(pages))
}
