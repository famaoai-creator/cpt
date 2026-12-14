//! Structural and Markdown comparison of already-read documents.
use crate::ReadOutput;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

const MAX_LINES: usize = 2000;
const MAX_HUNKS: usize = 50;

/// Content fields of cpt.document-diff/1. The caller supplies file identity.
pub fn compare_reads(before: &ReadOutput, after: &ReadOutput) -> Value {
    let (b, a) = (&before.document, &after.document);
    let mut result = json!({
        "format": { "before": b.format, "after": a.format, "same": b.format == a.format },
        "title": { "before": b.title, "after": a.title, "same": b.title == a.title },
        "read_truncated": { "before": b.truncated, "after": a.truncated },
        "counts": {
            "sections": [b.sections.len(), a.sections.len()],
            "tables": [b.tables.len(), a.tables.len()],
            "images": [b.images.len(), a.images.len()],
        },
    });
    result["text"] = text_diff(&before.markdown, &after.markdown);
    result
}

#[derive(Serialize)]
struct Hunk<'a> {
    before_line: usize,
    after_line: usize,
    removed: Vec<&'a str>,
    added: Vec<&'a str>,
}

// Keep one row of LCS lengths and one bit per pair for backtracking.
// Intern lines so a long repeated line is never compared byte by byte in the grid.
fn lcs(before: &[&str], after: &[&str]) -> (Vec<u64>, usize) {
    if before.is_empty() || after.is_empty() {
        return (Vec::new(), 0);
    }
    let mut ids = HashMap::new();
    let mut id = |line| {
        let next = ids.len();
        *ids.entry(line).or_insert(next)
    };
    let a: Vec<_> = after.iter().copied().map(&mut id).collect();
    let width = a.len();
    let mut bits = vec![0; (before.len() * width).div_ceil(64)];
    let mut row = vec![0usize; width + 1];
    for (i, line) in before.iter().enumerate().rev() {
        let b = id(*line);
        let mut diagonal = 0;
        for j in (0..width).rev() {
            let below = row[j];
            row[j] = if b == a[j] {
                diagonal + 1
            } else if below >= row[j + 1] {
                // Preserve the original deletion-first tie break.
                let k = i * width + j;
                bits[k / 64] |= 1 << (k % 64);
                below
            } else {
                row[j + 1]
            };
            diagonal = below;
        }
    }
    (bits, row[0])
}

fn text_diff(before: &str, after: &str) -> Value {
    let mut b: Vec<_> = before.lines().take(MAX_LINES + 1).collect();
    let mut a: Vec<_> = after.lines().take(MAX_LINES + 1).collect();
    let before_limited = b.len() > MAX_LINES;
    let after_limited = a.len() > MAX_LINES;
    b.truncate(MAX_LINES);
    a.truncate(MAX_LINES);
    let prefix = b.iter().zip(&a).take_while(|(x, y)| x == y).count();
    let (bits, common) = lcs(&b[prefix..], &a[prefix..]);
    let (mut i, mut j) = (prefix, prefix);
    let mut hunks = Vec::new();
    let mut total_hunks = 0;
    let mut gap = 3;
    while i < b.len() || j < a.len() {
        if i < b.len() && j < a.len() && b[i] == a[j] {
            gap += 1;
            i += 1;
            j += 1;
            continue;
        }
        if gap >= 3 {
            total_hunks += 1;
            if total_hunks <= MAX_HUNKS {
                hunks.push(Hunk { before_line: i + 1, after_line: j + 1, removed: vec![], added: vec![] });
            }
        }
        gap = 0;
        let hunk = hunks.get_mut(total_hunks - 1);
        let k = (i - prefix) * (a.len() - prefix) + (j - prefix);
        if j == a.len() || (i < b.len() && bits[k / 64] & (1 << (k % 64)) != 0) {
            if let Some(h) = hunk {
                h.removed.push(b[i]);
            }
            i += 1;
        } else {
            if let Some(h) = hunk {
                h.added.push(a[j]);
            }
            j += 1;
        }
    }
    json!({
        "lines": [b.len(), a.len()], "removed": b.len() - prefix - common, "added": a.len() - prefix - common,
        "hunks": hunks, "hunks_omitted": total_hunks > MAX_HUNKS, "total_hunks": total_hunks,
        "truncated_input": before_limited || after_limited,
        "line_limit_reached": { "before": before_limited, "after": after_limited },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_read_is_visible_even_for_matching_short_text() {
        let mut b = ReadOutput { document: crate::DocumentRead::new("pdf"), markdown: "same".into() };
        b.document.truncated = true;
        let a = ReadOutput { document: crate::DocumentRead::new("pdf"), markdown: "same".into() };
        let result = compare_reads(&b, &a);
        assert_eq!(result["read_truncated"], json!({"before":true,"after":false}));
        assert_eq!(result["text"]["truncated_input"], false);
        assert_eq!(result["text"]["total_hunks"], 0);
    }

    #[test]
    fn repeated_lines_break_ties_by_deleting_first() {
        let diff = text_diff("同じ\na\nb\na", "同じ\nb\na\nb");
        assert_eq!(diff["hunks"], json!([{"before_line":2,"after_line":2,"removed":["a"],"added":["b"]}]));
        assert_eq!(diff["removed"], 1);
        assert_eq!(diff["added"], 1);
    }

    #[test]
    fn counts_include_changes_beyond_the_last_visible_hunk() {
        for n in [50, 51, 120] {
            let diff = text_diff(&"old\na\nb\nc\n".repeat(n), &"new\na\nb\nc\n".repeat(n));
            assert_eq!(diff["hunks"].as_array().unwrap().len(), 50);
            assert_eq!(diff["total_hunks"], n);
            assert_eq!(diff["hunks_omitted"], n > 50);
            assert_eq!(diff["removed"], n);
            assert_eq!(diff["added"], n);
            assert_eq!(diff["truncated_input"], false);
        }
    }

    #[test]
    fn line_limit_is_independent_of_hunk_limit() {
        let full = "x\n".repeat(2000);
        let diff = text_diff(&full, &format!("{full}extra"));
        assert_eq!(diff["truncated_input"], true);
        assert_eq!(diff["line_limit_reached"], json!({"before":false,"after":true}));
        assert_eq!(diff["lines"], json!([2000, 2000]));
        assert_eq!(diff["added"], 0);
        assert_eq!(diff["hunks_omitted"], false);
        let diff = text_diff(&full, &"y\n".repeat(2000));
        assert_eq!(diff["truncated_input"], false);
        assert_eq!(diff["removed"], 2000);
        assert_eq!(diff["added"], 2000);
        assert_eq!(diff["hunks"][0]["removed"].as_array().unwrap().len(), 2000);
    }

    #[test]
    fn one_sided_changes_start_at_the_first_unmatched_line() {
        assert_eq!(text_diff("", "x")["hunks"], json!([{"before_line":1,"after_line":1,"removed":[],"added":["x"]}]));
        assert_eq!(text_diff("a\nb", "a")["hunks"], json!([{"before_line":2,"after_line":2,"removed":["b"],"added":[]}]));
    }
}
