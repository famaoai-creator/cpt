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
        ..e("apple-vision", "read", IMAGES, &["{helper:ocr}", "{in}"])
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
