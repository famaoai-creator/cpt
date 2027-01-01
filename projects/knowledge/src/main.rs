#![forbid(unsafe_code)]

mod analysis;
mod okf;
mod operations;
mod process_cli;
mod proposal;

use serde::Deserialize;
use serde_json::{json, Value};
use std::error::Error;
use std::path::Path;
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Envelope {
    schema: String,
    #[serde(flatten)]
    row: Row,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Row {
    Scope { compartment: String },
    Note { compartment: String, note: String, sha256: String, derived_from: Vec<Value>, text: String },
}

enum Request<'a> {
    Analyze(&'a analysis::Analysis),
    Search(&'a str),
    Select(&'a str, &'a str, &'a str, &'a okf::Source),
    Resolve { owner: &'a str, note: &'a str, hash: &'a str, reference: &'a str },
}

fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}')
}

fn is_japanese_word_char(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{323af}' | '\u{30a1}'..='\u{30fa}' | '々' | 'ー')
}

fn is_particle(text: &str) -> bool {
    matches!(
        text,
        "は" | "が" | "の" | "を" | "に" | "へ" | "と" | "で" | "も" | "や" | "か" | "ね" | "よ" | "から" | "まで" | "より" | "など" | "だけ" | "について"
    )
}

// Ignore standalone grammatical particles between Japanese word characters.
// Keep other hiragana runs intact, including okurigana such as the き in 手続き.
fn without_medial_particles(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut previous = None;
    while let Some((start, c)) = chars.next() {
        if is_hiragana(c) {
            while chars.peek().is_some_and(|&(_, c)| is_hiragana(c)) {
                chars.next();
            }
            let end = chars.peek().map_or(text.len(), |&(i, _)| i);
            let run = &text[start..end];
            if !(previous.is_some_and(is_japanese_word_char) && chars.peek().is_some_and(|&(_, c)| is_japanese_word_char(c)) && is_particle(run)) {
                key.push_str(run);
            }
        } else {
            key.push(c);
        }
        previous = Some(c);
    }
    key
}

struct SearchQuery {
    exact: String,
    japanese_key: Option<String>,
    particles_only: bool,
}

impl SearchQuery {
    fn new(query: &str) -> Self {
        let exact = query.to_lowercase();
        let japanese_key = (exact.chars().filter(|&c| is_japanese_word_char(c)).count() >= 2).then(|| without_medial_particles(&exact));
        Self { exact, japanese_key, particles_only: query.split_whitespace().all(is_particle) }
    }

    fn rank(&self, note: &str, text: &str) -> Option<(bool, usize)> {
        if self.particles_only {
            return None;
        }
        let note = note.to_lowercase();
        let text = text.to_lowercase();
        let score = text.matches(&self.exact).count() + 4 * note.matches(&self.exact).count();
        if score > 0 {
            return Some((true, score));
        }
        let key = self.japanese_key.as_deref()?;
        let score = without_medial_particles(&text).matches(key).count() + 4 * without_medial_particles(&note).matches(key).count();
        (score > 0).then_some((false, score))
    }
}

/// Whether `note` is a file of a skill. An agent loads a skill by itself, and a manual in one
/// repeats many words, so the notes people and sessions wrote come first.
fn of_skill(note: &str) -> bool {
    note.split_once('/').is_some_and(|(folder, _)| folder == "skills" || folder.starts_with("skills-"))
}

/// A snapshot line is at most this long (one note's text and its provenance).
const MAX_SNAPSHOT_LINE: usize = 16 * 1024 * 1024;

fn query(snapshot: impl Iterator<Item = std::result::Result<Value, cpt_client::Error>>, request: Request<'_>) -> Result<Value> {
    const LIMIT: usize = 20;
    let mut graph = analysis::Graph::default();
    let mut scope = None;
    let mut hits = Vec::new();
    let mut scanned = 0_u64;
    let search = match request {
        Request::Search(query) | Request::Select(query, ..) => Some(SearchQuery::new(query)),
        Request::Analyze(_) | Request::Resolve { .. } => None,
    };

    for line in snapshot {
        let entry: Envelope = serde_json::from_value(line?)?;
        if entry.schema != "cpt.knowledge-snapshot/1" {
            return Err("unknown CPT knowledge snapshot version".into());
        }
        match entry.row {
            Row::Scope { compartment } if scope.is_none() => scope = Some(compartment),
            Row::Scope { .. } => return Err("duplicate CPT snapshot scope".into()),
            Row::Note { compartment, note, sha256, derived_from, text } => {
                let viewer = scope.as_deref().ok_or("snapshot is missing its scope")?;
                if compartment != viewer && compartment != "common" {
                    return Err("CPT snapshot contains a note outside its scope".into());
                }
                scanned += 1;
                match request {
                    Request::Analyze(a) => graph.add(a, compartment, note, sha256, &text, derived_from)?,

                    Request::Search(_) | Request::Select(..) => {
                        let searchable = if let Request::Select(_, kind, id, source) = request {
                            if !note.ends_with(".md") {
                                continue;
                            }
                            let Some(excerpt) = source.verified_excerpt(kind, id, &text) else { continue };
                            if cpt_client::sha256_hex(text.as_bytes()) != sha256 {
                                return Err("snapshot content hash mismatch".into());
                            }
                            ("", excerpt)
                        } else {
                            (note.as_str(), text.as_str())
                        };
                        let Some(rank) = search.as_ref().and_then(|query| query.rank(searchable.0, searchable.1)) else {
                            continue;
                        };
                        let score = rank.1;
                        let rank = (!of_skill(&note), rank);
                        let hit = json!({ "compartment": compartment, "note": note, "sha256": sha256,
                            "derived_from": derived_from, "score": score });
                        let position = hits.partition_point(|(other_rank, value): &(_, Value)| {
                            *other_rank > rank
                                || (*other_rank == rank
                                    && (value["compartment"].as_str(), value["note"].as_str()) < (Some(compartment.as_str()), Some(note.as_str())))
                        });
                        if position < LIMIT {
                            hits.insert(position, (rank, hit));
                            hits.truncate(LIMIT);
                        }
                    }
                    Request::Resolve { owner, note: expected, hash, reference } if compartment == owner && note == expected && sha256 == hash => {
                        if cpt_client::sha256_hex(text.as_bytes()) != sha256 || !hits.is_empty() {
                            return Err("invalid or ambiguous document revision".into());
                        }
                        hits.push((
                            (false, (false, 0)),
                            json!({
                                "schema": "cpt.knowledge-retrieval/1", "compartment": viewer,
                                "ref": reference, "source": { "compartment": compartment, "note": note,
                                    "sha256": sha256, "derived_from": derived_from }, "text": text
                            }),
                        ));
                    }
                    Request::Resolve { .. } => {}
                }
            }
        }
    }
    let scope = scope.ok_or("CPT returned no snapshot scope")?;
    match request {
        Request::Analyze(a) => graph.finish(a, scope),
        Request::Search(_) | Request::Select(..) => Ok(json!({
            "schema": "cpt.knowledge-search/1", "compartment": scope,
            "scanned": scanned, "matches": hits.into_iter().map(|(_, item)| item).collect::<Vec<_>>()
        })),
        Request::Resolve { .. } => hits.pop().map(|(_, item)| item).ok_or_else(|| "the requested revision is unavailable in this scope".into()),
    }
}

/// What this program does for another extension's (`[cpt.provides]` in ext/knowledge.toml).
const FIND: &str = "cpt.knowledge-find/1";
const READ: &str = "cpt.knowledge-read/1";
const MAX_REQUEST: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    owner: String,
    note: String,
    sha256: String,
    #[serde(rename = "ref")]
    reference: String,
}

/// Search the notes `folder`'s compartment may see.
fn find(cpt: &str, folder: &str, text: &str) -> Result<Value> {
    if text.trim().is_empty() || text.len() > 256 {
        return Err("a query is 1 to 256 bytes".into());
    }
    snapshot(cpt, folder, &[], Request::Search(text.trim()))
}

/// Read one revision of a note `folder`'s compartment may see.
fn read(cpt: &str, folder: &str, owner: &str, note: &str, hash: &str, reference: &str) -> Result<Value> {
    if hash.len() != 64 || reference.is_empty() || reference.len() > 128 {
        return Err("a note's revision is its owner, name, sha256 and a reference of at most 128 bytes".into());
    }
    snapshot(cpt, folder, &["--note", owner, note], Request::Resolve { owner, note, hash, reference })
}

fn snapshot(cpt: &str, folder: &str, only: &[&str], request: Request<'_>) -> Result<Value> {
    // Each line is checked as it comes; leaving early (an error) stops CPT.
    let lines = cpt_client::Cpt::new(cpt).in_dir(folder).lines(&[&["knowledge", "snapshot"], only].concat(), "cpt.knowledge-snapshot/1", MAX_SNAPSHOT_LINE)?;
    query(lines, request)
}

/// Answer another extension's request, of the compartment `folder` is in: cpt says which.
fn answer(cpt: &str, folder: &str, contract: &str, input: impl std::io::Read) -> std::result::Result<Value, cpt_client::Error> {
    let of = |c: &str, answer: Value| -> Result<Value> {
        if answer["compartment"] != c {
            return Err(format!("this folder is not of compartment {c}").into());
        }
        Ok(answer)
    };
    match contract {
        FIND => cpt_client::uses::provide(contract, input, MAX_REQUEST, |c, asked: Find| of(c, find(cpt, folder, &asked.query)?)),
        READ => cpt_client::uses::provide(contract, input, MAX_REQUEST, |c, asked: Read| {
            of(c, read(cpt, folder, &asked.owner, &asked.note, &asked.sha256, &asked.reference)?)
        }),
        _ => Err(format!("cpt-knowledge does not provide {contract}: {FIND} or {READ}").into()),
    }
}

const USAGE: &str = "Usage: cpt-knowledge <absolute-cpt> <compartment-folder> <command> [arguments]
       cpt-knowledge --settings <absolute-cpt> <command> [arguments]

Commands:
  search <query>
  graph <policy.json>
  graph-html <policy.json>   (self-contained HTML on stdout)
  recommend-input | recommend-stream <policy.json>   (JSON task on stdin)
  check-claim <policy.json> <owner> <note> <sha256> <line>  (one claim on stdin; review hints only)
  review-excerpt <policy.json> <owner> <note> <sha256> <as-of> <type> <source-id>   (approved excerpt only; original on stdin; updated policy on stdout)
  sync-reviews <policy.json>   (dated verified revisions on stdin; updated JSON on stdout)
  refresh <policy.json>   (queue stale or changed revisions)
  compare-notes <policy.json> <left.md> <right.md>   (queue a curator comparison)
  recommend <policy.json> <task>
  semantic-propose <type> <source-id> <policy.json> <task>  (original text on stdin)
  propose <type> <source-id> <topic>  (submit an excerpt from stdin to intake.flags)
  select <type> <source-id> <query>  (original text on stdin)
  resolve <owner> <note> <sha256> <ref>
  provide <cpt.knowledge-find/1|cpt.knowledge-read/1>   (the request on stdin)
  used <work> <criterion> <owner> <note> <sha256>
  compare | compare-save <baseline@version> <candidate@version> <start-seq> <split-seq>
  comparison | adopt-saved <scope> <comparison-sha256>
  adopt <comparison.json>
  measure <recipe@version>

Local previews (original text on stdin; no CPT configuration needed):
  cpt-knowledge draft <type> <title> <source-id> <first> <last>
  cpt-knowledge extract <type> <source-id> <topic>
  cpt-knowledge semantic-extract <type> <source-id> <policy.json> <task>

Use graph to inspect revisions. Only current reviewed notes qualify for recommend.
See projects/knowledge/README.md for a policy example.";

fn semantic(kind: &str, source: &str, policy: &str, task: &str) -> Result<String> {
    let analysis = analysis::Analysis::load(policy, Some(task))?;
    okf::Source::read(std::io::stdin())?.best(kind, source, |lines| analysis.paragraph_score(lines))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if let [cmd, kind, source, topic] = args.as_slice() {
        if cmd == "extract" {
            print!("{}", okf::Source::read(std::io::stdin())?.extract(kind, source, topic)?);
            return Ok(());
        }
    }
    if let [cmd, kind, source, policy, task] = args.as_slice() {
        if cmd == "semantic-extract" {
            print!("{}", semantic(kind, source, policy, task)?);
            return Ok(());
        }
    }
    if let [cmd, kind, title, source, first, last] = args.as_slice() {
        if cmd == "draft" {
            let note = okf::Source::read(std::io::stdin())?.draft(kind, title, source, first.parse()?, last.parse()?)?;
            print!("{note}");
            return Ok(());
        }
    }
    let args = match args.as_slice() {
        [flag, cpt, rest @ ..] if flag == "--settings" => {
            let settings = cpt_client::Cpt::new(cpt).extension_settings("knowledge")?;
            let mut configured = vec![cpt.clone(), cpt_client::Cpt::path_setting(&settings, "folder")?.into()];
            configured.extend_from_slice(rest);
            configured
        }
        _ => args,
    };
    let [cpt, folder, action, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    if !Path::new(cpt).is_absolute() {
        return Err("CPT executable must be an absolute path".into());
    }
    if matches!(action.as_str(), "compare" | "compare-save" | "comparison" | "adopt" | "adopt-saved" | "measure") {
        return process_cli::run(cpt, folder, action, rest);
    }
    if let ("used", [work, criterion, owner, note, hash]) = (action.as_str(), rest) {
        let receipt = cpt_client::Cpt::new(cpt).in_dir(folder).call(&["knowledge", "used", work, criterion, owner, note, hash], "cpt.knowledge-use/1")?;
        if !receipt.held {
            return Err("CPT did not record the knowledge-use attestation".into());
        }
        println!("{}", receipt.value);
        return Ok(());
    }
    if let ("provide", [contract]) = (action.as_str(), rest) {
        cpt_client::uses::end(answer(cpt, folder, contract, std::io::stdin()));
    }
    if operations::run(cpt, folder, action, rest)? {
        return Ok(());
    }
    if let ("semantic-propose", [kind, source, policy, task]) = (action.as_str(), rest) {
        let draft = semantic(kind, source, policy, task)?;
        println!("{}", proposal::submit(cpt, folder, &draft)?);
        return Ok(());
    }
    if let ("propose", [kind, source, topic]) = (action.as_str(), rest) {
        let draft = okf::Source::read(std::io::stdin())?.extract(kind, source, topic)?;
        println!("{}", proposal::submit(cpt, folder, &draft)?);
        return Ok(());
    }
    let start = Instant::now();
    let mut output = match (action.as_str(), rest) {
        ("graph", [policy]) => snapshot(cpt, folder, &[], Request::Analyze(&analysis::Analysis::load(policy, None)?))?,
        ("recommend", [policy, task]) => snapshot(cpt, folder, &[], Request::Analyze(&analysis::Analysis::load(policy, Some(task))?))?,
        ("select", [kind, id, query]) => {
            if !cpt_client::name::id_ok(kind) {
                return Err("expected a knowledge type ID".into());
            }
            if !cpt_client::name::id_ok(id) {
                return Err("expected a source ID".into());
            }
            if query.len() > 256 || !cpt_client::name::line_ok(query, 256) {
                return Err("expected a query of 1 to 256 bytes".into());
            }
            let source = okf::Source::read(std::io::stdin())?;
            snapshot(cpt, folder, &[], Request::Select(query.trim(), kind, id, &source))?
        }
        ("search", [query]) => find(cpt, folder, query)?,
        ("resolve", [owner, note, hash, reference]) => read(cpt, folder, owner, note, hash, reference)?,
        _ => return Err("invalid knowledge command or arguments; run cpt-knowledge --help".into()),
    };
    output["elapsed_ms"] = json!(start.elapsed().as_millis());
    println!("{output}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn note(compartment: &str, name: &str, text: &str) -> Value {
        json!({
            "schema": "cpt.knowledge-snapshot/1", "kind": "note",
            "compartment": compartment, "note": name, "text": text,
            "sha256": cpt_client::sha256_hex(text.as_bytes()),
            "derived_from": []
        })
    }

    fn search(query_text: &str, rows: impl IntoIterator<Item = Value>) -> Result<Value> {
        let scope = json!({
            "schema": "cpt.knowledge-snapshot/1", "kind": "scope", "compartment": "team"
        });
        query(std::iter::once(scope).chain(rows).map(Ok), Request::Search(query_text))
    }

    #[test]
    fn japanese_search_ranks_exact_above_particle_variants() {
        let result = search(
            "契約更新手続き",
            [
                note("common", "契約の更新手続き.md", "契約の更新手続き、契約の更新手続き"),
                note("team", "exact.md", "契約更新手続き"),
                note("team", "unrelated.md", "契約の解約手続き、更新を確認"),
                note("team", "separate.md", "契約。更新手続き"),
                note("team", "particles.md", "の に は"),
                note("team", "different-ending.md", "契約の更新手続け"),
            ],
        )
        .unwrap();
        let matches = result["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0]["note"], "exact.md");
        assert_eq!(matches[0]["score"], 1);
        assert_eq!(matches[1]["note"], "契約の更新手続き.md");
        assert!(matches.iter().all(|entry| entry.get("text").is_none()));

        let reverse = search("契約の更新手続き", [note("team", "exact.md", "契約更新手続き")]).unwrap();
        assert_eq!(reverse["matches"][0]["note"], "exact.md");
    }

    #[test]
    fn particle_only_query_does_not_match() {
        for text in ["の", "の に", "について"] {
            let report = search(text, [note("team", "note.md", "契約の更新について")]).unwrap();
            assert_eq!(report["matches"], json!([]));
        }
    }

    #[test]
    fn a_note_comes_before_the_files_of_a_skill() {
        let manual = "renewal ".repeat(50);
        let rows = [note("common", "skills/guide/docs/work.md", &manual), note("team", "skills-codex/x/SKILL.md", &manual), note("team", "z.md", "renewal")];
        let report = search("renewal", rows).unwrap();
        let found: Vec<_> = report["matches"].as_array().unwrap().iter().map(|m| m["note"].as_str().unwrap()).collect();
        assert_eq!(found, ["z.md", "skills/guide/docs/work.md", "skills-codex/x/SKILL.md"]);
    }

    #[test]
    fn english_scoring_ties_and_result_limit_are_preserved() {
        let mut rows: Vec<_> = (0..22).rev().map(|i| note("team", &format!("{i:02}.md"), "RENEWAL")).collect();
        rows.push(note("team", "Renewal.md", ""));
        rows.push(note("common", "z.md", "renewal"));
        let result = search("rEnEwAl", rows).unwrap();
        let matches = result["matches"].as_array().unwrap();
        assert_eq!(result["schema"], "cpt.knowledge-search/1");
        assert_eq!(result["scanned"], 24);
        assert_eq!(matches.len(), 20);
        assert_eq!(matches[0]["note"], "Renewal.md");
        assert_eq!(matches[0]["score"], 4);
        assert_eq!(matches[1]["compartment"], "common");
        assert_eq!(matches[2]["note"], "00.md");
        assert_eq!(matches[19]["note"], "17.md");
    }

    #[test]
    fn search_rejects_snapshot_rows_outside_the_scope() {
        assert!(search("契約更新手続き", [note("other", "secret.md", "契約更新手続き")]).is_err());
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn selection_cannot_match_only_a_claim_in_the_title_or_file_name() {
        let source = okf::Source::read("unrelated".as_bytes()).unwrap();
        let draft = source.draft("fact", "market", "market", 1, 1).unwrap();
        let scope = json!({"schema":"cpt.knowledge-snapshot/1","kind":"scope","compartment":"team"});
        let rows = [scope, tests::note("team", "market.md", &draft)];
        let result = query(rows.into_iter().map(Ok), Request::Select("market", "fact", "market", &source)).unwrap();
        assert_eq!(result["matches"], json!([]));
    }

    #[test]
    fn selection_filters_before_ranking_and_preserves_scope() {
        let source = okf::Source::read("market data".as_bytes()).unwrap();
        let draft = source.draft("metric", "title", "report", 1, 1).unwrap();
        let select = |owner| {
            let scope = json!({"schema":"cpt.knowledge-snapshot/1","kind":"scope","compartment":"team"});
            let rows = std::iter::once(scope).chain((0..21).map(|i| tests::note("team", &format!("market-{i}.md"), "market"))).chain([tests::note(
                owner,
                "result.md",
                &draft,
            )]);
            query(rows.map(Ok), Request::Select("market", "metric", "report", &source))
        };
        let result = select("common").unwrap();
        assert_eq!(result["matches"].as_array().unwrap().len(), 1);
        assert_eq!(result["matches"][0]["sha256"], cpt_client::sha256_hex(&draft));
        assert!(!result.to_string().contains("market data"));
        assert!(select("another").is_err());
    }
}
