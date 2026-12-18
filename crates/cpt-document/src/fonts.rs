//! The fonts a deck names, measured from the font files this machine has.
//!
//! A deck names its fonts (`Meiryo`, `BIZ UDPゴシック`, `游ゴシック Light`); the width
//! model in [`crate::text_fit`] assumes every full-width glyph is 1em and Latin glyphs
//! follow a class average. Proportional Japanese faces (the `P` and `UI` ones) set kana
//! narrower, so the model reports wraps that never happen. When the named font is here,
//! its own advance widths are used instead; when it is not, the model stands and the
//! check says which fonts were estimated.
//!
//! Some fonts are only inside an application (PowerPoint for Mac carries Meiryo, Yu
//! Gothic and Calibri in its bundle): they measure what PowerPoint shows, but other
//! programs on this machine, a LibreOffice render among them, substitute them.

use crate::text_fit::Glyphs;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Faces read for their names, at most: a font folder holds a few thousand.
const MAX_FACES: usize = 20_000;
/// Distinct (font, bold) pairs measured in one process.
const MAX_RESOLVED: usize = 256;
/// Characters remembered per face.
const MAX_CACHED_CHARS: usize = 8_192;

/// Folders that only one application reads, with its name.
fn app_dirs() -> Vec<(PathBuf, &'static str)> {
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.push((PathBuf::from("/Applications/Microsoft PowerPoint.app/Contents/Resources/DFonts"), "PowerPoint"));
    }
    dirs
}

/// Where a named font was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Installed for every program.
    System,
    /// Only inside this application's bundle.
    App(&'static str),
    /// Not on this machine.
    Missing,
}

/// (normalised name, bold) → the face picked for it, or none here.
type Resolved = HashMap<(String, bool), Option<Arc<Face>>>;

/// One face, by its place in the database.
#[derive(Clone, Copy)]
struct Entry {
    id: fontdb::ID,
    weight: u16,
    italic: bool,
}

/// The fonts this check may measure with.
pub struct Fonts {
    db: fontdb::Database,
    /// Normalised name (family, full name, typographic family; every language) → faces.
    names: HashMap<String, Vec<Entry>>,
    app: Vec<(PathBuf, &'static str)>,
    /// `false` for [`Fonts::none`]: nothing is measured and nothing reported missing.
    consulted: bool,
    resolved: Mutex<Resolved>,
}

/// One face being measured, with the advances read so far.
pub struct Face {
    db_id: fontdb::ID,
    cache: Mutex<HashMap<char, Option<f64>>>,
}

/// A face and the set it belongs to: what [`crate::text_fit`] measures with.
#[derive(Clone)]
pub struct Measured {
    fonts: Arc<Fonts>,
    face: Arc<Face>,
}

/// Names Office writes for Japanese fonts whose files (the freely distributed builds
/// among them) carry only the English name, and the reverse.
const ALIASES: &[(&str, &str)] = &[
    ("BIZ UDPゴシック", "BIZ UDPGothic"),
    ("BIZ UDゴシック", "BIZ UDGothic"),
    ("BIZ UDP明朝", "BIZ UDPMincho"),
    ("BIZ UD明朝", "BIZ UDMincho"),
    ("メイリオ", "Meiryo"),
    ("游ゴシック", "Yu Gothic"),
    ("游ゴシック Light", "Yu Gothic Light"),
    ("游ゴシック Medium", "Yu Gothic Medium"),
    ("游明朝", "Yu Mincho"),
    ("ＭＳ ゴシック", "MS Gothic"),
    ("ＭＳ Ｐゴシック", "MS PGothic"),
    ("ＭＳ 明朝", "MS Mincho"),
    ("ＭＳ Ｐ明朝", "MS PMincho"),
    ("ヒラギノ角ゴ ProN", "Hiragino Kaku Gothic ProN"),
    ("ヒラギノ角ゴシック", "Hiragino Sans"),
    ("ヒラギノ明朝 ProN", "Hiragino Mincho ProN"),
];

/// Compared without case, spaces, hyphens and full-width forms (`ＭＳ` is `MS`).
fn normalise(name: &str) -> String {
    name.chars()
        .map(|c| match c as u32 {
            0xff01..=0xff5e => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            0x3000 => ' ',
            _ => c,
        })
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The names to look a deck's font up by: its own, and its alias.
fn spellings(name: &str) -> Vec<String> {
    let n = normalise(name);
    let mut out = vec![n.clone()];
    for (a, b) in ALIASES {
        if normalise(a) == n {
            out.push(normalise(b));
        } else if normalise(b) == n {
            out.push(normalise(a));
        }
    }
    out
}

impl Fonts {
    /// No fonts: every width is the model's. Checks that must not depend on the machine
    /// (tests, a reproducible CI run) use this.
    pub fn none() -> Fonts {
        Fonts { consulted: false, ..Fonts::from_db(fontdb::Database::new(), Vec::new()) }
    }

    /// The fonts in these folders only.
    pub fn from_dirs(dirs: &[&Path]) -> Fonts {
        let mut db = fontdb::Database::new();
        for d in dirs {
            db.load_fonts_dir(d);
        }
        Fonts::from_db(db, Vec::new())
    }

    /// The fonts installed on this machine, and those application bundles carry.
    pub fn system() -> Fonts {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let app: Vec<(PathBuf, &'static str)> = app_dirs().into_iter().filter(|(d, _)| d.is_dir()).collect();
        for (d, _) in &app {
            db.load_fonts_dir(d);
        }
        Fonts::from_db(db, app)
    }

    fn from_db(db: fontdb::Database, app: Vec<(PathBuf, &'static str)>) -> Fonts {
        let mut names: HashMap<String, Vec<Entry>> = HashMap::new();
        for face in db.faces().take(MAX_FACES) {
            let entry = Entry { id: face.id, weight: face.weight.0, italic: face.style != fontdb::Style::Normal };
            let mut seen: Vec<String> = face.families.iter().map(|(n, _)| normalise(n)).collect();
            // fontdb keeps the typographic family when there is one; decks also name the
            // legacy family ("游ゴシック Light") and the full name.
            db.with_face_data(face.id, |data, index| {
                if let Ok(f) = ttf_parser::Face::parse(data, index) {
                    for n in f.names() {
                        if matches!(n.name_id, ttf_parser::name_id::FAMILY | ttf_parser::name_id::FULL_NAME | ttf_parser::name_id::TYPOGRAPHIC_FAMILY) {
                            if let Some(s) = n.to_string() {
                                seen.push(normalise(&s));
                            }
                        }
                    }
                }
            });
            seen.sort();
            seen.dedup();
            for n in seen.into_iter().filter(|n| !n.is_empty()) {
                names.entry(n).or_default().push(entry);
            }
        }
        Fonts { db, names, app, consulted: true, resolved: Mutex::new(HashMap::new()) }
    }

    /// Where a font the deck names is.
    pub fn found(&self, name: &str) -> Found {
        let entries: Vec<&Entry> = spellings(name).iter().filter_map(|n| self.names.get(n)).flatten().collect();
        if entries.is_empty() {
            return Found::Missing;
        }
        let mut app = None;
        for e in entries {
            match self.app_of(e.id) {
                None => return Found::System,
                Some(a) => app = Some(a),
            }
        }
        app.map(Found::App).unwrap_or(Found::Missing)
    }

    fn app_of(&self, id: fontdb::ID) -> Option<&'static str> {
        let path = match &self.db.face(id)?.source {
            fontdb::Source::File(p) => p.clone(),
            fontdb::Source::SharedFile(p, _) => p.clone(),
            fontdb::Source::Binary(_) => return None,
        };
        self.app.iter().find(|(d, _)| path.starts_with(d)).map(|(_, a)| *a)
    }

    /// The upright face for this name, bold when asked and one exists.
    fn pick(&self, name: &str, bold: bool) -> Option<fontdb::ID> {
        let entries: Vec<&Entry> = spellings(name).iter().filter_map(|n| self.names.get(n)).flatten().collect();
        let want: i32 = if bold { 700 } else { 400 };
        let upright: Vec<&&Entry> = entries.iter().filter(|e| !e.italic).collect();
        let pool: Vec<&&Entry> = if upright.is_empty() { entries.iter().collect() } else { upright };
        pool.into_iter().min_by_key(|e| (e.weight as i32 - want).abs()).map(|e| e.id)
    }
}

impl Glyphs for Measured {
    fn advance_em(&self, c: char) -> Option<f64> {
        if let Some(hit) = self.face.cache.lock().ok()?.get(&c) {
            return *hit;
        }
        let w = self
            .fonts
            .db
            .with_face_data(self.face.db_id, |data, index| {
                let f = ttf_parser::Face::parse(data, index).ok()?;
                let g = f.glyph_index(c)?;
                let upem = f64::from(f.units_per_em());
                let advance = f64::from(f.glyph_hor_advance(g)?);
                (upem > 0.0).then_some(advance / upem)
            })
            .flatten();
        if let Ok(mut cache) = self.face.cache.lock() {
            if cache.len() < MAX_CACHED_CHARS {
                cache.insert(c, w);
            }
        }
        w
    }
}

/// A font set shared by the checks of a process: font folders are read once.
#[derive(Clone)]
pub struct Shared(Arc<Fonts>);

impl Shared {
    /// The machine's fonts, read on first use.
    pub fn system() -> Shared {
        static SYSTEM: OnceLock<Arc<Fonts>> = OnceLock::new();
        Shared(SYSTEM.get_or_init(|| Arc::new(Fonts::system())).clone())
    }

    /// A given set (tests pass `Fonts::none()` or a fixture folder).
    pub fn of(fonts: Fonts) -> Shared {
        Shared(Arc::new(fonts))
    }

    pub fn found(&self, name: &str) -> Found {
        self.0.found(name)
    }

    /// Whether this set stands for a machine's fonts (not [`Fonts::none`]).
    pub fn consulted(&self) -> bool {
        self.0.consulted
    }

    /// The face to measure `name` with, or `None` when it is not here.
    pub fn face(&self, name: &str, bold: bool) -> Option<Measured> {
        let key = (normalise(name), bold);
        let face = {
            let mut resolved = self.0.resolved.lock().ok()?;
            match resolved.get(&key) {
                Some(hit) => hit.clone(),
                None => {
                    let face = self.0.pick(name, bold).map(|db_id| Arc::new(Face { db_id, cache: Mutex::new(HashMap::new()) }));
                    if resolved.len() < MAX_RESOLVED {
                        resolved.insert(key, face.clone());
                    }
                    face
                }
            }
        }?;
        Some(Measured { fonts: self.0.clone(), face })
    }
}

/// Fonts a deck names, grouped by where they were found.
pub fn availability(shared: &Shared, names: impl IntoIterator<Item = String>) -> BTreeMap<String, Found> {
    if !shared.consulted() {
        return BTreeMap::new();
    }
    names.into_iter().filter(|n| !n.is_empty() && !n.starts_with('+')).map(|n| (n.clone(), shared.found(&n))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_compare_without_case_spaces_or_full_width_forms() {
        assert_eq!(normalise("ＭＳ Ｐゴシック"), normalise("MS Pゴシック"));
        assert_eq!(normalise("Yu Gothic Light"), "yugothiclight");
        assert!(spellings("BIZ UDPゴシック").contains(&normalise("BIZ UDPGothic")));
        assert!(spellings("Meiryo").contains(&normalise("メイリオ")));
        assert_eq!(spellings("Arial"), [normalise("Arial")]);
    }

    #[test]
    fn no_fonts_measures_nothing_and_reports_nothing() {
        let none = Shared::of(Fonts::none());
        assert!(none.face("Arial", false).is_none());
        assert!(availability(&none, ["Arial".to_string()]).is_empty());
    }

    #[test]
    fn a_font_folder_is_measured_by_family_and_full_name() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let fonts = Shared::of(Fonts::from_dirs(&[&dir]));
        assert_eq!(fonts.found("DejaVu Sans"), Found::System);
        assert_eq!(fonts.found("dejavu sans"), Found::System);
        assert_eq!(fonts.found("No Such Font"), Found::Missing);
        let face = fonts.face("DejaVu Sans", false).expect("the fixture face");
        let a = face.advance_em('a').unwrap();
        assert!((a - 1255.0 / 2048.0).abs() < 1e-9, "{a}");
        assert!(face.advance_em('\u{4e00}').is_none(), "no CJK glyph in DejaVu Sans");
    }
}
