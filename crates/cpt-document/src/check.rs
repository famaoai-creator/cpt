//! Document preflight: deterministic checks over the canonical read of a file.
//!
//! These are the checks a renderer or reviewer runs before a document leaves:
//! empty slides, missing titles, body text dense enough to overflow its shape,
//! images without alt text. The input is the same canonical read every other
//! consumer sees, so a finding always names the section the reader can open.
//!
//! [`check_file`] adds the checks only the file's bytes can answer (package structure,
//! fonts, shape geometry); those findings also name the package part.

use crate::model::ReadOutput;

/// Checks over a file's own bytes, for the formats that have them: package health,
/// East Asian fonts and a static text-fit estimate for PPTX. Other formats have none
/// yet. Errors are bounds the package exceeded (parts, sizes), not findings.
///
/// Text fit is measured with the fonts installed here where the deck's fonts are, so
/// the same deck may differ between machines; the findings say which fonts were missing.
pub fn check_file(format: &str, bytes: &[u8]) -> Result<Vec<Finding>, String> {
    check_file_with(format, bytes, &crate::fonts::Shared::system())
}

/// [`check_file`] with a given font set: `Fonts::none()` for a result that does not
/// depend on the machine.
pub fn check_file_with(format: &str, bytes: &[u8], fonts: &crate::fonts::Shared) -> Result<Vec<Finding>, String> {
    match format {
        "pptx" => {
            let package = crate::package::Package::read(bytes)?;
            let mut findings = crate::check_package::check_pptx_package(&package);
            findings.extend(crate::check_pptx::check_pptx_text(&package, fonts));
            Ok(findings)
        }
        _ => Ok(Vec::new()),
    }
}

/// One preflight finding.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Finding {
    /// `error` blocks publication; `warning` should be fixed; `info` is noise-level.
    pub severity: String,
    /// The check that fired, stable across runs for filtering.
    pub rule: String,
    /// The section (slide/sheet/page) the finding belongs to, when any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// The package part (`ppt/slides/slide2.xml`) a structural finding is about, when any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    pub message: String,
}

impl Finding {
    pub fn new(severity: &str, rule: &str, section: Option<String>, part: Option<&str>, message: String) -> Finding {
        Finding { severity: severity.into(), rule: rule.into(), section, part: part.map(str::to_string), message }
    }
}

/// Characters past which one slide's body text is unlikely to fit its shapes —
/// a heuristic floor, not a layout engine: 16:9 body text at 18pt fits ~1200.
const SLIDE_TEXT_DENSE: usize = 1200;
/// A table whose rows disagree about width is almost always a parse or author error.
fn uneven(body: &str) -> Option<String> {
    let mut lines = body.lines().peekable();
    let mut table = 0;
    while let Some(header) = lines.next() {
        if !header.starts_with('|')
            || !lines.peek().is_some_and(|line| line.starts_with('|') && line.contains('-') && line.trim_matches(['|', '-', ' ', ':']).is_empty())
        {
            continue;
        }
        // The canonical renderer wraps rows in pipes and escapes literal cell pipes.
        let width = |line: &str| line.matches('|').count() - line.matches("\\|").count() - 1;
        table += 1;
        let expected = width(header);
        let separator = lines.next().unwrap();
        if width(separator) != expected {
            return Some(format!("table {table} separator: expected {expected} columns, found {}", width(separator)));
        }
        let mut row_number = 1;
        while let Some(row) = lines.next_if(|line| line.starts_with('|')) {
            row_number += 1;
            let actual = width(row);
            if actual != expected {
                return Some(format!("table {table}, row {row_number}: expected {expected} columns, found {actual}"));
            }
        }
    }
    None
}

/// Run all checks over a canonical read.
pub fn check_read(read: &ReadOutput) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut push = |severity: &str, rule: &str, section: Option<String>, message: String| {
        findings.push(Finding::new(severity, rule, section, None, message));
    };

    if read.document.title.is_none() && !matches!(read.document.format.as_str(), "csv" | "tsv" | "json" | "yaml" | "text" | "markdown" | "log" | "toml") {
        push("info", "missing-title", None, "the document has no title in its metadata".into());
    }

    // Index whole level-two headings once. A prefix search for slide 1
    // would also match slide 10, and sheet headings use their actual names.
    let mut blocks = std::collections::HashMap::new();
    if read.document.sections.iter().any(|s| !s.hidden && matches!(s.kind.as_str(), "slide" | "sheet")) {
        let mut parts = read.markdown.split("\n## ");
        let first = parts.next().and_then(|part| part.strip_prefix("## "));
        for part in first.into_iter().chain(parts) {
            let (name, body) = part.split_once('\n').unwrap_or((part, ""));
            blocks.entry(name.trim_end_matches('\r')).or_insert(body);
        }
    }
    for section in &read.document.sections {
        if section.hidden || !matches!(section.kind.as_str(), "slide" | "sheet") {
            continue;
        }
        let label = format!("{} {}", section.kind, section.index);
        let heading = if section.kind == "sheet" { section.title.as_deref().unwrap_or(&label) } else { &label };
        let Some(&body) = blocks.get(heading) else {
            push("warning", "section-unavailable", Some(label), "the section was not found in the extracted text; check the original document".into());
            continue;
        };
        if section.kind == "slide" {
            let chars: usize = body.lines().filter(|l| !l.starts_with(['#', '>'])).map(|line| line.trim().chars().count()).sum();
            if chars == 0 {
                push("warning", "empty-slide", Some(label.clone()), "the slide has no body text".into());
            } else if chars > SLIDE_TEXT_DENSE {
                push("warning", "dense-slide", Some(label.clone()), format!("the slide carries {chars} characters of body text — unlikely to fit one slide"));
            }
            if section.title.is_none() {
                push("info", "untitled-slide", Some(label.clone()), "the slide has no title".into());
            }
        }
        if let Some(message) = uneven(body) {
            push("warning", "uneven-table", Some(label), message);
        }
    }

    for image in &read.document.images {
        if !image.decorative && image.alt_text.as_deref().is_none_or(|a| a.trim().is_empty()) {
            push("info", "image-no-alt", Some(image.location.clone()), "image has no alt text".into());
        }
    }
    findings
}
