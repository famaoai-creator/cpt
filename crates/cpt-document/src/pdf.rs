use crate::model::{DocumentImage, DocumentOcr, DocumentRead, DocumentSection, DocumentTable, ReadOutput};
use crate::{OcrCallback, OcrImage, MAX_OCR_IMAGES};
use crate::render::markdown_table;
use pdf_oxide::annotations::LinkAction;
use pdf_oxide::converters::ConversionOptions;
use pdf_oxide::editor::{DocumentEditor, EditableDocument, FormFieldValue};
use pdf_oxide::outline::{Destination, OutlineItem};
use std::path::Path;

const MAX_PDF_PAGES: usize = 1_000;
const MAX_PDF_IMAGES: usize = 500;
const MAX_PDF_MARKDOWN_BYTES: usize = 2 * 1024 * 1024;

const PASSWORD_ERROR: &str =
    "the pdf is password-protected. Ask the owner for a decrypted copy (remove the open/user password) and read that.";

fn clean_pdf_title(title: Option<String>) -> Option<String> {
    let title = title?.trim().to_string();
    if title.is_empty() || matches!(title.as_str(), "PDF Specification" | "Kyberion PDF") {
        None
    } else {
        Some(title)
    }
}

fn with_leading_title(markdown: String, title: Option<&str>) -> String {
    let Some(title) = title else { return markdown };
    let normalize = |value: &str| value.split_whitespace().collect::<String>();
    let duplicate = markdown
        .lines()
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .is_some_and(|h1| normalize(h1) == normalize(title));
    if duplicate {
        return markdown;
    }
    format!("# {title}\n\n{}", markdown.trim_end())
}

/// Ratio of decoded text that is raw-byte garbage: C0/C1 control characters
/// plus the Latin-1 supplement band. Ported from Kyberion's unreadable-text
/// heuristic for subset CID fonts without a Unicode cmap.
fn is_unmappable_text_layer(text: &str) -> bool {
    let mut non_space = 0usize;
    let mut control = 0usize;
    let mut latin1 = 0usize;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        non_space += 1;
        let cp = ch as u32;
        if cp < 0x20 || (0x7f..=0x9f).contains(&cp) {
            control += 1;
        } else if (0xa0..=0xff).contains(&cp) {
            latin1 += 1;
        }
    }
    if non_space == 0 {
        return false;
    }
    control as f64 / non_space as f64 > 0.02 || (control + latin1) as f64 / non_space as f64 > 0.3
}

fn push_outline(items: &[OutlineItem], depth: usize, out: &mut String) {
    for item in items {
        out.push_str(&"  ".repeat(depth));
        out.push_str("- ");
        out.push_str(&item.title);
        if let Some(dest) = &item.dest {
            match dest {
                Destination::PageIndex(page) => out.push_str(&format!(" (page {})", page + 1)),
                Destination::Named(name) if !name.is_empty() => out.push_str(&format!(" ({name})")),
                _ => {}
            }
        }
        out.push('\n');
        push_outline(&item.children, depth + 1, out);
    }
}

fn value_text(value: &FormFieldValue) -> String {
    match value {
        FormFieldValue::Text(value) => value.clone(),
        FormFieldValue::Boolean(value) => value.to_string(),
        FormFieldValue::Choice(value) => value.clone(),
        FormFieldValue::MultiChoice(values) => values.join(", "),
        FormFieldValue::None => String::new(),
    }
}

fn is_table_separator(line: &str) -> bool {
    line.trim_start_matches('|').trim_end_matches('|').split('|').all(|cell| {
        let cell = cell.trim();
        !cell.is_empty() && cell.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
    })
}

fn markdown_tables(markdown: &str) -> Vec<String> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index + 1 < lines.len() {
        if lines[index].trim_start().starts_with('|') && is_table_separator(lines[index + 1]) {
            let start = index;
            index += 2;
            while index < lines.len() && lines[index].trim_start().starts_with('|') {
                index += 1;
            }
            out.push(lines[start..index].join("\n") + "\n");
        } else {
            index += 1;
        }
    }
    out
}

fn page_links(editor: &DocumentEditor, page: usize) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(annotations) = editor.source().get_annotations(page) {
        for annotation in annotations {
            if let Some(LinkAction::Uri(uri)) = annotation.action {
                if !uri.trim().is_empty() && !out.iter().any(|seen| seen == &uri) {
                    out.push(uri);
                }
            }
        }
    }
    out
}

/// Read the PDF with optional OCR. With a callback, pages without a readable text
/// layer are rendered (200 dpi, capped in size by pdf_oxide) and recognized, and
/// the recognized text takes the page's place in the Markdown.
pub fn read_pdf_with(path: &Path, mut ocr: Option<OcrCallback>) -> Result<ReadOutput, String> {
    let mut editor = DocumentEditor::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if editor.source().is_encrypted() && !editor.source().is_authenticated() {
        return Err(format!("{}: {PASSWORD_ERROR}", path.display()));
    }
    let page_count = editor.page_count().map_err(|e| {
        if editor.source().is_encrypted() {
            format!("{}: {PASSWORD_ERROR}", path.display())
        } else {
            format!("{}: {e}", path.display())
        }
    })?;

    let mut result = DocumentRead::new("pdf");
    let title = clean_pdf_title(editor.title().ok().flatten());
    result.title = title.clone();
    if editor.source().is_encrypted() {
        result.warnings.push(
            "PDF is encrypted (owner/permissions lock or empty open password) — extracted what the document permits; embedded layout may be incomplete".into(),
        );
    }

    let mut out = String::new();
    if let Ok(Some(outline)) = editor.source().get_outline() {
        out.push_str("## Table of Contents\n\n");
        push_outline(&outline, 0, &mut out);
        out.push('\n');
    }

    let process_pages = page_count.min(MAX_PDF_PAGES);
    if page_count > process_pages {
        result.truncated = true;
        result.warnings.push(format!("PDF has {page_count} pages; only the first {MAX_PDF_PAGES} were read"));
    }
    let mut image_warning = false;
    let mut ocr_pages = 0usize;
    let mut ocr_over_limit = false;
    let mut unmappable_pages = Vec::new();
    let mut image_only_pages = Vec::new();
    let mut pages_with_images = 0usize;
    for page in 0..process_pages {
        let number = page + 1;
        let markdown = editor
            .source_mut()
            .to_markdown(page, &ConversionOptions::default())
            .map_err(|e| format!("{} page {number}: {e}", path.display()))?;
        let plain = editor.source_mut().extract_text(page).unwrap_or_default();
        let has_text_layer = editor.source().has_text_layer(page).unwrap_or(true);
        let images = editor.get_page_images(page).unwrap_or_default();
        if !images.is_empty() {
            pages_with_images += 1;
        }
        for image in &images {
            if result.images.len() < MAX_PDF_IMAGES {
                result.images.push(DocumentImage {
                    location: format!("page {number}"),
                    source: image.name.clone(),
                    alt_text: None,
                    format: None,
                    decorative: false,
                });
            } else if !image_warning {
                result.truncated = true;
                result.warnings.push(format!("more than {MAX_PDF_IMAGES} images; remaining image metadata was omitted"));
                image_warning = true;
            }
        }
        let unmappable = is_unmappable_text_layer(&format!("{plain}\n{markdown}"));
        let image_only = !has_text_layer || (markdown.trim().is_empty() && !images.is_empty());
        let mut recognized: Option<String> = None;
        if unmappable || image_only {
            if let Some(callback) = ocr.as_deref_mut() {
                if ocr_pages < MAX_OCR_IMAGES {
                    ocr_pages += 1;
                    let mut options = pdf_oxide::rendering::RenderOptions::default();
                    options.dpi = 200;
                    match pdf_oxide::rendering::render_page(editor.source(), page, &options) {
                        Ok(rendered) => {
                            let offer = OcrImage {
                                location: format!("page {number}"),
                                source: "rendered page".into(),
                                format: "png".into(),
                                bytes: rendered.data,
                            };
                            match callback(&offer) {
                                Ok(Some(text)) if !text.trim().is_empty() => recognized = Some(text.trim().to_string()),
                                Ok(_) => {}
                                Err(error) => result.warnings.push(format!("page {number}: OCR failed: {error}")),
                            }
                        }
                        Err(error) => result.warnings.push(format!("page {number}: page could not be rendered for OCR: {error}")),
                    }
                } else {
                    ocr_over_limit = true;
                }
            }
            if recognized.is_none() {
                if unmappable {
                    unmappable_pages.push(number);
                }
                if image_only {
                    image_only_pages.push(number);
                }
            }
        }
        for (index, table) in markdown_tables(&markdown).into_iter().enumerate() {
            result.tables.push(DocumentTable { name: format!("page {number} table {}", index + 1), markdown: table });
        }
        result.sections.push(DocumentSection { kind: "page".into(), index: number, title: None, hidden: false, has_notes: false });
        if page_count > 1 {
            out.push_str("---\n<!-- Page ");
            out.push_str(&number.to_string());
            out.push_str(" -->\n\n");
        }
        if let Some(text) = recognized {
            out.push_str(&text);
            out.push_str("\n\n");
            result.ocr.push(DocumentOcr { location: format!("page {number}"), source: "rendered page".into(), text });
        } else if unmappable {
            out.push_str("_Unreadable text layer: embedded font may lack a Unicode cmap._\n\n");
        } else if !markdown.trim().is_empty() {
            out.push_str(markdown.trim());
            out.push_str("\n\n");
        }
        let links = page_links(&editor, page);
        if !links.is_empty() {
            for link in links {
                out.push_str(&format!("- Link: {link}\n"));
            }
            out.push('\n');
        }
    }

    let ocr_note = if ocr.is_some() { "OCR yielded no text" } else { "document OCR is not enabled yet" };
    if !unmappable_pages.is_empty() {
        result.warnings.push(format!(
            "page {}: unmappable text layer (embedded fonts may lack a Unicode cmap) — {ocr_note}",
            unmappable_pages.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !image_only_pages.is_empty() {
        result.warnings.push(format!(
            "page {} has little or no extractable text; {ocr_note}",
            image_only_pages.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    if ocr_over_limit {
        result.truncated = true;
        result.warnings.push(format!("only the first {MAX_OCR_IMAGES} pages were OCR'd"));
    }
    if pages_with_images > 0 && ocr.is_none() {
        result.warnings.push("page images were not OCR'd — document OCR is not enabled yet".into());
    }

    match editor.get_form_fields() {
        Ok(fields) if !fields.is_empty() => {
            let mut rows = vec![vec!["Field".to_string(), "Type".to_string(), "Value".to_string()]];
            for field in fields {
                rows.push(vec![
                    field.name().to_string(),
                    field.field_type().map(|kind| format!("{kind:?}")).unwrap_or_else(|| "Unknown".into()),
                    value_text(&field.value()),
                ]);
            }
            let table = markdown_table(&rows);
            out.push_str("## Form Fields\n\n");
            out.push_str(&table);
            result.tables.push(DocumentTable { name: "form fields".into(), markdown: table });
        }
        Err(error) => result.warnings.push(format!("form fields could not be read: {error}")),
        _ => {}
    }

    let mut markdown = with_leading_title(out, title.as_deref()).trim_end().to_string() + "\n";
    if markdown.len() > MAX_PDF_MARKDOWN_BYTES {
        let mut end = MAX_PDF_MARKDOWN_BYTES;
        while !markdown.is_char_boundary(end) {
            end -= 1;
        }
        markdown.truncate(end);
        markdown.push_str("\n\n[truncated: PDF text exceeded 2 MiB]\n");
        result.truncated = true;
        result.warnings.push("PDF text exceeded 2 MiB and was truncated".into());
    }
    if markdown.trim().is_empty() {
        result.warnings.push("PDF yielded no readable text or pages".into());
    }
    result.warnings.sort();
    result.warnings.dedup();
    Ok(ReadOutput { markdown, document: result })
}

#[cfg(test)]
mod tests {
    use super::is_unmappable_text_layer;

    #[test]
    fn unmappable_ratio_distinguishes_prose_from_cid_garbage() {
        assert!(!is_unmappable_text_layer("これは本文です。 café"));
        assert!(is_unmappable_text_layer("\u{1}\u{2}\u{3}\u{4}\u{5}\u{6}\u{7}\u{8}"));
    }
}
