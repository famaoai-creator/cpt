//! What the hook and cpt's commands need from the audit log, kept up to date as the log
//! grows, so that nothing on a session's path reads the whole log, nor the whole index.
//!
//! The index is a SQLite database, `<root>/.cpt/index.db`, beside the log and out of the
//! sessions' reach like it. It names how far into the log it has read (the segment, bytes
//! into it, lines, the hash of the last line). Each use reads only the lines appended since
//! and checks each against the chain (its `prev`, `seq` and hash); a log whose next line
//! does not follow the indexed head is read again from a copy that fits, or from the start.
//! A hook looks up the few rows it needs (a file's tags, a session's, a launch), so its
//! cost does not grow with the history.
//!
//! One process at a time takes lines in (under `.cpt/index.lock`), in one transaction with
//! the position it reached: the index never holds lines it does not say it has read.
//!
//! When a segment is sealed, a copy of the index as of the sealed head is kept beside it
//! (`seg-<first>-<last>.index.db`): a lost or damaged index is rebuilt from a copy and the
//! segments after it, and once old segments are removed, from the copy at the last
//! removed one. (Copies of the JSON index of earlier versions, `.index.json`, are read too.)
//!
//! What it holds is derived from the log only: the log stays the record. It keeps the
//! tags of every file and session that has any, the launches (in full while they run,
//! in short once ended), their conversations and usage, and the works.

use crate::audit::{self, Seal};
use crate::label::CompartmentId;
use crate::origin::{Origin, Source};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const DB: &str = "index.db";
const LOCK: &str = "index.lock";
/// The JSON index of earlier versions: taken in once, then removed.
const LEGACY: &str = "index.json";
/// Bumped when what the index holds changes: an index of another version is rebuilt.
const VERSION: u32 = 8;
/// The version of the JSON index a legacy file or copy may have.
const LEGACY_VERSION: u32 = 2;

/// One launch: its start event and what became of it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LaunchEntry {
    /// The start event; once the launch has ended, only what is still asked of it.
    pub start: Value,
    /// A `cpt stop` reason.
    pub stopped: Option<String>,
    /// SessionEnd arrived before the last writer exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_end: Option<String>,
    /// `end` or `aborted`, with its reason.
    pub finished: Option<(String, Option<String>)>,
    /// When it ended or was found aborted.
    #[serde(default)]
    pub ended_at: Option<String>,
    /// The agent's conversations seen in it.
    #[serde(default)]
    pub conversations: BTreeSet<String>,
    /// Its `usage` event, once settled.
    #[serde(default)]
    pub usage: Option<Value>,
    /// Messages it sent to other sessions.
    #[serde(default)]
    pub talk_sent: u32,
}

/// What of a start event an ended launch keeps.
const KEPT_OF_START: &[&str] = &[
    "run",
    "compartment",
    "llm",
    "agent",
    "agent_home",
    "model",
    "effort",
    "pid",
    "pid_started",
    "time",
    "seq",
    "role",
    "ref",
    "peer_of",
    "protected_sha256",
    "connection_profile_sha256",
    "key_sha256",
];
/// What of a usage event the index keeps.
const KEPT_OF_USAGE: &[&str] = &["models", "currency", "time", "unpriced", "complete"];

/// How far into the log the index has read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pos {
    /// The segment being read (the `seq` of its first line) and bytes into it.
    segment: u64,
    offset: u64,
    /// Lines of the whole log read, the hash of the last and its time.
    lines: u64,
    head: String,
    last_time: String,
}

impl Pos {
    fn start() -> Self {
        Pos { segment: 0, offset: 0, lines: 0, head: audit::genesis().to_owned(), last_time: String::new() }
    }
}

/// The index of one managed tree, as of when it was loaded (lookups may see later lines
/// another process has taken in since: never fewer).
pub struct Index {
    conn: Mutex<Connection>,
    pos: Pos,
    /// What made the database's file itself when it was opened ([`file_of`]); `None`: not
    /// known, and the index is not kept for a later load.
    file: Option<(u64, u64)>,
}

/// What makes the file at `p` itself, where the platform can say.
fn file_of(p: &Path) -> Option<(u64, u64)> {
    crate::platform::file_id(&fs::metadata(p).ok()?)
}

fn path(root: &Path) -> PathBuf {
    root.join(audit::AUDIT_DIR).join(DB)
}

/// The copy of the index kept with a sealed segment.
fn checkpoint_path(root: &Path, s: &Seal) -> PathBuf {
    audit::segment_path(root, s).with_extension("index.db")
}

fn legacy_checkpoint_path(root: &Path, s: &Seal) -> PathBuf {
    audit::segment_path(root, s).with_extension("index.json")
}

/// An error of the index's database, in words. A database that no longer reads as one says
/// so apart from the log: the index is only a copy of what the log holds, and
/// `cpt audit verify` writes it again from the log.
fn sql(e: rusqlite::Error) -> String {
    if is_damage(&e) {
        format!("the audit log's index is damaged ({e}); the log itself is not judged by this: run cpt audit verify, which checks the log and writes the index again from it")
    } else {
        format!("the audit log's index: {e}")
    }
}

/// Whether SQLite says the file itself is broken (not a lock, a full disk or a bad query).
fn is_damage(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase))
}

/// Whether the index's database is there and broken as a database: SQLite cannot read it,
/// or its own check of the pages finds something. Asked only after the index failed to
/// load, to tell a broken copy (mended from the log) from a log that does not verify.
fn damaged(root: &Path) -> bool {
    let p = path(root);
    if !p.is_file() {
        return false;
    }
    let check = || -> rusqlite::Result<bool> {
        let c = Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(std::time::Duration::from_secs(20))?;
        let found: String = c.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        Ok(found != "ok")
    };
    check().unwrap_or_else(|e| is_damage(&e))
}

/// How the index is found, without changing it (`cpt status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// No index yet: the next command that needs it builds it from the log.
    Absent,
    /// It holds every line of the log (this many).
    Current(u64),
    /// The log has lines past it (it holds this many), or it is of another version: the
    /// next command that needs it brings it up.
    Behind(u64),
    /// It does not read as the index: why.
    Damaged(String),
}

/// Look at the index as it is on disk: nothing is taken in, built or mended.
pub fn standing(root: &Path) -> Standing {
    let p = path(root);
    if !p.is_file() {
        return Standing::Absent;
    }
    if damaged(root) {
        return Standing::Damaged("its database is damaged".into());
    }
    let read = || -> Result<Standing, String> {
        let c = Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql)?;
        Ok(match read_pos(&c)? {
            Some(pos) if current(root, &pos)? => Standing::Current(pos.lines),
            Some(pos) => Standing::Behind(pos.lines),
            None => Standing::Behind(0),
        })
    };
    read().unwrap_or_else(Standing::Damaged)
}

/// Where a damaged index is kept aside when it is replaced: one file, the last one.
const DAMAGED: &str = "index.damaged.db";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS files (path TEXT PRIMARY KEY, origin TEXT NOT NULL, released TEXT);
CREATE TABLE IF NOT EXISTS sessions (key TEXT PRIMARY KEY, origin TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS launches (run TEXT PRIMARY KEY, ord INTEGER NOT NULL, compartment TEXT, finished INTEGER NOT NULL, entry TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS launches_ord ON launches (ord);
CREATE INDEX IF NOT EXISTS launches_unfinished ON launches (ord) WHERE finished = 0;
CREATE INDEX IF NOT EXISTS launches_ref ON launches (compartment, json_extract(entry, '$.start.ref'), ord)
WHERE json_extract(entry, '$.start.ref') IS NOT NULL;
CREATE TABLE IF NOT EXISTS links (conv TEXT NOT NULL, run TEXT NOT NULL, PRIMARY KEY (conv, run));
CREATE INDEX IF NOT EXISTS links_run ON links (run);
CREATE TABLE IF NOT EXISTS works (seq INTEGER PRIMARY KEY, compartment TEXT, line TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS works_by_scope ON works(compartment, seq);
CREATE TABLE IF NOT EXISTS ledger (seq INTEGER PRIMARY KEY, compartment TEXT NOT NULL, kase TEXT NOT NULL, line TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS ledger_by_scope ON ledger(compartment, kase, seq);
CREATE TABLE IF NOT EXISTS agenda (seq INTEGER PRIMARY KEY, compartment TEXT NOT NULL, line TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS matter (seq INTEGER PRIMARY KEY, compartment TEXT NOT NULL, line TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS matter_by_scope ON matter(compartment, seq);
CREATE INDEX IF NOT EXISTS agenda_by_scope ON agenda(compartment, seq);
CREATE TABLE IF NOT EXISTS capture (seq INTEGER PRIMARY KEY, compartment TEXT NOT NULL, event_id TEXT NOT NULL, line TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS capture_by_scope ON capture(compartment, event_id, seq);
CREATE TABLE IF NOT EXISTS recipe_adoptions (seq INTEGER PRIMARY KEY, compartment TEXT NOT NULL, recipe TEXT NOT NULL, line TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS recipe_adoptions_by_scope ON recipe_adoptions(compartment, recipe, seq);
CREATE INDEX IF NOT EXISTS works_source_reference ON works(json_extract(line, '$.source.reference'))
WHERE json_extract(line, '$.event') = 'open' AND json_extract(line, '$.source.reference') IS NOT NULL;
CREATE INDEX IF NOT EXISTS works_by_id ON works(compartment, json_extract(line, '$.work'), seq,
    json_extract(line, '$.event'), json_extract(line, '$.by'), json_extract(line, '$.goal'));
CREATE INDEX IF NOT EXISTS works_acceptance ON works(compartment, json_extract(line, '$.work'), seq)
WHERE json_extract(line, '$.event') IN ('verdict', 'retract');
";
const TABLES: &[&str] = &["meta", "files", "sessions", "launches", "links", "works", "recipe_adoptions", "ledger", "agenda", "matter", "capture"];

fn open(p: &Path) -> Result<Connection, String> {
    let c = Connection::open(p).map_err(sql)?;
    c.busy_timeout(std::time::Duration::from_secs(20)).map_err(sql)?;
    let uv: u32 = c.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(sql)?;
    c.pragma_update(None, "synchronous", "NORMAL").map_err(sql)?;
    if uv != VERSION {
        wal(&c)?;
        c.execute_batch(SCHEMA).map_err(sql)?;
        c.pragma_update(None, "user_version", VERSION).map_err(sql)?;
    }
    Ok(c)
}

/// Put the database in WAL mode, which it keeps: once, when it is new. Changing the mode
/// is refused at once (SQLITE_BUSY, without the busy timeout) while another process has
/// the file open, as when two launches start together on a new tree: so it is asked only
/// when the mode is not WAL yet, and asked again for a while.
fn wal(c: &Connection) -> Result<(), String> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let mode: String = c.pragma_query_value(None, "journal_mode", |r| r.get(0)).map_err(sql)?;
        if mode.eq_ignore_ascii_case("wal") {
            return Ok(());
        }
        match c.pragma_update(None, "journal_mode", "WAL") {
            Ok(()) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::DatabaseBusy && std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => return Err(sql(e)),
        }
    }
}

fn get_meta(c: &Connection, k: &str) -> Result<Option<String>, String> {
    c.prepare_cached("SELECT v FROM meta WHERE k = ?1").and_then(|mut s| s.query_row([k], |r| r.get(0)).optional()).map_err(sql)
}

fn set_meta(c: &Connection, k: &str, v: &str) -> Result<(), String> {
    c.prepare_cached("INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v")
        .and_then(|mut s| s.execute([k, v]))
        .map(|_| ())
        .map_err(sql)
}

/// The position a database says it has read to; `None`: empty, or of another version.
fn read_pos(c: &Connection) -> Result<Option<Pos>, String> {
    if get_meta(c, "version")?.and_then(|v| v.parse::<u32>().ok()) != Some(VERSION) {
        return Ok(None);
    }
    let n = |k: &str| -> Result<u64, String> { Ok(get_meta(c, k)?.and_then(|v| v.parse().ok()).unwrap_or(0)) };
    Ok(Some(Pos {
        segment: n("segment")?,
        offset: n("offset")?,
        lines: n("lines")?,
        head: get_meta(c, "head")?.unwrap_or_else(|| audit::genesis().to_owned()),
        last_time: get_meta(c, "last_time")?.unwrap_or_default(),
    }))
}

fn write_pos(c: &Connection, p: &Pos) -> Result<(), String> {
    set_meta(c, "version", &VERSION.to_string())?;
    set_meta(c, "segment", &p.segment.to_string())?;
    set_meta(c, "offset", &p.offset.to_string())?;
    set_meta(c, "lines", &p.lines.to_string())?;
    set_meta(c, "head", &p.head)?;
    set_meta(c, "last_time", &p.last_time)
}

/// The origin the index kept for a file or a session. One that does not read is refused,
/// never read as none: that would drop another compartment's mark (as the decisions
/// ledger's fold refuses a malformed `carries`).
fn origin_of(text: &str) -> Result<Origin, String> {
    serde_json::from_str(text).map_err(|e| {
        format!("the audit log's index: a kept origin does not read ({e}); run `cpt audit verify`, which reads the log again and replaces the index")
    })
}

fn to_text<T: Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}

fn sources_of(line: &Value) -> Result<Origin, String> {
    match line.get("derived_from") {
        None | Some(Value::Null) => Ok(Origin::new()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("bad derived_from in audit line: {e}")),
    }
}

fn file_tags(c: &Connection, p: &str) -> Result<Option<Origin>, String> {
    c.prepare_cached("SELECT origin FROM files WHERE path = ?1")
        .and_then(|mut s| s.query_row([p], |r| r.get::<_, String>(0)).optional())
        .map_err(sql)?
        .map(|t| origin_of(&t))
        .transpose()
}

fn written(c: &Connection, p: &str, tags: &Origin) -> Result<(), String> {
    // A file that never carried a tag needs no entry; one that did keeps its tags, and a
    // release of it ends with this write.
    let had = file_tags(c, p)?;
    if tags.is_empty() && had.is_none() {
        return Ok(());
    }
    let mut all = had.unwrap_or_default();
    all.extend(tags.iter().cloned());
    let text = to_text(&all)?;
    c.prepare_cached(
        "INSERT INTO files (path, origin, released) VALUES (?1, ?2, NULL) \
         ON CONFLICT(path) DO UPDATE SET origin = excluded.origin, released = NULL",
    )
    .and_then(|mut s| s.execute(params![p, text]))
    .map(|_| ())
    .map_err(sql)
}

fn get_launch(c: &Connection, run: &str) -> Result<Option<LaunchEntry>, String> {
    let text: Option<String> =
        c.prepare_cached("SELECT entry FROM launches WHERE run = ?1").and_then(|mut s| s.query_row([run], |r| r.get(0)).optional()).map_err(sql)?;
    text.map(|t| serde_json::from_str(&t).map_err(|e| format!("the audit log's index: launch {run}: {e}"))).transpose()
}

fn put_launch(c: &Connection, run: &str, e: &LaunchEntry) -> Result<(), String> {
    let text = to_text(e)?;
    c.prepare_cached("UPDATE launches SET finished = ?2, entry = ?3 WHERE run = ?1")
        .and_then(|mut s| s.execute(params![run, e.finished.is_some(), text]))
        .map(|_| ())
        .map_err(sql)
}

fn session_in(c: &Connection, key: &str) -> Result<Origin, String> {
    Ok(c.prepare_cached("SELECT origin FROM sessions WHERE key = ?1")
        .and_then(|mut s| s.query_row([key], |r| r.get::<_, String>(0)).optional())
        .map_err(sql)?
        .map(|t| origin_of(&t))
        .transpose()?
        .unwrap_or_default())
}

mod fold;
use fold::fold;

/// Read the log from `pos` on, checking each line, across sealed segments into the open
/// one (or, with `stop_at`, up to that line), taking each line into `c`. `false`: the log
/// does not continue the indexed part.
fn catch_up(c: &Connection, root: &Path, pos: &mut Pos, stop_at: Option<u64>) -> Result<bool, String> {
    let seals = audit::seals(root)?;
    loop {
        if stop_at == Some(pos.lines) {
            return Ok(true);
        }
        let sealed = seals.iter().find(|s| s.first == pos.segment);
        let Some(file) = audit::segment_file(root, &seals, pos.segment) else {
            // A segment that is gone (removed, or the log replaced).
            return Ok(sealed.is_none() && pos.offset == 0 && audit::open_start(&seals).0 == pos.segment);
        };
        let mut f = match fs::File::open(&file) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(pos.offset == 0),
            Err(e) => return Err(format!("cannot open the audit log {}: {e}", file.display())),
        };
        let len = f.metadata().map_err(cpt_client::files::failed("read", &file))?.len();
        if len < pos.offset {
            return Ok(false);
        }
        f.seek(SeekFrom::Start(pos.offset)).map_err(cpt_client::files::failed("read", &file))?;
        let mut reader = BufReader::new(f);
        let mut buf = Vec::new();
        let mut first = true;
        loop {
            if stop_at == Some(pos.lines) {
                break;
            }
            let audit::Record::Whole(line, n) = audit::record(&mut reader, &mut buf, &file)? else {
                break;
            };
            let at = pos.lines;
            let (v, hash) = match audit::check_line(&pos.head, pos.lines, line) {
                Ok(x) => x,
                // The log does not continue the indexed part: read it again. From the
                // start too, when the file opened is another segment than the one asked
                // for: sealed and begun anew after the seals were read.
                Err(_) if first && (pos.lines > 0 || seq_of(line) != Some(pos.lines)) => return Ok(false),
                Err(e) => return Err(format!("audit log fails verification (seq {at}: {e}); fix it before going on")),
            };
            first = false;
            fold(c, &v)?;
            if let Some(t) = v["time"].as_str() {
                pos.last_time = t.to_owned();
            }
            pos.head = hash;
            pos.lines += 1;
            pos.offset += n as u64;
        }
        match sealed {
            Some(s) if pos.lines == s.last + 1 => {
                if pos.head != s.head {
                    return Ok(false);
                }
                pos.segment = s.last + 1;
                pos.offset = 0;
            }
            _ if stop_at == Some(pos.lines) => return Ok(true),
            // A sealed segment read to its end that does not reach its seal.
            Some(s) if audit::segment_path(root, s).exists() => return Ok(false),
            _ => return Ok(true),
        }
    }
}

/// The `seq` a line of the log says it has.
fn seq_of(line: &str) -> Option<u64> {
    serde_json::from_str::<Value>(line.trim_end()).ok()?["seq"].as_u64()
}

/// Whether the log has nothing past `pos` (checked without reading a line).
fn current(root: &Path, pos: &Pos) -> Result<bool, String> {
    let seals = audit::seals(root)?;
    if audit::open_start(&seals).0 != pos.segment {
        return Ok(false);
    }
    let len = fs::metadata(audit::log_path(root)).map(|m| m.len()).unwrap_or(0);
    Ok(len == pos.offset)
}

/// Hold the index for taking lines in or replacing it: one process at a time.
fn hold(root: &Path) -> Result<crate::platform::Locked, String> {
    let dir = root.join(audit::AUDIT_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let f = crate::platform::lock_file(&dir.join(LOCK))?;
    Ok(f)
}

/// Take the lines past what `c` holds, in one transaction with the position reached.
/// `false`: the log does not continue what `c` holds (nothing was taken).
fn advance(c: &mut Connection, root: &Path, stop_at: Option<u64>) -> Result<bool, String> {
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql)?;
    let mut pos = read_pos(&tx)?.unwrap_or_else(Pos::start);
    let before = pos.clone();
    if !catch_up(&tx, root, &mut pos, stop_at)? {
        return Ok(false);
    }
    if pos != before || get_meta(&tx, "version")?.is_none() {
        write_pos(&tx, &pos)?;
        tx.commit().map_err(sql)?;
    }
    Ok(true)
}

fn clear(c: &Connection, schema: &str) -> Result<(), String> {
    for t in TABLES {
        c.execute(&format!("DELETE FROM {schema}.{t}"), []).map_err(sql)?;
    }
    Ok(())
}

/// Make `c` hold exactly what the copy at `from` holds (`None`: nothing, from the start).
fn replace_with(c: &mut Connection, from: Option<&Path>) -> Result<(), String> {
    match from {
        Some(p) if p.extension().is_some_and(|x| x == "json") => {
            let legacy = read_legacy(p).ok_or_else(|| format!("{} cannot be read", p.display()))?;
            let tx = c.transaction().map_err(sql)?;
            clear(&tx, "main")?;
            legacy.into_db(&tx)?;
            tx.commit().map_err(sql)
        }
        Some(p) => {
            c.execute("ATTACH DATABASE ?1 AS copy", [p.to_string_lossy()]).map_err(sql)?;
            let done = (|| {
                let tx = c.transaction().map_err(sql)?;
                clear(&tx, "main")?;
                for t in TABLES {
                    if *t == "recipe_adoptions"
                        && !tx
                            .query_row("SELECT EXISTS(SELECT 1 FROM copy.sqlite_schema WHERE type='table' AND name=?1)", [t], |row| row.get::<_, bool>(0))
                            .map_err(sql)?
                    {
                        continue;
                    }
                    tx.execute(&format!("INSERT INTO main.{t} SELECT * FROM copy.{t}"), []).map_err(sql)?;
                }
                tx.commit().map_err(sql)
            })();
            c.execute("DETACH DATABASE copy", []).map_err(sql)?;
            done
        }
        None => {
            let tx = c.transaction().map_err(sql)?;
            clear(&tx, "main")?;
            write_pos(&tx, &Pos::start())?;
            tx.commit().map_err(sql)
        }
    }
}

/// A copy of the index at seal `s` that reads and fits it, of this version or a legacy
/// JSON one.
fn usable_copy(root: &Path, s: &Seal) -> Option<PathBuf> {
    let db = checkpoint_path(root, s);
    if db.is_file() {
        if let Ok(c) = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
            if matches!(read_pos(&c), Ok(Some(p)) if p.lines == s.last + 1 && p.head == s.head) {
                return Some(db);
            }
        }
    }
    let json = legacy_checkpoint_path(root, s);
    read_legacy(&json).filter(|l| l.lines == s.last + 1 && l.head == s.head).map(|_| json)
}

/// The seal whose copy a rebuild may start from at the earliest: the last removed segment
/// (`None`: none removed, the rebuild starts at the beginning).
fn first_usable(root: &Path, seals: &[Seal]) -> Option<usize> {
    seals.iter().rposition(|s| !audit::segment_path(root, s).exists())
}

/// Where a rebuild starts: from the beginning, or (once old segments are removed) from a
/// copy kept at a seal no earlier than the last removed segment: the oldest such copy that
/// reads (a prune cut short may have removed only some of its segments).
fn base(root: &Path) -> Result<Option<PathBuf>, String> {
    let seals = audit::seals(root)?;
    let Some(from) = first_usable(root, &seals) else { return Ok(None) };
    seals[from..]
        .iter()
        .find_map(|s| usable_copy(root, s))
        .map(Some)
        .ok_or_else(|| format!("no index copy at {} or later, and the segments before are removed", seals[from].file_name()))
}

/// The newest copy that reads, for an index that is lost or does not fit the log.
fn newest(root: &Path) -> Result<Option<PathBuf>, String> {
    let seals = audit::seals(root)?;
    let from = first_usable(root, &seals).unwrap_or(0);
    Ok(seals.get(from..).unwrap_or_default().iter().rev().find_map(|s| usable_copy(root, s)))
}

/// Bring `c` to the end of the log: on from where it is, else from the newest copy, else
/// from where a rebuild starts (the lock is held).
fn bring_up(c: &mut Connection, root: &Path) -> Result<(), String> {
    if read_pos(c)?.is_some() && advance(c, root, None)? {
        return Ok(());
    }
    if read_pos(c)?.is_none() {
        // An index of an earlier version: the JSON one, if it fits, saves reading the log.
        let legacy = root.join(audit::AUDIT_DIR).join(LEGACY);
        if legacy.is_file() {
            let fits = replace_with(c, Some(&legacy)).is_ok() && advance(c, root, None)?;
            let _ = fs::remove_file(&legacy);
            if fits {
                return Ok(());
            }
        }
    }
    if let Some(copy) = newest(root)? {
        replace_with(c, Some(&copy))?;
        if advance(c, root, None)? {
            return Ok(());
        }
    }
    replace_with(c, base(root)?.as_deref())?;
    if !advance(c, root, None)? {
        return Err("the audit log changed while it was read, or does not continue from its start: run cpt audit verify".into());
    }
    Ok(())
}

/// The index, brought up to date with the log.
///
/// An index whose database is damaged is only a broken copy of what the log holds: it is
/// written again from the log, once, and loaded. The log itself must verify first (every
/// kept segment against its seal); if it does not, or the rebuild fails, the first error
/// stays and nothing is replaced.
pub fn load(root: &Path) -> Result<Arc<Index>, String> {
    let first = match load_now(root) {
        Ok(idx) => return Ok(idx),
        Err(e) => e,
    };
    if !damaged(root) {
        return Err(first);
    }
    match repair(root) {
        Ok(mended) => {
            if mended {
                crate::diag::warn(
                    "index.rebuilt",
                    format!(
                        "the audit log's index was damaged and is written again from the log, which verifies; the damaged file is kept as {}",
                        root.join(audit::AUDIT_DIR).join(DAMAGED).display()
                    ),
                );
            }
            load_now(root)
        }
        Err(why) => Err(format!("{first}; writing it again from the log did not work: {why}")),
    }
}

/// Replace a damaged index by one built from the log. `false`: another process had mended
/// it by the time this one held the index.
///
/// The log is verified without its lock and before the index is held: a seal holds the
/// log's lock while it waits for the index (`checkpoint`), so taking them the other way
/// round here would leave the two waiting for each other. For the same reason no line is
/// added to the log here (a load can run inside a seal); the damaged file kept aside and
/// the line on standard error are the trace.
fn repair(root: &Path) -> Result<bool, String> {
    audit::verify_snapshot(root).map_err(|e| format!("the log itself does not verify ({e}): run cpt audit verify"))?;
    let _held = hold(root)?;
    if !damaged(root) {
        return Ok(false);
    }
    let (built, fresh) = build(root, None)?;
    drop(fresh);
    let db = path(root);
    let aside = root.join(audit::AUDIT_DIR).join(DAMAGED);
    let moved = fs::rename(&db, &aside).map_err(|e| format!("cannot move {} aside: {e}", db.display()));
    // What SQLite kept beside the damaged file belongs to it, not to the new one.
    remove_db(&db);
    let done = moved.and_then(|()| put_in_place(root, &built));
    remove_db(&built);
    done.map(|()| true)
}

/// Make the index hold what the database built at `built` holds (the index is held).
fn put_in_place(root: &Path, built: &Path) -> Result<(), String> {
    let db = path(root);
    let mut c = match open(&db) {
        Ok(c) => c,
        Err(_) => {
            remove_db(&db);
            open(&db)?
        }
    };
    replace_with(&mut c, Some(built))
}

fn load_now(root: &Path) -> Result<Arc<Index>, String> {
    let dir = root.join(audit::AUDIT_DIR);
    // Only a missing directory means a new tree. A broken link, a file or
    // a failed lookup must not erase evidence of unfinished launches.
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() || (meta.is_symlink() && dir.is_dir()) => {}
        Ok(_) => return Err(format!("{}: expected the audit log directory. Restore the original directory", dir.display())),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", dir.display())),
        Err(_) => {
            // No log yet: an index of nothing, kept in memory.
            let c = Connection::open_in_memory().map_err(sql)?;
            c.execute_batch(SCHEMA).map_err(sql)?;
            write_pos(&c, &Pos::start())?;
            return Ok(Arc::new(Index { conn: Mutex::new(c), pos: Pos::start(), file: None }));
        }
    }
    if let Some(kept) = kept(root)? {
        return Ok(kept);
    }
    // Known only when the same file is there before and after it is opened.
    let file = file_of(&path(root));
    let mut c = open(&path(root))?;
    let file = file.filter(|f| file_of(&path(root)) == Some(*f));
    let pos = match read_pos(&c)? {
        Some(pos) if current(root, &pos)? => pos,
        _ => {
            let _held = hold(root)?;
            bring_up(&mut c, root)?;
            read_pos(&c)?.ok_or("the audit log's index has no position")?
        }
    };
    let index = Arc::new(Index { conn: Mutex::new(c), pos, file });
    KEPT.with(|k| {
        let mut slot = k.borrow_mut();
        if slot.keeping {
            slot.last = Some((root.to_path_buf(), index.clone()));
        }
    });
    Ok(index)
}

/// Whether a [`Kept`] is alive on a thread, and the index it loaded last with its tree.
#[derive(Default)]
struct Slot {
    keeping: bool,
    last: Option<(PathBuf, Arc<Index>)>,
}

thread_local! {
    static KEPT: std::cell::RefCell<Slot> = const { std::cell::RefCell::new(Slot { keeping: false, last: None }) };
}

/// While this lives, [`load`] on this thread hands out the index it opened last for as long
/// as the log has nothing past it, in place of opening the database again. `cpt hook` holds
/// one for its one call, which asks for the index several times before it appends a line.
#[must_use]
pub struct Kept(());

/// Start keeping the loaded index on this thread (see [`Kept`]).
pub fn keep() -> Kept {
    KEPT.with(|k| *k.borrow_mut() = Slot { keeping: true, last: None });
    Kept(())
}

impl Drop for Kept {
    fn drop(&mut self) {
        KEPT.with(|k| *k.borrow_mut() = Slot::default());
    }
}

/// The kept index of `root`, when a load now would read no line either: the database is
/// still the file it was opened from, it still says the position this index has, and the
/// log has nothing past that. These are the tests a new load passes before it takes the
/// database as it is, so a kept index is never behind one opened now: after a line is
/// appended (by this process or another), or the index is written again, the next load
/// opens and catches up as always.
fn kept(root: &Path) -> Result<Option<Arc<Index>>, String> {
    let Some(index) = KEPT.with(|k| k.borrow().last.as_ref().filter(|(of, _)| of == root).map(|(_, i)| i.clone())) else {
        return Ok(None);
    };
    let same = index.file.is_some() && index.file == file_of(&path(root)) && index.with(read_pos)?.as_ref() == Some(&index.pos);
    Ok((same && current(root, &index.pos)?).then_some(index))
}

impl Index {
    fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
        let c = self.conn.lock().map_err(|_| "the audit log's index is held by a failed thread".to_owned())?;
        f(&c)
    }

    /// Lines of the log read: the `seq` of the next line.
    pub fn lines(&self) -> u64 {
        self.pos.lines
    }

    /// The hash of the last line read.
    pub fn head(&self) -> &str {
        &self.pos.head
    }

    /// The time of the last line read (RFC 3339), if any.
    pub fn last_time(&self) -> Option<&str> {
        (!self.pos.last_time.is_empty()).then_some(self.pos.last_time.as_str())
    }

    /// What session `key` (a launch, or an agent's conversation id) took in.
    pub fn session(&self, key: &str) -> Result<Origin, String> {
        self.with(|c| session_in(c, key))
    }

    /// Read launch status and intake together. Only unfinished launches in
    /// this compartment can delay disclosure.
    pub(crate) fn unsettled_reader(&self, owner: &CompartmentId) -> Result<Option<String>, String> {
        self.with(|c| {
            let mut stmt = c
                .prepare_cached(
                    "SELECT l.run, s.origin FROM launches l JOIN sessions s ON s.key = l.run
                 WHERE l.finished = 0 AND l.compartment = ?1 ORDER BY l.ord",
                )
                .map_err(sql)?;
            let mut rows = stmt.query([owner.as_str()]).map_err(sql)?;
            while let Some(row) = rows.next().map_err(sql)? {
                let tags = origin_of(&row.get::<_, String>(1).map_err(sql)?)?;
                if tags.iter().any(|s| &s.owner != owner) {
                    return Ok(Some(row.get(0).map_err(sql)?));
                }
            }
            Ok(None)
        })
    }

    /// Every file at or below `path` (as text: a prefix) that has an entry: its tags, and
    /// the content hash of a release in effect.
    pub fn files_under(&self, path: &str) -> Result<Vec<(String, Origin, Option<String>)>, String> {
        let upper = format!("{path}\u{10FFFF}");
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT path, origin, released FROM files WHERE path >= ?1 AND path < ?2").map_err(sql)?;
            let rows =
                s.query_map([path, upper.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?))).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|(p, o, rel)| Ok((p, origin_of(&o)?, rel)))).collect()
        })
    }

    /// Every file with an entry (for commands that look at all of them, not for hooks).
    pub fn files(&self) -> Result<Vec<(String, Origin, Option<String>)>, String> {
        self.files_under("")
    }

    /// The launch `run`.
    pub fn launch(&self, run: &str) -> Result<Option<LaunchEntry>, String> {
        self.with(|c| get_launch(c, run))
    }

    /// A scoped projection for an operator's correlation reference.
    pub fn launches_by_ref(&self, compartment: &CompartmentId, reference: &str) -> Result<Vec<Value>, String> {
        const LIMIT: usize = 256;
        self.with(|c| {
            let mut statement = c
                .prepare_cached(
                    "SELECT run,ord,json_extract(entry, '$.finished[0]'),json_extract(entry, '$.stopped') IS NOT NULL
                 FROM launches WHERE compartment=?1 AND json_extract(entry, '$.start.ref') IS NOT NULL
                   AND json_extract(entry, '$.start.ref')=?2 ORDER BY ord LIMIT ?3",
                )
                .map_err(sql)?;
            let rows = statement
                .query_map(params![compartment.as_str(), reference, LIMIT + 1], |r| {
                    Ok(serde_json::json!({
                        "run": r.get::<_,String>(0)?, "start_seq": r.get::<_,u64>(1)?,
                        "status": match r.get::<_,Option<String>>(2)?.as_deref() {
                            Some("end") => "ended",
                            Some(_) => "aborted",
                            None => "running",
                        },
                        "stop_recorded": r.get::<_,bool>(3)?,
                    }))
                })
                .map_err(sql)?;
            let rows = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
            if rows.len() > LIMIT {
                return Err("reference has more than 256 recorded starts".into());
            }
            Ok(rows)
        })
    }

    /// Every launch, in the order they started.
    pub fn launches(&self) -> Result<Vec<(String, LaunchEntry)>, String> {
        self.query_launches("SELECT run, entry FROM launches ORDER BY ord")
    }

    /// The launches still running.
    pub fn running(&self) -> Result<Vec<(String, LaunchEntry)>, String> {
        self.query_launches("SELECT run, entry FROM launches WHERE finished = 0 ORDER BY ord")
    }

    /// The latest launch whose process was `pid`, started at `started` (among those still
    /// running only, with `running`): looked up newest first, so the launch just started is
    /// found without reading the ones before it.
    pub fn launch_of_process(&self, pid: u32, started: &str, running: bool) -> Result<Option<(String, LaunchEntry)>, String> {
        const OF: &str = "json_extract(entry, '$.start.pid') = ?1 AND json_extract(entry, '$.start.pid_started') = ?2 ORDER BY ord DESC LIMIT 1";
        let q = if running {
            format!("SELECT run, entry FROM launches WHERE finished = 0 AND {OF}")
        } else {
            format!("SELECT run, entry FROM launches WHERE {OF}")
        };
        self.with(|c| {
            let found: Option<(String, String)> =
                c.prepare_cached(&q).and_then(|mut s| s.query_row(params![pid, started], |r| Ok((r.get(0)?, r.get(1)?))).optional()).map_err(sql)?;
            found
                .map(|(run, e)| serde_json::from_str(&e).map(|e| (run.clone(), e)).map_err(|x| format!("the audit log's index: launch {run}: {x}")))
                .transpose()
        })
    }

    fn query_launches(&self, q: &str) -> Result<Vec<(String, LaunchEntry)>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached(q).map_err(sql)?;
            let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql)?;
            rows.map(|r| {
                let (run, e) = r.map_err(sql)?;
                let e = serde_json::from_str(&e).map_err(|x| format!("the audit log's index: launch {run}: {x}"))?;
                Ok((run, e))
            })
            .collect()
        })
    }

    /// The launches agent conversation `conv` was linked to.
    pub fn links_of(&self, conv: &str) -> Result<BTreeSet<String>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT run FROM links WHERE conv = ?1").map_err(sql)?;
            let rows = s.query_map([conv], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql)).collect()
        })
    }

    /// The conversations linked to launch `run`.
    pub fn linked_to(&self, run: &str) -> Result<Vec<String>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT conv FROM links WHERE run = ?1 ORDER BY conv").map_err(sql)?;
            let rows = s.query_map([run], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql)).collect()
        })
    }

    /// The `work` events of `compartment`, in order.
    pub fn works(&self, compartment: &str) -> Result<Vec<Value>, String> {
        self.works_before(compartment, self.lines())
    }

    /// The ledger lines of `compartment` (of one case, when given), in order.
    pub fn ledger(&self, compartment: &str, case: Option<&str>) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT line FROM ledger WHERE compartment = ?1 AND (?2 IS NULL OR kase = ?2) ORDER BY seq").map_err(sql)?;
            let rows = s.query_map(params![compartment, case], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))).collect()
        })
    }

    /// The matter lines of `compartment` from line `from` of the log on, in order, each with
    /// its `seq`: what a reader that folded the lines before needs to go on.
    pub fn matters_from(&self, compartment: &str, from: u64) -> Result<Vec<(u64, Value)>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT seq, line FROM matter WHERE compartment = ?1 AND seq >= ?2 ORDER BY seq").map_err(sql)?;
            let rows = s.query_map(params![compartment, from], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?))).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|(seq, t)| Ok((seq, serde_json::from_str(&t).map_err(|e| e.to_string())?)))).collect()
        })
    }

    /// The matter lines of `compartment`, in order.
    pub fn matters(&self, compartment: &str) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT line FROM matter WHERE compartment = ?1 ORDER BY seq").map_err(sql)?;
            let rows = s.query_map([compartment], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))).collect()
        })
    }

    /// The lines cpt capture-audio wrote for `compartment`'s events (of `event_id`, or of
    /// all), in order.
    pub fn captures(&self, compartment: &str, event_id: Option<&str>) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT line FROM capture WHERE compartment = ?1 AND (?2 IS NULL OR event_id = ?2) ORDER BY seq").map_err(sql)?;
            let rows = s.query_map(params![compartment, event_id], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))).collect()
        })
    }

    /// The agenda lines of `compartment`, in order.
    pub fn agenda(&self, compartment: &str) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT line FROM agenda WHERE compartment = ?1 ORDER BY seq").map_err(sql)?;
            let rows = s.query_map([compartment], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))).collect()
        })
    }

    pub(crate) fn work_events(&self, compartment: &str, ids: &[String]) -> Result<Vec<Value>, String> {
        let cutoff = self.lines();
        self.with(|c| {
            let mut s =
                c.prepare_cached("SELECT line FROM works WHERE compartment=?1 AND json_extract(line, '$.work')=?2 AND seq<?3 ORDER BY seq").map_err(sql)?;
            let mut events = Vec::new();
            // Work histories are independent. Only the order within an id matters.
            for id in ids {
                let mut rows = s.query(params![compartment, id, cutoff]).map_err(sql)?;
                while let Some(row) = rows.next().map_err(sql)? {
                    events
                        .push(serde_json::from_str(&row.get::<_, String>(0).map_err(sql)?).map_err(|e| format!("invalid work event in the audit index: {e}"))?);
                }
            }
            Ok(events)
        })
    }

    /// Return a small replay set and the number of known active nonmatches.
    /// A group with multiple events always goes through the regular fold, so
    /// the metadata columns are only consulted for single-row groups.
    pub(crate) fn work_candidates(&self, compartment: &str, matches_text: impl Fn(&str, &str) -> bool) -> Result<Option<(Vec<String>, usize)>, String> {
        let cutoff = self.lines();
        self.with(|c| {
            let mut s = c
                .prepare_cached(
                    "SELECT json_extract(line, '$.work'), count(*), json_extract(line, '$.event'),
                json_extract(line, '$.by'), json_extract(line, '$.goal') FROM works INDEXED BY works_by_id
                WHERE compartment=?1 AND seq<?2 GROUP BY json_extract(line, '$.work')",
                )
                .map_err(sql)?;
            let mut rows = s.query(params![compartment, cutoff]).map_err(sql)?;
            let mut ids = Vec::new();
            let mut skipped = 0;
            while let Some(row) = rows.next().map_err(sql)? {
                let Ok(id) = row.get_ref(0).map_err(sql)?.as_str() else { return Ok(None) };
                if row.get::<_, i64>(1).map_err(sql)? == 1
                    && row.get_ref(2).map_err(sql)?.as_str() == Ok("open")
                    && row.get_ref(3).map_err(sql)?.as_str().is_ok_and(|by| !by.starts_with("matter:"))
                    && row.get_ref(4).map_err(sql)?.as_str().is_ok_and(|goal| !matches_text(id, goal))
                {
                    skipped += 1;
                } else {
                    // Prefer a sequential replay over many individual seeks.
                    if ids.len() >= 512 {
                        return Ok(None);
                    }
                    ids.push(id.to_owned());
                }
            }
            Ok(Some((ids, skipped)))
        })
    }

    pub(crate) fn works_before(&self, compartment: &str, cutoff: u64) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut s = c.prepare_cached("SELECT line FROM works WHERE compartment = ?1 AND seq < ?2 ORDER BY seq").map_err(sql)?;
            let rows = s.query_map(params![compartment, cutoff], |r| r.get::<_, String>(0)).map_err(sql)?;
            rows.map(|r| r.map_err(sql).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))).collect()
        })
    }

    pub(crate) fn recipe_adoption(&self, compartment: &str, recipe: &str) -> Result<Option<Value>, String> {
        self.with(|c| {
            let row: Option<String> = c
                .query_row(
                    "SELECT line FROM recipe_adoptions WHERE compartment=?1 AND recipe=?2 ORDER BY seq DESC LIMIT 1",
                    params![compartment, recipe],
                    |r| r.get(0),
                )
                .optional()
                .map_err(sql)?;
            row.map(|line| serde_json::from_str(&line).map_err(|e| e.to_string())).transpose()
        })
    }

    /// Use works_source_reference to identify the one opening without reading
    /// unrelated goals or evidence. Never return an id from another scope.
    pub(crate) fn work_by_source(&self, compartment: &str, reference: &str) -> Result<Option<String>, String> {
        self.with(|c| {
            let mut stmt = c
                .prepare(
                    "SELECT compartment, json_extract(line, '$.work') FROM works WHERE json_extract(line, '$.event') = 'open'
                 AND json_extract(line, '$.source.reference') IS NOT NULL
                 AND json_extract(line, '$.source.reference') = ?1 LIMIT 2",
                )
                .map_err(sql)?;
            let mut rows = stmt.query([reference]).map_err(sql)?;
            let Some(row) = rows.next().map_err(sql)? else { return Ok(None) };
            let scope: String = row.get(0).map_err(sql)?;
            let id: String = row.get(1).map_err(sql)?;
            if scope != compartment || rows.next().map_err(sql)?.is_some() {
                return Err("source reference already belongs to another Work in this tree".into());
            }
            Ok(Some(id))
        })
    }

    pub(crate) fn work_acceptance_seq(&self, compartment: &str, id: &str) -> Result<Option<u64>, String> {
        self.with(|c| {
            c.query_row(
                "SELECT CASE WHEN json_extract(line, '$.verdict') = 'accept' THEN seq END
             FROM works WHERE compartment = ?1 AND json_extract(line, '$.work') = ?2
               AND json_extract(line, '$.event') IN ('verdict', 'retract')
             ORDER BY seq DESC LIMIT 1",
                rusqlite::params![compartment, id],
                |row| row.get::<_, Option<u64>>(0),
            )
            .optional()
            .map(|seq| seq.flatten())
            .map_err(sql)
        })
    }

    fn count(&self, q: &str) -> Result<u64, String> {
        self.with(|c| c.query_row(q, [], |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(sql))
    }

    /// A digest of the tags the index holds (files and sessions), to compare two.
    fn digest(&self) -> Result<String, String> {
        self.with(|c| {
            let mut text = String::new();
            for q in [
                "SELECT path || ' ' || origin || ' ' || IFNULL(released, '') FROM files ORDER BY path",
                "SELECT key || ' ' || origin FROM sessions ORDER BY key",
            ] {
                let mut s = c.prepare(q).map_err(sql)?;
                let rows = s.query_map([], |r| r.get::<_, String>(0)).map_err(sql)?;
                for r in rows {
                    text.push_str(&r.map_err(sql)?);
                    text.push('\n');
                }
                text.push('\n');
            }
            Ok(audit::sha256_hex(text.as_bytes()))
        })
    }
}

/// Bring the index up to date (it is written as it takes lines in).
pub fn save_now(root: &Path) -> Result<(), String> {
    load(root).map(|_| ())
}

/// Forget what this process loaded. (Each load reads the database: nothing is kept.)
pub fn forget(_root: &Path) {}

/// Write a copy of the database `c` to `to`, whole or not at all.
fn copy_to(c: &Connection, to: &Path) -> Result<(), String> {
    let tmp = to.with_extension(format!("{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    c.execute("VACUUM INTO ?1", [tmp.to_string_lossy()]).map_err(sql)?;
    // Opened for writing: Windows refuses to flush a file opened for reading.
    fs::OpenOptions::new().write(true).open(&tmp).and_then(|f| f.sync_all()).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, to).map_err(|e| format!("cannot write {}: {e}", to.display()))
}

/// Keep a copy of the index as of the end of sealed segment `s` (the log's lock is held,
/// so the index ends there), and drop the copies no rebuild needs: all but this newest
/// one and the one a rebuild starts from.
pub fn checkpoint(root: &Path, s: &Seal) -> Result<(), String> {
    let idx = load(root)?;
    if idx.pos.lines != s.last + 1 || idx.pos.head != s.head {
        return Err(format!("the index is not at the end of {} ({} lines)", s.file_name(), idx.pos.lines));
    }
    idx.with(|c| copy_to(c, &checkpoint_path(root, s)))?;
    let start = base(root).ok().flatten();
    for x in audit::seals(root)?.iter().filter(|x| x.first != s.first) {
        for p in [checkpoint_path(root, x), legacy_checkpoint_path(root, x)] {
            if Some(&p) != start.as_ref() {
                let _ = fs::remove_file(p);
            }
        }
    }
    Ok(())
}

fn remove_db(p: &Path) {
    for x in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{x}", p.display()));
    }
}

/// A database of the index built from where a rebuild starts up to line `stop_at` (or the
/// end), in a file of its own.
fn build(root: &Path, stop_at: Option<u64>) -> Result<(PathBuf, Connection), String> {
    let p = root.join(audit::AUDIT_DIR).join(format!("index.build.{}.db", std::process::id()));
    remove_db(&p);
    let mut c = open(&p)?;
    // A segment sealed while it is read sends it back to the start: read it again.
    for _ in 0..3 {
        replace_with(&mut c, base(root)?.as_deref())?;
        if advance(&mut c, root, stop_at)? {
            return Ok((p, c));
        }
    }
    drop(c);
    remove_db(&p);
    Err("the audit log changed while it was read, or does not continue from its start: run cpt audit verify".into())
}

/// Make sure a copy of the index as of the end of sealed segment `s` exists (before the
/// segments up to it are removed): built from the log if it was never kept.
pub fn ensure_checkpoint(root: &Path, s: &Seal) -> Result<(), String> {
    if usable_copy(root, s).is_some() {
        return Ok(());
    }
    let (p, c) = build(root, Some(s.last + 1))?;
    let done = match read_pos(&c)? {
        Some(pos) if pos.lines == s.last + 1 && pos.head == s.head => copy_to(&c, &checkpoint_path(root, s)),
        _ => Err(format!("the index as of {} cannot be built from the log", s.file_name())),
    };
    drop(c);
    remove_db(&p);
    done
}

/// Read the kept log again from where a rebuild starts, verifying every line, and replace
/// the index. Returns whether the index it replaces disagreed with the log (it was stale,
/// damaged, or changed).
pub fn rebuild(root: &Path) -> Result<bool, String> {
    let (p, fresh) = build(root, None)?;
    let fresh_pos = read_pos(&fresh)?;
    let fresh = Index { conn: Mutex::new(fresh), pos: fresh_pos.clone().unwrap_or_else(Pos::start), file: None };
    let fresh_digest = fresh.digest();
    drop(fresh);
    let fresh_digest = match fresh_digest {
        Ok(d) => d,
        Err(e) => {
            remove_db(&p);
            return Err(e);
        }
    };
    let _held = hold(root)?;
    let db = path(root);
    let had = db.is_file() || root.join(audit::AUDIT_DIR).join(LEGACY).is_file();
    // The old index, brought to the same end, must hold the same.
    let disagreed = (|| -> Result<bool, String> {
        let mut c = open(&db)?;
        if read_pos(&c)?.is_none() || !advance(&mut c, root, None)? {
            return Ok(true);
        }
        let pos = read_pos(&c)?;
        let old = Index { conn: Mutex::new(c), pos: pos.clone().unwrap_or_else(Pos::start), file: None };
        Ok(pos != fresh_pos || old.digest()? != fresh_digest)
    })()
    .unwrap_or(true);
    let done = put_in_place(root, &p);
    remove_db(&p);
    done?;
    let _ = fs::remove_file(root.join(audit::AUDIT_DIR).join(LEGACY));
    Ok(had && disagreed)
}

/// Sizes of the log and its index, for `cpt audit stats`.
pub fn stats(root: &Path) -> Result<Value, String> {
    let seals = audit::seals(root)?;
    let size = |p: &Path| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let kept: Vec<&Seal> = seals.iter().filter(|s| audit::segment_path(root, s).exists()).collect();
    let open_bytes = size(&audit::log_path(root));
    let idx = load(root)?;
    let first_time = kept.first().map(|s| s.from.clone()).or_else(|| {
        let mut t = None;
        let _ = audit::scan(root, audit::open_start(&seals).0, &mut |_, l| {
            t = serde_json::from_str::<Value>(l).ok().and_then(|v| v["time"].as_str().map(str::to_owned));
            Ok(false)
        });
        t
    });
    let db = path(root);
    let index_bytes = size(&db) + size(Path::new(&format!("{}-wal", db.display())));
    Ok(json!({
        "lines": idx.lines(),
        "open_segment_bytes": open_bytes,
        "seal_at_bytes": segment_bytes(),
        "sealed_segments": seals.len(),
        "kept_segments": kept.len(),
        "kept_bytes": kept.iter().map(|s| s.bytes).sum::<u64>() + open_bytes,
        "removed_segments": seals.len() - kept.len(),
        "first_kept_time": first_time,
        "last_time": idx.last_time(),
        "index_bytes": index_bytes,
        "files_tagged": idx.count("SELECT COUNT(*) FROM files")?,
        "sessions_tagged": idx.count("SELECT COUNT(*) FROM sessions")?,
        "launches": idx.count("SELECT COUNT(*) FROM launches")?,
        "running": idx.count("SELECT COUNT(*) FROM launches WHERE finished = 0")?,
    }))
}

/// The size past which `cpt run` seals the open segment.
pub fn segment_bytes() -> u64 {
    std::env::var("CPT_AUDIT_SEGMENT_BYTES").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(audit::SEGMENT_BYTES)
}

/// Seal the open segment once it passes [`segment_bytes`] (`force`: whenever it has
/// lines), keeping a copy of the index at the seal.
pub fn seal(root: &Path, force: bool) -> Result<Option<Seal>, String> {
    let min = if force { 0 } else { segment_bytes() };
    audit::seal(root, min, &mut |s| checkpoint(root, s))
}

/// The JSON index of version 2, read to carry an existing tree over.
#[derive(Deserialize)]
struct Legacy {
    version: u32,
    #[serde(default)]
    segment: u64,
    offset: u64,
    lines: u64,
    head: String,
    #[serde(default)]
    last_time: String,
    files: BTreeMap<String, (Origin, Option<String>)>,
    sessions: BTreeMap<String, Origin>,
    launches: Vec<(String, LaunchEntry)>,
    #[serde(default)]
    works: Vec<Value>,
    #[serde(default)]
    links: BTreeMap<String, BTreeSet<String>>,
}

fn read_legacy(p: &Path) -> Option<Legacy> {
    let l: Legacy = serde_json::from_slice(&fs::read(p).ok()?).ok()?;
    (l.version == LEGACY_VERSION).then_some(l)
}

impl Legacy {
    fn into_db(self, c: &Connection) -> Result<(), String> {
        for (p, (o, rel)) in &self.files {
            c.execute("INSERT INTO files (path, origin, released) VALUES (?1, ?2, ?3)", params![p, to_text(o)?, rel]).map_err(sql)?;
        }
        for (k, o) in &self.sessions {
            c.execute("INSERT INTO sessions (key, origin) VALUES (?1, ?2)", params![k, to_text(o)?]).map_err(sql)?;
        }
        for (i, (run, e)) in self.launches.iter().enumerate() {
            let ord = e.start["seq"].as_u64().unwrap_or(i as u64) as i64;
            c.execute(
                "INSERT OR REPLACE INTO launches (run, ord, compartment, finished, entry) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![run, ord, e.start["compartment"].as_str(), e.finished.is_some(), to_text(e)?],
            )
            .map_err(sql)?;
        }
        for w in &self.works {
            c.execute(
                "INSERT OR REPLACE INTO works (seq, compartment, line) VALUES (?1, ?2, ?3)",
                params![w["seq"].as_u64().unwrap_or(0) as i64, w["compartment"].as_str(), w.to_string()],
            )
            .map_err(sql)?;
        }
        for (conv, runs) in &self.links {
            for r in runs {
                c.execute("INSERT OR IGNORE INTO links (conv, run) VALUES (?1, ?2)", [conv, r]).map_err(sql)?;
            }
        }
        write_pos(c, &Pos { segment: self.segment, offset: self.offset, lines: self.lines, head: self.head, last_time: self.last_time })
    }
}
