//! PDF overlay options. Only the host opens the PDF and its companion file.
use super::{png_dimensions, OpReport};

/// Resolve CLI ranges and library indices against the editor's own page tree.
pub(crate) enum Pages<'a> {
    Spec(Option<&'a str>),
    Indices(Option<&'a [usize]>),
}

impl Pages<'_> {
    pub(crate) fn resolve(self, count: usize) -> Result<Vec<usize>, String> {
        if count == 0 {
            return Err("the pdf has no pages".into());
        }
        match self {
            Self::Spec(None) | Self::Indices(None) => Ok((0..count).collect()),
            Self::Spec(Some(spec)) => super::parse_page_spec(spec, count),
            Self::Indices(Some([])) => Err("select at least one page for the overlay".into()),
            Self::Indices(Some(indices)) => {
                let mut seen = std::collections::HashSet::new();
                let mut pages = Vec::new();
                for &index in indices {
                    if index >= count {
                        return Err(format!("page {} does not exist (document has {count} pages)", index.saturating_add(1)));
                    }
                    if seen.insert(index) {
                        pages.push(index);
                    }
                }
                Ok(pages)
            }
        }
    }
}

fn number(value: &str, flag: &str) -> Result<f32, String> {
    value.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{flag} needs a finite number"))
}

pub(crate) fn check_stamp(x: f32, y: f32, width: f32, height: Option<f32>) -> Result<(), String> {
    for (flag, value) in [("--x", x), ("--y", y)] {
        if !(-1_000_000.0..=1_000_000.0).contains(&value) {
            return Err(format!("stamp {flag} must be between -1000000 and 1000000 points"));
        }
    }
    for (flag, value) in [("--width", Some(width)), ("--height", height)] {
        // The stamp stream writes six fractional digits. Never emit a zero scale.
        if value.is_some_and(|v| v > 0.0 && v < 0.000001 && format!("{v:.6}") == "0.000000") {
            return Err(format!("stamp {flag} rounds to zero; use at least 0.000001 points"));
        }
        if value.is_some_and(|v| !(v > 0.0 && v <= 2000.0)) {
            return Err(format!("stamp {flag} must be greater than 0 and at most 2000 points"));
        }
    }
    Ok(())
}

/// Position in points from the lower left. An omitted height preserves aspect ratio.
#[derive(Debug)]
pub struct Stamp {
    x: f32,
    y: f32,
    width: f32,
    height: Option<f32>,
}

impl Stamp {
    pub fn parse(x: Option<&str>, y: Option<&str>, width: Option<&str>, height: Option<&str>) -> Result<Self, String> {
        let x = number(x.unwrap_or("36"), "--x")?;
        let y = number(y.unwrap_or("36"), "--y")?;
        let width = number(width.unwrap_or("144"), "--width")?;
        let height = height.map(|s| number(s, "--height")).transpose()?;
        check_stamp(x, y, width, height)?;
        Ok(Self { x, y, width, height })
    }

    pub fn apply(&self, pdf: &[u8], png: &[u8], pages: Option<&str>) -> Result<(Vec<u8>, OpReport), String> {
        let height = match self.height {
            Some(height) => height,
            None => {
                let (w, h) = png_dimensions(png).ok_or("the stamp image is not a readable PNG")?;
                let height = self.width * h as f32 / w as f32;
                if height > 2000.0 {
                    return Err("automatic stamp height exceeds 2000 points; reduce --width or provide --height".into());
                }
                height
            }
        };
        crate::pdf_lowlevel::pdf_stamp_png_lowlevel(pdf, png, self.x, self.y, self.width, height, Pages::Spec(pages))
    }
}

/// Text and visual settings for a centered watermark.
#[derive(Debug)]
pub struct Watermark<'a> {
    text: &'a str,
    size: f32,
    opacity: f32,
    degrees: f32,
}

impl<'a> Watermark<'a> {
    pub fn parse(text: &'a str, size: Option<&str>, opacity: Option<&str>, degrees: Option<&str>) -> Result<Self, String> {
        let size = number(size.unwrap_or("48"), "--size")?;
        let opacity = number(opacity.unwrap_or("0.2"), "--opacity")?;
        let degrees = number(degrees.unwrap_or("45"), "--degrees")?;
        crate::pdf_edit::check_watermark(text, size, opacity, degrees)?;
        Ok(Self { text, size, opacity, degrees })
    }

    pub fn apply(&self, pdf: &[u8], font: &[u8], pages: Option<&str>) -> Result<(Vec<u8>, OpReport), String> {
        crate::pdf_edit::pdf_watermark_text(pdf, self.text, font, self.size, self.opacity, self.degrees, Pages::Spec(pages))
    }
}
