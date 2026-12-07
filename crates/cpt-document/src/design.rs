//! The versioned design input for `cpt document render`: `cpt.document-design/1`.
//!
//! Canonical Markdown is one-way — a heading level does not say whether the
//! author meant a slide title or a section break, and speaker notes do not
//! survive it at all. The design model says those things explicitly. It is a
//! serde contract, not a Kyberion copy; a tolerant adapter accepts the shapes
//! Kyberion design JSON uses (`slides` instead of `sections`, and so on).

use office_oxide::ir::{
    DocumentIR, Element, Heading, InlineContent, List, ListItem, Metadata, Paragraph, Section, Table, TableCell, TableRow, TextSpan,
};
use serde::Deserialize;

/// One section of a design: a slide, page, sheet or document section.
#[derive(Debug, Clone, Deserialize)]
pub struct DesignSection {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub paragraphs: Vec<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub numbered: Vec<String>,
    #[serde(default)]
    pub table: Vec<Vec<String>>,
    #[serde(default)]
    pub notes: Option<String>,
    /// Free-form layout hint, carried but not interpreted yet — a renderer that
    /// understands the hint may honor it, others must not fail on it.
    #[serde(default)]
    pub layout: Option<String>,
}

/// The `cpt.document-design/1` document model.
#[derive(Debug, Clone, Deserialize)]
pub struct DesignDocument {
    #[serde(default)]
    pub schema: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub sections: Vec<DesignSection>,
}

fn text_span(text: &str) -> InlineContent {
    InlineContent::Text(TextSpan { text: text.to_string(), ..Default::default() })
}

fn paragraph(text: &str) -> Element {
    Element::Paragraph(Paragraph { content: vec![text_span(text)], ..Default::default() })
}

fn heading(text: &str, level: u8) -> Element {
    Element::Heading(Heading { level, content: vec![text_span(text)], ..Default::default() })
}

fn list(items: &[String], ordered: bool) -> Element {
    let items = items.iter().map(|item| ListItem { content: vec![paragraph(item)], nested: None }).collect();
    Element::List(List { ordered, items, ..Default::default() })
}

fn table(rows: &[Vec<String>]) -> Element {
    let rows = rows
        .iter()
        .enumerate()
        .map(|(index, row)| TableRow {
            cells: row
                .iter()
                .map(|cell| TableCell { content: vec![paragraph(cell)], ..Default::default() })
                .collect(),
            is_header: index == 0,
            ..Default::default()
        })
        .collect();
    Element::Table(Table { rows, ..Default::default() })
}

impl DesignSection {
    fn elements(&self) -> Vec<Element> {
        let mut elements = Vec::new();
        // The section title doubles as the slide/page heading inside the body:
        // pptx slides get their title from the first heading, docx/pdf readers
        // show it in place.
        if let Some(title) = &self.title {
            elements.push(heading(title, 1));
        }
        for text in &self.paragraphs {
            elements.push(paragraph(text));
        }
        if !self.bullets.is_empty() {
            elements.push(list(&self.bullets, false));
        }
        if !self.numbered.is_empty() {
            elements.push(list(&self.numbered, true));
        }
        if !self.table.is_empty() {
            elements.push(table(&self.table));
        }
        elements
    }
}

impl DesignDocument {
    /// The office_oxide IR for the target format: one IR section per design
    /// section, speaker notes included.
    pub fn to_ir(&self, format: office_oxide::DocumentFormat) -> DocumentIR {
        DocumentIR {
            metadata: Metadata {
                format,
                title: self.title.clone(),
                author: self.author.clone(),
                ..Default::default()
            },
            sections: self
                .sections
                .iter()
                .map(|section| Section {
                    title: section.title.clone(),
                    elements: section.elements(),
                    speaker_notes: section.notes.as_ref().map(|notes| vec![paragraph(notes)]),
                    ..Default::default()
                })
                .collect(),
        }
    }

    /// Canonical Markdown for targets without an IR writer (PDF): the same
    /// content flattened into the read-side form.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        if let Some(title) = &self.title {
            out.push_str(&format!("# {title}\n\n"));
        }
        for (index, section) in self.sections.iter().enumerate() {
            if index > 0 {
                out.push_str("\n---\n\n");
            }
            for element in section.elements() {
                out.push_str(&crate::render::elements_markdown(std::slice::from_ref(&element)));
                out.push('\n');
            }
        }
        out
    }
}

/// Parse design JSON, accepting the Kyberion shapes as well: a top-level
/// `slides` array is read as `sections` of kind `slide`, and a slide's `body`
/// string array as `paragraphs`.
pub fn parse_design(json: &str) -> Result<DesignDocument, String> {
    let mut value: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("design input is not valid JSON: {e}"))?;
    if let Some(object) = value.as_object_mut() {
        if !object.contains_key("sections") {
            if let Some(slides) = object.remove("slides") {
                object.insert("sections".to_string(), slides);
            }
        }
        if let Some(serde_json::Value::Array(sections)) = object.get_mut("sections") {
            for section in sections {
                if let Some(slide) = section.as_object_mut() {
                    if !slide.contains_key("kind") {
                        slide.insert("kind".to_string(), serde_json::Value::String("slide".to_string()));
                    }
                    if !slide.contains_key("paragraphs") {
                        if let Some(body) = slide.remove("body") {
                            let paragraphs = match body {
                                serde_json::Value::String(text) => serde_json::Value::Array(vec![serde_json::Value::String(text)]),
                                other => other,
                            };
                            slide.insert("paragraphs".to_string(), paragraphs);
                        }
                    }
                }
            }
        }
    }
    let design: DesignDocument = serde_json::from_value(value).map_err(|e| format!("design JSON does not match cpt.document-design/1: {e}"))?;
    if design.sections.is_empty() {
        return Err("the design has no sections — nothing to render".into());
    }
    Ok(design)
}

/// Render a design document to the target format. Office targets go through
/// the IR; PDF flattens to canonical Markdown and reuses the markdown path.
pub fn render_design(
    design: &DesignDocument,
    target: crate::render::RenderTarget,
    fonts: &[(String, Vec<u8>)],
) -> Result<(Vec<u8>, crate::render::RenderReport), String> {
    use crate::render::RenderTarget;
    match target {
        RenderTarget::Pptx | RenderTarget::Docx | RenderTarget::Xlsx => {
            let format = match target {
                RenderTarget::Pptx => office_oxide::DocumentFormat::Pptx,
                RenderTarget::Docx => office_oxide::DocumentFormat::Docx,
                _ => office_oxide::DocumentFormat::Xlsx,
            };
            let ir = design.to_ir(format);
            let mut out = std::io::Cursor::new(Vec::new());
            office_oxide::create::create_from_ir_to_writer(&ir, format, &mut out)
                .map_err(|e| format!("render to {} failed: {e}", target.extension()))?;
            let bytes = out.into_inner();
            let report = crate::render::RenderReport { format: target, bytes: bytes.len(), notes: Vec::new() };
            Ok((bytes, report))
        }
        RenderTarget::Pdf => crate::render::render_markdown(&design.to_markdown(), target, fonts),
    }
}
