//! Send a candidate through the same audited drop as correction flags.
use super::{Result, Value};
use cpt_client::{sha256_hex, Cpt};
use std::io::Write;

fn flag(draft: &str) -> Result<String> {
    let text = format!("target: missing\nkind: missing\nsource: okf-excerpt/1\n\n## Candidate\n\n{draft}");
    if text.len() > 256 * 1024 {
        return Err("candidate exceeds the 256 KiB intake limit".into());
    }
    Ok(text)
}

pub fn submit(cpt: &str, folder: &str, draft: &str) -> Result<Value> {
    let text = flag(draft)?;
    put(cpt, folder, "excerpt", &text, None)
}

pub fn put(cpt: &str, folder: &str, prefix: &str, text: &str, expected: Option<&str>) -> Result<Value> {
    if text.len() > 256 * 1024 {
        return Err("flag exceeds 256 KiB".into());
    }
    let hash = sha256_hex(text);
    let name = format!("{prefix}-{hash}.md");
    let client = Cpt::new(cpt).in_dir(folder);
    let which = client.call(&["which", "."], "cpt.which/1")?;
    let scope = which.value["compartment"].as_str().filter(|s| cpt_client::name::ok(s)).ok_or("expected a compartment folder")?;

    if expected.is_some_and(|c| c != scope) {
        return Err("review scope changed before intake".into());
    }
    // Do not expose the excerpt in process arguments. Keep the private file until CPT has read it.
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    let path = file.path().to_str().ok_or("expected a UTF-8 temporary file path")?;
    let receipt = client.call(&["intake", "put", scope, "flags", "--name", &name, "--file", path], "cpt.intake-put/1")?;
    let value = receipt.value;
    if !receipt.held || value["compartment"] != scope || value["source"] != "flags" || value["sha256"] != hash {
        return Err("CPT did not confirm this candidate in the requested compartment".into());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::okf::Source;

    #[test]
    fn extracts_one_complete_paragraph_and_preserves_line_numbers() {
        let source = Source::read("ignore\r\n\r\n  \r\n市場\r\n市場の規模\r\n\r\nother".as_bytes()).unwrap();
        let draft = source.extract("metric", "report", "市場").unwrap();
        assert_eq!(draft, source.draft("metric", "市場", "report", 4, 5).unwrap());
        assert!(source.verified_excerpt("metric", "report", &draft).is_some());
        assert!(flag(&draft).unwrap().ends_with(&draft));
    }

    #[test]
    fn rejects_ambiguous_missing_and_oversize_candidates() {
        let source = Source::read("a\n\na".as_bytes()).unwrap();
        for topic in ["a", "b", " ", "a\n"] {
            assert!(source.extract("metric", "report", topic).is_err());
        }
        assert!(flag(&"x".repeat(256 * 1024)).is_err());
    }
}
