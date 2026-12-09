//! Reviewing a Work's artifact from the GUI, and the history of those reviews.
//!
//! The person reads the artifact (a Markdown file a recipe names, such as the minutes
//! `work/minutes/<sid>.md`), and its rendered page beside it when there is one
//! (`<stem>.html`, shown sandboxed: no scripts, nothing loaded). They correct a block's
//! text and comment on text they select. Save writes **one new review round**
//! (`cpt.artifact-review/1`) and nothing else:
//!
//! * where: the compartment's drop source `reviews` (`[intake.reviews] kind = "drop"`, no
//!   recipe), the folder cpt names (`cpt intake status`, `drop_into`). `cpt intake poll`
//!   takes it in and logs its hash; no Work opens for it (one Work per artifact: the Work
//!   is reworked with the round as its reason);
//! * how: `<stem>--<work>--review-NNN.json` (the Work in the name: two artifacts with one
//!   file name keep their own rounds; the older `<stem>--review-NNN.json` is read for the
//!   Work its record names), numbered after the rounds there and the rounds the log
//!   answered (a round the inbox's retention removed is not numbered again), written new
//!   only (a dot-file, then a link that fails if the name is taken): a round is never
//!   overwritten. Only records that name this Work and artifact are counted or shown;
//! * what: the round, when, the artifact's sha256 (and the rendered page's), the comments
//!   (quote, note, the block's text) and the edits (the block's line before and after),
//!   both as the console read the artifact, never as the page says it was.
//!
//! Only a console that acts for the person (a grant from the terminal) saves: a round is
//! the person's review. The verdict stays `cpt work review` (the person's command); the
//! view offers its rework note filled from the round.
//!
//! Whether a round was answered: the writer keeps `<stem>.review-log.md` beside the
//! artifact, a `## Round N` heading per round it answered.
//!
//! Every file is read where it is in the compartment's folder, not in a compartment nested
//! in it, and not through a link: checked again as it is opened (a link put in place of a
//! file after the page was opened is refused), the rendered page too when its one-use
//! address is used.

use crate::model::Action;
use crate::source::Source;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const RECORD: &str = "cpt.artifact-review/1";
pub const HISTORY: &str = "cpt.artifact-review-history/1";
pub const VIEW: &str = "cpt.artifact-review-view/1";
/// The drop source rounds go to.
pub const SOURCE: &str = "reviews";

const MAX_ARTIFACT: u64 = 4 << 20;
const MAX_RENDERED: u64 = 8 << 20;
const MAX_ITEMS: usize = 500;
const MAX_NOTE: usize = 2000;
const MAX_QUOTE: usize = 1000;
const MAX_LINE: usize = 4000;
const MAX_ROUNDS: usize = 999;

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:@-".contains(c))
}

/// Text of up to `max` characters, without control characters (tabs and, if `lines`, new
/// lines aside).
fn text_ok(s: &str, max: usize, what: &str, lines: bool) -> Result<String, String> {
    if s.chars().count() > max
        || s.chars()
            .any(|c| c.is_control() && c != '\t' && !(lines && c == '\n'))
    {
        return Err(format!("{what}: text of up to {max} characters"));
    }
    Ok(s.to_owned())
}

/// What is reviewed: a Work's artifact, where its rounds go, and its log.
#[derive(Debug, Clone)]
pub struct Target {
    pub compartment: String,
    pub work: String,
    pub folder: PathBuf,
    /// The folders of other compartments nested in `folder` (resolved): not this one's.
    pub others: Vec<PathBuf>,
    pub artifact: PathBuf,
    pub rendered: Option<PathBuf>,
    pub stem: String,
    pub drop_into: PathBuf,
    pub log: PathBuf,
}

impl Target {
    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.folder)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

/// `p` resolved, when it is inside `folder` and in none of `others` (compartments nested
/// in it): never a path the artifact's name points out of.
fn inside(folder: &Path, others: &[PathBuf], p: &Path) -> Option<PathBuf> {
    let f = folder.canonicalize().ok()?;
    let c = p.canonicalize().ok()?;
    (c.starts_with(&f) && !others.iter().any(|o| c.starts_with(o))).then_some(c)
}

/// The name a Work's id has in a file name (`:` and the like are `_`).
fn file_id(work: &str) -> String {
    work.chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._@-".contains(c) { c } else { '_' })
        .collect()
}

/// Work `work` of `compartment`, as cpt answers for it: its first Markdown artifact, the
/// compartment's `reviews` drop folder.
pub fn target(src: &Source, compartment: &str, work: &str) -> Result<Target, String> {
    if !id_ok(work) {
        return Err(format!("{work:?} is not a work id"));
    }
    let folder = src
        .folder(compartment)
        .ok_or(format!("no compartment {compartment}"))?
        .to_path_buf();
    let folder = folder
        .canonicalize()
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    // Compartments nested in this one's folder, as the console knows them and as cpt reads
    // the labels now: what is in them is theirs.
    let others: Vec<PathBuf> = src
        .compartments
        .iter()
        .cloned()
        .chain(crate::source::compartments(&src.exe, &src.root))
        .filter(|(c, _)| c != compartment)
        .filter_map(|(_, d)| d.canonicalize().ok())
        .filter(|d| d != &folder && d.starts_with(&folder))
        .collect();
    let w = src.json(Some(&folder), &["work", "show", work], "cpt.work/1")?;
    let w = if w.get("criteria").is_some() {
        w
    } else {
        w["work"].clone()
    };
    let artifact = w["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["kind"] == "artifact")
        .filter_map(|c| c["spec"].as_str())
        .map(|p| {
            let p = PathBuf::from(p);
            if p.is_absolute() {
                p
            } else {
                folder.join(p)
            }
        })
        .find(|p| p.extension().is_some_and(|x| x == "md"))
        .ok_or(format!(
            "work {work} names no Markdown artifact (artifact = [\"....md\"] in its recipe)"
        ))?;
    let artifact = inside(&folder, &others, &artifact).ok_or(format!(
        "{} is not there yet, or not in {compartment}'s folder (a compartment nested in it is not {compartment}'s): review it once it is delivered",
        artifact.display()
    ))?;
    let stem = artifact
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| id_ok(s))
        .ok_or(format!(
            "{}: its name is not a plain id (letters, digits, . _ : @ -)",
            artifact.display()
        ))?;
    let rendered = inside(&folder, &others, &artifact.with_extension("html"));
    let log = artifact.with_file_name(format!("{stem}.review-log.md"));
    let status = src.json(None, &["intake", "status"], "cpt.intake-status/1")?;
    let rows = status
        .get("items")
        .and_then(Value::as_array)
        .or(status.as_array())
        .cloned()
        .unwrap_or_default();
    let drop_into = rows
        .iter()
        .find(|r| r["compartment"] == compartment && r["source"] == SOURCE && r["kind"] == "drop")
        .and_then(|r| r["drop_into"].as_str())
        .map(PathBuf::from)
        .ok_or(format!(
            "{compartment} has no drop source '{SOURCE}': its label needs [intake.{SOURCE}] kind = \"drop\" (no recipe: a review opens no Work, it reworks this one)"
        ))?;
    // Made by intake's first poll, or by the first save: not by reading.
    let drop_into = match inside(&folder, &others, &drop_into) {
        Some(d) => d,
        None if !drop_into.exists()
            && drop_into.starts_with(&folder)
            && !others.iter().any(|o| drop_into.starts_with(o))
            && !drop_into
                .components()
                .any(|c| c == std::path::Component::ParentDir) =>
        {
            drop_into
        }
        None => {
            return Err(format!(
                "{}: the drop folder is not in {compartment}'s folder",
                drop_into.display()
            ))
        }
    };
    Ok(Target {
        compartment: compartment.to_owned(),
        work: work.to_owned(),
        folder,
        others,
        artifact,
        rendered,
        stem,
        drop_into,
        log,
    })
}

/// The file `p` of `t`'s compartment, up to `max` bytes, read where it is now: not a link,
/// inside the folder (and no nested compartment's) before it is opened and after, and the
/// file opened is the one checked (a link swapped in meanwhile is refused).
fn read_inside(t: &Target, p: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let moved = || {
        format!(
            "{}: not a file in {}'s folder now (moved, or a link put in its place): open the review again",
            p.display(),
            t.compartment
        )
    };
    let before = std::fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if !before.file_type().is_file() {
        return Err(moved());
    }
    let c = inside(&t.folder, &t.others, p).ok_or_else(moved)?;
    let f = std::fs::File::open(&c).map_err(|e| format!("{}: {e}", p.display()))?;
    let m = f.metadata().map_err(|e| format!("{}: {e}", p.display()))?;
    if !m.is_file()
        || !same_file(&before, &m)
        || inside(&t.folder, &t.others, p).as_ref() != Some(&c)
    {
        return Err(moved());
    }
    if m.len() > max {
        return Err(format!("{}: larger than {max} bytes", p.display()));
    }
    let mut b = Vec::new();
    f.take(max + 1)
        .read_to_end(&mut b)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    if b.len() as u64 > max {
        return Err(format!("{}: larger than {max} bytes", p.display()));
    }
    Ok(b)
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// One line of the artifact as the person edits it: its marker (`## `, `- `, `> `) and text.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub line: usize,
    pub kind: &'static str,
    pub prefix: String,
    pub text: String,
}

/// The artifact's blocks: every line that is not blank. Table separators and comments are
/// shown, not edited.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut fence = false;
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let t = line.trim_start();
        let split = |n: usize| {
            (
                line[..line.len() - t.len() + n].to_owned(),
                t[n..].to_owned(),
            )
        };
        let (kind, (prefix, body)) = if t.starts_with("```") {
            fence = !fence;
            ("meta", (line.to_owned(), String::new()))
        } else if fence {
            ("code", split(0))
        } else if let Some(n) = (1..=6).find(|n| t.starts_with(&format!("{} ", "#".repeat(*n)))) {
            (["h1", "h2", "h3", "h4", "h5", "h6"][n - 1], split(n + 1))
        } else if t.starts_with("<!--")
            || (t.starts_with('|') && t.trim_matches(|c| "|:- ".contains(c)).is_empty())
        {
            ("meta", (line.to_owned(), String::new()))
        } else if t.starts_with('|') {
            ("row", split(0))
        } else if let Some(r) = t.strip_prefix("> ") {
            ("quote", split(t.len() - r.len()))
        } else if t.starts_with("- ") || t.starts_with("* ") {
            ("li", split(2))
        } else if let Some(d) = t
            .find(". ")
            .filter(|d| *d > 0 && *d < 4 && t[..*d].bytes().all(|b| b.is_ascii_digit()))
        {
            ("li", split(d + 2))
        } else {
            ("p", split(0))
        };
        out.push(Block {
            line: i + 1,
            kind,
            prefix,
            text: body,
        });
    }
    out
}

/// The file of round `n` of `t`.
fn round_name(t: &Target, n: u32) -> String {
    format!("{}--{}--review-{n:03}.json", t.stem, file_id(&t.work))
}

/// The rounds of `t` there are: (round, file, record). A file named for this Work counts
/// unless its record names another Work or artifact (an unreadable one is shown as such);
/// the older `<stem>--review-NNN.json` counts only when its record names this Work and
/// artifact (the drop folder is the whole compartment's).
fn rounds(t: &Target) -> Vec<(u32, PathBuf, Value)> {
    let ours = format!("{}--{}--review-", t.stem, file_id(&t.work));
    let older = format!("{}--review-", t.stem);
    let artifact = t.rel(&t.artifact);
    let number = |name: &str, lead: &str| -> Option<u32> {
        let n = name.strip_prefix(lead)?.strip_suffix(".json")?;
        if n.len() != 3 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok()
    };
    let mut v: Vec<(u32, PathBuf, Value)> = std::fs::read_dir(&t.drop_into)
        .map(|r| {
            r.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let (n, named) = match number(&name, &ours) {
                        Some(n) => (n, true),
                        None => (number(&name, &older)?, false),
                    };
                    let r: Value = read_inside(t, &e.path(), 4 << 20)
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok())
                        .unwrap_or(Value::Null);
                    let mine = r["work"] == t.work.as_str() && r["artifact"] == artifact.as_str();
                    (mine || (named && r.is_null())).then(|| (n, e.path(), r))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    v
}

/// The log's text (empty when there is none, or it is not a file of the compartment).
fn log_text(t: &Target) -> String {
    read_inside(t, &t.log, 4 << 20)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// The round headings of the log (`## Round N`).
pub fn answered(log: &str) -> Vec<u32> {
    log.lines()
        .filter_map(|l| {
            let r = l.trim().strip_prefix("##")?.trim_start();
            let r = r
                .strip_prefix("Round")
                .or_else(|| r.strip_prefix("round"))?;
            let n: String = r
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            n.parse().ok()
        })
        .collect()
}

/// The history of the artifact's reviews (`cpt.artifact-review-history/1`).
pub fn history(t: &Target) -> Value {
    let done = answered(&log_text(t));
    let items: Vec<Value> = rounds(t)
        .iter()
        .map(|(n, p, r)| {
            let count = |k: &str| r[k].as_array().map_or(0, Vec::len);
            json!({
                "round": n, "file": t.rel(p), "at": r["at"], "reviewer": r["reviewer"],
                "artifact_sha256": r["artifact_sha256"], "rendered_sha256": r["rendered"]["sha256"],
                "comments": count("comments"), "edits": count("edits"),
                "answered": done.contains(n), "readable": r["schema"] == RECORD,
            })
        })
        .collect();
    json!({
        "schema": HISTORY,
        "compartment": t.compartment, "work": t.work,
        "artifact": t.rel(&t.artifact), "log": t.rel(&t.log), "log_exists": t.log.is_file(),
        "rounds": items,
    })
}

/// The note to send the Work back with, for round `n` (the person gives it to `cpt work review`).
pub fn reason(t: &Target, n: u32, file: &str, comments: usize, edits: usize, ja: bool) -> String {
    let (artifact, log) = (t.rel(&t.artifact), t.rel(&t.log));
    if ja {
        format!("レビュー第{n}回（{file}）：コメント{comments}件・本文の修正{edits}件。すべてを {artifact} に反映し、{log} の「## Round {n}」に1件ずつ、何を変えたか（変えないならその理由）を書いてください。")
    } else {
        format!("Review round {n} ({file}): {comments} comments and {edits} edits. Apply every one to {artifact}, and answer each under \"## Round {n}\" in {log}: what changed, or why not.")
    }
}

/// What the review page shows (`cpt.artifact-review-view/1`): the artifact's blocks, its
/// hash, the history, the latest round's rework note and the review actions.
pub fn view(src: &Source, compartment: &str, work: &str, ja: bool) -> Result<Value, String> {
    let t = target(src, compartment, work)?;
    let bytes = read_inside(&t, &t.artifact, MAX_ARTIFACT)?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| format!("{}: not UTF-8 text", t.artifact.display()))?;
    let bs: Vec<Value> = blocks(&text)
        .into_iter()
        .map(|b| json!({ "line": b.line, "kind": b.kind, "prefix": b.prefix, "text": b.text }))
        .collect();
    let h = history(&t);
    let latest = h["rounds"].as_array().and_then(|r| r.last()).cloned();
    let note = latest.as_ref().map(|r| {
        reason(
            &t,
            r["round"].as_u64().unwrap_or(0) as u32,
            r["file"].as_str().unwrap_or_default(),
            r["comments"].as_u64().unwrap_or(0) as usize,
            r["edits"].as_u64().unwrap_or(0) as usize,
            ja,
        )
    });
    let rendered = t.rendered.as_ref().and_then(|p| {
        read_inside(&t, p, MAX_RENDERED)
            .ok()
            .map(|b| json!({ "path": t.rel(p), "sha256": sha256_hex(&b) }))
    });
    let ask = crate::panels::Ask {
        locale: if ja { "ja" } else { "en" }.into(),
        person: src.person.is_some(),
        ..Default::default()
    };
    let mut actions: Vec<Action> = Vec::new();
    if src.person.is_some() {
        actions.push(crate::panels::review_action(
            &ask,
            work,
            compartment,
            note.clone(),
        ));
    } else {
        actions.push(Action::Terminal {
            label: if ja {
                "端末で判定する"
            } else {
                "Review at the terminal"
            }
            .into(),
            argv: vec!["work".into(), "review".into(), work.into()],
            compartment: Some(compartment.into()),
        });
    }
    if let Some(n) = &note {
        actions.push(Action::Copy {
            label: if ja {
                "差し戻しの理由をコピー"
            } else {
                "Copy the rework note"
            }
            .into(),
            text: n.clone(),
        });
    }
    Ok(json!({
        "schema": VIEW,
        "compartment": compartment, "work": work,
        "artifact": t.rel(&t.artifact), "artifact_sha256": sha256_hex(&bytes),
        "rendered": rendered,
        "blocks": bs,
        "history": h,
        "rework_note": note,
        "can_save": src.person.is_some(),
        "actions": actions,
    }))
}

/// Save one review round from the page's `input`:
/// `{artifact_sha256, comments: [{line, quote, note}], edits: [{line, text}]}`.
pub fn save(
    src: &Source,
    compartment: &str,
    work: &str,
    input: &Value,
    now: &str,
    ja: bool,
) -> Result<Value, String> {
    if src.person.is_none() {
        return Err("this console acts for no one: a review is the person's; start cpt-console gui at a terminal to save one".into());
    }
    let t = target(src, compartment, work)?;
    let bytes = read_inside(&t, &t.artifact, MAX_ARTIFACT)?;
    let sha = sha256_hex(&bytes);
    if input["artifact_sha256"].as_str() != Some(sha.as_str()) {
        return Err(format!("{} changed since the page read it: open the review again (your comments are not saved)", t.rel(&t.artifact)));
    }
    let text = String::from_utf8(bytes).map_err(|_| "the artifact is not UTF-8 text".to_owned())?;
    let bs = blocks(&text);
    let block = |line: &Value| -> Result<&Block, String> {
        let n = line.as_u64().ok_or("line: a number")? as usize;
        bs.iter()
            .find(|b| b.line == n && b.kind != "meta")
            .ok_or(format!("line {n} is not a block of the artifact"))
    };
    let list = |k: &str| -> Result<Vec<Value>, String> {
        let v = input[k].as_array().cloned().unwrap_or_default();
        if v.len() > MAX_ITEMS {
            return Err(format!("{k}: up to {MAX_ITEMS}"));
        }
        Ok(v)
    };
    let mut edits = Vec::new();
    let mut after_of = std::collections::BTreeMap::new();
    for e in list("edits")? {
        let b = block(&e["line"])?;
        let new = text_ok(
            e["text"].as_str().ok_or("an edit's text")?,
            MAX_LINE,
            "an edit",
            false,
        )?;
        if new == b.text {
            continue;
        }
        if after_of.insert(b.line, new.clone()).is_some() {
            return Err(format!("line {} is edited twice", b.line));
        }
        edits.push(json!({ "line": b.line, "before": format!("{}{}", b.prefix, b.text), "after": format!("{}{new}", b.prefix) }));
    }
    let mut comments = Vec::new();
    for c in list("comments")? {
        let b = block(&c["line"])?;
        let quote = text_ok(
            c["quote"].as_str().unwrap_or_default().trim(),
            MAX_QUOTE,
            "a quote",
            true,
        )?;
        let note = text_ok(
            c["note"].as_str().unwrap_or_default().trim(),
            MAX_NOTE,
            "a comment",
            true,
        )?;
        if note.is_empty() {
            return Err(format!("the comment on line {} is empty", b.line));
        }
        let edited = after_of.get(&b.line);
        if !quote.is_empty()
            && !b.text.contains(&quote)
            && !edited.is_some_and(|a| a.contains(&quote))
        {
            return Err(format!("the quote {quote:?} is not in line {}", b.line));
        }
        let context: String = b.text.chars().take(300).collect();
        comments.push(json!({ "line": b.line, "quote": quote, "note": note, "context": context }));
    }
    if comments.is_empty() && edits.is_empty() {
        return Err("nothing to save: no comment and no edit".into());
    }
    let rendered = t.rendered.as_ref().and_then(|p| {
        read_inside(&t, p, MAX_RENDERED)
            .ok()
            .map(|b| json!({ "path": t.rel(p), "sha256": sha256_hex(&b) }))
    });
    let not_ours = || {
        format!(
            "{}: the drop folder is not in {compartment}'s folder",
            t.drop_into.display()
        )
    };
    // Checked before a folder is made, and again after: nothing is made through a link.
    let mut there = t.drop_into.as_path();
    while std::fs::symlink_metadata(there).is_err() {
        there = there.parent().ok_or_else(not_ours)?;
    }
    if inside(&t.folder, &t.others, there).is_none()
        || t.drop_into
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(not_ours());
    }
    std::fs::create_dir_all(&t.drop_into).map_err(|e| format!("{}: {e}", t.drop_into.display()))?;
    if inside(&t.folder, &t.others, &t.drop_into).is_none() {
        return Err(not_ours());
    }
    let (nc, ne) = (comments.len(), edits.len());
    // After every round there is and every round the log answered: a round the inbox's
    // retention removed is not numbered again (its answer in the log would count for it).
    let mut n = rounds(&t)
        .iter()
        .map(|(n, _, _)| *n)
        .chain(answered(&log_text(&t)))
        .max()
        .unwrap_or(0)
        + 1;
    for _ in 0..8 {
        if n as usize > MAX_ROUNDS {
            return Err(format!(
                "{} has {MAX_ROUNDS} rounds: no more are numbered",
                t.stem
            ));
        }
        let record = json!({
            "schema": RECORD,
            "round": n, "at": now,
            "compartment": compartment, "work": work,
            "artifact": t.rel(&t.artifact), "artifact_sha256": sha,
            "rendered": rendered,
            "reviewer": "person", "via": "cpt-console",
            "comments": comments, "edits": edits,
        });
        let path = t.drop_into.join(round_name(&t, n));
        match write_new(
            &path,
            (serde_json::to_string_pretty(&record).unwrap_or_default() + "\n").as_bytes(),
        ) {
            Ok(()) => {
                let file = t.rel(&path);
                let note = reason(&t, n, &file, nc, ne, ja);
                return Ok(json!({
                    "saved": true, "round": n, "file": file, "sha256": sha256_hex(&std::fs::read(&path).unwrap_or_default()),
                    "comments": nc, "edits": ne, "rework_note": note,
                    "next": format!("cpt intake poll (takes it in), then cpt work review {work} --verdict rework --note <the note> in {compartment}'s folder"),
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err("the round could not be numbered: try again".into())
}

/// Write `data` at `path`, which must not exist: through a dot-file (intake skips those)
/// and a hard link, which fails if the name is taken.
fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut nonce = [0u8; 6];
    let _ = getrandom::getrandom(&mut nonce);
    let tmp = path.with_file_name(format!(
        ".{name}.{}.tmp",
        nonce.iter().map(|x| format!("{x:02x}")).collect::<String>()
    ));
    std::fs::write(&tmp, data)?;
    let r = std::fs::hard_link(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    r
}

// ---- the rendered page, in a sandboxed frame ----

static TICKETS: Mutex<Vec<(String, Target, PathBuf, Instant)>> = Mutex::new(Vec::new());
const TICKET_LIFE: Duration = Duration::from_secs(60);

/// A one-use address for the rendered page of `t` (the frame cannot send the console's key).
pub fn frame_ticket(t: &Target) -> Result<String, String> {
    let p = t.rendered.clone().ok_or(format!(
        "no rendered page beside {} ({}.html)",
        t.rel(&t.artifact),
        t.stem
    ))?;
    let mut b = [0u8; 24];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    let ticket: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let mut all = TICKETS.lock().map_err(|_| "tickets are not usable")?;
    all.retain(|(_, _, _, at)| at.elapsed() < TICKET_LIFE);
    if all.len() >= 64 {
        all.remove(0);
    }
    all.push((ticket.clone(), t.clone(), p, Instant::now()));
    Ok(ticket)
}

/// The rendered page a ticket was given for, once: read where it is now, checked again.
pub fn frame_page(ticket: &str) -> Result<Vec<u8>, String> {
    let mut all = TICKETS.lock().map_err(|_| "tickets are not usable")?;
    all.retain(|(_, _, _, at)| at.elapsed() < TICKET_LIFE);
    let i = all
        .iter()
        .position(|(t, _, _, _)| {
            t.len() == ticket.len()
                && t.bytes()
                    .zip(ticket.bytes())
                    .fold(0u8, |a, (x, y)| a | (x ^ y))
                    == 0
        })
        .ok_or("this address was used or is too old: open the review again")?;
    let (_, t, p, _) = all.remove(i);
    drop(all);
    read_inside(&t, &p, MAX_RENDERED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_the_lines_with_their_markers() {
        let b = blocks("# 議事録\n\n- 出席者：山田さん\n## 決定事項\n1. 来週出す [10:02]\n| a | b |\n|---|---|\n> 「はい」\n<!-- internal -->\n本文\n");
        let k: Vec<(&str, &str)> = b.iter().map(|b| (b.kind, b.text.as_str())).collect();
        assert_eq!(
            k,
            [
                ("h1", "議事録"),
                ("li", "出席者：山田さん"),
                ("h2", "決定事項"),
                ("li", "来週出す [10:02]"),
                ("row", "| a | b |"),
                ("meta", ""),
                ("quote", "「はい」"),
                ("meta", ""),
                ("p", "本文")
            ]
        );
        assert_eq!((b[3].line, b[3].prefix.as_str()), (5, "1. "));
    }

    /// A compartment folder `b` with `inner` (another compartment) nested in it.
    fn place(d: &Path) -> Target {
        let folder = d.join("b");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        let folder = folder.canonicalize().unwrap();
        Target {
            compartment: "example-co".into(),
            work: "w1".into(),
            others: vec![folder.join("inner")],
            artifact: folder.join("m1.md"),
            rendered: Some(folder.join("m1.html")),
            stem: "m1".into(),
            drop_into: folder.join("inbox/reviews"),
            log: folder.join("m1.review-log.md"),
            folder,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_put_in_place_of_a_file_is_not_read() {
        let d = tempfile::tempdir().unwrap();
        let t = place(d.path());
        std::fs::write(d.path().join("secret.html"), "secret").unwrap();
        std::fs::write(t.folder.join("m1.html"), "page").unwrap();
        assert_eq!(read_inside(&t, &t.folder.join("m1.html"), 100).unwrap(), b"page");
        std::fs::remove_file(t.folder.join("m1.html")).unwrap();
        std::os::unix::fs::symlink(d.path().join("secret.html"), t.folder.join("m1.html")).unwrap();
        let e = read_inside(&t, &t.folder.join("m1.html"), 100).unwrap_err();
        assert!(e.contains("a link put in its place"), "{e}");
        // A link to a file of the folder itself is refused too: the file read is the one named.
        std::fs::write(t.folder.join("other.html"), "other").unwrap();
        std::fs::remove_file(t.folder.join("m1.html")).unwrap();
        std::os::unix::fs::symlink(t.folder.join("other.html"), t.folder.join("m1.html")).unwrap();
        assert!(read_inside(&t, &t.folder.join("m1.html"), 100).is_err());
    }

    #[test]
    fn a_file_in_a_nested_compartment_is_not_read() {
        let d = tempfile::tempdir().unwrap();
        let t = place(d.path());
        std::fs::write(t.folder.join("inner/x.md"), "x").unwrap();
        assert!(read_inside(&t, &t.folder.join("inner/x.md"), 100).is_err());
        assert!(inside(&t.folder, &t.others, &t.folder.join("inner/x.md")).is_none());
    }

    #[test]
    fn the_log_says_which_rounds_were_answered() {
        assert_eq!(
            answered("# log\n## Round 1\n- c1: done\n##  round 3 (2026-12-08)\n### Round 9\n"),
            [1, 3]
        );
    }
}
