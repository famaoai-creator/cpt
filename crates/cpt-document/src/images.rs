pub use cpt_client::raster::{decode_image, inspect_image, ImageHeader, ImageLimits, Raster};
use pdf_oxide::editor::DocumentEditor;
use pdf_oxide::extractors::ImageData;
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
        let Some(format) = name.rsplit('.').next().and_then(Raster::from_extension) else {
            out.warnings.push(format!("{name}: vector or unsupported image format was not extracted"));
            continue;
        };
        if entry.size() as usize > MAX_IMAGE_BYTES {
            out.truncated = true;
            out.warnings.push(format!("{name}: image exceeds 16 MiB and was not extracted"));
            continue;
        }
        let bytes = match cpt_client::files::read_at_most(&mut entry, MAX_IMAGE_BYTES as u64) {
            Ok(bytes) => bytes,
            Err(e) if cpt_client::files::too_large(&e).is_some() => {
                out.truncated = true;
                out.warnings.push(format!("{name}: image exceeds 16 MiB and was not extracted"));
                continue;
            }
            Err(e) => return Err(format!("{name}: {e}")),
        };
        if !format.matches(&bytes) {
            out.warnings.push(format!("{name}: image bytes do not match .{}; not extracted", format.extension()));
            continue;
        }
        let (number, format) = (out.images.len() + 1, format.extension());
        push_limited(
            &mut out,
            ExtractedImage { location: name.clone(), source: name, format: format.into(), suggested_name: format!("office-image-{number:03}.{format}"), bytes },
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

/// A picture's perceptual fingerprint: a 64-bit grayscale difference hash (9×8) paired
/// with a 4×4 RGB average color grid (48 bytes, `[r, g, b]` per cell). Combining both
/// catches isoluminant color shifts and small regional changes that grayscale dHash misses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualFingerprint {
    pub dhash: u64,
    pub grid: [u8; 48],
}

impl VisualFingerprint {
    /// The 48-byte RGB grid formatted as 96 lowercase hexadecimal digits.
    pub fn grid_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(self.grid.len() * 2);
        for b in self.grid {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }
}

/// Compute both the grayscale dHash (9×8) and the 4×4 RGB average color grid (from a 32×32
/// RGB resize, 8×8 pixels per cell) in a single bounded decode. PNG and JPEG only, at most
/// 16 megapixels.
pub fn visual_fingerprint(bytes: &[u8]) -> Result<VisualFingerprint, String> {
    const LIMITS: ImageLimits = ImageLimits { max_pixels: MAX_PIXELS, max_side: u32::MAX, max_alloc: MAX_PIXELS * 4 + (1 << 20), require_end: false };
    let (_, picture) = decode_image(bytes, None, &LIMITS).map_err(|e| format!("picture: {e}"))?;
    let small = image::imageops::resize(&picture.to_luma8(), 9, 8, image::imageops::FilterType::Triangle);
    let mut dhash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            dhash = (dhash << 1) | u64::from(small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0]);
        }
    }
    let rgb = image::imageops::resize(&picture.to_rgb8(), 32, 32, image::imageops::FilterType::Triangle);
    let mut grid = [0u8; 48];
    for row in 0..4usize {
        for col in 0..4usize {
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for y in (row * 8)..((row + 1) * 8) {
                for x in (col * 8)..((col + 1) * 8) {
                    let p = rgb.get_pixel(x as u32, y as u32);
                    sr += u32::from(p[0]);
                    sg += u32::from(p[1]);
                    sb += u32::from(p[2]);
                }
            }
            let base = (row * 4 + col) * 3;
            grid[base] = (sr / 64) as u8;
            grid[base + 1] = (sg / 64) as u8;
            grid[base + 2] = (sb / 64) as u8;
        }
    }
    Ok(VisualFingerprint { dhash, grid })
}

/// A picture's difference hash: the picture in grey, shrunk to 9×8, one bit per pair of
/// neighbours (is the left one brighter). Near-identical pictures (the same slide shown
/// again, a cursor moved) differ in few bits; another slide in many. PNG and JPEG only,
/// at most 16 megapixels.
pub fn image_fingerprint(bytes: &[u8]) -> Result<u64, String> {
    visual_fingerprint(bytes).map(|v| v.dhash)
}

#[cfg(test)]
mod fingerprint_tests {
    use super::image_fingerprint;

    fn png(f: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let img = image::GrayImage::from_fn(64, 48, |x, y| image::Luma([f(x, y)]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_same_picture_has_the_same_fingerprint_and_another_slide_a_distant_one() {
        let a = png(|x, _| (x * 4) as u8);
        let nudged = png(|x, y| (x * 4) as u8 + u8::from(x == 3 && y == 3));
        let b = png(|x, _| 255 - (x * 4) as u8);
        let (fa, fn_, fb) = (image_fingerprint(&a).unwrap(), image_fingerprint(&nudged).unwrap(), image_fingerprint(&b).unwrap());
        assert!((fa ^ fn_).count_ones() <= 2);
        assert!((fa ^ fb).count_ones() > 32);
        assert!(image_fingerprint(b"not a picture").is_err());

        // Isoluminant color change: grayscale dHash is identical (0 distance), RGB grid differs sharply.
        let encode_rgb = |rgb: [u8; 3]| {
            let img = image::RgbImage::from_fn(64, 48, |_, _| image::Rgb(rgb));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let va = super::visual_fingerprint(&encode_rgb([180, 50, 50])).unwrap();
        let vb = super::visual_fingerprint(&encode_rgb([50, 180, 50])).unwrap();
        assert_eq!((va.dhash ^ vb.dhash).count_ones(), 0);
        assert_ne!(va.grid, vb.grid);
        assert_eq!(va.grid_hex().len(), 96);
    }
}

#[cfg(test)]
mod check_tests {
    use super::*;

    const ROOMY: ImageLimits = ImageLimits { max_pixels: 1 << 20, max_side: 4096, max_alloc: 64 << 20, require_end: true };

    fn encoded(format: image::ImageFormat, w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(w, h).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn each_format_is_known_by_its_extension_and_its_leading_bytes() {
        let samples: [(&str, Raster, &[u8]); 8] = [
            ("png", Raster::Png, b"\x89PNG\r\n\x1a\n...."),
            ("JPEG", Raster::Jpeg, b"\xff\xd8\xff\xe0...."),
            ("gif", Raster::Gif, b"GIF87a...."),
            ("gif", Raster::Gif, b"GIF89a...."),
            ("bmp", Raster::Bmp, b"BM........"),
            ("tiff", Raster::Tiff, b"II*\0......"),
            ("tif", Raster::Tiff, b"MM\0*......"),
            ("heic", Raster::Heic, b"\0\0\0\x18ftypheic\0\0"),
        ];
        for (ext, format, bytes) in samples {
            assert_eq!(Raster::from_extension(ext), Some(format), "{ext}");
            assert_eq!(Raster::sniff(bytes), Some(format), "{ext}");
            assert!(format.matches(bytes));
            assert_eq!(Raster::from_extension(format.extension()), Some(format));
        }
        assert_eq!(Raster::from_extension("svg"), None);
        assert_eq!(Raster::sniff(b"\xff\xd8\x00 not a jpeg"), None);
        assert_eq!(Raster::sniff(b"\0\0\0\x18ftypheic"), None, "a heic box needs more than its brand");
        assert!(!Raster::Png.matches(b"\x89PNG"));
    }

    #[test]
    fn png_and_jpeg_are_checked_whole_and_by_their_own_bytes() {
        for (format, raster, other) in [(image::ImageFormat::Png, Raster::Png, Raster::Jpeg), (image::ImageFormat::Jpeg, Raster::Jpeg, Raster::Png)] {
            let bytes = encoded(format, 6, 4);
            let header = inspect_image(&bytes, Some(raster), &ROOMY).unwrap();
            assert_eq!(header, ImageHeader { format: raster, width: 6, height: 4 });
            assert_eq!(inspect_image(&bytes, None, &ROOMY).unwrap(), header);
            let (_, picture) = decode_image(&bytes, None, &ROOMY).unwrap();
            assert_eq!((picture.width(), picture.height()), (6, 4));
            assert!(inspect_image(&bytes, Some(other), &ROOMY).is_err());
            let truncated = inspect_image(&bytes[..bytes.len() - 1], Some(raster), &ROOMY).unwrap_err();
            assert!(truncated.starts_with("incomplete"), "{truncated}");
            let trailing = [bytes.as_slice(), b"appended"].concat();
            assert!(inspect_image(&trailing, None, &ROOMY).is_err(), "bytes after the end are refused");
            let pixels_only = ImageLimits { require_end: false, ..ROOMY };
            assert_eq!(decode_image(&trailing, None, &pixels_only).unwrap().0, header, "unless only the pixels are kept");
            let hollow = [&bytes[..8], &bytes[bytes.len() - 12..]].concat();
            assert!(decode_image(&hollow, Some(raster), &ROOMY).is_err());
        }
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0; 20]);
        assert!(inspect_image(&gif, None, &ROOMY).is_err());
        assert!(inspect_image(&gif, Some(Raster::Gif), &ROOMY).unwrap_err().contains("not checked"));
        assert!(inspect_image(b"", None, &ROOMY).is_err());
    }

    #[test]
    fn each_caller_s_limits_bound_pixels_sides_and_decoder_memory() {
        let bytes = encoded(image::ImageFormat::Png, 64, 32);
        let at = |max_pixels, max_side, max_alloc| ImageLimits { max_pixels, max_side, max_alloc, require_end: true };
        inspect_image(&bytes, None, &at(64 * 32, 64, 1 << 20)).unwrap();
        assert!(inspect_image(&bytes, None, &at(64 * 32 - 1, 64, 1 << 20)).unwrap_err().contains("larger than"));
        assert!(inspect_image(&bytes, None, &at(1 << 20, 63, 1 << 20)).is_err());
        decode_image(&bytes, None, &at(1 << 20, 64, 1 << 20)).unwrap();
        assert!(decode_image(&bytes, None, &at(1 << 20, 64, 1024)).is_err(), "64x32 RGB needs more than 1 KiB");
    }
}
