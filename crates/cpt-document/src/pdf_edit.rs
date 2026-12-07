//! Limited PDF content editing beyond whole-page operations.
//!
//! Two deliberately narrow primitives live here: text-span replacement through
//! pdf_oxide's DOM editor, and vector text watermarks. Both are pure bytes in,
//! bytes out; cpt owns file governance.

use pdf_oxide::editor::DocumentEditor;
use pdf_oxide::geometry::Rect;

use crate::ops::{OpReport, MAX_OP_INPUT_BYTES};

fn open_editor(bytes: &[u8]) -> Result<DocumentEditor, String> {
    if bytes.len() > MAX_OP_INPUT_BYTES {
        return Err("input is larger than the operation cap".into());
    }
    let editor = DocumentEditor::from_bytes(bytes.to_vec()).map_err(|e| format!("input is not a readable PDF: {e}"))?;
    if editor.source().is_encrypted() && !editor.source().is_authenticated() {
        return Err("the pdf is password-protected. Ask the owner for a decrypted copy and transform that.".into());
    }
    Ok(editor)
}

/// Replace text in extracted text spans. This is intentionally limited:
/// the match must occur inside one extracted span, and the replacement result
/// must be encodable in WinAnsi because overlay text is written with base-14
/// fonts. Rotated spans are not rewritten. If any matched span is unsupported,
/// the operation fails before producing bytes rather than writing a partial edit.
pub fn pdf_replace_text(input: &[u8], pairs: &[(String, String)], pages: Option<&[usize]>) -> Result<(Vec<u8>, OpReport), String> {
    if pairs.is_empty() {
        return Err("no replacements given".into());
    }
    if pairs.len() > 100 {
        return Err("at most 100 replacements are accepted for one pdf edit".into());
    }
    for (find, replace) in pairs {
        if find.is_empty() {
            return Err("a replacement's find text may not be empty".into());
        }
        if replace.is_empty() {
            return Err("a replacement may not be empty; a redaction operation must be explicit".into());
        }
        if find.chars().count() > 4096 || replace.chars().count() > 4096 {
            return Err("one replacement is longer than 4096 characters".into());
        }
    }

    let mut editor = open_editor(input)?;
    let count = pdf_oxide::editor::EditableDocument::page_count(&mut editor).map_err(|e| e.to_string())?;
    let targets: Vec<usize> = match pages {
        Some(pages) => pages.to_vec(),
        None => (0..count).collect(),
    };
    for &page in &targets {
        if page >= count {
            return Err(format!("page {} does not exist (document has {count} pages)", page + 1));
        }
    }

    let mut replacements = 0usize;
    let mut touched_pages = Vec::new();
    let intersects_padded = |a: Rect, b: Rect, padding: f32| {
        a.x - padding < b.x + b.width && a.x + a.width + padding > b.x && a.y - padding < b.y + b.height && a.y + a.height + padding > b.y
    };
    for page_index in targets {
        let mut page = editor.get_page(page_index).map_err(|e| format!("page {}: {e}", page_index + 1))?;
        let texts = page.find_text(|_| true);
        let mut planned: Vec<(usize, Rect, pdf_oxide::elements::TextContent, usize)> = Vec::new();
        for (element_index, element) in texts.iter().enumerate() {
            let mut updated = element.content.text.clone();
            let mut element_replacements = 0usize;
            for (find, replace) in pairs {
                let n = updated.matches(find).count();
                if n > 0 {
                    updated = updated.replace(find, replace);
                    element_replacements += n;
                }
            }
            if element_replacements == 0 {
                continue;
            }
            if element.content.rotation_degrees.is_some_and(|r| r.abs() > 0.1) || element.content.matrix.is_some() {
                return Err(format!(
                    "page {}: the match is in a rotated/transformed text span; pdf replace-text does not rewrite those yet",
                    page_index + 1
                ));
            }
            if !updated.chars().all(pdf_oxide::fonts::encoding::is_winansi_char) {
                return Err(format!(
                    "page {}: the replacement result needs Unicode outside WinAnsi; pdf replace-text currently redraws with base-14 fonts and supports WinAnsi text only",
                    page_index + 1
                ));
            }
            let bbox = element.content.bbox;
            if !bbox.width.is_finite() || !bbox.height.is_finite() || bbox.width <= 0.0 || bbox.height <= 0.0 {
                return Err(format!("page {}: the matching text span has no usable bounding box", page_index + 1));
            }
            let mut overlay = element.content.clone();
            overlay.text = updated;
            planned.push((element_index, bbox, overlay, element_replacements));
        }

        for (planned_index, bbox, _, _) in &planned {
            let padding = 0.5f32.max(bbox.height * 0.02);
            for (other_index, other) in texts.iter().enumerate() {
                if other_index == *planned_index || planned.iter().any(|(index, _, _, _)| index == &other_index) {
                    continue;
                }
                if intersects_padded(*bbox, other.content.bbox, padding) {
                    return Err(format!(
                        "page {}: the matching text span overlaps another text span; replacing it could destroy neighbouring text, so nothing was written",
                        page_index + 1
                    ));
                }
            }
        }

        if !planned.is_empty() {
            for (_, bbox, overlay, element_replacements) in planned {
                editor
                    .add_redaction(page_index, [bbox.x, bbox.y, bbox.x + bbox.width, bbox.y + bbox.height], None)
                    .map_err(|e| format!("page {}: {e}", page_index + 1))?;
                page.add_text(overlay);
                replacements += element_replacements;
            }
            editor.save_page(page).map_err(|e| format!("page {}: {e}", page_index + 1))?;
            touched_pages.push(page_index + 1);
        }
    }

    if replacements > 0 {
        let mut options = pdf_oxide::redaction::RedactionOptions::default();
        options.draw_overlay_when_no_ic = false;
        options.optional_content = pdf_oxide::redaction::OcgPolicy::Keep;
        editor
            .apply_redactions_destructive(options)
            .map_err(|e| format!("destructively removing the original text failed: {e}"))?;
    }

    if replacements == 0 {
        return Err(
            "the find text did not occur in a single extracted PDF text span — PDF text is often split into spans; nothing written".into(),
        );
    }
    let bytes = editor.save_to_bytes().map_err(|e| format!("saving the edited PDF failed: {e}"))?;
    Ok((
        bytes,
        OpReport {
            warnings: vec![
                "replacement text is redrawn with a base-14 font; exact font metrics and appearance are not preserved".into(),
                "the original span area is destructively cleared before the replacement is overlaid; overlapping artwork in that area may be removed".into(),
            ],
            changed: serde_json::json!({ "replacements": replacements, "pages": touched_pages }),
        },
    ))
}


struct GlyphOutline {
    x_offset: f32,
    baseline_y: f32,
    scale: f32,
    operations: Vec<pdf_oxide::elements::PathOperation>,
    current: (f32, f32),
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

impl GlyphOutline {
    fn new(x_offset: f32, baseline_y: f32, scale: f32) -> Self {
        Self {
            x_offset,
            baseline_y,
            scale,
            operations: Vec::new(),
            current: (0.0, 0.0),
            min_x: f32::INFINITY,
            min_y: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            max_y: f32::NEG_INFINITY,
        }
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x_offset + x * self.scale, self.baseline_y + y * self.scale)
    }

    fn note(&mut self, x: f32, y: f32) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
    }
}

impl ttf_parser::OutlineBuilder for GlyphOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.operations.push(pdf_oxide::elements::PathOperation::MoveTo(x, y));
        self.current = (x, y);
        self.note(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.operations.push(pdf_oxide::elements::PathOperation::LineTo(x, y));
        self.current = (x, y);
        self.note(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        let (x1, y1) = self.point(x1, y1);
        let (x, y) = self.point(x, y);
        let c1 = (x0 + (x1 - x0) * 2.0 / 3.0, y0 + (y1 - y0) * 2.0 / 3.0);
        let c2 = (x + (x1 - x) * 2.0 / 3.0, y + (y1 - y) * 2.0 / 3.0);
        self.operations.push(pdf_oxide::elements::PathOperation::CurveTo(c1.0, c1.1, c2.0, c2.1, x, y));
        self.current = (x, y);
        self.note(x1, y1);
        self.note(x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.point(x1, y1);
        let (x2, y2) = self.point(x2, y2);
        let (x, y) = self.point(x, y);
        self.operations.push(pdf_oxide::elements::PathOperation::CurveTo(x1, y1, x2, y2, x, y));
        self.current = (x, y);
        self.note(x1, y1);
        self.note(x2, y2);
        self.note(x, y);
    }

    fn close(&mut self) {
        self.operations.push(pdf_oxide::elements::PathOperation::ClosePath);
    }
}

fn glyph_kerning(face: &ttf_parser::Face, left: ttf_parser::GlyphId, right: ttf_parser::GlyphId) -> i16 {
    face.tables()
        .kern
        .and_then(|table| {
            table
                .subtables
                .into_iter()
                .filter(|subtable| subtable.horizontal && !subtable.variable && !subtable.has_cross_stream)
                .find_map(|subtable| subtable.glyphs_kerning(left, right))
        })
        .unwrap_or(0)
}

fn watermark_path(text: &str, font_bytes: &[u8], size_points: f32, opacity: f32) -> Result<pdf_oxide::elements::PathContent, String> {
    use pdf_oxide::elements::PathContent;
    use pdf_oxide::extractors::text::{ArtifactType, PaginationSubtype};

    if text.trim().is_empty() {
        return Err("watermark text may not be empty".into());
    }
    if text.chars().count() > 200 {
        return Err("watermark text is limited to 200 characters".into());
    }
    if text.chars().any(|c| c.is_control()) {
        return Err("watermark text must be one line without control characters".into());
    }
    if !(6.0..=200.0).contains(&size_points) || !size_points.is_finite() {
        return Err("watermark size must be points in [6, 200]".into());
    }
    if !(0.01..=1.0).contains(&opacity) || !opacity.is_finite() {
        return Err("watermark opacity must be in [0.01, 1.0]".into());
    }
    if font_bytes.len() > MAX_OP_INPUT_BYTES {
        return Err("the font is larger than the operation cap".into());
    }
    let face = ttf_parser::Face::parse(font_bytes, 0).map_err(|_| "the font is not a readable TTF/OTF font".to_string())?;
    let units_per_em = face.units_per_em();
    if units_per_em == 0 {
        return Err("the font's units-per-em is zero".into());
    }
    let scale = size_points / units_per_em as f32;

    let advance = |id: ttf_parser::GlyphId| face.glyph_hor_advance(id).unwrap_or(0) as f32 * scale;
    let mut width = 0.0f32;
    let mut previous = None;
    for ch in text.chars() {
        let id = face.glyph_index(ch).ok_or_else(|| format!("the font has no glyph for {ch:?}"))?;
        if let Some(previous) = previous {
            width += glyph_kerning(&face, previous, id) as f32 * scale;
        }
        width += advance(id);
        previous = Some(id);
    }
    if width <= 0.0 {
        return Err("the watermark text has no width in this font".into());
    }

    let mut pen_x = -width / 2.0;
    let ascent = face.ascender() as f32 * scale;
    let descent = face.descender() as f32 * scale;
    let baseline_y = -(ascent + descent) / 2.0;
    let mut operations = Vec::new();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut previous = None;

    for ch in text.chars() {
        let id = face.glyph_index(ch).ok_or_else(|| format!("the font has no glyph for {ch:?}"))?;
        if let Some(previous) = previous {
            pen_x += glyph_kerning(&face, previous, id) as f32 * scale;
        }
        let mut builder = GlyphOutline::new(pen_x, baseline_y, scale);
        if face.outline_glyph(id, &mut builder).is_some() {
            operations.extend(builder.operations);
            min_x = min_x.min(builder.min_x);
            min_y = min_y.min(builder.min_y);
            max_x = max_x.max(builder.max_x);
            max_y = max_y.max(builder.max_y);
        }
        pen_x += advance(id);
        previous = Some(id);
        if operations.len() > 50_000 {
            return Err("the watermark outlines are too large for one operation".into());
        }
    }
    if operations.len() < 2 || !min_x.is_finite() {
        return Err("the font produced no outline artwork for the watermark".into());
    }

    // Opacity is approximated by tint: true ExtGState alpha is not exposed by
    // pdf_oxide's path element. A 0.2 watermark is therefore light gray rather
    // than transparent black; it stays crisp vector artwork either way.
    let shade = 1.0 - opacity;
    let mut path = PathContent::from_operations(operations)
        .with_fill(pdf_oxide::layout::Color::new(shade, shade, shade));
    path.stroke_color = None;
    path.stroke_width = 0.0;
    path.artifact_type = Some(ArtifactType::Pagination(PaginationSubtype::Watermark));
    path.bbox = Rect::new(min_x, min_y, max_x - min_x, max_y - min_y);
    Ok(path)
}

/// Add a diagonal vector-text watermark to pages. The text is outlined with
/// the caller-supplied TTF/OTF font, so CJK works when the font covers it. The
/// watermark is visual only (not selectable text) and centered on each page.
pub fn pdf_watermark_text(
    input: &[u8],
    text: &str,
    font_bytes: &[u8],
    size_points: f32,
    opacity: f32,
    degrees: f32,
    pages: Option<&[usize]>,
) -> Result<(Vec<u8>, OpReport), String> {
    if !degrees.is_finite() {
        return Err("watermark rotation must be finite degrees".into());
    }
    let watermark = watermark_path(text, font_bytes, size_points, opacity)?;
    let width = watermark.bbox.width;
    let height = watermark.bbox.height;

    let mut editor = open_editor(input)?;
    let count = pdf_oxide::editor::EditableDocument::page_count(&mut editor).map_err(|e| e.to_string())?;
    let targets: Vec<usize> = match pages {
        Some(pages) => pages.to_vec(),
        None => (0..count).collect(),
    };
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();

    for &page_index in &targets {
        if page_index >= count {
            return Err(format!("page {} does not exist (document has {count} pages)", page_index + 1));
        }
        let media = editor.get_page_media_box(page_index).map_err(|e| format!("page {}: {e}", page_index + 1))?;
        let center_x = (media[0] + media[2]) / 2.0;
        let center_y = (media[1] + media[3]) / 2.0;
        let mut path = watermark.clone();
        path.matrix = Some([cos, sin, -sin, cos, center_x, center_y]);
        editor
            .edit_page(page_index, |page| {
                page.add_path(path.clone());
                Ok(())
            })
            .map_err(|e| format!("page {}: {e}", page_index + 1))?;
    }

    let bytes = editor.save_to_bytes().map_err(|e| format!("saving the watermarked PDF failed: {e}"))?;
    Ok((
        bytes,
        OpReport {
            warnings: vec![
                "the watermark is outlined vector artwork; it is visual only, not selectable text".into(),
                "watermark opacity is approximated as a gray tint because the PDF editor does not expose alpha graphics state".into(),
                "watermark text is laid out glyph-by-glyph; scripts needing complex shaping are not supported".into(),
            ],
            changed: serde_json::json!({
                "pages": targets.iter().map(|p| p + 1).collect::<Vec<_>>(),
                "text_chars": text.chars().count(),
                "size": size_points,
                "opacity": opacity,
                "degrees": degrees,
                "bounds": [width, height],
            }),
        },
    ))
}
