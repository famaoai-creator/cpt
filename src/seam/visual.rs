//! Still images from registered cameras and window backends.
use super::media::{collect, named, CaptureDevices, Input};
use cpt_adapter::driver::media::FRAME;
use std::time::Duration;
impl CaptureDevices {
    pub fn frame(&self, camera: &Input, fps: Option<u32>, timeout: Duration, authorize: impl FnMut() -> Result<(), String>) -> Result<Vec<u8>, String> {
        let mut job = self.job(FRAME);
        job.options.insert("camera".into(), camera.index.to_string());
        named(&mut job, "camera", camera);
        if let Some(fps) = fps {
            job.options.insert("camera_fps".into(), fps.to_string());
        }
        let bytes = collect(self.command(&job)?, false, 16 * 1024 * 1024, timeout, authorize)?;
        validate_image(&bytes, "jpg", true)?;
        Ok(bytes)
    }
}

/// Limit compressed input separately from decoder memory. Some decoders
/// accept a truncated stream, so require the end marker as well.
pub(super) fn validate_image(bytes: &[u8], ext: &str, decode: bool) -> Result<(), String> {
    use image::ImageFormat;
    let format = match ext {
        "png" if bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82") => ImageFormat::Png,
        "jpg" if bytes.ends_with(&[0xff, 0xd9]) => ImageFormat::Jpeg,
        _ => return Err(format!("incomplete {ext} image")),
    };
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(format!("expected a {ext} image"));
    }
    {
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 << 20);
        reader.limits(limits);
        if decode {
            reader.decode().map_err(|e| format!("invalid {ext} image: {e}"))?;
        } else {
            let (w, h) = reader.into_dimensions().map_err(|e| format!("invalid {ext} header: {e}"))?;
            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_777_216 {
                return Err("frame dimensions exceed 16 MiPixels or are empty".into());
            }
        }
    }
    Ok(())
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
}
