//! Append-only, hash-chained audit log at `<root>/.cpt/audit.jsonl`.
//!
//! Each line is one access decision. Its `hash` is SHA-256 over the previous line's hash
//! and this line's other fields, so editing, removing or reordering lines breaks the chain
//! from that point on.
//!
//! The log sits in the managed root, outside every compartment, so file tools governed by
//! the hook can neither read nor write it. A process with plain shell access can still
//! rewrite the whole file consistently; anchoring the head hash somewhere else (a
//! commit, a message to yourself) is what makes that detectable.
//!
//! The log is kept in segments, so it can grow for years: lines are appended to the open
//! segment (`audit.jsonl`), and `cpt run` seals it when it passes a size
//! ([`SEGMENT_BYTES`]): it moves to `.cpt/audit/seg-<first>-<last>.jsonl`, and a seal (its
//! first and last line, the hash before its first line and of its last, its length and
//! SHA-256) is added to `.cpt/audit/seals.jsonl`. The chain runs on across segments: the
//! next segment's first line follows the sealed head. A person may remove old sealed
//! segments (`cpt audit prune`); their seals stay, so what remains still verifies, and
//! the log records the removal.

use crate::access::{Access, Decision};
use crate::clock;
use crate::label::CompartmentId;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const AUDIT_DIR: &str = ".cpt";
const LOG: &str = "audit.jsonl";
const LOCK: &str = "audit.lock";
const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// Where sealed segments and their seals are kept, under `.cpt`.
pub const SEGMENTS_DIR: &str = "audit";
const SEALS: &str = "seals.jsonl";
/// The size past which `cpt run` seals the open segment (`CPT_AUDIT_SEGMENT_BYTES` changes it).
pub const SEGMENT_BYTES: u64 = 64 << 20;
/// How much of the end of the log is read at a time to find its last line.
const TAIL_STEP: u64 = 64 * 1024;

/// One access decision, as recorded.
#[derive(Debug, Clone, Serialize)]
pub struct Event<'a> {
    pub tool: &'a str,
    /// Claude Code's `session_id`, to tell one agent session from another.
    pub claude_session: Option<&'a str>,
    /// `CPT_RUN`: the `cpt run` launch, shared by the hook and the cpt MCP server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<&'a str>,
    pub session: Option<&'a CompartmentId>,
    pub access: Access,
    pub path: &'a Path,
    pub compartment: Option<&'a CompartmentId>,
    /// SHA-256 of the target's `.label.toml`, so a label edited between two events shows.
    pub label_sha256: Option<String>,
    #[serde(flatten)]
    pub decision: &'a Decision,
}

pub fn log_path(root: &Path) -> PathBuf {
    root.join(AUDIT_DIR).join(LOG)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A sealed segment of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seal {
    /// `seq` of its first and last line.
    pub first: u64,
    pub last: u64,
    /// The hash before its first line, and of its last.
    pub prev: String,
    pub head: String,
    pub bytes: u64,
    pub sha256: String,
    /// `time` of its first and last line.
    pub from: String,
    pub to: String,
}

impl Seal {
    pub fn file_name(&self) -> String {
        format!("seg-{:012}-{:012}.jsonl", self.first, self.last)
    }
}

fn segments_dir(root: &Path) -> PathBuf {
    root.join(AUDIT_DIR).join(SEGMENTS_DIR)
}

/// The file of a sealed segment.
pub fn segment_path(root: &Path, s: &Seal) -> PathBuf {
    segments_dir(root).join(s.file_name())
}

/// The seals, oldest first, each checked to follow the one before.
pub fn seals(root: &Path) -> Result<Vec<Seal>, String> {
    let path = segments_dir(root).join(SEALS);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read the audit log's seals {}: {e}", path.display())),
    };
    let mut out: Vec<Seal> = Vec::new();
    // A last line without its newline is a seal whose writing was cut short: its segment
    // was never moved (that comes after), so it is no seal. `append` cuts it off.
    let whole = match text.rfind('\n') {
        Some(n) => &text[..n + 1],
        None => "",
    };
    for (i, l) in whole.lines().enumerate() {
        let s: Seal = serde_json::from_str(l).map_err(|e| format!("{} line {}: {e}", path.display(), i + 1))?;
        let (want_first, want_prev) = out.last().map_or((0, GENESIS), |p| (p.last + 1, p.head.as_str()));
        if s.first != want_first || s.prev != want_prev || s.last < s.first {
            return Err(format!("{} line {}: the seal does not follow the one before", path.display(), i + 1));
        }
        out.push(s);
    }
    Ok(out)
}

/// Where the open segment starts: the `seq` and `prev` of its first line.
pub fn open_start(seals: &[Seal]) -> (u64, String) {
    seals.last().map_or((0, GENESIS.to_owned()), |s| (s.last + 1, s.head.clone()))
}

/// The `seq` of the first line of a file, if it has a whole first line.
fn first_seq(path: &Path) -> Option<u64> {
    let f = File::open(path).ok()?;
    let mut line = String::new();
    BufReader::new(f).read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(line.trim_end()).ok()?;
    v["seq"].as_u64()
}

/// The file holding the segment that starts at `first`: a sealed one (also while it is
/// being moved, when it is still the open file), or the open one. `None`: no such
/// segment (removed, or not started).
pub fn segment_file(root: &Path, seals: &[Seal], first: u64) -> Option<PathBuf> {
    let open = log_path(root);
    if let Some(s) = seals.iter().find(|s| s.first == first) {
        let p = segment_path(root, s);
        if p.exists() {
            return Some(p);
        }
        return (first_seq(&open) == Some(first)).then_some(open);
    }
    if open_start(seals).0 != first {
        return None;
    }
    // The open file may still hold the segment being sealed, for a moment.
    match fs::metadata(&open) {
        Ok(m) if m.len() > 0 => (first_seq(&open) == Some(first)).then_some(open),
        _ => Some(open),
    }
}

fn lock(root: &Path) -> Result<File, String> {
    let dir = root.join(AUDIT_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
        .map_err(|e| format!("cannot open audit lock: {e}"))?;
    lock.lock().map_err(|e| format!("cannot lock audit log: {e}"))?;
    Ok(lock)
}

/// Append one event (an [`Event`], or any other JSON object) under an exclusive lock and
/// flush it to disk. Returns the new line's hash.
///
/// A log that ends in the middle of a line (a crash or a full disk while writing) is
/// mended first: the broken end is kept aside in `.cpt/audit.torn.<time>`, the log is cut
/// back to its last whole line, and a `recovered` event records it.
/// Make sure the log is in one piece after a seal cut short (the log's lock is held): a
/// seal line written halfway is cut off, and a segment sealed but not moved is moved now,
/// before anything is added after it.
fn heal(root: &Path) -> Result<(), String> {
    let dir = segments_dir(root);
    let sp = dir.join(SEALS);
    if let Ok(text) = fs::read(&sp) {
        if !text.is_empty() && text.last() != Some(&b'\n') {
            let keep = text.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
            let f = OpenOptions::new().write(true).open(&sp).map_err(|e| format!("cannot repair {}: {e}", sp.display()))?;
            f.set_len(keep as u64).and_then(|_| f.sync_all()).map_err(|e| format!("cannot repair {}: {e}", sp.display()))?;
        }
    }
    let all = seals(root)?;
    if let Some(s) = all.last() {
        let open = log_path(root);
        let dest = segment_path(root, s);
        if !dest.exists() && first_seq(&open) == Some(s.first) {
            let len = fs::metadata(&open).map(|m| m.len()).unwrap_or(0);
            if len != s.bytes {
                return Err(format!(
                    "the open audit log holds the segment sealed as {} but is {len} bytes, not {}: run cpt audit verify",
                    s.file_name(),
                    s.bytes
                ));
            }
            fs::rename(&open, &dest).map_err(|e| format!("cannot finish moving the sealed segment: {e}"))?;
            sync_dir(&dir);
            sync_dir(&root.join(AUDIT_DIR));
        }
    }
    Ok(())
}

/// Make a rename in `dir` last through a power loss.
fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

pub fn append<T: Serialize + ?Sized>(root: &Path, event: &T) -> Result<String, String> {
    let _lock = lock(root)?;
    heal(root)?;
    let path = log_path(root);
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let (seq, prev) = match last_line(&mut file)? {
        Tail::Empty => open_start(&seals(root)?),
        Tail::Line(line) => after(&line)?,
        Tail::Torn { line, whole } => {
            let len = file.metadata().map_err(|e| e.to_string())?.len();
            let mut torn = Vec::new();
            file.seek(SeekFrom::Start(whole)).map_err(|e| e.to_string())?;
            file.read_to_end(&mut torn).map_err(|e| e.to_string())?;
            let aside = root.join(AUDIT_DIR).join(format!("audit.torn.{}.{}", clock::now_unix(), std::process::id()));
            File::create(&aside)
                .and_then(|mut f| f.write_all(&torn).and_then(|_| f.sync_all()))
                .map_err(|e| format!("cannot keep the broken end of the log aside: {e}"))?;
            file.set_len(whole).map_err(|e| format!("cannot cut the log back to its last whole line: {e}"))?;
            let (s, p) = match line {
                Some(l) => after(&l)?,
                None => open_start(&seals(root)?),
            };
            let note = serde_json::json!({ "tool": "cpt", "access": "note", "event": "recovered",
                "torn_bytes": len - whole, "torn_sha256": sha256_hex(&torn), "kept_as": aside });
            let h = write_line(&mut file, s, &p, &note)?;
            (s + 1, h)
        }
    };
    write_line(&mut file, seq, &prev, event)
    // The lock is released when `_lock` drops.
}

fn after(line: &str) -> Result<(u64, String), String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("last audit line is not JSON: {e}"))?;
    let seq = v["seq"].as_u64().ok_or("last audit line has no seq")?;
    let hash = v["hash"].as_str().ok_or("last audit line has no hash")?;
    Ok((seq + 1, hash.to_owned()))
}

fn write_line<T: Serialize + ?Sized>(file: &mut File, seq: u64, prev: &str, event: &T) -> Result<String, String> {
    let now = clock::now_unix();
    let mut body = match serde_json::to_value(event).map_err(|e| e.to_string())? {
        Value::Object(m) => m,
        _ => return Err("event did not serialize to an object".into()),
    };
    body.insert("seq".into(), seq.into());
    body.insert("time".into(), clock::rfc3339(now).into());
    body.insert("prev".into(), prev.to_owned().into());
    let hash = chain_hash(prev, &body);
    body.insert("hash".into(), hash.clone().into());
    let mut line = Value::Object(body).to_string();
    line.push('\n');
    file.write_all(line.as_bytes()).map_err(|e| format!("cannot write audit log: {e}"))?;
    file.sync_data().map_err(|e| format!("cannot flush audit log: {e}"))?;
    Ok(hash)
}

/// The hash of a line: SHA-256 over `prev`, a newline, and the line's fields other than
/// `hash` as JSON with keys in sorted order.
fn chain_hash(prev: &str, body: &Map<String, Value>) -> String {
    let mut fields = body.clone();
    fields.remove("hash");
    let sorted: std::collections::BTreeMap<_, _> = fields.into_iter().collect();
    let json = serde_json::to_string(&sorted).unwrap_or_default();
    sha256_hex(format!("{prev}\n{json}").as_bytes())
}

enum Tail {
    Empty,
    Line(String),
    /// The file does not end with a newline: its last whole line (if any) and where the
    /// whole lines end.
    Torn { line: Option<String>, whole: u64 },
}

/// The last line of the file, read from the end backwards, however long it is.
fn last_line(file: &mut File) -> Result<Tail, String> {
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len == 0 {
        return Ok(Tail::Empty);
    }
    // Bytes from `start` to the end, read back step by step until two newlines (or the
    // start of the file) frame the last whole line.
    let mut start = len;
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let from = start.saturating_sub(TAIL_STEP);
        let mut chunk = vec![0u8; (start - from) as usize];
        file.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
        file.read_exact(&mut chunk).map_err(|e| e.to_string())?;
        chunk.extend_from_slice(&tail);
        tail = chunk;
        start = from;
        let ends_whole = tail.last() == Some(&b'\n');
        // Where the whole lines end, and the newline before the last whole line.
        let whole_end = if ends_whole { Some(tail.len() - 1) } else { tail.iter().rposition(|b| *b == b'\n') };
        let Some(we) = whole_end else {
            if start == 0 {
                return Ok(Tail::Torn { line: None, whole: 0 });
            }
            continue;
        };
        let before = tail[..we].iter().rposition(|b| *b == b'\n');
        if before.is_none() && start > 0 {
            continue;
        }
        let line_start = before.map_or(0, |i| i + 1);
        let line = String::from_utf8(tail[line_start..we].to_vec()).map_err(|e| format!("audit log is not UTF-8: {e}"))?;
        return Ok(if ends_whole { Tail::Line(line) } else { Tail::Torn { line: Some(line), whole: start + we as u64 + 1 } });
    }
}

/// Check one line of the log against the line before it (`prev`, `seq`): its hash.
pub fn check_line(prev: &str, seq: u64, line: &str) -> Result<(Value, String), String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let Value::Object(body) = &v else { return Err("not an object".into()) };
    if body.get("seq").and_then(Value::as_u64) != Some(seq) {
        return Err(format!("expected seq {seq}"));
    }
    if body.get("prev").and_then(Value::as_str) != Some(prev) {
        return Err("prev does not match the line before (removed or reordered lines)".into());
    }
    let stated = body.get("hash").and_then(Value::as_str).ok_or("no hash")?.to_owned();
    if chain_hash(prev, body) != stated {
        return Err("hash does not match its contents (edited line)".into());
    }
    Ok((v, stated))
}

/// The hash a log starts from.
pub fn genesis() -> &'static str {
    GENESIS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verified {
    /// Lines in the whole log, removed segments included (the `seq` of the next line).
    pub lines: u64,
    /// Hash of the last line: write it down somewhere else to detect a full rewrite later.
    pub head: String,
    /// Sealed segments, and how many of them are still kept.
    pub segments: usize,
    pub kept: usize,
}

/// Recompute the chain of one segment file from `(seq, prev)`. Returns the next `seq`,
/// the head, the byte length and the time of its first and last line.
fn verify_file(path: &Path, mut seq: u64, mut prev: String) -> Result<(u64, String, u64, String, String), String> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((seq, prev, 0, String::new(), String::new())),
        Err(e) => return Err(format!("cannot open {}: {e}", path.display())),
    };
    let (mut bytes, mut from, mut to) = (0u64, String::new(), String::new());
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        let at = format!("line {} of the log ({})", seq + 1, path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        if !line.ends_with('\n') {
            return Err(format!("{at}: the log ends in the middle of a line (the next append mends it)"));
        }
        let (v, hash) = check_line(&prev, seq, line.trim_end_matches('\n')).map_err(|e| format!("{at}: {e}"))?;
        let time = v["time"].as_str().unwrap_or_default().to_owned();
        if from.is_empty() {
            from.clone_from(&time);
        }
        to = time;
        prev = hash;
        seq += 1;
    }
    Ok((seq, prev, bytes, from, to))
}

/// Check the log as `cpt run` does before each launch: the seals follow each other, every
/// kept sealed segment has its sealed length, and the open segment's chain is recomputed
/// from the last seal. A line edited in a sealed segment without changing its length is
/// found by [`verify`].
pub fn verify_open(root: &Path) -> Result<Verified, String> {
    settled(root, verify_open_now)
}

/// A check read without the log's lock can catch a seal halfway (its seal line written,
/// its segment not moved yet) or a segment sealed and a new one begun after it read the
/// seals, and take an intact log for a broken one. What it finds wrong is checked again
/// under the lock, after a seal cut short is finished (as the next append would).
fn settled(root: &Path, check: fn(&Path) -> Result<Verified, String>) -> Result<Verified, String> {
    match check(root) {
        Ok(v) => Ok(v),
        Err(_) => {
            let _lock = lock(root)?;
            heal(root)?;
            check(root)
        }
    }
}

fn verify_open_now(root: &Path) -> Result<Verified, String> {
    let seals = seals(root)?;
    let mut kept = 0;
    for s in &seals {
        match fs::metadata(segment_path(root, s)) {
            Ok(m) if m.len() == s.bytes => kept += 1,
            Ok(m) => return Err(format!("sealed segment {} is {} bytes, its seal says {}", s.file_name(), m.len(), s.bytes)),
            Err(_) => {}
        }
    }
    let (seq, prev) = open_start(&seals);
    let (lines, head, ..) = verify_file(&log_path(root), seq, prev)?;
    Ok(Verified { lines, head, segments: seals.len(), kept })
}

/// Recompute the whole chain: every kept sealed segment line by line, against its seal
/// (first and last line, head, length, SHA-256), then the open segment. Segments a person
/// removed are skipped; a segment missing between two kept ones is an error.
pub fn verify(root: &Path) -> Result<Verified, String> {
    settled(root, verify_now)
}

fn verify_now(root: &Path) -> Result<Verified, String> {
    let seals = seals(root)?;
    let mut kept = 0;
    let mut gap = false;
    for s in &seals {
        let p = segment_path(root, s);
        if !p.exists() {
            if kept > 0 {
                gap = true;
            }
            continue;
        }
        if gap {
            return Err(format!("a sealed segment before {} is missing", s.file_name()));
        }
        let bytes = fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        if bytes.len() as u64 != s.bytes || sha256_hex(&bytes) != s.sha256 {
            return Err(format!("sealed segment {} does not match its seal (length or SHA-256)", s.file_name()));
        }
        let (next, head, ..) = verify_file(&p, s.first, s.prev.clone())?;
        if next != s.last + 1 || head != s.head {
            return Err(format!("sealed segment {} does not end where its seal says", s.file_name()));
        }
        kept += 1;
    }
    if kept == 0 && !seals.is_empty() && seals.iter().all(|s| !segment_path(root, s).exists()) {
        // Every sealed segment removed: the open one is checked from the last seal.
    }
    let (seq, prev) = open_start(&seals);
    let (lines, head, ..) = verify_file(&log_path(root), seq, prev)?;
    Ok(Verified { lines, head, segments: seals.len(), kept })
}

/// Seal the open segment if it has lines (and, with `min_bytes`, is at least that long).
/// Under the log's lock: its chain is checked, its seal written, then it is moved; `then`
/// runs before the lock is released (to bring the index to the sealed head and keep a
/// copy of it). Returns the seal.
pub fn seal(root: &Path, min_bytes: u64, then: &mut dyn FnMut(&Seal) -> Result<(), String>) -> Result<Option<Seal>, String> {
    let _lock = lock(root)?;
    heal(root)?;
    let all = seals(root)?;
    let (seq, prev) = open_start(&all);
    let open = log_path(root);
    let size = fs::metadata(&open).map(|m| m.len()).unwrap_or(0);
    if size == 0 || size < min_bytes {
        return Ok(None);
    }
    let (next, head, bytes, from, to) = verify_file(&open, seq, prev.clone())?;
    if next == seq {
        return Ok(None);
    }
    let sha = sha256_hex(&fs::read(&open).map_err(|e| e.to_string())?);
    let s = Seal { first: seq, last: next - 1, prev, head, bytes, sha256: sha, from, to };
    let dir = segments_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // The seal first: a reader that finds it before the file has moved reads the open
    // file as the sealed segment (see segment_file).
    let mut f = OpenOptions::new().create(true).append(true).open(dir.join(SEALS)).map_err(|e| format!("cannot write the seal: {e}"))?;
    f.write_all(format!("{}\n", serde_json::to_string(&s).map_err(|e| e.to_string())?).as_bytes())
        .and_then(|_| f.sync_data())
        .map_err(|e| format!("cannot write the seal: {e}"))?;
    fs::rename(&open, segment_path(root, &s)).map_err(|e| format!("cannot move the sealed segment: {e}"))?;
    sync_dir(&dir);
    sync_dir(&root.join(AUDIT_DIR));
    then(&s)?;
    Ok(Some(s))
}

/// Remove sealed segments whose last line is older than `before` (`YYYY-MM-DD`). The log
/// records the removal first, naming each seal; the seals stay. Returns the seals removed.
pub fn prune(root: &Path, before: &str, by: &str, keep_from: &mut dyn FnMut(&Seal) -> Result<(), String>) -> Result<Vec<Seal>, String> {
    let all = seals(root)?;
    let gone: Vec<Seal> =
        all.iter().filter(|s| s.to.as_str() < before && segment_path(root, s).exists()).cloned().collect();
    // Only from the oldest on: a kept segment is never followed by a removed one.
    let firsts: Vec<u64> = all.iter().filter(|s| segment_path(root, s).exists()).map(|s| s.first).collect();
    let n = gone.iter().zip(&firsts).take_while(|(g, f)| g.first == **f).count();
    let gone: Vec<Seal> = gone.into_iter().take(n).collect();
    if gone.is_empty() {
        return Ok(gone);
    }
    let last = gone.last().expect("not empty");
    // What the index held when the last removed segment ended is kept, to rebuild from.
    keep_from(last)?;
    append(root, &serde_json::json!({ "tool": "cpt audit prune", "access": "note", "event": "pruned", "by": by,
        "before": before, "segments": gone.iter().map(|s| serde_json::json!({ "first": s.first, "last": s.last, "head": s.head, "sha256": s.sha256 })).collect::<Vec<_>>() }))?;
    for s in &gone {
        fs::remove_file(segment_path(root, s)).map_err(|e| format!("cannot remove {}: {e}", s.file_name()))?;
    }
    Ok(gone)
}

/// Every line from `seq` `from` on, oldest first, across the kept segments, as text; `f`
/// returns `false` to stop. Segments that end before `from` are not read.
pub fn scan(root: &Path, from: u64, f: &mut dyn FnMut(u64, &str) -> Result<bool, String>) -> Result<(), String> {
    let seals = seals(root)?;
    let mut parts: Vec<(u64, PathBuf)> = Vec::new();
    for s in seals.iter().filter(|s| s.last >= from) {
        if let Some(p) = segment_file(root, &seals, s.first) {
            parts.push((s.first, p));
        }
    }
    let open = open_start(&seals).0;
    if let Some(p) = segment_file(root, &seals, open) {
        parts.push((open, p));
    }
    for (mut seq, p) in parts {
        let Ok(file) = File::open(&p) else { continue };
        for line in BufReader::new(file).lines() {
            let line = line.map_err(|e| format!("{}: {e}", p.display()))?;
            if seq >= from && !f(seq, &line)? {
                return Ok(());
            }
            seq += 1;
        }
    }
    Ok(())
}

/// Read the log as JSON, optionally keeping only the lines of one agreement and the last
/// `last` lines (which are found without reading the segments before them).
pub fn read(root: &Path, agreement: Option<&str>, last: Option<usize>) -> Result<Vec<Value>, String> {
    let from = match (last, agreement) {
        (Some(n), None) => crate::index::load(root)?.lines().saturating_sub(n as u64),
        _ => 0,
    };
    let mut out: Vec<Value> = Vec::new();
    scan(root, from, &mut |_, l| {
        if agreement.is_none_or(|a| l.contains(a)) {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                if agreement.is_none_or(|a| v["agreement"] == a) {
                    out.push(v);
                }
            }
        }
        Ok(true)
    })?;
    if let Some(n) = last {
        out.drain(..out.len().saturating_sub(n));
    }
    Ok(out)
}

/// What `cpt audit follow` prints per line of the log.
pub const FOLLOW_SCHEMA: &str = "cpt.audit-follow/1";

/// Print the log's lines as they are appended, one JSON object per line:
/// `{"schema", "line", "event"}`, `line` counting from 1 (its `seq` + 1: give it back as
/// `from` to go on where a reader stopped). Without `from`, only lines appended from now
/// on. Follows the log across sealed segments. Runs until the output closes or `go_on`
/// (told how many lines were printed) says to stop.
pub fn follow_while(root: &Path, from: Option<usize>, out: &mut dyn std::io::Write, go_on: &mut dyn FnMut(usize) -> bool) -> Result<(), String> {
    // Where to start: a `seq`.
    let mut next: u64 = match from {
        Some(f) => (f.max(1) - 1) as u64,
        None => crate::index::load(root)?.lines(),
    };
    let mut printed = 0usize;
    loop {
        let mut stop = false;
        scan(root, next, &mut |seq, l| {
            // Only whole, chained lines: a line being written is read next time.
            let Ok(event) = serde_json::from_str::<Value>(l) else { return Ok(false) };
            let v = serde_json::json!({ "schema": FOLLOW_SCHEMA, "line": seq + 1, "event": event });
            if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
                stop = true;
                return Ok(false);
            }
            printed += 1;
            next = seq + 1;
            Ok(true)
        })?;
        if stop || !go_on(printed) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// [`follow_while`], until the output closes.
pub fn follow(root: &Path, from: Option<usize>, out: &mut dyn std::io::Write) -> Result<(), String> {
    follow_while(root, from, out, &mut |_| true)
}
