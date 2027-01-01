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
use crate::error::CptError;
use crate::label::CompartmentId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::{Map, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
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
/// Compact JSON bytes, excluding the newline. Independent of the rotation setting.
pub const MAX_RECORD_BYTES: u64 = 64 << 20;
/// How much of the end of the log is read at a time to find its last line.
const TAIL_STEP: u64 = 64 * 1024;

/// One access decision, as recorded.
#[derive(Debug, Clone, Serialize)]
pub struct Event<'a> {
    pub tool: &'a str,
    /// The agent's conversation id (the hook payload's `session_id`), to tell one agent
    /// session from another.
    pub agent_session: Option<&'a str>,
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

/// [`cpt_client::sha256_hex`], for byte slices (the one implementation).
pub fn sha256_hex(bytes: &[u8]) -> String {
    cpt_client::sha256_hex(bytes)
}

/// The agent conversation of an audit line. Logs written before the field was named
/// generically carry it as `claude_session`; those lines stay readable.
pub fn agent_session(line: &Value) -> Option<&str> {
    line["agent_session"].as_str().or_else(|| line["claude_session"].as_str())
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

/// The `seq` of the first line the log still holds: past the sealed segments a person
/// removed (`cpt audit prune`).
pub fn first_kept(root: &Path) -> Result<u64, String> {
    let seals = seals(root)?;
    Ok(seals.iter().find(|s| segment_path(root, s).exists()).map_or_else(|| open_start(&seals).0, |s| s.first))
}

/// Where the open segment starts: the `seq` and `prev` of its first line.
pub fn open_start(seals: &[Seal]) -> (u64, String) {
    seals.last().map_or((0, GENESIS.to_owned()), |s| (s.last + 1, s.head.clone()))
}

/// The `seq` of the first line of a file, if it has a whole first line.
fn first_seq(path: &Path) -> Option<u64> {
    let f = File::open(path).ok()?;
    let mut buf = Vec::new();
    let Record::Whole(line, _) = record(&mut BufReader::new(f), &mut buf, path).ok()? else {
        return None;
    };
    let v: Value = serde_json::from_str(line).ok()?;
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

fn lock(root: &Path) -> Result<crate::platform::Locked, String> {
    let dir = root.join(AUDIT_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let lock = crate::platform::queued_lock_file(&dir.join(LOCK))?;
    Ok(lock)
}

/// Make sure the log is in one piece after a seal cut short (the log's lock is held): a
/// seal line written halfway is cut off, and a segment sealed but not moved is moved now,
/// before anything is added after it.
fn heal(root: &Path) -> Result<Vec<Seal>, String> {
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
    Ok(all)
}

/// Make a rename in `dir` last through a power loss.
fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Append one event (an [`Event`], or any other JSON object) under an exclusive lock and
/// flush it to disk. Returns the new line's hash.
///
/// A log that ends in the middle of a line (a crash or a full disk while writing) is
/// mended first: the broken end is kept aside in `.cpt/audit.torn.<time>`, the log is cut
/// back to its last whole line, and a `recovered` event records it.
pub fn append<T: Serialize + ?Sized>(root: &Path, event: &T) -> Result<String, CptError> {
    let now = || -> Result<(u64, String), String> {
        let _lock = lock(root)?;
        let seals = heal(root)?;
        append_locked(root, &seals, event)
    };
    now().map(|(_, hash)| hash).map_err(|e| unwritten(root, e))
}

/// [`append`], answering the new line's `seq` instead: for a caller that tells someone
/// where in the log to look.
pub fn append_seq<T: Serialize + ?Sized>(root: &Path, event: &T) -> Result<u64, CptError> {
    let now = || -> Result<(u64, String), String> {
        let _lock = lock(root)?;
        let seals = heal(root)?;
        append_locked(root, &seals, event)
    };
    now().map(|(seq, _)| seq).map_err(|e| unwritten(root, e))
}

/// A line that could not be added: the error every caller passes on. Its kind is decided
/// here, the one place, so a program is told `audit_log` whichever command met it, and the
/// person is told what to look at.
fn unwritten(root: &Path, why: String) -> CptError {
    CptError::audit_log(format!(
        "{why} (the audit log in {} was not written: see that the disk has room and the folder is yours to write, then run cpt audit verify)",
        root.join(AUDIT_DIR).display()
    ))
}

/// Reconcile an interrupted delivery under the same lock as rotation and append.
/// A prior sync error may have left visible bytes, so sync again before acknowledging.
///
/// The log is read for a line that `matches` before the lock is taken, as far as it goes
/// then; under the lock only the lines appended since are read (every hook's append waits
/// for that lock, and the log grows for years). A line once whole never changes, so the two
/// readings together are the whole log as it is under the lock; when the second cannot go on
/// from where the first stopped (the line before is not the one it read), the whole log is
/// read again under the lock, as it always was.
pub(crate) fn append_unless(root: &Path, event: &Value, mut matches: impl FnMut(&Value) -> bool) -> Result<(), String> {
    let mut found = false;
    // The line after the last one read, and that one's hash.
    let mut read: Option<(u64, String)> = None;
    let early = stream::scan_events(root, 0, &mut |seq, v| {
        found = matches(&v);
        read = v["hash"].as_str().map(|h| (seq + 1, h.to_owned()));
        Ok(!found && read.is_some())
    });
    if early.is_err() {
        // Read without the lock it may have met a seal halfway: read again under it.
        (found, read) = (false, None);
    }
    let _lock = lock(root)?;
    let seals = heal(root)?;
    if !found {
        let mut rest = |v: Value| {
            found = matches(&v);
            Ok(!found)
        };
        let on = match &read {
            Some((next, head)) => stream::scan_events_after(root, *next, head, &mut |_, v| rest(v)).is_ok(),
            None => false,
        };
        if !on {
            found = false;
            stream::events(root, 0, &mut |v| {
                found = matches(&v);
                Ok(!found)
            })?;
        }
    }
    if !found {
        append_locked(root, &seals, event)?;
    } else {
        match OpenOptions::new().write(true).open(log_path(root)) {
            Ok(file) => file.sync_data().map_err(cpt_client::files::failed("sync", log_path(root)))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// Returns the new line's `seq` and hash.
fn append_locked<T: Serialize + ?Sized>(root: &Path, seals: &[Seal], event: &T) -> Result<(u64, String), String> {
    let path = log_path(root);
    let mut file = OpenOptions::new().create(true).read(true).append(true).open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let tail = last_line(&mut file)?;
    let first = matches!(&tail, Tail::Empty);
    let (seq, prev) = match tail {
        Tail::Empty => open_start(seals),
        Tail::Line(line) => after(&line)?,
        Tail::Torn { line, whole } => {
            let len = file.metadata().map_err(cpt_client::files::failed("read", &path))?.len();
            file.seek(SeekFrom::Start(whole)).map_err(cpt_client::files::failed("read", &path))?;
            let aside = root.join(AUDIT_DIR).join(format!("audit.torn.{}.{}", clock::now_unix(), cpt_client::random_hex(8)?));
            File::create_new(&aside)
                .and_then(|mut f| std::io::copy(&mut file, &mut f).and_then(|_| f.sync_all()))
                .map_err(|e| format!("cannot keep the broken end of the log aside: {e}"))?;
            let torn_hash = cpt_client::sha256_file(&aside)?;
            file.set_len(whole).map_err(|e| format!("cannot cut the log back to its last whole line: {e}"))?;
            let (s, p) = match line {
                Some(l) => after(&l)?,
                None => open_start(seals),
            };
            let note = serde_json::json!({ "tool": "cpt", "access": "note", "event": "recovered",
                "torn_bytes": len - whole, "torn_sha256": torn_hash, "kept_as": aside });
            let h = write_line(&mut file, s, &p, &note)?;
            (s + 1, h)
        }
    };
    let hash = write_line(&mut file, seq, &prev, event)?;
    if first {
        sync_dir(&root.join(AUDIT_DIR));
    }
    Ok((seq, hash))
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
    if line.len() as u64 > MAX_RECORD_BYTES {
        return Err(format!("audit record exceeds {MAX_RECORD_BYTES} bytes"));
    }
    line.push('\n');
    file.write_all(line.as_bytes()).map_err(|e| format!("cannot write audit log: {e}"))?;
    file.sync_data().map_err(|e| format!("cannot flush audit log: {e}"))?;
    Ok(hash)
}

/// The hash of a line: SHA-256 over `prev`, a newline, and the line's fields other than
/// `hash` as JSON with keys in sorted order.
fn chain_hash(prev: &str, body: &Map<String, Value>) -> String {
    let sorted: std::collections::BTreeMap<_, _> = body.iter().filter(|(k, _)| k.as_str() != "hash").collect();
    let mut hash = cpt_client::Sha256::new();
    hash.update(prev);
    hash.update(b"\n");
    serde_json::to_writer(&mut hash, &sorted).expect("writing JSON values to a digest is infallible");
    hash.finish_hex()
}

enum Tail {
    Empty,
    Line(String),
    /// The file does not end with a newline: its last whole line (if any) and where the
    /// whole lines end.
    Torn {
        line: Option<String>,
        whole: u64,
    },
}

/// The last line of the file, read from the end backwards, however long it is.
fn last_line(file: &mut File) -> Result<Tail, String> {
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len == 0 {
        return Ok(Tail::Empty);
    }
    // Find offsets once, then read only the complete line. No growing prefix copies.
    let mut end = len;
    let mut whole = None;
    let mut chunk = vec![0; TAIL_STEP as usize];
    loop {
        let start = end.saturating_sub(TAIL_STEP);
        let bytes = &mut chunk[..(end - start) as usize];
        file.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
        file.read_exact(bytes).map_err(|e| e.to_string())?;
        let mut marks = bytes.iter().enumerate().rev().filter(|(_, b)| **b == b'\n').map(|(i, _)| start + i as u64 + 1);
        if whole.is_none() {
            whole = marks.next();
        }
        let previous = marks.next();
        if previous.is_some() || start == 0 {
            let Some(stop) = whole else { return Ok(Tail::Torn { line: None, whole: 0 }) };
            let offset = previous.unwrap_or(0);
            file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
            let line = cpt_client::files::read_string_at_most(file.take(stop - offset - 1), MAX_RECORD_BYTES).map_err(|e| format!("audit log: {e}"))?;
            return Ok(if stop == len { Tail::Line(line) } else { Tail::Torn { line: Some(line), whole: stop } });
        }
        end = start;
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
    let mut buf = Vec::new();
    loop {
        let at = format!("line {} of the log ({})", seq + 1, path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        let (line, n) = match record(&mut reader, &mut buf, path)? {
            Record::End => break,
            Record::Torn => return Err(format!("{at}: the log ends in the middle of a line (the next append mends it)")),
            Record::Whole(line, n) => (line, n),
        };
        bytes += n as u64;
        let (v, hash) = check_line(&prev, seq, line).map_err(|e| format!("{at}: {e}"))?;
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

/// [`verify_open`] as the log is found, changing nothing: no lock is taken and a seal cut
/// short is not finished, so a seal going on at that moment can show as an error.
pub fn verify_open_snapshot(root: &Path) -> Result<Verified, String> {
    verify_open_now(root)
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

/// Non-healing snapshot. A concurrent seal can cause a transient error.
pub fn verify_snapshot(root: &Path) -> Result<Verified, String> {
    verify_now(root)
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
        if fs::metadata(&p).map_err(cpt_client::files::failed("read", &p))?.len() != s.bytes || cpt_client::sha256_file(&p)? != s.sha256 {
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
    let all = heal(root)?;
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
    let sha = cpt_client::sha256_file(&open)?;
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
    let gone: Vec<Seal> = all.iter().filter(|s| s.to.as_str() < before && segment_path(root, s).exists()).cloned().collect();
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
    append(
        root,
        &serde_json::json!({ "tool": "cpt audit prune", "access": "note", "event": "pruned", "by": by,
        "before": before, "segments": gone.iter().map(|s| serde_json::json!({ "first": s.first, "last": s.last, "head": s.head, "sha256": s.sha256 })).collect::<Vec<_>>() }),
    )?;
    for s in &gone {
        fs::remove_file(segment_path(root, s)).map_err(|e| format!("cannot remove {}: {e}", s.file_name()))?;
    }
    Ok(gone)
}

mod stream;
pub use stream::{follow, follow_checked, follow_while, scan, scan_events, scan_events_after, FOLLOW_SCHEMA};
pub(crate) use stream::{record, Record};

/// Stream verified log events from sequence 0 until the visitor returns `false` or ends.
pub fn each(root: &Path, f: &mut dyn FnMut(Value) -> Result<bool, String>) -> Result<(), String> {
    stream::events(root, 0, f)
}

/// The most lines `cpt audit show -n` keeps to print (they are held in memory until the end
/// of the log is read).
pub const MAX_SHOWN: usize = 100_000;

/// Which lines of the log `cpt audit show` gives: every part given must hold. Each part is
/// checked once, here, as it is taken from the command line.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Only {
    agreement: Option<String>,
    compartment: Option<crate::CompartmentId>,
    run: Option<String>,
    tool: Option<String>,
    denied: bool,
    since: Option<String>,
}

impl Only {
    /// The lines of one agreement (its disclosure ledger).
    pub fn agreement(mut self, id: &str) -> Only {
        self.agreement = Some(id.to_owned());
        self
    }

    /// The lines of one compartment.
    pub fn compartment(mut self, id: crate::CompartmentId) -> Only {
        self.compartment = Some(id);
        self
    }

    /// The lines of one launch (`CPT_RUN`, the `run` of `cpt sessions`).
    pub fn run(mut self, id: &str) -> Result<Only, CptError> {
        crate::name::id_check("--run", id).map_err(CptError::usage)?;
        self.run = Some(id.to_owned());
        Ok(self)
    }

    /// The lines whose `tool` is exactly this (`Bash`, `cpt gate`, `cpt intake`, ...).
    pub fn tool(mut self, name: &str) -> Result<Only, CptError> {
        if name.is_empty() || !crate::name::line_ok(name, 128) {
            return Err(CptError::usage("--tool takes a tool's name as the log has it (one line, 128 characters at most)"));
        }
        self.tool = Some(name.to_owned());
        Ok(self)
    }

    /// The lines that record a refusal (`"allowed": false`).
    pub fn denied(mut self) -> Only {
        self.denied = true;
        self
    }

    /// The lines of this day (UTC, as the log's `time`) and later.
    pub fn since(mut self, date: &str) -> Result<Only, CptError> {
        if !clock::is_date(date) {
            return Err(CptError::usage(format!("--since takes a date YYYY-MM-DD (UTC, as the log's time), not {date:?}")));
        }
        self.since = Some(date.to_owned());
        Ok(self)
    }

    fn takes(&self, v: &Value) -> bool {
        self.agreement.as_deref().is_none_or(|a| v["agreement"] == a)
            && self.compartment.as_ref().is_none_or(|c| v["compartment"] == c.as_str())
            && self.run.as_deref().is_none_or(|r| v["run"] == r)
            && self.tool.as_deref().is_none_or(|t| v["tool"] == t)
            && (!self.denied || v["allowed"] == false)
            // RFC 3339 in UTC sorts as text, and a date is the start of its day.
            && self.since.as_deref().is_none_or(|d| v["time"].as_str().is_some_and(|t| t >= d))
    }

    fn all(&self) -> bool {
        *self == Only::default()
    }
}

/// Give `f` the lines of the log that `only` takes, oldest first: all of them as they are
/// read (nothing is kept), or with `last` the last that many (at most [`MAX_SHOWN`], kept
/// until the end is read; with no other condition they are found without reading the
/// segments before them, and with one the sealed segments are read only when the open one
/// has too few). The conditions are applied before the last are taken, so a busy neighbour
/// does not push the lines asked for out.
pub fn show(root: &Path, only: &Only, last: Option<usize>, f: &mut dyn FnMut(Value) -> Result<(), String>) -> Result<(), CptError> {
    if last.is_some_and(|n| n > MAX_SHOWN) {
        return Err(CptError::usage(format!("-n takes at most {MAX_SHOWN} lines; without -n every line that matches is given as it is read")));
    }
    let Some(n) = last else {
        stream::events(root, 0, &mut |v| {
            if only.takes(&v) {
                f(v)?;
            }
            Ok(true)
        })?;
        return Ok(());
    };
    if n == 0 {
        return Ok(());
    }
    let mut from = if only.all() { crate::index::load(root)?.lines().saturating_sub(n as u64) } else { open_start(&seals(root)?).0 };
    loop {
        let mut kept: std::collections::VecDeque<Value> = std::collections::VecDeque::new();
        stream::events(root, from, &mut |v| {
            if only.takes(&v) {
                kept.push_back(v);
                if kept.len() > n {
                    kept.pop_front();
                }
            }
            Ok(true)
        })?;
        if from == 0 || only.all() || kept.len() == n {
            kept.into_iter().try_for_each(f)?;
            return Ok(());
        }
        from = 0;
    }
}

/// How many refusals of each kind the log of compartment `c` holds (since the date, where
/// given), the most frequent first: the kind of access and the tool, never what was asked
/// for. For a reader who may know what is often refused but not the compartment's files.
/// At most [`MAX_DENIAL_KINDS`] kinds are listed; `total` counts all of them.
pub fn denials(root: &Path, c: &crate::CompartmentId, since: Option<&str>) -> Result<Value, CptError> {
    let mut only = Only::default().compartment(c.clone()).denied();
    if let Some(d) = since {
        only = only.since(d)?;
    }
    let mut counts: std::collections::BTreeMap<(String, String), u64> = Default::default();
    let mut total = 0u64;
    // A name that is not one (the agent said it) is counted, not repeated.
    let word = |v: &Value| v.as_str().filter(|w| !w.is_empty() && crate::name::line_ok(w, 128)).unwrap_or("other").to_owned();
    show(root, &only, None, &mut |v| {
        total += 1;
        let kind = (word(&v["access"]), word(&v["tool"]));
        // A log with endless tool names does not grow the table without end.
        let kind = if counts.contains_key(&kind) || counts.len() < MAX_DENIAL_KINDS * 10 { kind } else { ("other".to_owned(), "other".to_owned()) };
        *counts.entry(kind).or_default() += 1;
        Ok(())
    })?;
    let mut items: Vec<_> = counts.into_iter().collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    items.truncate(MAX_DENIAL_KINDS);
    let items: Vec<Value> = items.into_iter().map(|((access, tool), count)| serde_json::json!({ "access": access, "tool": tool, "count": count })).collect();
    Ok(serde_json::json!({ "compartment": c, "since": since, "total": total, "items": items }))
}

/// The kinds of refusal [`denials`] lists.
pub const MAX_DENIAL_KINDS: usize = 50;

/// Read the log as JSON, optionally keeping only the lines of one agreement and the last
/// `last` lines (which are found without reading the segments before them).
pub fn read(root: &Path, agreement: Option<&str>, last: Option<usize>) -> Result<Vec<Value>, String> {
    let only = agreement.map(|a| Only::default().agreement(a)).unwrap_or_default();
    let mut out = Vec::new();
    show(root, &only, last, &mut |v| {
        out.push(v);
        Ok(())
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A delivery is in the log once, however many try it at once and wherever its line is:
    /// read before the lock, appended since by another, or in a sealed segment.
    #[test]
    fn a_delivery_tried_by_many_at_once_is_appended_once() {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let line = |id: &str| json!({ "tool": "cpt store", "access": "note", "delivery_id": id });
        let deliver = |id: &str| super::append_unless(&root, &line(id), |v| v["tool"] == "cpt store" && v["delivery_id"] == id).unwrap();
        let count = |id: &str| super::read(&root, None, None).unwrap().iter().filter(|v| v["delivery_id"] == id).count();
        deliver("first");
        deliver("first");
        assert_eq!(count("first"), 1);
        for i in 0..40 {
            super::append(&root, &json!({ "tool": "test", "access": "note", "i": i })).unwrap();
        }
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for id in ["a", "b", "c", "first"] {
                        deliver(id);
                    }
                });
            }
            // Others append meanwhile: the lines between the two readings.
            s.spawn(|| {
                for i in 0..40 {
                    super::append(&root, &json!({ "tool": "test", "access": "note", "i": i })).unwrap();
                }
            });
        });
        assert_eq!([count("a"), count("b"), count("c"), count("first")], [1, 1, 1, 1]);
        // Sealed: the line is in a segment, the open one is empty.
        crate::index::seal(&root, true).unwrap().unwrap();
        deliver("a");
        deliver("new");
        assert_eq!([count("a"), count("new")], [1, 1]);
        super::verify(&root).unwrap();
    }

    fn shown(root: &Path, only: &Only, last: Option<usize>) -> Vec<u64> {
        let mut seqs = Vec::new();
        show(root, only, last, &mut |v| {
            seqs.push(v["seq"].as_u64().unwrap());
            Ok(())
        })
        .unwrap();
        seqs
    }

    #[test]
    fn show_gives_the_lines_every_condition_holds_for_and_with_n_the_last_of_them() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        for (tool, run, allowed) in [("Bash", "r1", true), ("Read", "r1", false), ("Bash", "r2", false), ("cpt gate", "r2", false), ("Read", "r1", false)] {
            append(root, &serde_json::json!({ "tool": tool, "access": "x", "run": run, "allowed": allowed, "agreement": "nda" })).unwrap();
        }
        let all = Only::default();
        assert_eq!(shown(root, &all, None), [0, 1, 2, 3, 4]);
        assert_eq!(shown(root, &all, Some(2)), [3, 4]);
        assert_eq!(shown(root, &all.clone().run("r1").unwrap(), None), [0, 1, 4]);
        assert_eq!(shown(root, &all.clone().tool("cpt gate").unwrap(), None), [3]);
        assert_eq!(shown(root, &all.clone().denied(), None), [1, 2, 3, 4]);
        assert_eq!(shown(root, &all.clone().run("r1").unwrap().denied(), None), [1, 4]);
        assert_eq!(shown(root, &all.clone().run("r1").unwrap().denied(), Some(1)), [4], "the last of those that match, not of the log");
        assert_eq!(shown(root, &all.clone().agreement("nda").tool("Read").unwrap(), Some(5)), [1, 4]);
        // Days compare as the log writes its time (UTC).
        let today = clock::date(clock::now_unix());
        assert_eq!(shown(root, &all.clone().since(&today).unwrap(), None).len(), 5);
        assert_eq!(shown(root, &all.clone().since("2999-01-01").unwrap(), None), [0u64; 0]);
        assert_eq!(read(root, Some("nda"), Some(1)).unwrap().len(), 1);
    }

    #[test]
    fn what_show_is_asked_is_checked_where_it_is_taken() {
        let kind = |r: Result<Only, CptError>| r.unwrap_err().kind;
        assert_eq!(kind(Only::default().run("../x")), crate::error::Kind::Usage);
        assert_eq!(kind(Only::default().tool("")), crate::error::Kind::Usage);
        assert_eq!(kind(Only::default().tool("a\u{1b}[2J")), crate::error::Kind::Usage);
        assert_eq!(kind(Only::default().since("yesterday")), crate::error::Kind::Usage);
        let d = tempfile::tempdir().unwrap();
        let e = show(d.path(), &Only::default(), Some(MAX_SHOWN + 1), &mut |_| Ok(())).unwrap_err();
        assert_eq!(e.kind, crate::error::Kind::Usage);
        assert!(e.message.contains("at most 100000"), "{e}");
    }

    #[test]
    fn an_agent_session_reads_the_current_and_legacy_field_names() {
        assert_eq!(agent_session(&serde_json::json!({"agent_session":"new"})), Some("new"));
        assert_eq!(agent_session(&serde_json::json!({"claude_session":"old"})), Some("old"));
        assert_eq!(agent_session(&serde_json::json!({"agent_session":"new","claude_session":"old"})), Some("new"));
        assert_eq!(agent_session(&serde_json::json!({})), None);
    }
}
