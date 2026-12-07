//! Document preflight: deterministic checks over the canonical read of a file.
//!
//! These are the checks a renderer or reviewer runs before a document leaves:
//! empty slides, missing titles, body text dense enough to overflow its shape,
//! images without alt text. The input is the same canonical read every other
//! consumer sees, so a finding always names the section the reader can open.

use crate::model::ReadOutput;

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
    pub message: String,
}

/// Characters past which one slide's body text is unlikely to fit its shapes —
/// a heuristic floor, not a layout engine: 16:9 body text at 18pt fits ~1200.
const SLIDE_TEXT_DENSE: usize = 1200;
/// A table whose rows disagree about width is almost always a parse or author error.
fn uneven(rows: &[&str]) -> bool {
    let widths: Vec<usize> = rows
        .iter()
        .filter(|l| l.starts_with('|') && !l.replace(['|', '-', ' ', ':'], "").is_empty())
        .map(|l| l.matches('|').count())
        .collect();
    widths.iter().max().is_some_and(|max| widths.iter().any(|w| *w + 1 < *max))
}

/// Run all checks over a canonical read.
pub fn check_read(read: &ReadOutput) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut push = |severity: &str, rule: &str, section: Option<String>, message: String| {
        findings.push(Finding { severity: severity.into(), rule: rule.into(), section, message });
    };

    if read.document.title.is_none() && !matches!(read.document.format.as_str(), "csv" | "tsv" | "json" | "yaml" | "text" | "markdown" | "log" | "toml") {
        push("info", "missing-title", None, "the document has no title in its metadata".into());
    }

    for section in &read.document.sections {
        let label = format!("{} {}", section.kind, section.index);
        if section.hidden {
            continue;
        }
        // Locate the section's block in the canonical markdown: slides start at
        // "## slide N", sheets at "## <name>". What follows, up to the next
        // same-level heading, is the body this check measures.
        let marker = format!("## {} {}", section.kind, section.index);
        let body = read
            .markdown
            .split(&marker)
            .nth(1)
            .map(|rest| rest.split("\n## ").next().unwrap_or(rest))
            .unwrap_or("");
        let body_text: String = body.lines().filter(|l| !l.starts_with('#') && !l.starts_with('>')).collect();
        let visible = body_text.trim();
        if visible.is_empty() && section.kind == "slide" {
            push("warning", "empty-slide", Some(label.clone()), "the slide has no body text".into());
        }
        if section.kind == "slide" && visible.chars().count() > SLIDE_TEXT_DENSE {
            push(
                "warning",
                "dense-slide",
                Some(label.clone()),
                format!("the slide carries {} characters of body text — unlikely to fit one slide", visible.chars().count()),
            );
        }
        if section.kind == "slide" && section.title.is_none() {
            push("info", "untitled-slide", Some(label.clone()), "the slide has no title".into());
        }
        let table_lines: Vec<&str> = body.lines().filter(|l| l.starts_with('|')).collect();
        if table_lines.len() >= 3 && uneven(&table_lines) {
            push("warning", "uneven-table", Some(label.clone()), "table rows disagree about column count".into());
        }
    }

    for image in &read.document.images {
        if !image.decorative && image.alt_text.as_deref().is_none_or(|a| a.trim().is_empty()) {
            push("info", "image-no-alt", Some(image.location.clone()), "image has no alt text".into());
        }
    }
    findings
}
