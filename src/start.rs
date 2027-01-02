//! `cpt do`: a person says what they want done, and cpt does the setup that takes.
//!
//! Someone who has a document to be written up should not have to know that there is a kit for it,
//! that it goes into a compartment's label, that it needs a definition, which folder the
//! document goes to and which command then opens the work. Each of those is a mechanism of
//! its own, with its own check and its own decision; this module only puts them in order:
//!
//! * the **shelf** ([`shelf`]): folders of kits and programs, each saying in plain words what
//!   it does for a person (`start.toml`, [`Entry`]). cpt names none of them: what can be
//!   asked for is what is on the shelf;
//! * the **plan** ([`plan`]): read only. What was asked is matched to one entry, and every
//!   step still missing is worked out against the files as they are, in words. Where the
//!   person must choose (which work, whose information, which AI), the plan stops there and
//!   says so: a compartment is never guessed, since it decides who may read what is given;
//! * **doing it** ([`carry_out`]): the plan is made again and must be the one that was shown
//!   (its sha256); then each step goes through the function its own command uses, decided by
//!   the person or the live rule that command asks for. Nothing here grants by itself.
//!
//! Every step is skipped when what it makes is there, so a run cut short is finished by
//! asking again, and the same content given twice is one item and one work.

mod routes;
use crate::error::CptError;
use crate::intake::Compartment;
use crate::kit::Kit;
use crate::label::CompartmentId;
use crate::locate::{locate, Location};
pub(crate) use routes::input_version;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The file by which a kit or a program says what it does for a person.
pub const FILE: &str = "start.toml";
pub const SCHEMA: &str = "cpt.start/1";
/// The folder of a person who has no managed tree yet, in their home.
pub const HOME_TREE: &str = "cpt";
/// The compartment made for a person who has none.
pub const FIRST_COMPARTMENT: &str = "my-work";
/// The largest document a person may give (its text must then fit an intake item).
pub const MAX_FILE: u64 = 32 << 20;
/// The largest `start.toml`, and the most entries one shelf folder is read for.
const MAX_ENTRY: u64 = 64 << 10;
const MAX_ENTRIES: usize = 512;
/// The most characters of what a person asked that are read.
pub const MAX_WHAT: usize = 256 << 10;

/// A text for a person, in Japanese and in English.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub ja: String,
    pub en: String,
}

impl Text {
    pub fn get(&self, ja: bool) -> &str {
        if ja {
            &self.ja
        } else {
            &self.en
        }
    }
}

/// What a person gives to start it, and where it goes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// The drop source of the kit's label request that takes it.
    pub source: String,
    /// Older installed kit versions may still use their original intake.
    #[serde(default)]
    pub source_by_version: BTreeMap<String, String>,
    /// What to give, in words.
    pub needs: Text,
    /// What the person asked is enough by itself (a brief); else a file is needed.
    #[serde(default)]
    pub words: bool,
}

/// A program of the shelf a person starts.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    /// `cpt-<name>`: looked for beside cpt, then on PATH.
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// How to install it, shown when it is not there.
    pub install: String,
}

/// `start.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub schema: String,
    pub title: Text,
    /// What the person gets.
    pub gives: Text,
    /// Words that name it when a person asks.
    pub words: Vec<String>,
    /// Advisory artifact formats. Handoffs require separate acceptance and authorization.
    #[serde(default)]
    pub produces: Vec<String>,
    #[serde(default)]
    pub accepts: Vec<String>,
    #[serde(default)]
    pub input: Option<Input>,
    /// For each definition type the kit requires: the file of the kit to start with.
    #[serde(default)]
    pub starter: BTreeMap<String, String>,
    #[serde(default)]
    pub program: Option<Program>,
    /// What the person has to settle first: it is not started from here alone.
    #[serde(default)]
    pub setup: Option<Text>,
}

/// `start.toml`'s text as an entry.
pub fn parse(text: &str) -> Result<Entry, String> {
    let e: Entry = toml::from_str(text).map_err(|e| format!("{FILE}: {e}"))?;
    if e.schema != SCHEMA {
        return Err(format!("{FILE}: schema is {SCHEMA:?}, not {:?}", e.schema));
    }
    for formats in [&e.produces, &e.accepts] {
        if formats.len() > 16 || formats.iter().any(|s| !crate::process::name_ok(s)) || formats.iter().collect::<BTreeSet<_>>().len() != formats.len() {
            return Err(format!("{FILE}: at most 16 unique artifact format names"));
        }
    }
    if let Some(i) = &e.input {
        if !crate::name::ok(&i.source)
            || i.source_by_version.len() > 16
            || i.source_by_version.iter().any(|(v, s)| v.parse::<u32>().map_or(true, |n| n.to_string() != *v) || !crate::name::ok(s))
        {
            return Err(format!("{FILE}: invalid input source or kit version"));
        }
    }
    let mut shown = vec![&e.title, &e.gives];
    shown.extend(e.input.iter().map(|i| &i.needs));
    shown.extend(&e.setup);
    if shown.iter().flat_map(|t| [&t.ja, &t.en]).any(|t| t.trim().is_empty() || t.len() > 500 || t.chars().any(crate::name::control)) {
        return Err(format!("{FILE}: each text is one line of 1 to 500 bytes, in ja and en"));
    }
    if e.words.is_empty() || e.words.len() > 64 || e.words.iter().any(|w| w.trim().is_empty() || w.len() > 100 || w.chars().any(crate::name::control)) {
        return Err(format!("{FILE}: words: 1 to 64 words a person would use, each at most 100 bytes"));
    }
    if e.input.is_some() == (e.program.is_some() || e.setup.is_some()) {
        return Err(format!("{FILE}: either [input] (started by what a person gives), or [program] and setup"));
    }
    if let Some(p) = &e.program {
        let plain = |s: &str| !s.is_empty() && s.len() <= 200 && !s.chars().any(crate::name::control);
        if !p.name.starts_with("cpt-") || !crate::process::name_ok(&p.name) || p.args.len() > 16 || !p.args.iter().all(|a| plain(a)) || !plain(&p.install) {
            return Err(format!("{FILE}: program.name is cpt-<name>, with at most 16 plain args and an install line"));
        }
    }
    for (kind, f) in &e.starter {
        if !crate::defs::type_ok(kind) || !crate::kit::rel_ok(f) {
            return Err(format!("{FILE}: starter {kind:?} = {f:?}: a definition type and a file in the kit's folder"));
        }
    }
    Ok(e)
}

/// One thing a person can ask for.
#[derive(Debug, Clone)]
pub struct Task {
    pub id: String,
    /// A kit (else a program or a project that needs settling first).
    pub kit: bool,
    pub dir: PathBuf,
    pub entry: Entry,
}

/// The folders whose `kits/*` and `projects/*` are on the shelf: `CPT_SHELF`'s alone when it
/// is set, else what is installed beside cpt (`<prefix>/share/cpt`) and the source cpt was
/// built from.
pub fn shelves(home: &Path, exe: Option<&Path>) -> Vec<PathBuf> {
    if let Some(s) = std::env::var_os("CPT_SHELF").filter(|s| !s.is_empty()) {
        return vec![PathBuf::from(s)];
    }
    let installed = exe.and_then(Path::parent).and_then(Path::parent).map(|p| p.join("share").join("cpt"));
    // The path is the build machine's: elsewhere, only a folder of the person's own counts,
    // or another user of this machine could put a shelf where it was.
    let source = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))).filter(|p| same_owner(p, home));
    installed.into_iter().chain(source).filter(|p| p.is_dir()).collect()
}

#[cfg(unix)]
fn same_owner(p: &Path, home: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((fs::metadata(p), fs::metadata(home)), (Ok(a), Ok(b)) if a.uid() == b.uid())
}

#[cfg(not(unix))]
fn same_owner(p: &Path, home: &Path) -> bool {
    // Without an owner to compare, only what is in the person's own home.
    matches!((p.canonicalize(), home.canonicalize()), (Ok(p), Ok(h)) if p.starts_with(h.as_path()))
}

fn read_entry(file: &Path) -> Result<Entry, String> {
    cpt_client::files::read_text_at_most(file, MAX_ENTRY).map_err(cpt_client::files::failed("read", file)).and_then(|t| parse(&t))
}

/// Everything on the shelf, by name (the first shelf wins), and what could not be read.
pub fn shelf(shelves: &[PathBuf]) -> (Vec<Task>, Vec<String>) {
    let (mut found, mut problems) = (BTreeMap::new(), Vec::new());
    for s in shelves {
        for (sub, kit) in [("kits", true), ("projects", false)] {
            let mut dirs: Vec<PathBuf> = fs::read_dir(s.join(sub)).into_iter().flatten().flatten().take(MAX_ENTRIES).map(|e| e.path()).collect();
            dirs.sort();
            for dir in dirs {
                let file = dir.join(FILE);
                let id = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
                if !crate::process::name_ok(&id) || !file.is_file() || found.contains_key(&id) {
                    continue;
                }
                match read_entry(&file) {
                    Ok(entry) => {
                        found.insert(id.clone(), Task { id, kit, dir, entry });
                    }
                    Err(e) => problems.push(format!("{}: {e}", file.display())),
                }
            }
        }
    }
    (found.into_values().collect(), problems)
}

/// Whether `word` is in `text` (both lowercase): a word of ASCII letters as a whole word (a
/// plural too), any other as it is written.
fn names(text: &str, word: &str) -> bool {
    if !word.is_ascii() {
        return text.contains(word);
    }
    text.match_indices(word).any(|(i, _)| {
        let edge = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric());
        let rest = &text[i + word.len()..];
        edge(text[..i].chars().next_back()) && (edge(rest.chars().next()) || rest.strip_prefix('s').is_some_and(|r| edge(r.chars().next())))
    })
}

/// The tasks `what` names: those that share the most of its words, best first alone.
pub fn matching<'a>(tasks: &'a [Task], what: &str) -> Vec<&'a Task> {
    candidates(tasks, what, false)
}

fn candidates<'a>(tasks: &'a [Task], what: &str, file: bool) -> Vec<&'a Task> {
    let what = what.to_lowercase();
    let scored: Vec<(usize, &Task)> = tasks.iter().map(|t| (score(t, &what), t)).filter(|(n, _)| *n > 0).collect();
    let best = scored.iter().map(|(n, _)| *n).max().unwrap_or(0);
    // An instruction about the output may name another workflow. A setup-only
    // winner cannot consume the supplied file. Include the best matching input
    // tasks so the person can decide, without inspecting the file or starting it.
    let input_best = if file { scored.iter().filter(|(_, t)| t.entry.input.is_some()).map(|(n, _)| *n).max() } else { None };
    scored.into_iter().filter(|(n, t)| *n == best || (Some(*n) == input_best && t.entry.input.is_some())).map(|(_, t)| t).collect()
}

fn score(t: &Task, what: &str) -> usize {
    let words: BTreeSet<String> =
        t.entry.words.iter().map(|w| w.to_lowercase()).chain([&t.id, &t.entry.title.ja, &t.entry.title.en].map(|w| w.to_lowercase())).collect();
    words.iter().filter(|w| names(what, w)).map(|w| w.chars().count()).sum()
}

/// Where `cpt do` works.
pub struct Env {
    /// The managed tree of the current folder, if it is in one.
    pub root: Option<PathBuf>,
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
    pub exe: Option<PathBuf>,
    pub shelves: Vec<PathBuf>,
    /// Say it in Japanese (else in English).
    pub ja: bool,
}

/// What was asked.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub what: String,
    /// The file the person gives (relative to the current folder).
    pub file: Option<PathBuf>,
    pub task: Option<String>,
    pub compartment: Option<String>,
    pub llm: Option<String>,
}

/// The steps a ready plan takes, with what they were worked out from.
struct Steps {
    make_root: bool,
    make_common: bool,
    make_compartment: bool,
    id: CompartmentId,
    install: Option<Install>,
    label: Option<LabelStep>,
    definitions: Vec<(PathBuf, String)>,
    item: Item,
    source: String,
}

struct Install {
    /// Whether its files are still to be placed (else only to be accepted).
    place: bool,
    dir: PathBuf,
    name: String,
    /// The sha256 of every file of the kit, as it was when the plan was made.
    content: BTreeMap<String, String>,
}

struct LabelStep {
    fragment: String,
    /// The label it was merged with; `None` for a compartment not made yet.
    was: Option<String>,
}

struct Item {
    name: String,
    text: String,
}

/// What `cpt do` found, and what it would do.
pub struct Plan {
    /// The answer (`cpt.do/1`): `stage`, and for a ready plan `will` and `plan_sha256`.
    pub answer: Value,
    root: PathBuf,
    steps: Option<Steps>,
}

impl Plan {
    pub fn stage(&self) -> &str {
        self.answer["stage"].as_str().unwrap_or_default()
    }
    pub fn sha256(&self) -> Option<&str> {
        self.answer["plan_sha256"].as_str()
    }
}

fn task_json(t: &Task, ja: bool) -> Value {
    json!({ "produces": t.entry.produces, "accepts": t.entry.accepts, "task": t.id, "kind": if t.kit { "kit" } else { "project" }, "title": t.entry.title.get(ja), "gives": t.entry.gives.get(ja),
            "needs": t.entry.input.as_ref().map(|i| i.needs.get(ja)), "words_enough": t.entry.input.as_ref().map(|i| i.words),
            "starts_here": t.entry.input.is_some() || (t.entry.program.is_some() && t.entry.setup.is_none()) })
}

/// The tree a person without one gets: `~/cpt`, when it is one already, is not there, or is
/// an empty folder.
fn home_tree(home: &Path) -> Result<(PathBuf, bool), CptError> {
    let dir = home.join(HOME_TREE);
    if crate::locate::find_root(&dir).is_some_and(|r| r == dir) {
        return Ok((dir, false));
    }
    if let Some(outer) = crate::locate::find_root(home) {
        return Ok((outer, false));
    }
    let free = match fs::read_dir(&dir) {
        Ok(mut d) => d.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !free {
        return Err(CptError::refused(format!(
            "{} is not cpt's. Leave it unchanged. In a separate empty folder run `touch {}`, then retry there, or use your managed tree",
            dir.display(),
            crate::label::ROOT_FILE
        )));
    }
    Ok((dir, true))
}

/// The item's text and name, from what was given or from the words asked. `Err(Ok(why))`:
/// the person has to give something else.
fn item_of(env: &Env, input: &Input, ask: &Ask, root: &Path, c: &CompartmentId, notes: &mut Vec<String>) -> Result<Item, Result<String, CptError>> {
    let ja = env.ja;
    let say = |j: &str, e: &str| -> Result<String, CptError> { Ok(if ja { j.to_owned() } else { e.to_owned() }) };
    let asked = ask.what.trim();
    let (stem, text) = match &ask.file {
        None if input.words && !asked.is_empty() => ("request".to_owned(), asked.to_owned()),
        None => return Err(Ok(input.needs.get(ja).to_owned())),
        Some(p) => {
            let path = crate::defs::source_path(root, c, p, &env.cwd, false, &format!("what '{c}' works on")).map_err(Err)?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let m = fs::metadata(&path).map_err(|e| Err(CptError::not_found(format!("{}: {e}", path.display()))))?;
            if !m.is_file() {
                return Err(Err(CptError::usage(format!("{}: not a file", path.display()))));
            }
            if m.len() > MAX_FILE {
                return Err(say("ファイルは32 MiB までです。分けて渡してください。", "A file is at most 32 MiB: give it in parts."));
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            let text = match ext.as_str() {
                "pdf" | "docx" | "pptx" | "xlsx" | "xlsm" | "doc" | "ppt" | "xls" | "html" | "htm" => {
                    let r = cpt_document::read_path(&path).map_err(|e| Err(CptError::usage(format!("{name}: {e}"))))?;
                    if r.document.truncated {
                        return Err(say(
                            "文書が大きく、一部しか読み取れませんでした。分けて渡してください。",
                            "The document is too large to read whole: give it in parts.",
                        ));
                    }
                    // What was not read (a page that is a picture) is said before it is used.
                    notes.extend(r.document.warnings.iter().take(5).map(|w| format!("{name}: {w}")));
                    r.markdown
                }
                "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "mp4" | "mov" | "webm" => {
                    return Err(say(
                        "音声や動画はそのままでは使えません。文字起こしのテキストを渡してください（cpt do 文字起こし で方法が分かります）。",
                        "Sound or video cannot be used as it is: give its transcript as text (cpt do transcription says how).",
                    ))
                }
                _ => {
                    let b = cpt_client::files::read_file_at_most(&path, MAX_FILE).map_err(|e| Err(format!("{name}: {e}").into()))?;
                    match String::from_utf8(b) {
                        Ok(t) => t.trim_start_matches('\u{feff}').to_owned(),
                        Err(_) => {
                            return Err(say(
                                "このファイルは文字として読めません。UTF-8 のテキスト、PDF、Word、PowerPoint、Excel を渡してください。",
                                "This file does not read as text: give UTF-8 text, PDF, Word, PowerPoint or Excel.",
                            ))
                        }
                    }
                }
            };
            // A brief is what was asked and the file together. Other work is about the file
            // alone (a transcript, a contract): what was asked only chose it, and that is said.
            let text = if input.words && !asked.is_empty() && !text.trim().is_empty() {
                format!("{asked}\n\n{text}")
            } else {
                if !input.words && !asked.is_empty() {
                    notes.push(
                        say(
                            "依頼の言葉は仕事を選ぶために使い、AI にはファイルの中身だけを渡します。細かい注文は、できた下書きを見て「直し」で伝えてください。",
                            "Your words chose the work; the AI is given the file alone. Ask for particulars when you review the draft (rework).",
                        )
                        .map_err(Err)?,
                    );
                }
                text
            };
            (Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), text)
        }
    };
    if text.trim().is_empty() {
        return Err(say(
            "文字が読み取れませんでした（画像だけの文書かもしれません）。文字の入ったファイルを渡してください。",
            "No text could be read (the document may be pictures only): give a file with text.",
        ));
    }
    if text.len() > crate::intake::PUT_BYTES {
        return Err(say("文字が 256 KiB を超えます。分けて渡してください。", "The text is over 256 KiB: give it in parts."));
    }
    // Named by its content: the same given twice is one item.
    let plain: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
    let plain = Some(plain.trim_matches('-')).filter(|p| !p.is_empty()).unwrap_or("item");
    let name = format!("{plain}-{}.md", &crate::audit::sha256_hex(text.as_bytes())[..12]);
    Ok(Item { name, text })
}

/// The AI connections of `label`, and whether the first one's program is there.
fn llms_of(env: &Env, label: &crate::label::Label, connections: &crate::connect::Connections) -> Result<Vec<(String, bool)>, CptError> {
    let resolved = connections.resolve(label)?;
    if label.llms.selection == crate::label::Selection::Auto && resolved.iter().any(|(_, k)| matches!(k, crate::connect::Kind::Llm { .. })) {
        let selected = crate::run::select(
            &resolved,
            crate::run::Criteria {
                compartment: &label.compartment,
                config_dir: &env.config,
                exe: env.exe.as_deref(),
                role_name: None,
                role: None,
                llm: None,
                model: None,
                effort: None,
                auto: true,
                ask: true,
            },
        )?;
        return Ok(vec![(selected.name, true)]);
    }
    Ok(resolved
        .into_iter()
        .filter_map(|(n, k)| match k {
            crate::connect::Kind::Llm { agent, .. } => {
                Some((n, crate::adapter::for_agent(agent).is_none_or(|a| crate::adapter::program_to_run(a, env.exe.as_deref()).is_ok())))
            }
            _ => None,
        })
        .collect())
}

/// Work out what doing `ask` takes, reading only.
pub fn plan(env: &Env, ask: &Ask) -> Result<Plan, CptError> {
    let ja = env.ja;
    let t = |j: &str, e: &str| if ja { j.to_owned() } else { e.to_owned() };
    if ask.what.len() > MAX_WHAT {
        return Err(CptError::usage(format!("what is asked is at most {} KiB: give a longer text as a file", MAX_WHAT >> 10)));
    }
    let (tasks, problems) = shelf(&env.shelves);
    let (root, make_root) = match &env.root {
        Some(r) => (r.clone(), false),
        None => home_tree(&env.home)?,
    };
    let mut answer = json!({ "asked": ask.what.trim().chars().take(200).collect::<String>(), "managed_root": root });
    if !problems.is_empty() {
        answer["shelf_problems"] = json!(problems);
    }
    let stop = |mut answer: Value, stage: &str, message: String, more: Value| -> Result<Plan, CptError> {
        answer["stage"] = json!(stage);
        answer["message"] = json!(message);
        if let Value::Object(m) = more {
            answer.as_object_mut().expect("an object").extend(m);
        }
        Ok(Plan { answer, root: root.clone(), steps: None })
    };

    // Which task.
    let found: Vec<&Task> = match &ask.task {
        Some(id) => vec![tasks.iter().find(|t| &t.id == id).ok_or_else(|| CptError::not_found(format!("no task '{id}' on the shelf: cpt do lists them")))?],
        None => candidates(&tasks, &ask.what, ask.file.is_some()),
    };
    let task = match found[..] {
        [one] => one,
        _ => {
            let none = found.is_empty();
            // What starts at once comes first.
            let choices: Vec<_> = if none { tasks.iter().collect() } else { found };
            let mut list: Vec<Value> = choices.iter().map(|t| task_json(t, ja)).collect();
            let has_file = ask.file.is_some();
            list.sort_by_key(|t| (has_file && t["words_enough"].is_null(), t["starts_here"] != true));
            let message = match (list.is_empty(), none) {
                (true, _) => t(
                    "できることの一覧が見つかりません。cpt のソースのフォルダを CPT_SHELF に指定してください。",
                    "Nothing is on the shelf: set CPT_SHELF to the folder of cpt's source.",
                ),
                (_, true) if !ask.what.trim().is_empty() => t(
                    "依頼に合う仕事を特定できませんでした。続きなら、CLI では cpt work list --compartment <区画名>、MCP では利用可能なら work_list で確認してください。新規なら、何に困っていて、どんな成果物で解決を確認できますか？",
                    "No matching task found. For ongoing work, use cpt work list --compartment <name> in the CLI or work_list if available over MCP. For new work, what problem should the result solve and how will you check it?",
                ),
                (_, true) => t("どれをしますか？", "What would you like to do?"),
                _ if has_file && choices.iter().any(|t| t.entry.input.is_some()) && choices.iter().any(|t| t.entry.input.is_none()) => t(
                    "ファイルを使う仕事と、ここではファイルを受け取らない仕事があります。どれを始めますか？",
                    "Only some tasks take your file here. Which task should start?",
                ),
                _ => t("いくつか当てはまります。どれですか？", "More than one fits. Which one?"),
            };
            return stop(answer, "choose", message, json!({ "tasks": list }));
        }
    };
    let e = &task.entry;
    answer["task"] = task_json(task, ja);
    // Keep the second intent visible even when keyword ranking selected only one.
    // No new work, file transfer or authority is implied by matching formats.
    routes::suggest(&tasks, task, &ask.what.to_lowercase(), &mut answer);
    let readme = task.dir.join("README.md");
    let Some(input) = &e.input else {
        let mut more = json!({ "readme": readme });
        if let Some(p) = &e.program {
            let beside =
                env.exe.as_deref().and_then(Path::parent).map(|d| d.join(format!("{}{}", p.name, std::env::consts::EXE_SUFFIX))).filter(|f| f.is_file());
            let at = beside.or_else(|| crate::platform::Facts::host().find(&p.name));
            more["program"] = json!({ "name": p.name, "args": p.args, "found": at, "install": p.install });
            if at.is_none() {
                let m = format!(
                    "{} {}",
                    t(
                        "このプログラムはまだ入っていません。cpt のソースのフォルダで次を実行してください：",
                        "This program is not installed yet. In the folder of cpt's source, run:"
                    ),
                    p.install
                );
                return stop(answer, "install", m, more);
            }
            if e.setup.is_none() {
                return stop(answer, "open", e.gives.get(ja).to_owned(), more);
            }
        }
        return stop(answer, "setup", e.setup.as_ref().map(|s| s.get(ja).to_owned()).unwrap_or_default(), more);
    };

    // Whose information it is: where the person is, what they named, or the only one there.
    let all = if make_root { Vec::new() } else { crate::intake::compartments(&root)? };
    let today = crate::clock::today(&root).unwrap_or_else(|_| crate::clock::date(crate::clock::now_unix()));
    let theirs: Vec<&Compartment> = all.iter().filter(|c| !c.id.is_common() && !c.label.personal && c.label.phase(&today).open()).collect();
    let here = match (&ask.compartment, make_root) {
        (None, false) => match locate(&env.cwd, &env.cwd)?.location {
            Location::Compartment { label, .. } if !label.compartment.is_common() => Some(label.compartment.to_string()),
            _ => None,
        },
        _ => None,
    };
    let id = match ask.compartment.clone().or(here) {
        Some(n) => CompartmentId::new(&n)?,
        None => match theirs[..] {
            [] => CompartmentId::new(FIRST_COMPARTMENT)?,
            [one] => one.id.clone(),
            _ => {
                let names: Vec<&str> = theirs.iter().map(|c| c.id.as_str()).collect();
                return stop(
                    answer,
                    "where",
                    t(
                        "どの区画（顧客や案件ごとの入れ物）の仕事ですか？ 渡した内容は、その区画の中だけで使います。",
                        "Whose work is it? What you give stays in the compartment you choose.",
                    ),
                    json!({ "compartments": names }),
                );
            }
        },
    };
    if id.is_common() {
        return Err(CptError::usage("common is shared by every compartment: name a work compartment"));
    }
    answer["compartment"] = json!(id);
    let there = all.iter().find(|c| c.id == id);
    if there.is_none() && !make_root && crate::run::compartments(&root)?.iter().any(|(c, _)| c == &id) {
        return Err(CptError::refused(format!("compartment '{id}' is closed: name another")));
    }
    let made;
    let (comp, label_text) = match there {
        Some(c) => (c, crate::label::read_text(&c.dir).map_err(crate::label::unread(&c.dir))?),
        None => {
            let text = format!("compartment = \"{id}\"\nallow = []\n");
            made = Compartment { id: id.clone(), dir: root.join(id.as_str()), label: crate::label::Label::parse(&text)? };
            (&made, text)
        }
    };

    // The kit: as it is installed, else as it is on the shelf.
    let have = crate::kit::installed(&env.config, &task.id);
    let mut install = None;
    let mut notes = Vec::new();
    // Changes to the operator's files that wait for the person: this kit's own may be from a
    // run of this cut short, and are finished when they are what the shelf has. No others
    // are touched, but agents wait for them, so they are said.
    let standing = crate::ext::preview(&env.config, &env.state)?;
    let waiting: Vec<&String> = match standing.at {
        Some(_) => standing.added.iter().chain(&standing.changed).chain(&standing.removed).collect(),
        // The first use takes them as they are.
        None => Vec::new(),
    };
    let own = format!("{}/{}/", crate::kit::DIR, task.id);
    let (mine, others): (Vec<&String>, Vec<&String>) = waiting.into_iter().partition(|f| f.starts_with(&own));
    if !others.is_empty() {
        let list = others.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(", ");
        notes.push(t(
            &format!("ほかに、まだ承認していない設定の変更があります（{list}）。中身を見て `cpt ext accept` するまで、AI は始まらないことがあります"),
            &format!("Other setting changes wait for you ({list}): look at them, then `cpt ext accept`; the AI may not start until then"),
        ));
    }
    let content_of = |dir: &Path| -> Result<BTreeMap<String, String>, CptError> {
        let files = crate::life::plain_files(dir, 8);
        files.into_iter().map(|f| Ok((f.clone(), crate::runtime::sha256_file(&dir.join(&f))?))).collect()
    };
    let (kit, info): (Kit, Value) = match &have {
        Some(_) => {
            if !mine.is_empty() {
                let i = Install { place: false, dir: task.dir.clone(), name: task.id.clone(), content: content_of(&task.dir)? };
                if unlike(env, &i).is_some() {
                    return stop(
                        answer,
                        "setup",
                        t(
                            "入れてあるキットに、まだ承認していない変更があります。中身を見て `cpt ext accept` してから、もう一度実行してください。",
                            "The installed kit has changes you have not accepted: look at them, `cpt ext accept`, then ask again.",
                        ),
                        json!({ "readme": readme }),
                    );
                }
                install = Some(i);
            }
            crate::kit::load_installed(&crate::kit::installed_dir(&env.config, &task.id))?
        }
        None => {
            let (k, info) = crate::kit::load(&task.dir)?;
            if k.name != task.id {
                return Err(format!("{}: the kit is named '{}': its folder must be too", task.dir.display(), k.name).into());
            }
            install = Some(Install { place: true, dir: task.dir.clone(), name: k.name.clone(), content: content_of(&task.dir)? });
            (k, info)
        }
    };
    let mut resolved = input.clone();
    if let Some(source) = input.source_by_version.get(&kit.version.to_string()) {
        resolved.source.clone_from(source);
    }
    let input = &resolved;
    answer["source"] = json!(input.source);
    if kit.request.connections.is_some() || kit.request.autonomy.is_some() {
        // Those have steps of the person's own (a sign-in, a rule to apply): give the
        // exact executable sequence so the user can run it straight away.
        let mut cmds = Vec::new();
        if there.is_none() {
            cmds.push(format!("cpt new {id}"));
        }
        if have.is_none() {
            cmds.push(format!("cpt kit install {}", task.dir.display()));
            cmds.push("cpt ext accept".to_owned());
        }
        cmds.push(format!("cpt kit adopt {} --compartment {id}", task.id));
        return stop(answer, "setup", cmds.join(" && "), json!({ "readme": readme }));
    }

    // The label: an AI to work with, and the kit's tables.
    let mut add = toml::Table::new();
    let mut lets_in = false;
    let mut planned = comp.label.clone();
    let automatic = planned.llms.adoption != crate::label::Adoption::Manual;
    let connections = crate::connect::Connections::load(&env.config)?;
    if automatic {
        let adoption = crate::detect::discover_for(&env.home, &planned, &connections, Some(&env.config));
        if !adoption.add.is_empty() {
            lets_in = true;
            planned.allow.extend(adoption.add.iter().cloned());
            add.insert("allow".into(), toml::Value::Array(adoption.add.iter().cloned().map(toml::Value::String).collect()));
            answer["adopt_llms"] = json!(adoption.add);
        }
    }
    let llms = llms_of(env, &planned, &connections)?;
    let llm = match llms.first() {
        Some((name, true)) => {
            // Work uses the configured default. Never silently substitute it for an explicit destination.
            if let Some(asked) = ask.llm.as_ref().filter(|a| *a != name) {
                return Err(CptError::refused(t(
                    &format!("「{id}」の既定の AI は {name} です。指定した {asked:?} とは異なるため、接続先を確認してください。"),
                    &format!("'{id}' uses {name} by default. Check the destination before proceeding with a different AI ({asked:?})."),
                )));
            }
            name.clone()
        }
        Some((name, false)) => {
            return stop(
                answer,
                "llm",
                t(
                    &format!("この区画が使う AI「{name}」のプログラムが見つかりません。入れてサインインしてから、もう一度実行してください。"),
                    &format!("The program of {name}, the AI this compartment uses, is not here: install it and sign in, then ask again."),
                ),
                json!({ "llms": [] }),
            )
        }
        None if automatic => {
            return stop(
                answer,
                "llm",
                t(
                    &format!("自動採用できる AI がありません。cpt llms --compartment {id} で理由を確認してください。"),
                    &format!("No eligible AI. Check cpt llms --compartment {id} for reasons."),
                ),
                json!({"llms": []}),
            )
        }
        None => {
            let inventory = crate::adapter::inventory(Some(&env.config));
            let found: Vec<String> = crate::detect::Detection::new(&inventory)
                .agents(&env.home, std::env::var_os("PATH").as_deref())
                .into_iter()
                .filter_map(|f| f.allow_name)
                .collect();
            let pick = match (&ask.llm, &found[..]) {
                (Some(l), _) if found.contains(l) => l.clone(),
                (Some(l), _) => return Err(CptError::not_found(format!("no AI '{l}' found on this machine: cpt llms lists them"))),
                (None, [one]) => one.clone(),
                (None, []) => {
                    let known: Vec<String> = crate::adapter::all().iter().map(|a| a.describe()).filter(|d| !d.probe.is_empty()).map(|d| d.display).collect();
                    let known = known.join(", ");
                    return stop(
                        answer,
                        "llm",
                        t(
                            &format!("この機械で使える AI が見つかりません。どれか1つを入れてサインインしてから、もう一度実行してください（{known}）。"),
                            &format!("No AI agent was found on this machine: install one and sign in, then ask again ({known})."),
                        ),
                        json!({ "llms": [] }),
                    );
                }
                (None, _) => {
                    return stop(
                        answer,
                        "llm",
                        t("どの AI に任せますか？ 渡した内容はその AI に送られます。", "Which AI should do it? What you give is sent to it."),
                        json!({ "llms": found }),
                    )
                }
            };
            lets_in = true;
            add.insert("allow".into(), toml::Value::Array(vec![toml::Value::String(pick.clone())]));
            pick
        }
    };
    let fragment = crate::kit::fragments(&env.config, Some(comp), &kit, &info)?.label.unwrap_or_default();
    let wants: toml::Table = toml::from_str(&fragment).map_err(|e| e.to_string())?;
    let takes = |r: &crate::intake::Recipe| r.on.iter().any(|s| s == &input.source);
    let recipes: BTreeSet<&String> = wants.get("recipe").and_then(toml::Value::as_table).into_iter().flat_map(|r| r.keys()).collect();
    // A recipe of the kit's name that takes the source is the kit's, adopted: what the
    // person changed in it since is theirs, not a conflict.
    let adopted = comp.label.recipe.iter().any(|(n, r)| recipes.contains(n) && takes(r));
    if let Some((other, _)) = comp.label.recipe.iter().find(|(n, r)| takes(r) && !recipes.contains(n)) {
        return stop(
            answer,
            "conflict",
            t(
                &format!(
                    "区画「{id}」では、同じ入れ物（inbox/{}）を別の仕事「{other}」が使っています。取り込み先を分けるか、情報を分離する必要があれば別の区画を指定してください。",
                    input.source
                ),
                &format!("In '{id}', inbox/{} already starts other work ('{other}'): use distinct intake sources, or another compartment if ownership differs.", input.source),
            ),
            json!({ "suggest": format!("{id}-{}", task.id) }),
        );
    }
    if !adopted {
        // A kit may request its own connections. Keep the planned LLMs first.
        if let (Some(toml::Value::Array(llms)), Some(kit_allow)) = (add.get_mut("allow"), wants.get("allow")) {
            let Some(extra) = kit_allow.as_array() else {
                return Err(CptError::usage("kit allow must be an array"));
            };
            llms.extend(extra.iter().cloned());
        }
        for (key, value) in wants {
            add.entry(key).or_insert(value);
        }
    }
    let mut label = None;
    let mut widens = None;
    if !add.is_empty() {
        let fragment = toml::to_string(&add).map_err(|e| e.to_string())?;
        let o = crate::merge::edit(&label_text, Some(&fragment), &[])?;
        if !o.conflicts.is_empty() {
            let at: Vec<&str> = o.conflicts.iter().map(|c| c.path.as_str()).collect();
            return stop(
                answer,
                "conflict",
                t(
                    &format!(
                        "区画「{id}」の設定（.label.toml）が、同じ名前で違うことを言っています：{}。別の区画名を付けると、新しく作って始められます。",
                        at.join(", ")
                    ),
                    &format!("The label of '{id}' already says these differently: {}. Name another compartment and it is made for this.", at.join(", ")),
                ),
                json!({ "conflicts": o.conflicts, "suggest": format!("{id}-{}", task.id) }),
            );
        }
        let new = crate::label::Label::parse(&o.text)?;
        if !new.recipe.values().any(takes) {
            return Err(format!("{}: input.source {:?} opens no work of the kit", task.dir.join(FILE).display(), input.source).into());
        }
        if o.changed {
            widens = crate::label::widens(&label_text, &o.text);
            label = Some(LabelStep { fragment, was: there.map(|_| crate::audit::sha256_hex(label_text.as_bytes())) });
        }
    }

    // The definitions it needs: the kit's own to start with, where there is none of the type.
    let mut definitions = Vec::new();
    for (kind, _) in kit.requires.iter().flatten().filter(|(_, r)| r.need == crate::kit::Need::Required) {
        let present = there.is_some() && crate::defs::list(&root, Some(std::slice::from_ref(&id)), Some(kind))?.iter().any(|d| d["error"].is_null());
        if present {
            continue;
        }
        let Some(f) = e.starter.get(kind) else {
            return stop(answer, "setup", format!("cpt def add {id} <file.toml>   # {kind}"), json!({ "readme": readme }));
        };
        let file = crate::kit::inside(&task.dir, f)?;
        let text = cpt_client::files::read_text_at_most(&file, crate::defs::MAX_BYTES as u64).map_err(|e| format!("{}: {e}", file.display()))?;
        let head = crate::defs::check(&text)?;
        if &head.kind != kind {
            return Err(format!("{}: it is {}, not {kind}", file.display(), head.kind).into());
        }
        definitions.push((file, text));
    }

    // What the person gives.
    let item = match item_of(env, input, ask, &root, &id, &mut notes) {
        Ok(i) => i,
        Err(Ok(why)) => return stop(answer, "input", why, json!({})),
        Err(Err(e)) => return Err(e),
    };
    let make_common = install.is_some() && !kit.skills.is_empty() && !all.iter().any(|c| c.id.is_common());

    // In words, and in the order they are done.
    let dir = comp.dir.display();
    let mut will = Vec::new();
    let mut step = |step: &str, text: String| will.push(json!({ "step": step, "text": text }));
    if make_root {
        step("root", t(&format!("cpt の作業フォルダ {} を作ります", root.display()), &format!("Make cpt's working folder {}", root.display())));
    }
    if make_common {
        step("common", t("AI への手順書を置く共用の場所（common）を作ります", "Make the shared place for the AI's instructions (common)"));
    }
    if there.is_none() {
        step(
            "compartment",
            t(
                &format!("この仕事の区画「{id}」を {dir} に作ります。中の情報はほかの区画から見えません"),
                &format!("Make the compartment '{id}' at {dir}: other compartments do not see what is in it"),
            ),
        );
    }
    if install.as_ref().is_some_and(|i| !i.place) {
        step(
            "kit",
            t(
                &format!("入れかけの「{}」の道具（{}）を使うことを承認します", e.title.ja, task.id),
                &format!("Accept the use of the checks for \"{}\" ({}), installed before", e.title.en, task.id),
            ),
        );
    } else if install.is_some() {
        step(
            "kit",
            t(
                &format!("「{}」の手順と確認の道具（{}）を {} から入れ、使うことを承認します", e.title.ja, task.id, task.dir.display()),
                &format!("Install the instructions and checks for \"{}\" ({}) from {}, and accept their use", e.title.en, task.id, task.dir.display()),
            ),
        );
    }
    if label.is_some() {
        let mut how = if let Some(names) = answer["adopt_llms"].as_array() {
            let names = names.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ");
            t(&format!("。次の AI を許可します：{names}"), &format!(", and allow these AIs: {names}"))
        } else if lets_in {
            t(&format!("。AI「{llm}」を使えるようにします"), &format!(", and let it use the AI {llm}"))
        } else {
            String::new()
        };
        if let Some(w) = widens.as_deref().filter(|_| there.is_some()) {
            how.push_str(&t(&format!("（今より広く許す項目：{w}）"), &format!(" (what it allows more than now: {w})")));
        }
        step(
            "label",
            t(
                &format!("区画「{id}」の設定に、この仕事の受け取り口と担当を足します{how}"),
                &format!("Add this work's intake and roles to the settings of '{id}'{how}"),
            ),
        );
    }
    for (_, text) in &definitions {
        let h = crate::defs::check(text)?;
        step(
            "define",
            t(
                &format!("標準の書き方（{}）を区画に置きます。あとから自分用に直せます", h.kind),
                &format!("Put the standard rules ({}) in the compartment; change them to your own later", h.kind),
            ),
        );
    }
    let place = comp.dir.join(crate::life::INBOX).join(&input.source).join(&item.name);
    if place.is_file() {
        step(
            "give",
            t(
                &format!("同じ内容を前に受け取っています（{}）。同じ仕事の続きとして扱います", item.name),
                &format!("The same content was given before ({}): it is taken up as the same work", item.name),
            ),
        );
    } else {
        step(
            "give",
            t(
                &format!("渡された内容を区画の inbox/{} に入れます（{}、{} バイト）", input.source, item.name, item.text.len()),
                &format!("Put what you gave in the compartment's inbox/{} ({}, {} bytes)", input.source, item.name, item.text.len()),
            ),
        );
    }
    step(
        "run",
        t(
            &format!("AI（{llm}）に下書きを作らせ、確認係の AI が見ます。渡した内容は {llm} の提供元に送られます。受け取るかどうかは、できたものを見て決めます"),
            &format!("Have the AI ({llm}) draft it and a second pass check it. What you gave is sent to {llm}'s provider. Whether to take the draft is decided once it is there"),
        ),
    );
    answer["stage"] = json!("ready");
    answer["message"] = json!(t("これから次のことをします。", "This is what will be done."));
    answer["llm"] = json!(llm);
    if automatic || planned.llms.selection == crate::label::Selection::Auto {
        answer["pin_llm"] = json!(true);
    }
    answer["widens"] = json!(widens);
    answer["will"] = json!(will);
    answer["notes"] = json!(notes);
    let bound = json!({
        "answer": answer, "item": crate::audit::sha256_hex(item.text.as_bytes()),
        "kit": install.as_ref().map(|i| &i.content), "label": label.as_ref().map(|l| (&l.fragment, &l.was)),
        "definitions": definitions.iter().map(|(_, t)| crate::audit::sha256_hex(t.as_bytes())).collect::<Vec<_>>(),
    });
    answer["plan_sha256"] = json!(crate::audit::sha256_hex(bound.to_string().as_bytes()));
    let steps = Steps { make_root, make_common, make_compartment: there.is_none(), id, install, label, definitions, item, source: input.source.clone() };
    Ok(Plan { answer, root: root.clone(), steps: Some(steps) })
}

/// Decides one step as its own command would: who acts, when the person or a live rule lets
/// them (`what`, the question, the tree).
pub type Decide<'a> = &'a dyn Fn(&str, &crate::autonomy::Ask, &Path) -> Result<String, CptError>;

/// What was given, in place: its compartment, and the works it opened before (none: poll).
#[derive(Debug)]
pub struct Placed {
    pub root: PathBuf,
    pub dir: PathBuf,
    pub compartment: CompartmentId,
    pub source: String,
    key: String,
}

impl Placed {
    /// Take it in: read its source once, so that its recipe opens the work (no agent runs).
    pub fn take_in(&self, state: &Path) -> Result<Vec<String>, String> {
        {
            let _lock = crate::intake::lock(state)?.ok_or("another cpt intake poll is running: ask again when it ends")?;
            let ctx = crate::intake::Ctx { root: &self.root, state, now: crate::clock::now_unix(), force: true };
            crate::intake::poll_drop(&ctx, &self.compartment, &self.source)?;
        }
        self.works(state)
    }

    /// The works opened for what was given.
    pub fn works(&self, state: &Path) -> Result<Vec<String>, String> {
        Ok(crate::intake::Works::load(state, &self.compartment, &self.source)?.0.into_iter().filter(|(k, _)| k.ends_with(&self.key)).map(|(_, w)| w).collect())
    }
}

/// Do what a ready plan says, up to putting what was given in its place. `person`: whether
/// the person asks (a folder for a whole tree is made for them only).
pub fn carry_out(env: &Env, plan: Plan, person: bool, by: &str, decide: Decide) -> Result<Placed, CptError> {
    let Some(s) = plan.steps else { return Err(CptError::refused(format!("nothing to do yet ({})", plan.answer["stage"].as_str().unwrap_or_default()))) };
    let root = plan.root;
    if s.make_root {
        if !person {
            return Err(CptError::people_only("a program works in a managed tree there is: the first one is made for a person, at a terminal"));
        }
        fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let marker = root.join(crate::label::ROOT_FILE);
        match cpt_client::files::create_new(&marker, b"") {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("{}: {e}", marker.display()).into()),
            _ => {}
        }
    }
    // As the tree is found from inside it: links resolved, as every record names it.
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let new = |id: &CompartmentId| -> Result<(), CptError> {
        let a = crate::autonomy::Ask { decision: "new", compartment: id.as_str(), subject: id.as_str(), what: "new", ..Default::default() };
        let by = decide("cpt do that makes a compartment", &a, &root)?;
        crate::life::new_compartment(&root, id, &by)?;
        Ok(())
    };
    if s.make_common {
        new(&CompartmentId::new("common")?)?;
    }
    if s.make_compartment {
        new(&s.id)?;
    }
    if let Some(i) = &s.install {
        // What was there before is what it was: a change the person has not looked at does
        // not become accepted by this.
        crate::ext::standing(Some(&root), &env.config, &env.state)?;
        if i.place {
            let _lock = crate::ext::config_lock(&env.state)?;
            crate::kit::install(Some(&root), &env.config, &i.dir, by)?;
        }
        accept_kit(env, &root, i, decide)?;
    }
    if let Some(l) = &s.label {
        let id = s.id.as_str();
        let (o, before) = crate::label::edit_preview(&root, id, Some(&l.fragment), &[])?;
        if l.was.as_ref().is_some_and(|w| w != &before) || !o.conflicts.is_empty() {
            return Err(CptError::refused(format!("the label of '{id}' changed since the plan was shown: ask again")));
        }
        let widens = crate::label::narrows(&root, id, &o.text)?;
        let a = crate::autonomy::Ask {
            decision: "label",
            compartment: id,
            subject: id,
            what: if widens.is_some() { "widen" } else { "narrow" },
            ..Default::default()
        };
        let by = decide(&format!("cpt do that changes the label of '{id}'"), &a, &root)?;
        let conn = crate::connect::Connections::load(&env.config)?;
        crate::label::edit(&root, id, Some(&l.fragment), &[], Some(&before), &|n| conn.kind(n).is_some(), &by, widens.is_some(), None)?;
    }
    for (file, text) in &s.definitions {
        let h = crate::defs::check(text)?;
        let subject = format!("{}/{}", h.kind, h.name);
        crate::defs::filtered(&root, &env.config, &env.state, &s.id, file, text)?;
        let a = crate::autonomy::Ask { decision: "define", compartment: s.id.as_str(), subject: &subject, what: &h.kind, ..Default::default() };
        let by = decide(&format!("cpt do that adds {subject}"), &a, &root)?;
        crate::defs::put(&root, &s.id, text, crate::defs::Put::Add, &by)?;
    }
    let dir =
        crate::intake::compartments(&root)?.into_iter().find(|c| c.id == s.id).map(|c| c.dir).ok_or_else(|| format!("no active compartment '{}'", s.id))?;
    let sha = crate::audit::sha256_hex(s.item.text.as_bytes());
    let at = dir.join(crate::life::INBOX).join(&s.source).join(&s.item.name);
    // Given before (its name says its content): it is there already, and so may be its work.
    if crate::runtime::sha256_file(&at).ok().as_deref() != Some(sha.as_str()) {
        crate::intake::put(&root, &env.state, &s.id, &s.source, &s.item.name, &s.item.text, by)?;
    }
    let key = format!(":{}:{}:{sha}", s.source, crate::intake::sid(&s.item.name));
    Ok(Placed { root, dir, compartment: s.id, source: s.source, key })
}

/// The kit's files under cpt's config that the person has not accepted: `(file, sha256)`,
/// and whether each is what the plan has.
fn unaccepted(env: &Env, i: &Install) -> Vec<(String, String, bool)> {
    let home = format!("{}/{}/", crate::kit::DIR, i.name);
    let upstream = format!("{}/", crate::kit::UPSTREAM);
    let mut out = Vec::new();
    for f in crate::ext::files(&env.config, &env.state) {
        let Some(file) = f["file"].as_str().filter(|_| f["state"] != "accepted") else { continue };
        let Some(rel) = file.strip_prefix(&home) else { continue };
        // A file that is gone has no sha256, and is nothing the plan has.
        let sha = f["sha256"].as_str().unwrap_or_default();
        let same = i.content.get(rel.strip_prefix(&upstream).unwrap_or(rel)).is_some_and(|h| h == sha);
        out.push((file.to_owned(), sha.to_owned(), same));
    }
    out
}

/// The first of them that is not what the plan has.
fn unlike(env: &Env, i: &Install) -> Option<String> {
    unaccepted(env, i).into_iter().find(|(_, _, same)| !same).map(|(f, _, _)| f)
}

/// Accept the files the install placed, each only as it was in the plan the person saw.
fn accept_kit(env: &Env, root: &Path, i: &Install, decide: Decide) -> Result<(), CptError> {
    let pending = unaccepted(env, i);
    if let Some((file, _, _)) = pending.iter().find(|(_, _, same)| !same) {
        return Err(CptError::refused(format!("{file} is not what the plan showed: nothing of the kit is accepted; look at it, then cpt ext accept")));
    }
    for (file, sha, _) in pending {
        crate::ext::rule_may_accept(&file).map_err(CptError::people_only)?;
        let a = crate::autonomy::Ask { decision: "config", compartment: "*", subject: &file, what: "accept", ..Default::default() };
        let by = decide("cpt do that accepts what a kit installed", &a, root)?;
        crate::ext::accept_file(Some(root), &env.config, &env.state, &file, &sha, &by, "")?;
    }
    Ok(())
}
