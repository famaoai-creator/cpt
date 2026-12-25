//! Shared record framing, verified scans and resumable delivery.
use super::*;

pub(crate) enum Record<'a> {
    End,
    Torn,
    Whole(&'a str, usize),
}

/// Decode only after finding the commit marker. A partial UTF-8 code point at
/// the end of an active write must wait just like any other incomplete line.
pub(crate) fn record<'a>(reader: &mut impl BufRead, buf: &'a mut Vec<u8>, path: &Path) -> Result<Record<'a>, String> {
    buf.clear();
    let n = reader.take(MAX_RECORD_BYTES + 1).read_until(b'\n', buf).map_err(|e| format!("{}: {e}", path.display()))?;
    if n == 0 {
        return Ok(Record::End);
    }
    if buf.last() != Some(&b'\n') {
        if n as u64 > MAX_RECORD_BYTES {
            return Err(format!("{}: audit record exceeds {MAX_RECORD_BYTES} bytes", path.display()));
        }
        return Ok(Record::Torn);
    }
    let line = std::str::from_utf8(&buf[..n - 1]).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Record::Whole(line, n))
}

struct Cursor {
    segment: u64,
    offset: u64,
    next: u64,
    prev: String,
}

type Visit<'a> = dyn FnMut(u64, &str, Value) -> Result<bool, String> + 'a;

fn visit(root: &Path, from: u64, anchor: Option<&str>, cursor: &mut Option<Cursor>, f: &mut Visit<'_>) -> Result<(), String> {
    let seals = seals(root)?;
    let (open, head) = open_start(&seals);
    let mut checked = anchor.is_none();
    let mut buf = Vec::new();
    for (first, prev, seal) in seals.iter().filter(|s| s.last >= from).map(|s| (s.first, &s.prev, Some(s))).chain(std::iter::once((open, &head, None))) {
        let path = match seal {
            Some(s) => {
                let p = segment_path(root, s);
                if p.try_exists().map_err(cpt_client::files::failed("read", &p))? {
                    p
                } else if first_seq(&log_path(root)) == Some(first) {
                    log_path(root)
                } else {
                    continue;
                }
            }
            None => log_path(root),
        };
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && seal.is_none() => {
                if first == from && anchor == Some(prev.as_str()) {
                    checked = true;
                }
                break;
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        // Between writing a seal and renaming, the open file still belongs to it.
        if seal.is_none() && first > 0 && seals.last().is_some_and(|s| !segment_path(root, s).exists() && first_seq(&path) == Some(s.first)) {
            break;
        }
        let mut pos = cursor.take().filter(|c| c.segment == first && c.next <= from).unwrap_or_else(|| Cursor {
            segment: first,
            offset: 0,
            next: first,
            prev: prev.clone(),
        });
        if file.metadata().map_err(cpt_client::files::failed("read", &path))?.len() < pos.offset {
            return Err("audit log shortened while following".into());
        }
        file.seek(SeekFrom::Start(pos.offset)).map_err(cpt_client::files::failed("read", &path))?;
        let mut reader = BufReader::new(file);
        loop {
            if pos.next == from && anchor == Some(pos.prev.as_str()) {
                checked = true;
            }
            let Record::Whole(line, n) = record(&mut reader, &mut buf, &path)? else { break };
            let seq = pos.next;
            let (event, hash) = check_line(&pos.prev, seq, line).map_err(|e| format!("audit seq {seq}: {e}"))?;
            if seal.is_some_and(|s| seq > s.last || (seq == s.last && hash != s.head)) {
                return Err("audit segment disagrees with its seal".into());
            }
            pos.prev = hash;
            pos.next += 1;
            pos.offset += n as u64;
            if seq >= from {
                if !checked {
                    return Err("audit resume hash does not match the previous line".into());
                }
                if !f(seq, line, event)? {
                    return Ok(());
                }
            }
        }
        if seal.is_some_and(|s| pos.next != s.last + 1 || pos.offset != s.bytes) {
            return Err("incomplete sealed audit segment".into());
        }
        *cursor = Some(pos);
    }
    if !checked {
        return Err("audit resume position unavailable or hash mismatch".into());
    }
    Ok(())
}

pub(super) fn events(root: &Path, from: u64, f: &mut dyn FnMut(Value) -> Result<bool, String>) -> Result<(), String> {
    visit(root, from, None, &mut None, &mut |_, _, v| f(v))
}

/// Verified log events starting at the zero-based sequence number.
pub fn scan_events(root: &Path, from: u64, f: &mut dyn FnMut(u64, Value) -> Result<bool, String>) -> Result<(), String> {
    visit(root, from, None, &mut None, &mut |seq, _, v| f(seq, v))
}

/// [`scan_events`] from `from` on, only when the line before it has the hash `previous`: a
/// reader that kept where it stopped goes on only on the history it read.
pub fn scan_events_after(root: &Path, from: u64, previous: &str, f: &mut dyn FnMut(u64, Value) -> Result<bool, String>) -> Result<(), String> {
    visit(root, from, Some(previous), &mut None, &mut |seq, _, v| f(seq, v))
}

/// Verified, newline-terminated lines starting at the zero-based sequence number.
pub fn scan(root: &Path, from: u64, f: &mut dyn FnMut(u64, &str) -> Result<bool, String>) -> Result<(), String> {
    visit(root, from, None, &mut None, &mut |seq, line, _| f(seq, line))
}

pub const FOLLOW_SCHEMA: &str = "cpt.audit-follow/1";

pub fn follow_while(root: &Path, from: Option<usize>, out: &mut dyn Write, go_on: &mut dyn FnMut(usize) -> bool) -> Result<(), String> {
    follow_checked(root, from, None, None, out, go_on)
}

/// `from` is inclusive and one-based. Supply the preceding event hash to
/// resume only on that history. Subsequent polls reuse the verified byte offset.
pub fn follow_checked(
    root: &Path,
    from: Option<usize>,
    previous: Option<&str>,
    only: Option<&CompartmentId>,
    out: &mut dyn Write,
    go_on: &mut dyn FnMut(usize) -> bool,
) -> Result<(), String> {
    let (mut next, mut anchor) = match from {
        Some(n) => (n.saturating_sub(1) as u64, previous.map(str::to_owned)),
        None => {
            if previous.is_some() {
                return Err("--after-hash requires --from".into());
            }
            let idx = crate::index::load(root)?;
            (idx.lines(), Some(idx.head().to_owned()))
        }
    };
    let mut out = std::io::BufWriter::new(out);
    let mut printed = 0;
    let mut cursor = None;
    loop {
        let mut stop = false;
        let expected = anchor.take();
        visit(root, next, expected.as_deref(), &mut cursor, &mut |seq, _, event| {
            // Advance over every verified line even when only one compartment is shown.
            next = seq + 1;
            anchor = event["hash"].as_str().map(str::to_owned);
            if only.is_some_and(|c| event["compartment"] != c.as_str()) {
                return Ok(true);
            }
            #[derive(Serialize)]
            struct Follow<'a> {
                schema: &'static str,
                line: u64,
                event: &'a Value,
            }
            let v = Follow { schema: FOLLOW_SCHEMA, line: seq + 1, event: &event };
            if serde_json::to_writer(&mut out, &v).is_err() || out.write_all(b"\n").and_then(|_| out.flush()).is_err() {
                stop = true;
                return Ok(false);
            }
            printed += 1;
            Ok(true)
        })?;
        if stop || !go_on(printed) {
            return Ok(());
        }
        if anchor.is_none() {
            anchor = expected;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

pub fn follow(root: &Path, from: Option<usize>, out: &mut dyn Write) -> Result<(), String> {
    follow_while(root, from, out, &mut |_| true)
}
