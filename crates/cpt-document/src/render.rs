//! Markdown rendering in both directions:
//!
//! - IR → Markdown helpers (`markdown_table`, `elements_markdown`,
//!   `slide_elements_markdown`) used by the readers to produce canonical Markdown.
//! - Markdown → document bytes (`render_markdown`) for `cpt document render`:
//!   Office targets go through office_oxide's IR, PDF through pdf_oxide's builder
//!   with caller-supplied TrueType/OpenType fonts for Unicode coverage (CJK).

use office_oxide::ir::{Element, InlineContent, Table};

// ── IR → Markdown (read side) ────────────────────────────────────────────────

/// Escape a table cell for a pipe table: pipes would break the column structure,
/// newlines would break the row structure.
fn cell_text(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ").trim().to_string()
}

/// Rows as a GFM pipe table. The first row is the header; there is no alignment
/// row width padding — compact output is the canonical form.
pub fn markdown_table(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let row_line = |row: &[String]| {
        let mut line = String::from("|");
        for col in 0..width {
            line.push(' ');
            line.push_str(&cell_text(row.get(col).map(String::as_str).unwrap_or("")));
            line.push_str(" |");
        }
        line.push('\n');
        line
    };
    let mut out = row_line(&rows[0]);
    out.push('|');
    for _ in 0..width {
        out.push_str("---|");
    }
    out.push('\n');
    for row in &rows[1..] {
        out.push_str(&row_line(row));
    }
    out
}

/// Inline spans as Markdown: bold/italic/underline markers and links.
fn inline_markdown(spans: &[InlineContent]) -> String {
    let mut out = String::new();
    for span in spans {
        match span {
            InlineContent::Text(text) => {
                let mut piece = text.text.clone();
                if text.bold {
                    piece = format!("**{piece}**");
                }
                if text.italic {
                    piece = format!("*{piece}*");
                }
                if let Some(link) = &text.hyperlink {
                    piece = format!("[{piece}]({link})");
                }
                out.push_str(&piece);
            }
            InlineContent::LineBreak => out.push('\n'),
            other => {
                // Fields, tabs and other inline content degrade to a space rather than nothing.
                let _ = other;
                out.push(' ');
            }
        }
    }
    out
}

fn table_element_markdown(table: &Table) -> String {
    let rows: Vec<Vec<String>> = table
        .rows
        .iter()
        .map(|row| row.cells.iter().map(|cell| elements_markdown(&cell.content).trim().replace('\n', " ")).collect())
        .collect();
    markdown_table(&rows)
}

fn list_markdown(list: &office_oxide::ir::List, indent: usize, out: &mut String) {
    for (index, item) in list.items.iter().enumerate() {
        for _ in 0..indent {
            out.push_str("  ");
        }
        if list.ordered {
            out.push_str(&format!("{}. ", index + 1));
        } else {
            out.push_str("- ");
        }
        let text = elements_markdown(&item.content);
        let text = text.trim();
        out.push_str(text);
        out.push('\n');
        if let Some(nested) = &item.nested {
            list_markdown(nested, indent + 1, out);
        }
    }
}

fn elements_markdown_with(elements: &[Element], heading_shift: usize) -> String {
    let mut out = String::new();
    for element in elements {
        match element {
            Element::Heading(heading) => {
                let level = (heading.level as usize + heading_shift).clamp(1, 6);
                for _ in 0..level {
                    out.push('#');
                }
                out.push(' ');
                out.push_str(&inline_markdown(&heading.content));
                out.push_str("\n\n");
            }
            Element::Paragraph(paragraph) => {
                let text = inline_markdown(&paragraph.content);
                if !text.trim().is_empty() {
                    out.push_str(&text);
                    out.push('\n');
                }
            }
            Element::List(list) => list_markdown(list, 0, &mut out),
            Element::Table(table) => out.push_str(&table_element_markdown(table)),
            Element::TextBox(textbox) => out.push_str(&elements_markdown_with(&textbox.content, heading_shift)),
            Element::Image(image) => {
                if let Some(alt) = &image.alt_text {
                    if !alt.trim().is_empty() {
                        out.push_str(&format!("![{alt}]\n"));
                    }
                }
            }
            Element::Footnote(note) | Element::Endnote(note) => {
                let text = elements_markdown_with(&note.content, heading_shift);
                if !text.trim().is_empty() {
                    out.push_str(&text);
                }
            }
            _ => {}
        }
    }
    out
}

/// Document body elements as canonical Markdown — headings keep their native level.
pub fn elements_markdown(elements: &[Element]) -> String {
    elements_markdown_with(elements, 0)
}

/// Slide elements as canonical Markdown. Slides themselves are `## slide N`
/// headings in the canonical form, so a slide's own headings shift down two
/// levels to nest under them.
pub fn slide_elements_markdown(elements: &[Element]) -> String {
    elements_markdown_with(elements, 2)
}

// ── Markdown → document bytes (render side) ──────────────────────────────────

/// Input cap for the markdown source: the renderer's own limits are lower,
/// but a huge source should fail before parsing, not inside it.
const MAX_MARKDOWN_BYTES: u64 = 8 * 1024 * 1024;

/// The document formats `render` can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    Pptx,
    Docx,
    Xlsx,
    Pdf,
}

impl RenderTarget {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "pptx" => Ok(Self::Pptx),
            "docx" => Ok(Self::Docx),
            "xlsx" => Ok(Self::Xlsx),
            "pdf" => Ok(Self::Pdf),
            other => Err(format!("unknown render target {other:?} — use pptx, docx, xlsx or pdf")),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Pptx => "pptx",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pdf => "pdf",
        }
    }
}

/// What changed, for the operation log.
#[derive(Debug, Clone)]
pub struct RenderReport {
    pub format: RenderTarget,
    pub bytes: usize,
    pub notes: Vec<String>,
}

/// Render canonical Markdown to the target format. `fonts` are `(name, bytes)`
/// TrueType/OpenType pairs used only for the PDF target, for Unicode coverage
/// (CJK) beyond the bundled fallback; they are ignored for Office targets.
pub fn render_markdown(
    markdown: &str,
    target: RenderTarget,
    fonts: &[(String, Vec<u8>)],
) -> Result<(Vec<u8>, RenderReport), String> {
    if markdown.len() as u64 > MAX_MARKDOWN_BYTES {
        return Err(format!("markdown source is larger than {} MiB", MAX_MARKDOWN_BYTES / 1024 / 1024));
    }
    for (_, bytes) in fonts {
        if bytes.len() > crate::ops::MAX_OP_INPUT_BYTES {
            return Err("a font file is larger than the input cap".into());
        }
    }
    match target {
        RenderTarget::Pptx | RenderTarget::Docx | RenderTarget::Xlsx => {
            let format = match target {
                RenderTarget::Pptx => office_oxide::DocumentFormat::Pptx,
                RenderTarget::Docx => office_oxide::DocumentFormat::Docx,
                _ => office_oxide::DocumentFormat::Xlsx,
            };
            let mut out = std::io::Cursor::new(Vec::new());
            office_oxide::create::create_from_markdown_to_writer(markdown, format, &mut out)
                .map_err(|e| format!("render to {} failed: {e}", target.extension()))?;
            let bytes = out.into_inner();
            let notes = if fonts.is_empty() { Vec::new() } else { vec!["fonts are only embedded in pdf output; ignored here".to_string()] };
            let report = RenderReport { format: target, bytes: bytes.len(), notes };
            Ok((bytes, report))
        }
        RenderTarget::Pdf => {
            let mut pdf = if fonts.is_empty() {
                pdf_oxide::api::Pdf::from_markdown(markdown)
            } else {
                pdf_oxide::api::Pdf::from_markdown_with_fonts(markdown, fonts)
            }
            .map_err(|e| format!("render to pdf failed: {e}"))?;
            let bytes = pdf.save_to_bytes().map_err(|e| format!("serializing the pdf failed: {e}"))?;
            let notes = if fonts.is_empty() {
                vec!["no font supplied — text outside the bundled fallback coverage (CJK) may not render; pass --font".to_string()]
            } else {
                Vec::new()
            };
            let report = RenderReport { format: target, bytes: bytes.len(), notes };
            Ok((bytes, report))
        }
    }
}
