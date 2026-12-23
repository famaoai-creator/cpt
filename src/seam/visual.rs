//! Still images from registered cameras and window backends.
use super::media::{collect, named, CaptureDevices, Input};
use cpt_adapter::driver::media::FRAME;
use std::time::Duration;
pub struct FrameSample {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl CaptureDevices {
    pub fn frame(
        &self,
        camera: &Input,
        fps: Option<u32>,
        max_width: Option<u32>,
        timeout: Duration,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<FrameSample, String> {
        let mut job = self.job(FRAME);
        job.options.insert("camera".into(), camera.index.to_string());
        named(&mut job, "camera", camera);
        if let Some(fps) = fps {
            job.options.insert("camera_fps".into(), fps.to_string());
        }
        if let Some(width) = max_width {
            job.options.insert("still_max_width".into(), width.to_string());
        }
        let bytes = collect(self.command(&job)?, false, 16 * 1024 * 1024, timeout, authorize)?;
        let (width, height) = validate_image(&bytes, "jpg", true)?;
        Ok(FrameSample { bytes, width, height })
    }
}

/// Limit compressed input separately from decoder memory: at most 256 MiB for the
/// decoder; a frame that is not decoded has at most 16 MiPixels. The checks themselves
/// are `cpt_document::inspect_image`'s.
pub(super) fn validate_image(bytes: &[u8], ext: &str, decode: bool) -> Result<(u32, u32), String> {
    use cpt_document::{ImageLimits, Raster};
    let format = match ext {
        "png" => Raster::Png,
        "jpg" => Raster::Jpeg,
        _ => return Err(format!("incomplete {ext} image")),
    };
    if decode {
        let limits = ImageLimits { max_pixels: 16_777_216, max_side: u32::MAX, max_alloc: 256 << 20, require_end: true };
        let (header, _) = cpt_document::decode_image(bytes, Some(format), &limits)?;
        Ok((header.width, header.height))
    } else {
        let limits = ImageLimits { max_pixels: 16_777_216, max_side: u32::MAX, max_alloc: 256 << 20, require_end: true };
        let header = cpt_document::inspect_image(bytes, Some(format), &limits)?;
        Ok((header.width, header.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_require_the_expected_format_and_a_decodable_body() {
        for (format, ext, other) in [(image::ImageFormat::Png, "png", "jpg"), (image::ImageFormat::Jpeg, "jpg", "png")] {
            let mut out = std::io::Cursor::new(Vec::new());
            image::GrayImage::new(8, 8).write_to(&mut out, format).unwrap();
            let bytes = out.into_inner();
            validate_image(&bytes, ext, true).unwrap();
            assert!(validate_image(&bytes, other, true).is_err());
            assert!(validate_image(&bytes[..bytes.len() - 1], ext, true).is_err());
            let broken = [&bytes[..8], &bytes[bytes.len() - 12..]].concat();
            assert!(validate_image(&broken, ext, true).is_err());
        }
    }

    #[test]
    fn frames_read_only_by_header_are_bounded_at_16_mipixels() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::GrayImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        validate_image(&png(4096, 4096), "png", false).unwrap();
        let err = validate_image(&png(4097, 4096), "png", false).unwrap_err();
        assert!(err.contains("larger than 16777216 pixels"), "{err}");
        let err_decode = validate_image(&png(4097, 4096), "png", true).unwrap_err();
        assert!(err_decode.contains("larger than 16777216 pixels"), "{err_decode}");
        assert!(validate_image(&png(4, 4), "gif", false).is_err());
    }
}
