#![forbid(unsafe_code)]
//! Document reading for cpt: Office/HTML/text/data files to canonical Markdown
//! plus structured warnings, sections, tables and image metadata.

mod check;
mod check_package;
mod check_pptx;
pub mod command;
mod design;
mod diff;
mod fallback;
pub mod fonts;
mod html;
mod images;
mod model;
mod office;
pub mod ops;
mod package;
mod pdf;
mod pdf_edit;
mod pdf_lowlevel;
mod pptx_filter;
mod render;
pub mod summary;
mod text;
mod text_fit;
mod url;
mod xml;

pub use check::{check_file, check_file_with, check_read, Finding};
pub use design::{parse_design, render_design, DesignDocument, DesignSection};
pub use diff::compare_reads;
pub use images::{
    decode_image, extract_images, image_fingerprint, inspect_image, visual_fingerprint, ExtractedImage, ExtractedImages, ImageHeader, ImageLimits, Raster,
    VisualFingerprint,
};
pub use model::{DocumentImage, DocumentOcr, DocumentRead, DocumentSection, DocumentTable, ReadOutput};
pub use render::{render_markdown, RenderReport, RenderTarget};
pub use url::url_extension;

use std::path::Path;

/// One raster image offered to an OCR callback: a rendered PDF page or an
/// embedded Office image. Bytes are owned so the callback may write them to scratch.
pub struct OcrImage {
    pub location: String,
    pub source: String,
    pub format: String,
    pub bytes: Vec<u8>,
}

/// How the caller answers an image OCR request: `Ok(Some(text))` when text was
/// recognized, `Ok(None)` when the image had none, `Err` when OCR itself failed.
pub type OcrCallback<'a> = &'a mut dyn FnMut(&OcrImage) -> Result<Option<String>, String>;

/// Images OCR'd per document read: a bound on engine invocations for one file.
pub const MAX_OCR_IMAGES: usize = 50;

/// The end of every warning about images that were not OCR'd because the read did
/// not ask for OCR. It names how to ask, and `office_ocr_pass` drops warnings
/// ending in it once OCR ran.
pub const OCR_NOT_REQUESTED: &str = "OCR was not requested (read with --ocr to OCR them)";

/// Read `path` into canonical Markdown and its structured document metadata.
pub fn read_path(path: &Path) -> Result<ReadOutput, String> {
    read_path_with_options(path, None)
}

/// [`read_path`] with options. OCR is strictly opt-in: without a callback nothing
/// is recognized, matching the warnings the readers emit.
pub fn read_path_with_options(path: &Path, ocr: Option<OcrCallback>) -> Result<ReadOutput, String> {
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pptx" | "docx" | "xlsx" | "xlsm" => {
            let mut read = office::read_office(path, &ext)?;
            if let Some(callback) = ocr {
                office_ocr_pass(&mut read, path, callback);
            }
            Ok(read)
        }
        "doc" | "xls" | "ppt" => office::read_office(path, &ext),
        "pdf" => pdf::read_pdf_with(path, ocr),
        "html" | "htm" | "txt" | "md" | "markdown" | "log" | "toml" | "csv" | "tsv" | "json" | "yaml" | "yml" => text::read_text(path, &ext),
        _ => Err(format!("unsupported document format .{ext}")),
    }
}

/// OCR an Office file's embedded raster images and append what they said. The
/// "not OCR'd yet" warnings the reader emitted no longer apply once OCR ran.
fn office_ocr_pass(read: &mut ReadOutput, path: &Path, callback: OcrCallback) {
    let extracted = match extract_images(path) {
        Ok(extracted) => extracted,
        Err(error) => {
            read.document.warnings.push(format!("embedded images could not be extracted for OCR: {error}"));
            return;
        }
    };
    read.document.warnings.retain(|w| !w.contains(OCR_NOT_REQUESTED));
    let mut misses = 0usize;
    let mut recognized: Vec<(ExtractedImage, String)> = Vec::new();
    for image in extracted.images.iter().take(MAX_OCR_IMAGES) {
        let offer = OcrImage { location: image.location.clone(), source: image.source.clone(), format: image.format.clone(), bytes: image.bytes.clone() };
        match callback(&offer) {
            Ok(Some(text)) if !text.trim().is_empty() => recognized.push((image.clone(), text.trim().to_string())),
            Ok(_) => misses += 1,
            Err(error) => read.document.warnings.push(format!("{}: image OCR failed: {error}", image.location)),
        }
    }
    if extracted.images.len() > MAX_OCR_IMAGES {
        read.document.truncated = true;
        read.document.warnings.push(format!("only the first {MAX_OCR_IMAGES} embedded images were OCR'd"));
    }
    if recognized.is_empty() {
        if misses > 0 {
            read.document.warnings.push(format!("image OCR ran but recognized no text ({misses} images)"));
        }
        return;
    }
    read.markdown.push_str(
        "
## Image text (OCR)
",
    );
    for (image, text) in recognized {
        read.markdown.push_str(&format!(
            "
### {}

{}
",
            image.location, text
        ));
        read.document.ocr.push(DocumentOcr { location: image.location.clone(), source: image.source.clone(), text });
    }
}

/// The compatibility reader returns text only, with contiguous section numbers.
pub fn read_ooxml_text(input: &Path) -> Result<String, String> {
    fallback::legacy_text(input)
}

pub fn may_try_fallback(input: &Path, error: &str) -> bool {
    input.extension().and_then(|x| x.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")) && !error.contains("password-protected")
}

pub fn check_ocr_input(input: &Path) -> Result<(), String> {
    let ext = input.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !supported_extension(&ext) || !matches!(ext.as_str(), "pdf" | "pptx" | "docx" | "xlsx" | "xlsm") {
        return Err(format!("cpt read --ocr reads documents with images (pdf, pptx, docx, xlsx); .{ext} has no embedded images to recognize"));
    }
    Ok(())
}

const EXTENSIONS: &[&str] =
    &["pptx", "docx", "xlsx", "xlsm", "doc", "xls", "ppt", "pdf", "html", "htm", "txt", "md", "markdown", "log", "toml", "csv", "tsv", "json", "yaml", "yml"];

/// Whether this extension has a cpt-document reader.
pub fn supported_extension(ext: &str) -> bool {
    EXTENSIONS.contains(&ext)
}
