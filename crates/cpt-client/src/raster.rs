//! Bounded PNG and JPEG validation for callers that handle images.

/// A raster format, known by its leading (magic) bytes. The one table cpt uses to tell
/// what a picture is: file extensions name a format, the bytes must then agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raster {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Tiff,
    Heic,
}

impl Raster {
    /// The format a file extension names (`jpg` and `jpeg`, `tif` and `tiff`), any case.
    pub fn from_extension(ext: &str) -> Option<Raster> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "png" => Raster::Png,
            "jpg" | "jpeg" => Raster::Jpeg,
            "gif" => Raster::Gif,
            "bmp" => Raster::Bmp,
            "tif" | "tiff" => Raster::Tiff,
            "heic" => Raster::Heic,
            _ => return None,
        })
    }

    /// The extension cpt writes for the format.
    pub fn extension(self) -> &'static str {
        match self {
            Raster::Png => "png",
            Raster::Jpeg => "jpg",
            Raster::Gif => "gif",
            Raster::Bmp => "bmp",
            Raster::Tiff => "tif",
            Raster::Heic => "heic",
        }
    }

    /// Whether `bytes` start as this format does.
    pub fn matches(self, bytes: &[u8]) -> bool {
        match self {
            Raster::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            Raster::Jpeg => bytes.starts_with(b"\xff\xd8\xff"),
            Raster::Gif => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
            Raster::Bmp => bytes.starts_with(b"BM"),
            Raster::Tiff => bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*"),
            Raster::Heic => bytes.len() > 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1"),
        }
    }

    /// The format `bytes` start as, if any.
    pub fn sniff(bytes: &[u8]) -> Option<Raster> {
        [Raster::Png, Raster::Jpeg, Raster::Gif, Raster::Bmp, Raster::Tiff, Raster::Heic].into_iter().find(|f| f.matches(bytes))
    }

    /// Whether `bytes` end as a whole stream of this format does: PNG with its IEND chunk,
    /// JPEG with its end-of-image marker. Some decoders accept a truncated stream, and
    /// bytes after the end are not part of the picture.
    fn complete(self, bytes: &[u8]) -> bool {
        match self {
            Raster::Png => bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82"),
            Raster::Jpeg => bytes.ends_with(&[0xff, 0xd9]),
            _ => false,
        }
    }

    fn decoder(self) -> Option<image::ImageFormat> {
        match self {
            Raster::Png => Some(image::ImageFormat::Png),
            Raster::Jpeg => Some(image::ImageFormat::Jpeg),
            _ => None,
        }
    }
}

/// How large a checked picture may be. Each caller passes its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    /// The most pixels (width × height); zero-sized pictures are always refused.
    pub max_pixels: u64,
    /// The most pixels along either side.
    pub max_side: u32,
    /// The most bytes the decoder may allocate.
    pub max_alloc: u64,
    /// Require the format's end marker as the last bytes (PNG's IEND chunk, JPEG's
    /// end-of-image). Set it whenever the bytes themselves are kept or passed on: some
    /// decoders accept a truncated stream, and bytes after the end are not the picture.
    /// A caller that keeps only re-encoded pixels may leave it off.
    pub require_end: bool,
}

/// A PNG or JPEG that passed [`inspect_image`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageHeader {
    pub format: Raster,
    pub width: u32,
    pub height: u32,
}

/// Check a PNG or JPEG without decoding its pixels: the bytes must start as the format
/// does (as `expected`, when given) and, with `limits.require_end`, end as it does; the
/// header must parse, and the size must be within `limits`. Only PNG and JPEG are accepted.
pub fn inspect_image(bytes: &[u8], expected: Option<Raster>, limits: &ImageLimits) -> Result<ImageHeader, String> {
    let format = match expected {
        Some(format) => format,
        None => Raster::sniff(bytes).filter(|f| f.decoder().is_some()).ok_or("expected a png or jpg image")?,
    };
    let ext = format.extension();
    let decoder = format.decoder().ok_or_else(|| format!("{ext} images are not checked; expected png or jpg"))?;
    if limits.require_end && !format.complete(bytes) {
        return Err(format!("incomplete {ext} image"));
    }
    if !format.matches(bytes) {
        return Err(format!("expected a {ext} image"));
    }
    let (width, height) = reader(bytes, decoder, limits).into_dimensions().map_err(|e| format!("invalid {ext} header: {e}"))?;
    if width == 0 || height == 0 || width.max(height) > limits.max_side || u64::from(width) * u64::from(height) > limits.max_pixels {
        return Err(format!("{ext} image is empty or larger than {} pixels ({} per side)", limits.max_pixels, limits.max_side));
    }
    Ok(ImageHeader { format, width, height })
}

/// [`inspect_image`], then decode every pixel within `limits`.
pub fn decode_image(bytes: &[u8], expected: Option<Raster>, limits: &ImageLimits) -> Result<(ImageHeader, image::DynamicImage), String> {
    let header = inspect_image(bytes, expected, limits)?;
    let decoder = header.format.decoder().ok_or("expected png or jpg")?;
    let picture = reader(bytes, decoder, limits).decode().map_err(|e| format!("invalid {} image: {e}", header.format.extension()))?;
    Ok((header, picture))
}

fn reader<'a>(bytes: &'a [u8], format: image::ImageFormat, limits: &ImageLimits) -> image::ImageReader<std::io::Cursor<&'a [u8]>> {
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut bound = image::Limits::default();
    bound.max_image_width = Some(limits.max_side);
    bound.max_image_height = Some(limits.max_side);
    bound.max_alloc = Some(limits.max_alloc);
    reader.limits(bound);
    reader
}
