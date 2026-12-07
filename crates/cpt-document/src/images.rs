use pdf_oxide::extractors::ImageData;
use pdf_oxide::editor::DocumentEditor;
use std::io::Read;
use std::path::Path;

const MAX_IMAGES: usize = 100;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedImage {
    pub location: String,
    pub source: String,
    pub format: String,
    pub suggested_name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedImages {
    pub images: Vec<ExtractedImage>,
    pub warnings: Vec<String>,
    pub truncated: bool,
}

fn raster_extension(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpg"),
        "gif" => Some("gif"),
        "bmp" => Some("bmp"),
        "tif" | "tiff" => Some("tif"),
        "heic" => Some("heic"),
        _ => None,
    }
}

fn magic_matches(format: &str, bytes: &[u8]) -> bool {
    match format {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" => bytes.starts_with(b"\xff\xd8\xff"),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "bmp" => bytes.starts_with(b"BM"),
        "tif" => bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*"),
        "heic" => bytes.len() > 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1"),
        _ => false,
    }
}

fn push_limited(out: &mut ExtractedImages, image: ExtractedImage, why_full: &str) {
    if out.images.len() >= MAX_IMAGES {
        out.truncated = true;
        if !out.warnings.iter().any(|w| w == why_full) {
            out.warnings.push(why_full.into());
        }
        return;
    }
    let bytes = image.bytes.len();
    let total: usize = out.images.iter().map(|i| i.bytes.len()).sum();
    if bytes > MAX_IMAGE_BYTES || total + bytes > MAX_TOTAL_BYTES {
        out.truncated = true;
        out.warnings.push(format!("{} omitted: image byte limits would be exceeded", image.location));
        return;
    }
    out.images.push(image);
}

fn office_images(path: &Path, ext: &str) -> Result<ExtractedImages, String> {
    if matches!(ext, "doc" | "xls" | "ppt") {
        return Ok(ExtractedImages { warnings: vec!["legacy binary Office image extraction is not supported".into()], ..Default::default() });
    }
    let prefix = match ext {
        "pptx" => "ppt/media/",
        "docx" => "word/media/",
        "xlsx" | "xlsm" => "xl/media/",
        _ => return Ok(ExtractedImages::default()),
    };
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{} is not a readable zip package: {e}", path.display()))?;
    let mut out = ExtractedImages::default();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if !name.starts_with(prefix) {
            continue;
        }
        let Some(format) = raster_extension(&name) else {
            out.warnings.push(format!("{name}: vector or unsupported image format was not extracted"));
            continue;
        };
        if entry.size() as usize > MAX_IMAGE_BYTES {
            out.truncated = true;
            out.warnings.push(format!("{name}: image exceeds 16 MiB and was not extracted"));
            continue;
        }
        let mut bytes = Vec::new();
        entry.by_ref().take((MAX_IMAGE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
        if bytes.len() > MAX_IMAGE_BYTES {
            out.truncated = true;
            out.warnings.push(format!("{name}: image exceeds 16 MiB and was not extracted"));
            continue;
        }
        if !magic_matches(format, &bytes) {
            out.warnings.push(format!("{name}: image bytes do not match .{format}; not extracted"));
            continue;
        }
        let number = out.images.len() + 1;
        push_limited(
            &mut out,
            ExtractedImage {
                location: name.clone(),
                source: name,
                format: format.into(),
                suggested_name: format!("office-image-{number:03}.{format}"),
                bytes,
            },
            "more than 100 embedded images; remaining images were not extracted",
        );
    }
    Ok(out)
}

fn pdf_image_png(image: &pdf_oxide::extractors::PdfImage) -> Result<Vec<u8>, String> {
    if u64::from(image.width()) * u64::from(image.height()) > MAX_PIXELS {
        return Err("image exceeds 16 megapixels".into());
    }
    let dynamic = image.to_dynamic_image().map_err(|e| e.to_string())?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    dynamic.write_to(&mut cursor, image::ImageFormat::Png).map_err(|e| format!("PNG encode: {e}"))?;
    Ok(cursor.into_inner())
}

fn pdf_images(path: &Path) -> Result<ExtractedImages, String> {
    let mut editor = DocumentEditor::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pages = pdf_oxide::editor::EditableDocument::page_count(&mut editor).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = ExtractedImages::default();
    for page in 0..pages {
        let images = editor.source_mut().extract_images(page).unwrap_or_default();
        for (index, image) in images.iter().enumerate() {
            let location = format!("page {} image {}", page + 1, index + 1);
            let encoded = match image.data() {
                ImageData::Jpeg(bytes) if image.color_space().components() != 4 && bytes.len() <= MAX_IMAGE_BYTES => Ok((bytes.clone(), "jpg")),
                _ => pdf_image_png(image).map(|bytes| (bytes, "png")),
            };
            match encoded {
                Ok((bytes, format)) => {
                    push_limited(
                        &mut out,
                        ExtractedImage {
                            location: location.clone(),
                            source: format!("pdf {location}"),
                            format: format.into(),
                            suggested_name: format!("page-{:03}-image-{:03}.{format}", page + 1, index + 1),
                            bytes,
                        },
                        "more than 100 embedded images; remaining images were not extracted",
                    );
                }
                Err(error) => out.warnings.push(format!("{location}: {error}")),
            }
        }
    }
    Ok(out)
}

/// Extract raster embedded images into memory. The caller owns any governed write:
/// names are generated here, never taken from package paths.
pub fn extract_images(path: &Path) -> Result<ExtractedImages, String> {
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pptx" | "docx" | "xlsx" | "xlsm" | "doc" | "xls" | "ppt" => office_images(path, &ext),
        "pdf" => pdf_images(path),
        _ => Ok(ExtractedImages::default()),
    }
}
