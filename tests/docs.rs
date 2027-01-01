//! The repository's documents: links that lead somewhere, and the header that says what a
//! development document is and when it was last checked (docs/development/README.md).

use std::fs;
use std::path::{Path, PathBuf};

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap().map(Result::unwrap) {
        let (path, kind) = (e.path(), e.file_type().unwrap());
        let name = e.file_name();
        if kind.is_dir() && name != "target" && name != "node_modules" {
            markdown(&path, out);
        } else if kind.is_file() && path.extension().is_some_and(|x| x == "md") {
            out.push(path);
        }
    }
}

/// The files `text` links to, as written: no web address, no place within the same file, and
/// nothing written as code (an example of a link is not one).
fn links(text: &str) -> Vec<String> {
    let mut fenced = false;
    let mut found = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            continue;
        }
        let prose: String = line.split('`').step_by(2).collect::<Vec<_>>().join("`");
        for rest in prose.split("](").skip(1) {
            let Some((target, _)) = rest.split_once(')') else { continue };
            let file = target.split(['#', ' ']).next().unwrap();
            if !file.is_empty() && !file.contains(':') {
                found.push(file.to_owned());
            }
        }
    }
    found
}

/// The `key: value` lines between the two `---` a document starts with.
fn header(text: &str) -> Option<Vec<(&str, &str)>> {
    let (head, _) = text.strip_prefix("---\n")?.split_once("\n---\n")?;
    head.lines().map(|l| l.split_once(": ")).collect()
}

/// What is wrong with the header of the document at `rel` in docs/development/, if anything.
fn header_problem(rel: &str, text: &str) -> Option<String> {
    let (kind, states): (&str, &[&str]) = match rel.split_once('/') {
        None if rel == "status.md" => ("status", &["current"]),
        None if rel == "roadmap.md" => ("roadmap", &["current"]),
        Some(("decisions", _)) => ("decision", &["accepted", "superseded"]),
        Some(("notes", _)) => ("design-note", &["proposed", "partial", "implemented", "superseded"]),
        _ => return Some("no such place: status.md, roadmap.md, decisions/ or notes/".into()),
    };
    let text = text.replace("\r\n", "\n");
    let Some(h) = header(&text) else { return Some("does not start with a header (---)".into()) };
    let [("type", t), ("state", s), ("checked", d)] = h[..] else {
        return Some("the header is type, state and checked, in this order".into());
    };
    if t != kind {
        return Some(format!("type is {t}, not {kind}"));
    }
    if !states.contains(&s) {
        return Some(format!("state is {s}, not one of {}", states.join(", ")));
    }
    cpt::clock::days_of(d).is_none().then(|| format!("checked is {d}, not a date"))
}

#[test]
fn every_link_between_documents_leads_to_a_file() {
    let mut files = vec![repo().join("README.md"), repo().join("AGENTS.md"), repo().join("CLAUDE.md")];
    for dir in [".agents", "adapters", "docs", "eval", "kits", "projects"] {
        markdown(&repo().join(dir), &mut files);
    }
    let mut broken = Vec::new();
    for f in &files {
        for l in links(&fs::read_to_string(f).unwrap()) {
            if !f.parent().unwrap().join(&l).exists() {
                broken.push(format!("{}: {l}", f.strip_prefix(repo()).unwrap().display()));
            }
        }
    }
    assert!(broken.is_empty(), "links to files that are not there:\n{}", broken.join("\n"));
}

#[test]
fn a_development_document_says_what_it_is_and_when_it_was_checked() {
    let top = repo().join("docs/development");
    let mut files = Vec::new();
    markdown(&top, &mut files);
    let mut wrong = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(&top).unwrap().to_str().unwrap().replace('\\', "/");
        if rel == "README.md" {
            continue;
        }
        if let Some(why) = header_problem(&rel, &fs::read_to_string(f).unwrap()) {
            wrong.push(format!("docs/development/{rel}: {why}"));
        }
    }
    assert!(wrong.is_empty(), "see docs/development/README.md:\n{}", wrong.join("\n"));
}

#[test]
fn a_header_with_a_missing_or_unknown_value_is_refused() {
    let ok = "---\ntype: decision\nstate: accepted\nchecked: 2027-01-01\n---\n# One\n";
    assert_eq!(header_problem("decisions/one.md", ok), None);
    assert_eq!(header_problem("decisions/one.md", &ok.replace('\n', "\r\n")), None);
    for (rel, text) in [
        ("decisions/one.md", "# One\n".to_owned()),
        ("decisions/one.md", ok.replace("state: accepted\n", "")),
        ("decisions/one.md", ok.replace("accepted", "maybe")),
        ("decisions/one.md", ok.replace("2027-01-01", "2027-13-01")),
        ("notes/one.md", ok.to_owned()),
        ("one.md", ok.to_owned()),
    ] {
        assert!(header_problem(rel, &text).is_some(), "{rel}: {text}");
    }
}

#[test]
fn a_link_written_as_code_is_an_example() {
    let text = "[a](a.md#part) `[b](b.md)` [c](https://example.com/c.md) [d](#d)\n```\n[e](e.md)\n```\n[f](../f/)\n";
    assert_eq!(links(text), ["a.md", "../f/"]);
}
