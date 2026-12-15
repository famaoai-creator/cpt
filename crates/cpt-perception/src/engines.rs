//! The perception engines that ship with cpt and run tools of this machine (`cpt read`,
//! `listen`, `speak`): which tool, with which arguments, for which files, on which
//! systems. cpt's own readers (documents, text) and the built-in drivers' engines are
//! registered in `lib.rs` around this table. No I/O: cpt finds the programs, runs them in
//! a box and reads what they print.
//!
//! A command's words may hold `{in}` (the input), `{out}` (the file to write), `{tmp}` (a
//! scratch file) and `{helper:<name>}`: a helper of this bundled extension, compiled once
//! from the source [`helper`] gives.

/// One built-in engine that runs a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinEngine {
    pub name: String,
    /// read, listen, speak.
    pub verb: String,
    pub exts: Vec<String>,
    pub command: Vec<String>,
    /// Programs that must be on PATH (default: the command's program, unless `tools`).
    pub needs: Vec<String>,
    /// Tool runtimes it runs (`cpt tools`).
    pub tools: Vec<String>,
    /// Where it runs (darwin, linux, win32); none: everywhere.
    pub platforms: Vec<String>,
    /// What else cpt may use it for: `ocr` (it reads an image to text on this machine, for
    /// `cpt read --ocr`), `fallback` (it reads a document cpt's own reader could not).
    pub roles: Vec<String>,
}

/// An entry of the table: an engine that runs a tool, or where the built-in drivers'
/// engines go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Tool(BuiltinEngine),
    Drivers,
}

const IMAGES: &[&str] = &["png", "jpg", "jpeg", "heic", "tif", "tiff", "gif", "bmp"];

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn e(name: &str, verb: &str, exts: &[&str], command: &[&str]) -> BuiltinEngine {
    BuiltinEngine {
        name: name.into(),
        verb: verb.into(),
        exts: strings(exts),
        command: strings(command),
        needs: Vec::new(),
        tools: Vec::new(),
        platforms: Vec::new(),
        roles: Vec::new(),
    }
}

pub const OCR_SETTINGS: [&str; 2] = ["CPT_OCR_VISION_LANGUAGES", "CPT_OCR_TESSERACT_LANGUAGES"];

/// Native language identifiers differ. Keep each value a single argument.
pub fn configure(engine: &mut BuiltinEngine, setting: &impl Fn(&str) -> Option<String>) {
    let key = match engine.name.as_str() {
        "apple-vision" => OCR_SETTINGS[0],
        "tesseract" => OCR_SETTINGS[1],
        _ => return,
    };
    if let Some(value) = setting(key).filter(|s| !s.is_empty()) {
        *engine.command.last_mut().expect("language argument") = value;
    }
}

pub fn check_settings(engine: &crate::Engine) -> Result<(), String> {
    if engine.builtin && engine.roles.iter().any(|r| r == "ocr") {
        let separator = match engine.name.as_str() {
            "apple-vision" => ',',
            "tesseract" => '+',
            _ => return Ok(()),
        };
        let value = engine.command.last().ok_or("missing OCR language")?;
        if value.len() > 256
            || !value
                .split(separator)
                .all(|s| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
        {
            return Err(format!("{} needs language codes separated by {separator}", engine.name));
        }
    }
    Ok(())
}

/// The built-in engines that run tools, in the order cpt tries them.
pub fn table() -> Vec<Entry> {
    let pdftotext = BuiltinEngine {
        tools: strings(&["poppler"]),
        roles: strings(&["fallback"]),
        ..e("pdftotext", "read", &["pdf"], &["pdftotext", "-layout", "-enc", "UTF-8", "{in}", "-"])
    };
    let textutil = BuiltinEngine {
        platforms: strings(&["darwin"]),
        ..e("textutil", "read", &["doc", "docx", "rtf", "rtfd", "html", "htm", "odt", "webarchive"], &["textutil", "-convert", "txt", "-stdout", "{in}"])
    };
    // Apple Vision, through cpt's own Swift program (compiled once with swiftc).
    let vision = BuiltinEngine {
        needs: strings(&["swiftc"]),
        platforms: strings(&["darwin"]),
        roles: strings(&["ocr"]),
        ..e("apple-vision", "read", IMAGES, &["{helper:ocr}", "{in}", "ja-JP,en-US"])
    };
    let tesseract = BuiltinEngine {
        tools: strings(&["tesseract"]),
        roles: strings(&["ocr"]),
        ..e("tesseract", "read", IMAGES, &["tesseract", "{in}", "stdout", "-l", "jpn+eng"])
    };
    let say = BuiltinEngine { platforms: strings(&["darwin"]), ..e("say", "speak", &["txt", "md"], &["say", "-f", "{in}", "-o", "{out}"]) };
    let espeak = BuiltinEngine { tools: strings(&["espeak_ng"]), ..e("espeak-ng", "speak", &["txt", "md"], &["espeak-ng", "-f", "{in}", "-w", "{out}"]) };
    vec![Entry::Tool(pdftotext), Entry::Tool(textutil), Entry::Tool(vision), Entry::Tool(tesseract), Entry::Drivers, Entry::Tool(say), Entry::Tool(espeak)]
}

/// A helper program of the bundled perception extension that an engine runs
/// (`{helper:<name>}`): its source, and the command that compiles it (`{src}` the source
/// file, `{bin}` the program to write).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub name: String,
    /// The source file's extension.
    pub ext: String,
    pub source: String,
    pub compile: Vec<String>,
}

/// The helper called `name`.
pub fn helper(name: &str) -> Option<Helper> {
    match name {
        "ocr" => Some(Helper {
            name: "ocr".into(),
            ext: "swift".into(),
            source: include_str!("ocr.swift").into(),
            compile: strings(&["swiftc", "-O", "-o", "{bin}", "{src}"]),
        }),
        _ => None,
    }
}

/// The engines that may do one action, in order, and those that may not, with why.
pub struct Candidates<'a> {
    /// Never empty.
    pub usable: Vec<&'a crate::Engine>,
    pub excluded: Vec<Failed>,
}

/// An engine left out or failed, and why.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Failed {
    pub engine: String,
    pub why: String,
}

/// The engines of `all` for `verb` and `ext`: those `named`, in that order, or else all of
/// them in the order given. An engine is left out, with why, when it is not built in and
/// `allows` refuses its name, when `allows` refuses its `model_ref`, or when `check` (the
/// host's admission and installation checks) refuses it.
pub fn select<'a>(
    all: &'a [crate::Engine],
    verb: crate::Verb,
    ext: &str,
    named: &[String],
    allows: impl Fn(&str) -> bool,
    check: impl Fn(&crate::Engine) -> Result<(), String>,
) -> Result<Candidates<'a>, String> {
    use crate::{Engine, Verb};
    let fits_verb = |e: &&Engine| (e.builtin || e.roles.is_empty() || !named.is_empty()) && e.verb == verb && e.exts.iter().any(|x| x == ext);
    let fits: Vec<&Engine> = if named.is_empty() {
        all.iter().filter(fits_verb).collect()
    } else {
        let mut v = Vec::new();
        for n in named {
            let e = all.iter().filter(fits_verb).find(|e| &e.name == n).ok_or_else(|| {
                let can: Vec<&str> = all.iter().filter(fits_verb).map(|e| e.name.as_str()).collect();
                format!("no engine '{n}' can {} .{ext} files (those that can: {})", verb.name(), if can.is_empty() { "none".into() } else { can.join(", ") })
            })?;
            if !v.iter().any(|x: &&Engine| x.name == e.name) {
                v.push(e);
            }
        }
        v
    };
    if fits.is_empty() {
        return Err(if verb.generates() {
            format!(
                "no engine makes {} from .{ext} files: the operator adds one in connections.toml (kind = \"engine\", verb = \"{}\", exts = [\"txt\"], command = [..., \"{{in}}\", \"{{out}}\"])",
                match verb {
                    Verb::Image => "an image",
                    Verb::Video => "a video",
                    _ => "music",
                },
                verb.name()
            )
        } else {
            format!("no engine can {verb:?} .{ext} files").to_lowercase()
        });
    }
    let (mut ok, mut excluded) = (Vec::new(), Vec::new());
    for e in fits {
        if !e.builtin && !allows(&e.name) {
            excluded.push(Failed { engine: e.name.clone(), why: "not in the data's allow list".into() });
        } else if let Some(reference) = e.model_ref.as_ref().filter(|n| !allows(n)) {
            excluded.push(Failed { engine: e.name.clone(), why: format!("model_ref '{reference}' is not in the data's allow list") });
        } else if let Err(why) = check(e) {
            excluded.push(Failed { engine: e.name.clone(), why });
        } else {
            ok.push(e);
        }
    }
    if ok.is_empty() {
        let names: Vec<String> = excluded.iter().map(|f| format!("{} ({})", f.engine, f.why)).collect();
        return Err(format!("no usable engine for .{ext}: {}", names.join(", ")));
    }
    Ok(Candidates { usable: ok, excluded })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Verb};

    #[test]
    fn selection_keeps_the_named_order_and_says_why_each_is_left_out() {
        let engine = |name: &str, model_ref: Option<&str>| -> Engine {
            serde_json::from_value(serde_json::json!({"name": name, "verb": "image", "exts": ["txt"], "model_ref": model_ref})).unwrap()
        };
        let mut builtin = engine("own", None);
        builtin.builtin = true;
        let all = [engine("a", None), engine("b", Some("m")), builtin];
        let named = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let c = select(&all, Verb::Image, "txt", &named(&["own", "b", "a", "own"]), |n| n == "b", |_| Ok(())).unwrap();
        assert_eq!(c.usable.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["own"]);
        let why: Vec<_> = c.excluded.iter().map(|f| format!("{}: {}", f.engine, f.why)).collect();
        assert_eq!(why, ["b: model_ref 'm' is not in the data's allow list", "a: not in the data's allow list"]);
        let refused = select(&all, Verb::Image, "txt", &[], |_| true, |_| Err("down".into())).err().unwrap();
        assert_eq!(refused, "no usable engine for .txt: a (down), b (down), own (down)");
        assert_eq!(select(&all, Verb::Read, "txt", &[], |_| true, |_| Ok(())).err().unwrap(), "no engine can read .txt files");
    }
}
