use crate::html;
use crate::model::{DocumentRead, DocumentSection, DocumentTable, ReadOutput};
use crate::render::markdown_table;
use std::path::Path;

const DELIMITED_TABLE_MAX_ROWS: usize = 200;
const DELIMITED_TABLE_MAX_COLS: usize = 40;

fn format_name(ext: &str) -> &'static str {
    match ext {
        "html" | "htm" => "html",
        "md" | "markdown" => "markdown",
        "csv" => "csv",
        "tsv" => "tsv",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        _ => "text",
    }
}

fn read_delimited(source: &str, format: &str, result: &mut DocumentRead) -> String {
    let delimiter = if format == "tsv" { b'\t' } else { b',' };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(source.as_bytes());
    let mut rows = Vec::new();
    for row in reader.records() {
        match row {
            Ok(row) => {
                let row: Vec<String> = row.iter().map(|cell| cell.trim().to_string()).collect();
                if row.iter().any(|cell| !cell.is_empty()) {
                    rows.push(row);
                }
            }
            Err(_) => {
                result.warnings.push(format!("{format} is not parseable — printed as-is"));
                return source.to_string();
            }
        }
    }
    if rows.is_empty() {
        result.warnings.push("document body is empty".into());
        return source.to_string();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.len() > DELIMITED_TABLE_MAX_ROWS || width > DELIMITED_TABLE_MAX_COLS {
        result.warnings.push(format!(
            "{format} left as-is ({} rows, {width} columns) — use data tools for queries",
            rows.len()
        ));
        return source.to_string();
    }
    let markdown = markdown_table(&rows);
    result.tables.push(DocumentTable { name: format.into(), markdown: markdown.clone() });
    markdown
}

pub fn read_text(path: &Path, ext: &str) -> Result<ReadOutput, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut source = String::from_utf8_lossy(&bytes).into_owned();
    if source.starts_with('\u{feff}') {
        source = source.trim_start_matches('\u{feff}').to_string();
    }
    source = source.replace("\r\n", "\n");
    let format = format_name(ext);
    let mut result = DocumentRead::new(format);
    let markdown = match format {
        "csv" | "tsv" => read_delimited(&source, format, &mut result),
        "json" => {
            if source.trim().is_empty() {
                result.warnings.push("document body is empty".into());
                source.clone()
            } else {
                match serde_json::from_str::<serde_json::Value>(&source) {
                    Ok(value) => serde_json::to_string_pretty(&value).unwrap_or_else(|_| source.clone()) + "\n",
                    Err(_) => {
                        result.warnings.push("JSON is not parseable — printed as-is".into());
                        source.clone()
                    }
                }
            }
        }
        "html" => {
            let converted = html::html_to_markdown(&source);
            result.title = converted.title.clone();
            result.warnings.extend(converted.warnings.clone());
            converted.markdown
        }
        _ => {
            if source.trim().is_empty() {
                result.warnings.push("document body is empty".into());
            }
            if format == "markdown" {
                result.title = source.lines().find_map(|line| line.strip_prefix("# ").map(str::trim).filter(|x| !x.is_empty()).map(str::to_string));
            }
            source.clone()
        }
    };
    result.sections.push(DocumentSection { kind: "document".into(), index: 1, title: result.title.clone(), hidden: false, has_notes: false });
    // Prose formats pass through byte-for-byte after encoding normalization,
    // like Kyberion; generated canonical forms (csv/tsv/json/html) end in one newline.
    let markdown = if matches!(format, "markdown" | "text" | "yaml") {
        markdown
    } else if markdown.trim().is_empty() {
        String::new()
    } else {
        markdown.trim_end().to_string() + "\n"
    };
    Ok(ReadOutput { markdown, document: result })
}
