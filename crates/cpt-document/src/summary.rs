//! Report content from a canonical read. The host supplies the schema and input identity.
use crate::{check_read, Finding, ReadOutput};
use serde_json::{json, Value};

/// Structure and text statistics for document digest.
pub fn digest(read: &ReadOutput) -> Value {
    let doc = &read.document;
    let mut headings = Vec::new();
    let mut kinds = serde_json::Map::new();
    for s in &doc.sections {
        let count = kinds.entry(&s.kind).or_insert(json!(0));
        *count = json!(count.as_u64().unwrap_or_default() + 1);
        if let Some(title) = &s.title {
            headings.push(json!({ "kind": s.kind, "index": s.index, "title": title, "hidden": s.hidden }));
        }
    }
    let mut result = json!({
        "format": doc.format, "title": doc.title,
        "tables": doc.tables.len(), "images": doc.images.len(), "ocr_segments": doc.ocr.len(),
        "warnings": doc.warnings, "truncated": doc.truncated,
        "text": { "lines": read.markdown.lines().count(), "words": read.markdown.split_whitespace().count(), "chars": read.markdown.chars().count() },
    });
    result["sections"] = Value::Object(kinds);
    result["headings"] = Value::Array(headings);
    result
}

/// Preflight findings and severity totals, separate from reader warnings.
pub fn check(read: &ReadOutput) -> Value {
    report(check_read(read), read)
}

/// [`check`] plus the checks over the file's bytes ([`crate::check_file`]). `bytes` are
/// the bytes the host already read and hashed, so what is checked is what was named.
pub fn check_with_bytes(read: &ReadOutput, bytes: &[u8]) -> Result<Value, String> {
    let mut findings = check_read(read);
    findings.extend(crate::check_file(&read.document.format, bytes)?);
    Ok(report(findings, read))
}

fn report(findings: Vec<Finding>, read: &ReadOutput) -> Value {
    let count = |level: &str| findings.iter().filter(|f| f.severity == level).count();
    let (errors, warnings) = (count("error"), count("warning"));
    json!({
        "ok": errors == 0 && warnings == 0,
        "counts": { "error": errors, "warning": warnings, "info": count("info") },
        "findings": findings,
        "reader_warnings": read.document.warnings,
        "truncated": read.document.truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentRead, DocumentSection};

    fn section(kind: &str, index: usize, title: Option<&str>) -> DocumentSection {
        DocumentSection { kind: kind.into(), index, title: title.map(String::from), hidden: false, has_notes: false }
    }

    #[test]
    fn digest_keeps_hidden_headings_and_counts_untitled_sections() {
        let mut document = DocumentRead::new("pptx");
        document.sections = vec![section("slide", 1, None), section("slide", 2, Some("資料"))];
        document.sections[1].hidden = true;
        let summary = digest(&ReadOutput { document, markdown: "日本 語\n次".into() });
        assert_eq!(summary["sections"], json!({"slide":2}));
        assert_eq!(summary["headings"], json!([{"kind":"slide","index":2,"hidden":true,"title":"資料"}]));
        assert_eq!(summary["text"], json!({"lines":2,"words":3,"chars":6}));
    }

    #[test]
    fn partial_read_and_reader_warnings_are_distinct_from_findings() {
        let mut document = DocumentRead::new("pptx");
        document.truncated = true;
        document.warnings.push("partial".into());
        document.sections = vec![section("slide", 1, Some("A"))];
        let report = check(&ReadOutput { document, markdown: "## slide 10\n## slide 1\nBody".into() });
        assert_eq!(report["counts"], json!({"error":0,"warning":0,"info":1}));
        assert_eq!(report["ok"], true);
        assert_eq!(report["truncated"], true);
        assert_eq!(report["reader_warnings"], json!(["partial"]));
    }

    #[test]
    fn missing_and_empty_slides_are_distinct_and_hidden_slides_are_skipped() {
        let mut document = DocumentRead::new("pptx");
        document.sections = (1..=3).map(|i| section("slide", i, Some("Title"))).collect();
        document.sections[2].hidden = true;
        let report = check(&ReadOutput { document, markdown: "## slide 2\n### Speaker notes\n> notes only".into() });
        assert_eq!(report["counts"]["warning"], 2);
        assert_eq!(report["ok"], false);
        let rules: Vec<_> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["severity"] == "warning")
            .map(|f| (f["section"].as_str().unwrap(), f["rule"].as_str().unwrap()))
            .collect();
        assert_eq!(rules, [("slide 1", "section-unavailable"), ("slide 2", "empty-slide")]);
    }

    #[test]
    fn dense_slide_threshold_counts_unicode_characters_and_excludes_notes() {
        let mut document = DocumentRead::new("pptx");
        document.sections.push(section("slide", 1, Some("Title")));
        let mut read = ReadOutput { document, markdown: format!("## slide 1\n{}\n> notes\n", "字".repeat(1200)) };
        assert_eq!(check(&read)["ok"], true);
        read.markdown.push('字');
        assert_eq!(check(&read)["counts"]["warning"], 1);
    }

    #[test]
    fn table_width_is_checked_per_table_in_the_named_sheet() {
        let mut document = DocumentRead::new("xlsx");
        document.sections = vec![section("sheet", 1, Some("集計"))];
        let mut read = ReadOutput { document, markdown: "## 集計\n|a|\n|---|\n|x\\|y|\n\n|b|c|\n|---|---|\n|1|2|\n".into() };
        assert_eq!(check(&read)["ok"], true);
        read.markdown.push_str("|3|\n");
        let report = check(&read);
        assert_eq!(report["ok"], false);
        assert_eq!(report["counts"]["warning"], 1);
        let finding = report["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "uneven-table").unwrap();
        assert_eq!(finding["section"], "sheet 1");
        assert_eq!(finding["message"], "table 2, row 3: expected 2 columns, found 1");
    }
}
