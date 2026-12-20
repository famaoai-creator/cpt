//! A renderer's width model for slide text, without fonts or rendering.
//!
//! Ported from Kyberion's `protocol-text-fit` and `ja-line-break`: full-width glyphs are
//! 1em, about ¼em of space is inserted where CJK meets Latin, lines break at any CJK
//! character (kinsoku permitting) but never inside a Latin word, and a line is
//! size × 1.2 × line spacing tall. Calibrated there against LibreOffice; it decides
//! a fit with a margin, it does not typeset.

/// Points per inch; slide geometry is EMU (914400 per inch), type is points.
pub const POINTS_PER_INCH: f64 = 72.0;
pub const EMU_PER_INCH: f64 = 914_400.0;
/// Single line height as a multiple of font size (ascent + descent + gap).
pub const LINE_FACTOR: f64 = 1.2;
/// The last line's leading below the glyphs is not visible ink.
pub const LAST_LINE_SLACK_EM: f64 = 0.15;
/// Autospace a renderer inserts between CJK and Latin runs (em).
const CJK_LATIN_AUTOSPACE_EM: f64 = 0.25;
/// A run wider than the area by less than this still wraps (geometry is rounded), so
/// "exactly fits" counts as a wrap.
const FIT_EPSILON_EM: f64 = 0.05;

/// Square in a CJK font: ideographs, kana, full-width forms, and the symbol blocks
/// Japanese slides use (①, →, ■, ※, ★).
pub fn is_fullwidth(c: char) -> bool {
    let code = c as u32;
    matches!(code,
        0x1100..=0x115f | 0x203b | 0x2190..=0x21ff | 0x2460..=0x24ff | 0x2500..=0x25ff | 0x2600..=0x27bf
        | 0x2e80..=0x303f | 0x3041..=0x33ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xa000..=0xa4cf
        | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff01..=0xff60 | 0xffe0..=0xffe6)
}

/// Japanese text that needs an East Asian font: kana, ideographs, CJK punctuation and
/// full-width forms (not the symbol blocks, which Latin fonts often carry).
pub fn is_japanese(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x303f | 0x3041..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0xff01..=0xff9f)
}

/// Latin advance widths per character class, in em.
struct LatinMetrics {
    lower: f64,
    upper: f64,
    digit: f64,
    narrow: f64,
    wide: f64,
    punct: f64,
    space: f64,
    /// Bold widening of Latin glyphs (CJK bold faces keep the 1em advance).
    bold: f64,
}

/// Helvetica / Arial class averages (within ±5% in LibreOffice 25.8).
const PROPORTIONAL: LatinMetrics = LatinMetrics { lower: 0.52, upper: 0.66, digit: 0.56, narrow: 0.25, wide: 0.85, punct: 0.4, space: 0.27, bold: 1.08 };
/// BIZ UD (universal-design) faces set Latin about a quarter wider. Unmeasured faces use
/// the proportional table: guessing wider would report wraps a renderer never makes.
const BIZ_UD: LatinMetrics = LatinMetrics { lower: 0.66, upper: 0.76, digit: 0.75, narrow: 0.35, wide: 0.95, punct: 0.55, space: 0.3, bold: 1.03 };

fn metrics(latin_font: Option<&str>) -> &'static LatinMetrics {
    let family = latin_font.unwrap_or("").to_lowercase();
    let compact: String = family.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("bizud") {
        &BIZ_UD
    } else {
        &PROPORTIONAL
    }
}

fn is_latin_word(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn char_em(c: char, m: &LatinMetrics) -> f64 {
    if matches!(c, ' ' | '\t' | '\u{a0}') {
        return m.space;
    }
    if is_fullwidth(c) {
        return 1.0;
    }
    if ('\u{ff61}'..='\u{ff9f}').contains(&c) {
        return 0.5;
    }
    if "iljtfrI.,:;'|!`".contains(c) {
        m.narrow
    } else if "mwMW@%&".contains(c) {
        m.wide
    } else if "()[]{}-/\\\"*+=<>~^_#$?".contains(c) {
        m.punct
    } else if c.is_ascii_uppercase() {
        m.upper
    } else if c.is_ascii_digit() {
        m.digit
    } else {
        m.lower
    }
}

/// Advance widths read from a font file, in em; `None` where the face has no glyph.
pub trait Glyphs {
    fn advance_em(&self, c: char) -> Option<f64>;
}

/// The faces a line is set in, when this machine has them: full-width characters take
/// the East Asian face, the rest the Latin one, each falling back to the other and then
/// to the class model.
#[derive(Clone, Copy, Default)]
pub struct Faces<'a> {
    pub latin: Option<&'a dyn Glyphs>,
    pub ea: Option<&'a dyn Glyphs>,
    /// Set Japanese and Latin side by side, as PowerPoint does; LibreOffice (and the
    /// model by default) puts about a quarter em between them.
    pub no_autospace: bool,
}

impl Faces<'_> {
    /// Every visible character of `text` has a glyph in one of the faces: its width is
    /// measured, not estimated.
    pub fn measures(&self, text: &str) -> bool {
        text.chars().filter(|c| !c.is_whitespace()).all(|c| measured(c, *self).is_some())
    }
}

fn measured(c: char, faces: Faces) -> Option<f64> {
    let (first, second) = if is_fullwidth(c) { (faces.ea, faces.latin) } else { (faces.latin, faces.ea) };
    first.and_then(|f| f.advance_em(c)).or_else(|| second.and_then(|f| f.advance_em(c)))
}

/// Width of a run of text in em, including the CJK↔Latin autospace.
pub fn width_em(text: &str, bold: bool, latin_font: Option<&str>) -> f64 {
    width_em_with(text, bold, latin_font, Faces::default())
}

/// [`width_em`] with the faces' own advances where they have the glyph. A face picked
/// for bold carries its bold widths, so the class model's bold widening applies only to
/// characters no face had.
pub fn width_em_with(text: &str, bold: bool, latin_font: Option<&str>, faces: Faces) -> f64 {
    let m = metrics(latin_font);
    let mut em = 0.0;
    let mut prev: Option<char> = None;
    for c in text.chars() {
        let full = is_fullwidth(c);
        em += match measured(c, faces) {
            Some(w) => w,
            None if full => 1.0,
            None => char_em(c, m) * if bold { m.bold } else { 1.0 },
        };
        if let Some(p) = prev.filter(|_| !faces.no_autospace) {
            if (is_fullwidth(p) && is_latin_word(c)) || (full && is_latin_word(p)) {
                em += CJK_LATIN_AUTOSPACE_EM;
            }
        }
        prev = Some(c);
    }
    em
}

/// May not start a line: closing brackets, small kana, punctuation, the prolonged mark.
pub fn no_line_start(c: char) -> bool {
    "、。，．・：；？！゛゜ー―～…‥）〕］｝〉》」』】〙〗’”%‰℃ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ々ゝゞヽヾ)]},.!?:;".contains(c)
}

/// May not end a line: opening brackets.
pub fn no_line_end(c: char) -> bool {
    "（〔［｛〈《「『【〘〖‘“([{".contains(c)
}

pub fn kinsoku_allows_break(before: Option<char>, after: Option<char>) -> bool {
    match (before, after) {
        (Some(b), Some(a)) => !no_line_start(a) && !no_line_end(b),
        _ => true,
    }
}

/// Wrap one paragraph the way a renderer does: greedy; CJK may break between any two
/// characters (kinsoku permitting); Latin words stay whole unless one is wider than the
/// line. Returns the rendered lines.
/// Measures with the faces this machine has, where it has them.
pub fn wrap_with(paragraph: &str, max_em: f64, bold: bool, latin_font: Option<&str>, faces: Faces) -> Vec<String> {
    if paragraph.is_empty() || max_em <= 0.0 {
        return vec![paragraph.to_string()];
    }
    // Units: a Latin word with its trailing spaces, or one other character.
    let chars: Vec<char> = paragraph.chars().collect();
    let mut units: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_fullwidth(chars[i]) && chars[i] != ' ' {
            let mut j = i;
            while j < chars.len() && !is_fullwidth(chars[j]) && chars[j] != ' ' {
                j += 1;
            }
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            units.push(chars[i..j].iter().collect());
            i = j;
        } else {
            units.push(chars[i].to_string());
            i += 1;
        }
    }
    let width = |s: &str| width_em_with(s.trim_end(), bold, latin_font, faces);
    let limit = max_em - FIT_EPSILON_EM;
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for unit in units {
        let candidate = format!("{current}{unit}");
        if current.is_empty() || width(&candidate) <= limit {
            current = candidate;
        } else {
            // Kinsoku: a unit that may not start a line pulls the previous character
            // down with it; an opening bracket may not end the line either.
            let mut prev: Vec<char> = current.chars().collect();
            let last = prev.last().copied();
            if !kinsoku_allows_break(last, unit.chars().next()) && prev.len() > 1 {
                prev.pop();
                lines.push(prev.iter().collect::<String>().trim_end().to_string());
                current = format!("{}{unit}", last.unwrap_or_default());
            } else {
                lines.push(current.trim_end().to_string());
                current = unit.trim_start().to_string();
            }
        }
        // A single word wider than the line breaks mid-word, also when it starts the
        // paragraph (Kyberion's model split it only after a wrap).
        while width(&current) > limit && current.chars().count() > 1 {
            let cs: Vec<char> = current.chars().collect();
            let mut cut = cs.len() - 1;
            while cut > 1 && width(&cs[..cut].iter().collect::<String>()) > limit {
                cut -= 1;
            }
            lines.push(cs[..cut].iter().collect());
            current = cs[cut..].iter().collect();
        }
    }
    lines.push(current.trim_end().to_string());
    lines
}

/// The text rectangle of a preset shape as insets (top, right, bottom, left) in inches,
/// from the preset formulas with default adjust values. `None` for a preset the model
/// does not know: the caller reports it as undecidable rather than guessing.
pub fn preset_insets(preset: &str, w: f64, h: f64, adj: Option<f64>) -> Option<[f64; 4]> {
    let ss = w.min(h);
    let none = [0.0; 4];
    Some(match preset {
        "rect" | "flowChartProcess" | "snip1Rect" => none,
        "roundRect" => {
            let d = ss * adj.unwrap_or(16667.0).min(50000.0) * 0.29289 / 100000.0;
            [d; 4]
        }
        "flowChartAlternateProcess" => [ss / 6.0 * 0.29289; 4],
        "ellipse" | "flowChartConnector" => {
            let (dx, dy) = (w / 2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2), h / 2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2));
            [dy, dx, dy, dx]
        }
        "homePlate" | "pentagon" => {
            let a = adj.unwrap_or(50000.0).min(100000.0 * w / ss);
            [0.0, ss * a / 100000.0 / 2.0, 0.0, 0.0]
        }
        "chevron" => {
            let a = adj.unwrap_or(50000.0).min(100000.0 * w / ss);
            let x1 = ss * a / 100000.0;
            if x1 < w - x1 {
                [0.0, x1, 0.0, x1]
            } else {
                none
            }
        }
        "rightArrow" | "leftArrow" | "leftRightArrow" => {
            // Default adjusts (50000, 50000): text sits in the shaft.
            let dx1 = ss * 0.5;
            let dy1 = h / 4.0;
            let side = dx1 - (h / 2.0 - dy1) * dx1 / (h / 2.0);
            match preset {
                "rightArrow" => [dy1, side, dy1, 0.0],
                "leftArrow" => [dy1, 0.0, dy1, side],
                _ => [dy1, side, dy1, side],
            }
        }
        "triangle" => [h / 2.0, w / 4.0, 0.0, w / 4.0],
        "diamond" => [h / 4.0, w / 4.0, h / 4.0, w / 4.0],
        "octagon" => [ss * adj.unwrap_or(29289.0).min(50000.0) / 200000.0; 4],
        "plaque" => [ss * adj.unwrap_or(16667.0).min(50000.0) * std::f64::consts::FRAC_1_SQRT_2 / 100000.0; 4],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The expected values are Kyberion's protocol-text-fit tests for the same inputs.
    #[test]
    fn full_width_is_one_em_and_cjk_latin_boundaries_add_a_quarter() {
        assert_eq!(width_em("日本語", false, None), 3.0);
        assert!((width_em("API連携", false, None) - (0.66 + 0.66 + 0.25 + 0.25 + 2.0)).abs() < 1e-9);
        assert!(width_em("Window", false, Some("BIZ UDPゴシック")) > width_em("Window", false, Some("Arial")));
        assert!(width_em("ab", true, None) > width_em("ab", false, None));
        assert_eq!(width_em("漢字", true, None), 2.0, "CJK bold keeps the 1em advance");
    }

    #[test]
    fn measured_faces_replace_the_model_where_they_have_the_glyph() {
        struct Half;
        impl Glyphs for Half {
            fn advance_em(&self, c: char) -> Option<f64> {
                c.is_ascii_alphabetic().then_some(0.5)
            }
        }
        let half = Half;
        let faces = Faces { latin: Some(&half), ea: None, no_autospace: false };
        assert_eq!(width_em_with("abcd", false, None, faces), 2.0);
        assert!(faces.measures("abcd") && !faces.measures("ab日本"), "日本 has no glyph in the face");
        // A full-width character no face has stays 1em; the Japanese–Latin space is optional.
        assert_eq!(width_em_with("ab日", false, None, faces), 1.0 + 1.0 + CJK_LATIN_AUTOSPACE_EM);
        assert_eq!(width_em_with("ab日", false, None, Faces { no_autospace: true, ..faces }), 2.0);
    }

    #[test]
    fn wrapping_keeps_latin_words_whole_and_obeys_kinsoku() {
        assert_eq!(wrap_with("あいう。", 3.5, false, None, Faces::default()), ["あい", "う。"], "。 pulls the previous character down");
        assert_eq!(wrap_with("hello world", 3.5, false, None, Faces::default()), ["hello", "world"]);
        assert_eq!(wrap_with("短い", 10.0, false, None, Faces::default()), ["短い"]);
        assert_eq!(
            wrap_with("あ「かぎ」", 2.5, false, None, Faces::default()).first().map(String::as_str),
            Some("あ"),
            "an opening bracket does not end a line"
        );
        let long = wrap_with("supercalifragilistic", 3.0, false, None, Faces::default());
        assert!(long.len() > 1 && long.iter().all(|l| width_em(l, false, None) <= 3.0));
    }

    #[test]
    fn preset_insets_cover_the_common_label_shapes_and_refuse_unknown_ones() {
        assert_eq!(preset_insets("rect", 2.0, 1.0, None), Some([0.0; 4]));
        let round = preset_insets("roundRect", 2.0, 1.0, None).unwrap();
        assert!((round[0] - 1.0 * 16667.0 * 0.29289 / 100000.0).abs() < 1e-9);
        let chevron = preset_insets("chevron", 3.0, 1.0, None).unwrap();
        assert_eq!((chevron[1], chevron[3]), (0.5, 0.5));
        assert_eq!(preset_insets("cloud", 2.0, 1.0, None), None);
    }
}
