//! The repository's documents: links that lead to a file and a place in it, references that
//! start with a list of their sections, commands that exist, and the header that says what a
//! development document is and when it was last checked (docs/development/README.md).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// Every document an agent or a person may follow a link in.
fn documents() -> Vec<PathBuf> {
    let mut files = vec![repo().join("README.md"), repo().join("AGENTS.md"), repo().join("CLAUDE.md")];
    for dir in [".agents", "adapters", "docs", "eval", "kits", "projects"] {
        markdown(&repo().join(dir), &mut files);
    }
    files
}

/// The lines of `text` outside its code blocks.
fn prose(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines().filter(move |line| {
        let fence = line.trim_start().starts_with("```");
        fenced ^= fence;
        !fence && !fenced
    })
}

/// What `text` links to, as `(file, place)`: no web address, and nothing written as code (an
/// example of a link is not one). An empty file is the document itself.
fn links(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in prose(text) {
        let plain: String = line.split('`').step_by(2).collect::<Vec<_>>().join("`");
        for rest in plain.split("](").skip(1) {
            let Some((target, _)) = rest.split_once(')') else { continue };
            let target = target.split(' ').next().unwrap();
            if !target.contains(':') {
                let (file, place) = target.split_once('#').unwrap_or((target, ""));
                found.push((file.to_owned(), place.to_owned()));
            }
        }
    }
    found
}

/// The place GitHub gives a heading: its words in lower case, without punctuation.
fn slug(heading: &str) -> String {
    heading.to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// A heading of a document: its level and every place that leads to it.
struct Section {
    level: usize,
    title: String,
    places: Vec<String>,
}

/// The headings of `text`, each with its own place and those of the `<a id>` lines above it,
/// and every `<a id>` of the text.
fn sections(text: &str) -> (Vec<Section>, Vec<String>) {
    let (mut found, mut ids, mut above): (Vec<Section>, Vec<String>, Vec<String>) = Default::default();
    for line in prose(text) {
        for rest in line.split("<a id=\"").skip(1) {
            let id = rest.split('"').next().unwrap().to_owned();
            ids.push(id.clone());
            above.push(id);
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        if let Some(title) = line.get(level..).filter(|_| (1..=6).contains(&level)).and_then(|l| l.strip_prefix(' ')) {
            let base = slug(title.trim());
            let same = found.iter().filter(|s| slug(&s.title) == base).count();
            above.push(if same == 0 { base } else { format!("{base}-{same}") });
            found.push(Section { level, title: title.trim().to_owned(), places: std::mem::take(&mut above) });
        } else if !line.trim().is_empty() && !line.starts_with("<a id=") {
            above.clear();
        }
    }
    (found, ids)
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
fn every_link_between_documents_leads_to_a_file_and_a_place_in_it() {
    let mut broken = Vec::new();
    for f in &documents() {
        for (file, place) in links(&fs::read_to_string(f).unwrap()) {
            let to = if file.is_empty() { f.clone() } else { f.parent().unwrap().join(&file) };
            let there = to.exists()
                && (place.is_empty() || to.extension().is_none_or(|x| x != "md") || {
                    let (sections, ids) = sections(&fs::read_to_string(&to).unwrap());
                    ids.contains(&place) || sections.iter().any(|s| s.places.contains(&place))
                });
            if !there {
                broken.push(format!("{}: {file}#{place}", f.strip_prefix(repo()).unwrap().display()));
            }
        }
    }
    assert!(broken.is_empty(), "links to what is not there:\n{}", broken.join("\n"));
}

/// The references are long: an agent reads the list at the top, then the one section.
#[test]
fn a_reference_starts_with_a_list_of_all_its_sections() {
    let mut files = Vec::new();
    markdown(&repo().join("docs/reference"), &mut files);
    let mut missing = Vec::new();
    for f in &files {
        let text = fs::read_to_string(f).unwrap().replace("\r\n", "\n");
        let top = &text[..text.find("\n## ").unwrap()];
        let listed: Vec<String> = links_to_places(top);
        for s in sections(&text).0.iter().filter(|s| matches!(s.level, 2 | 3)) {
            if !s.places.iter().any(|p| listed.contains(p)) {
                missing.push(format!("{}: - [{}](#{})", f.file_name().unwrap().display(), s.title, s.places[0]));
            }
        }
    }
    assert!(missing.is_empty(), "add to the list at the top:\n{}", missing.join("\n"));
}

/// The places in the same document that `text` links to; a title may hold code or brackets.
fn links_to_places(text: &str) -> Vec<String> {
    text.split("](#").skip(1).filter_map(|r| r.split_once(')')).map(|(place, _)| place.to_owned()).collect()
}

/// What an agent is told to run is a command cpt has.
#[test]
fn the_guides_for_agents_name_only_commands_cpt_has() {
    let out = Command::new(env!("CARGO_BIN_EXE_cpt")).arg("--help").output().unwrap();
    let help = String::from_utf8(out.stdout).unwrap();
    let known: Vec<&str> = help.lines().filter_map(|l| l.strip_prefix("  cpt ")).filter_map(|l| l.split(' ').next()).flat_map(|w| w.split('|')).collect();
    assert!(known.contains(&"queue") && known.contains(&"do"), "{known:?}");
    let mut unknown = Vec::new();
    for f in ["README.md", ".agents/skills/cpt/SKILL.md", "docs/answering-people.md", "docs/getting-started.md", "docs/operations.md", "docs/recipes.md"] {
        let text = fs::read_to_string(repo().join(f)).unwrap();
        // Code only: `cpt <word>` inline, or a line of a block.
        let inline = text.lines().flat_map(|l| l.split('`').skip(1).step_by(2));
        for code in inline.chain(text.lines()) {
            let Some(word) = code.strip_prefix("cpt ").and_then(|c| c.split([' ', '/']).next()) else { continue };
            if word.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !word.starts_with('-') && !known.contains(&word) {
                unknown.push(format!("{f}: cpt {word}"));
            }
        }
    }
    assert!(unknown.is_empty(), "commands cpt does not have:\n{}", unknown.join("\n"));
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
    let found = links(text);
    let found: Vec<(&str, &str)> = found.iter().map(|(f, p)| (f.as_str(), p.as_str())).collect();
    assert_eq!(found, [("a.md", "part"), ("", "d"), ("../f/", "")]);
}

#[test]
fn a_heading_is_reached_by_its_words_and_by_the_id_above_it() {
    let (found, ids) = sections("<a id=\"cost\"></a>\n\n## 費用（`cpt cost`）\n```\n## not one\n```\n## A b\ntext\n## A b\n");
    let places: Vec<&[String]> = found.iter().map(|s| s.places.as_slice()).collect();
    assert_eq!(places, [&["cost".to_owned(), "費用cpt-cost".to_owned()][..], &["a-b".to_owned()], &["a-b-1".to_owned()]]);
    assert_eq!(ids, ["cost"]);
}
