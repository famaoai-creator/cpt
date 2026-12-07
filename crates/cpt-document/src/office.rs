use crate::model::{DocumentImage, DocumentRead, DocumentSection, DocumentTable, ReadOutput};
use crate::render::{elements_markdown, markdown_table, slide_elements_markdown};
use office_oxide::ir::Element;
use office_oxide::options::{OnIncomplete, ParseOptions};
use office_oxide::{Document, DocumentFormat};
use std::path::Path;

fn title_is_placeholder(title: &str) -> bool {
    matches!(title, "" | "Kyberion Native Document" | "Kyberion Native Presentation" | "Kyberion Native Spreadsheet" | "PDF Specification" | "Kyberion PDF")
}

fn clean_title(title: Option<&str>) -> Option<String> {
    let title = title?.trim();
    (!title_is_placeholder(title)).then(|| title.to_string())
}

fn explicit_core_title(doc: &Document) -> Option<String> {
    let props = if let Some(d) = doc.as_pptx() {
        d.core_properties.as_ref()
    } else if let Some(d) = doc.as_docx() {
        d.core_properties.as_ref()
    } else if let Some(d) = doc.as_xlsx() {
        d.core_properties.as_ref()
    } else {
        None
    }?;
    clean_title(props.title.as_deref())
}

fn images_in(elements: &[Element], location: &str, out: &mut Vec<DocumentImage>) {
    for element in elements {
        match element {
            Element::Image(image) => out.push(DocumentImage {
                location: location.into(),
                source: image.source_url.clone().unwrap_or_else(|| "embedded".into()),
                alt_text: image.alt_text.clone(),
                format: image.format.as_ref().map(|f| format!("{f:?}").to_ascii_lowercase()),
                decorative: image.decorative,
            }),
            Element::TextBox(tb) => images_in(&tb.content, location, out),
            Element::Footnote(note) | Element::Endnote(note) => images_in(&note.content, location, out),
            Element::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        images_in(&cell.content, location, out);
                    }
                }
            }
            Element::List(list) => {
                for item in &list.items {
                    images_in(&item.content, location, out);
                    if let Some(nested) = &item.nested {
                        images_in_nested_list(nested, location, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn images_in_nested_list(list: &office_oxide::ir::List, location: &str, out: &mut Vec<DocumentImage>) {
    for item in &list.items {
        images_in(&item.content, location, out);
        if let Some(nested) = &item.nested {
            images_in_nested_list(nested, location, out);
        }
    }
}

fn tables_in(elements: &[Element], prefix: &str, out: &mut Vec<DocumentTable>) {
    let mut index = out.len() + 1;
    for element in elements {
        if let Element::Table(table) = element {
            let rows: Vec<Vec<String>> = table
                .rows
                .iter()
                .map(|row| {
                    row.cells
                        .iter()
                        .map(|cell| crate::render::elements_markdown(&cell.content).trim().to_string())
                        .collect()
                })
                .collect();
            let markdown = markdown_table(&rows);
            if !markdown.trim().is_empty() {
                out.push(DocumentTable { name: format!("{prefix} table {index}"), markdown });
                index += 1;
            }
        }
    }
}

fn push_warnings(result: &mut DocumentRead, doc: &Document, ir_warnings: &[String]) {
    result.warnings.extend(ir_warnings.iter().cloned());
    for damage in doc.damage() {
        let part = damage.part.as_deref().unwrap_or("document");
        result.warnings.push(format!("{part}: {}", damage.detail));
    }
    result.warnings.sort();
    result.warnings.dedup();
}

fn with_leading_title(markdown: String, title: Option<&str>) -> String {
    let Some(title) = title else { return markdown };
    let h1 = markdown.lines().find_map(|line| line.strip_prefix("# ")).map(str::trim);
    if h1 == Some(title) {
        return markdown;
    }
    format!("# {title}\n\n{}", markdown.trim_end())
}

fn read_pptx(doc: &Document, ir: &office_oxide::ir::DocumentIR, result: &mut DocumentRead) -> String {
    let Some(pptx) = doc.as_pptx() else {
        return ir.sections.iter().map(|s| elements_markdown(&s.elements)).collect::<Vec<_>>().join("\n");
    };
    let mut out = String::new();
    let mut image_count = 0usize;
    for (index, slide) in pptx.slides.iter().enumerate() {
        let number = index + 1;
        let location = format!("slide {number}");
        let section = ir.sections.get(index);
        out.push_str(&format!("## slide {number}{}\n", if slide.hidden { " (hidden)" } else { "" }));
        if let Some(section) = section {
            out.push_str(&slide_elements_markdown(&section.elements));
            if let Some(notes) = &section.speaker_notes {
                let notes = slide_elements_markdown(notes);
                if !notes.trim().is_empty() {
                    out.push_str("### Speaker notes\n");
                    for line in notes.trim().lines() {
                        out.push_str("> ");
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
            let before = result.images.len();
            images_in(&section.elements, &location, &mut result.images);
            image_count += result.images.len().saturating_sub(before);
            tables_in(&section.elements, &location, &mut result.tables);
        }
        if let Some(error) = &slide.parse_error {
            result.warnings.push(format!("slide {number}: {error}"));
        }
        result.sections.push(DocumentSection {
            kind: "slide".into(),
            index: number,
            title: section.and_then(|s| s.title.clone()),
            hidden: slide.hidden,
            has_notes: slide.notes.is_some(),
        });
    }
    if image_count > 0 {
        result.warnings.push("slide images were not OCR'd — document OCR is not enabled yet".into());
    }
    for (part, why) in &pptx.unreadable_parts {
        result.warnings.push(format!("unreadable part {part}: {why}"));
    }
    out
}

fn read_xlsx(doc: &Document, result: &mut DocumentRead) -> String {
    let Some(xlsx) = doc.as_xlsx() else {
        return String::new();
    };
    let mut out = String::new();
    let mut hidden = Vec::new();
    for (index, sheet) in xlsx.worksheets.iter().enumerate() {
        let number = index + 1;
        let is_hidden = !matches!(sheet.state, office_oxide::xlsx::SheetState::Visible);
        if is_hidden {
            hidden.push(sheet.name.clone());
        }
        result.sections.push(DocumentSection {
            kind: "sheet".into(),
            index: number,
            title: Some(sheet.name.clone()),
            hidden: is_hidden,
            has_notes: false,
        });
        if is_hidden {
            continue;
        }
        let mut max_col = 0usize;
        let mut any = false;
        for row in &sheet.rows {
            for cell in &row.cells {
                max_col = max_col.max(cell.reference.col as usize + 1);
                any = true;
            }
        }
        out.push_str(&format!("## {}\n", sheet.name));
        if !any {
            out.push_str("(Empty sheet)\n");
            continue;
        }
        let rows: Vec<Vec<String>> = sheet
            .rows
            .iter()
            .map(|row| {
                let mut cells = vec![String::new(); max_col];
                for cell in &row.cells {
                    let col = cell.reference.col as usize;
                    if col < max_col {
                        cells[col] = xlsx.format_cell_value(cell);
                    }
                }
                cells
            })
            .collect();
        let markdown = markdown_table(&rows);
        out.push_str(&markdown);
        if !markdown.trim().is_empty() {
            result.tables.push(DocumentTable { name: sheet.name.clone(), markdown });
        }
        if !sheet.hyperlinks.is_empty() {
            out.push_str("\n### Links\n");
            for link in &sheet.hyperlinks {
                let target = match &link.target {
                    office_oxide::xlsx::HyperlinkTarget::External(url) => url.to_string(),
                    office_oxide::xlsx::HyperlinkTarget::Internal(target) => target.clone(),
                };
                let label = link.tooltip.as_deref().unwrap_or(&link.cell_ref);
                out.push_str(&format!("- [{label}]({target})\n"));
            }
        }
    }
    if !hidden.is_empty() {
        out.push_str(&format!("_Hidden sheets not read: {}_\n", hidden.join(", ")));
        result.warnings.push(format!("hidden sheets not read: {}", hidden.join(", ")));
    }
    for (sheet, why) in &xlsx.unreadable_sheets {
        result.warnings.push(format!("unreadable sheet {sheet}: {why}"));
    }
    out
}

fn read_ir_sections(ir: &office_oxide::ir::DocumentIR, result: &mut DocumentRead) -> String {
    let mut out = String::new();
    for (index, section) in ir.sections.iter().enumerate() {
        result.sections.push(DocumentSection {
            kind: "section".into(),
            index: index + 1,
            title: section.title.clone(),
            hidden: false,
            has_notes: section.speaker_notes.is_some(),
        });
        out.push_str(&elements_markdown(&section.elements));
        images_in(&section.elements, &format!("section {}", index + 1), &mut result.images);
        tables_in(&section.elements, &format!("section {}", index + 1), &mut result.tables);
    }
    out
}

pub fn read_office(path: &Path, ext: &str) -> Result<ReadOutput, String> {
    let mut options = ParseOptions::default();
    options.limits = office_oxide::limits::Limits::strict();
    options.on_incomplete = OnIncomplete::Report;
    options.lazy_pictures = true;
    let doc = match Document::open_with(path, &options) {
        Ok(doc) => doc,
        Err(error) => {
            if matches!(ext, "pptx" | "xlsx" | "xlsm") {
                if let Ok(read) = crate::fallback::read_incomplete_ooxml(path, ext) {
                    return Ok(read);
                }
            }
            return Err(format!("{}: {error}", path.display()));
        }
    };
    let format = match doc.format() {
        DocumentFormat::Pptx => "pptx",
        DocumentFormat::Docx => "docx",
        DocumentFormat::Xlsx => "xlsx",
        DocumentFormat::Doc => "doc",
        DocumentFormat::Xls => "xls",
        DocumentFormat::Ppt => "ppt",
    };
    let ir = doc.to_ir();
    let core_title = explicit_core_title(&doc);
    let mut result = DocumentRead::new(format);
    result.title = core_title.clone().or_else(|| clean_title(ir.metadata.title.as_deref()));

    let body = match format {
        "pptx" | "ppt" => read_pptx(&doc, &ir, &mut result),
        "xlsx" | "xls" => read_xlsx(&doc, &mut result),
        _ => read_ir_sections(&ir, &mut result),
    };
    push_warnings(&mut result, &doc, &ir.metadata.warnings);
    result.truncated = ir.metadata.text_truncated;
    let markdown = with_leading_title(body, core_title.as_deref()).trim_end().to_string() + "\n";
    if markdown.trim().is_empty() {
        result.warnings.push("document body is empty".into());
    }
    debug_assert_eq!(ext, if ext == "xlsm" { "xlsm" } else { format });
    Ok(ReadOutput { markdown, document: result })
}
