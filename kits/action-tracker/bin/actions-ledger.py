#!/usr/bin/env python3
"""actions-ledger: the action items and open questions of a compartment's accepted minutes,
kept in a ledger outside sessions, and handed to the inbox as one follow-up bundle before the
next meeting of a series.

Usage:
  actions-ledger.py scan <cpt> --folder <compartment folder> --policy <def> --ledger <file>
                    [--today YYYY-MM-DD]
  actions-ledger.py followup <cpt> --folder <compartment folder> --compartment <c>
                    --policy <def> --ledger <file> --series <key> [--today YYYY-MM-DD]
  actions-ledger.py close <ledger> <id> --reason <text> [--by <name>] [--today YYYY-MM-DD]

<cpt> is the cpt executable (an absolute path). <def> is a file holding the compartment's
cpt.action-policy/1 as `cpt def show <c> cpt.action-policy/1 <name>` prints it (cpt.def-show/1
JSON; a definition comes only through cpt, never as its TOML file). <file> is the ledger
(cpt.action-ledger/1), an operator file outside the compartment folder: one per compartment.

scan reads the minutes the policy's globs name inside the folder (never through a link, never
outside it), takes each 宿題 row and 未決事項 item, gives it a stable id (the sha256 of the
meeting and the normalized text), adds the new ones, and never deletes one. An item is closed
only by the policy's rule (a later meeting's line in a close section naming it) or by a person
(close). Prints cpt.action-scan/1; exit 0, or 1 when a file was refused (not read).

followup builds one Markdown bundle for a series (overdue, due soon, open, 期限不明, open
questions, closed since the last follow-up), puts it with `cpt intake put <c> followups --name
<series>-<YYYYMMDD>.md --file ...` (an identical item already there counts as put) and records the
follow-up in the ledger once the put held. Prints cpt.action-followup/1; exit 0 put (or nothing
to put), 1 cpt refused the put, 2 bad input.

close marks one item closed by a person, with the reason, in the ledger itself (the item's
history and the ledger's events). Prints cpt.action-close/1; exit 1 when it was closed already.

Errors: exit 2 and one cpt.error/1 line on stderr. Standard library only."""
import datetime as dt
import glob
import hashlib
import json
import os
import re
import stat
import sys
import tempfile
import unicodedata

# cpt's conventions and the way to call it (cpt_client.py, next to this one).
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import Cpt, CptError, fail, run, FOUND  # noqa: E402

POLICY = "cpt.action-policy/1"
LEDGER = "cpt.action-ledger/1"
SOURCE = "followups"
MAX_DEF = 1024 * 1024
MAX_MINUTES = 4 * 1024 * 1024
MAX_LEDGER = 32 * 1024 * 1024
MAX_FILES = 500
MAX_BUNDLE = 256 * 1024
MAX_REASON = 500
CPT_TIMEOUT = 60
FORMATS = ("iso", "slash", "month-day", "weekday", "relative")
KEY = re.compile(r"[a-z0-9][a-z0-9_-]{0,31}\Z")
TIME = re.compile(r"\[(\d{1,2}):(\d{2})(?::\d{2})?\]")
DATE = re.compile(r"(\d{4})[-/](\d{1,2})[-/](\d{1,2})")
SEPARATOR = re.compile(r"^\|?\s*:?-{2,}")
WEEKDAYS = "月火水木金土日"
EMPTY = ("", "なし", "-", "ー", "―", "—", "未定", "TBD")


# ---------------------------------------------------------------- reading what is given

def read_bytes(path, limit, what):
    try:
        with open(path, "rb") as f:
            raw = f.read(limit + 1)
    except OSError as e:
        fail(f"{path}: {e}")
    if len(raw) > limit:
        fail(f"{path}: {what} is at most {limit // 1024} KiB")
    return raw


def decode(raw, path, what):
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"{path}: {what} is not UTF-8 ({e.reason} at byte {e.start})")


def load_record(path, want, limit, hint=""):
    text = decode(read_bytes(path, limit, f"a {want} record"), path, f"a {want} record")
    try:
        doc = json.loads(text)
    except json.JSONDecodeError as e:
        fail(f"{path}: not JSON ({e}); expected a {want} record{hint}")
    if not isinstance(doc, dict) or doc.get("schema") != want:
        fail(f"{path}: expected a {want} record{hint}")
    return doc


def load_policy(path):
    """The compartment's cpt.action-policy/1, from the file holding `cpt def show`'s answer."""
    how = f" (cpt def show <c> {POLICY} <name> > file)"
    shown = load_record(path, "cpt.def-show/1", MAX_DEF, how)
    content = shown.get("content")
    if not isinstance(content, dict) or content.get("schema") != POLICY:
        fail(f"{path}: expected a {POLICY} definition{how}")
    return Policy(content, path)


def strings(v, what, path, default):
    if v is None:
        return list(default)
    if not isinstance(v, list) or not all(isinstance(s, str) and s.strip() for s in v):
        fail(f"{path}: {what} is a list of words")
    return [s.strip() for s in v]


class Policy:
    """What the compartment's definition says, checked once here."""

    def __init__(self, d, path):
        self.name = str(d.get("name", ""))
        self.minutes = strings(d.get("minutes"), "minutes", path, [])
        if not self.minutes:
            fail(f"{path}: minutes names at least one glob of minutes files (e.g. \"work/minutes/*.md\")")
        for g in self.minutes:
            parts = g.replace("\\", "/").split("/")
            if os.path.isabs(g) or g.startswith(("/", "~")) or ".." in parts or re.match(r"^[A-Za-z]:", g):
                fail(f"{path}: minutes glob {g!r} is relative to the compartment folder, inside it (no '..', not absolute)")
        soon = d.get("due_soon_days", 3)
        if isinstance(soon, bool) or not isinstance(soon, int) or not 0 <= soon <= 365:
            fail(f"{path}: due_soon_days is a whole number of days, 0 to 365")
        self.soon = soon
        due = d.get("due") or {}
        if not isinstance(due, dict):
            fail(f"{path}: [due] is a table")
        self.formats = strings(due.get("formats"), "due.formats", path, FORMATS)
        for f in self.formats:
            if f not in FORMATS:
                fail(f"{path}: due.formats knows {', '.join(FORMATS)}, not {f!r}")
        relative = due.get("relative") or {}
        if not isinstance(relative, dict) or not all(
            isinstance(k, str) and isinstance(v, int) and not isinstance(v, bool) and 0 <= v <= 366 for k, v in relative.items()
        ):
            fail(f"{path}: due.relative maps a word to the days after the meeting (0 to 366)")
        self.relative = {nfkc(k).strip(): v for k, v in relative.items()}
        owners = d.get("owners") or {}
        if not isinstance(owners, dict):
            fail(f"{path}: [owners] maps a name to the other ways it is written")
        self.honorifics = strings(d.get("honorifics"), "honorifics", path, ["さん", "様", "氏", "くん", "君"])
        self.aliases = {}
        for name, others in owners.items():
            for alias in [name] + strings(others, f"owners.{name}", path, []):
                self.aliases[self.bare(alias)] = nfkc(name).strip()
        self.series = []
        for s in d.get("series") or []:
            if not isinstance(s, dict) or not isinstance(s.get("key"), str) or not KEY.match(s["key"]):
                fail(f"{path}: each [[series]] has a key of lowercase letters, digits, '-' and '_' (at most 32)")
            prefix = s.get("title_prefix")
            if not isinstance(prefix, str) or not prefix.strip():
                fail(f"{path}: series {s['key']!r} has a title_prefix")
            self.series.append((s["key"], nfkc(prefix).strip()))
        close = d.get("close") or {}
        if not isinstance(close, dict) or not isinstance(close.get("minutes", True), bool):
            fail(f"{path}: [close] is a table; close.minutes is true or false")
        self.close_by_minutes = close.get("minutes", True)
        self.close_sections = strings(close.get("sections"), "close.sections", path, ["決定事項", "宿題"])
        self.done_words = [nfkc(w).lower() for w in strings(close.get("done_words"), "close.done_words", path, ["完了", "済み", "対応済", "done"])]
        sections = d.get("sections") or {}
        columns = d.get("columns") or {}
        if not isinstance(sections, dict) or not isinstance(columns, dict):
            fail(f"{path}: [sections] and [columns] are tables")
        self.actions = str(sections.get("actions", "宿題"))
        self.questions = str(sections.get("questions", "未決事項"))
        self.columns = {k: str(columns.get(k, v)) for k, v in (("text", "内容"), ("owner", "担当"), ("due", "期限"), ("time", "根拠の時刻"))}

    def bare(self, name):
        n = re.sub(r"\s+", "", nfkc(name))
        for h in self.honorifics:
            if n.endswith(h) and len(n) > len(h):
                n = n[: -len(h)]
                break
        return n

    def owner(self, written):
        """The owner as the policy names them: honorifics off, aliases to their name."""
        if written is None:
            return None
        names = []
        for part in re.split(r"[、,，/／・]", nfkc(written)):
            part = re.sub(r"（[^）]*）|\([^)]*\)", "", part).strip()
            if part in EMPTY:
                continue
            b = self.bare(part)
            names.append(self.aliases.get(b, b))
        return "、".join(dict.fromkeys(names)) or None

    def series_of(self, title):
        t = nfkc(title or "").lstrip("# ").strip()
        return next((k for k, p in self.series if t.startswith(p)), None)


# ---------------------------------------------------------------- text

def nfkc(s):
    return unicodedata.normalize("NFKC", s)


def norm(s):
    """An item's text as the ledger keeps it: no time citations, spaces collapsed."""
    s = TIME.sub("", s)
    s = re.sub(r"\s+", " ", s).strip()
    return s.rstrip("。．. ").strip()


def match_key(s):
    """What two lines are compared by: the normalized text, no spaces, lower case."""
    return re.sub(r"\s+", "", nfkc(norm(s))).lower()


def time_of(s):
    m = TIME.search(s or "")
    return f"[{int(m.group(1)):02d}:{m.group(2)}]" if m else None


def item_id(meeting, kind, text):
    return hashlib.sha256(f"{match_key(meeting)}\0{kind}\0{match_key(text)}".encode("utf-8")).hexdigest()[:16]


def parse_date(s):
    m = DATE.search(s or "")
    if not m:
        return None
    try:
        return dt.date(int(m.group(1)), int(m.group(2)), int(m.group(3)))
    except ValueError:
        return None


def due_of(written, meeting, policy):
    """The date a 期限 value names, or None (期限不明). Dates without a year, weekdays and
    relative words are counted from the meeting's date; without it they stay unknown."""
    if written is None:
        return None
    s = re.sub(r"\s+", "", nfkc(written))
    s = re.sub(r"(まで|迄|中)$", "", s)
    if s in EMPTY:
        return None
    enabled = set(policy.formats)

    def day(y, m, d):
        try:
            return dt.date(y, m, d)
        except ValueError:
            return None

    if "iso" in enabled and (m := re.match(r"(\d{4})-(\d{1,2})-(\d{1,2})(?!\d)", s)):
        return day(int(m.group(1)), int(m.group(2)), int(m.group(3)))
    if "slash" in enabled and (m := re.match(r"(\d{4})/(\d{1,2})/(\d{1,2})(?!\d)", s)):
        return day(int(m.group(1)), int(m.group(2)), int(m.group(3)))
    if meeting is None:
        return None
    if "month-day" in enabled and (m := re.match(r"(\d{1,2})/(\d{1,2})(?![\d/])", s) or re.match(r"(\d{1,2})月(\d{1,2})日", s)):
        d = day(meeting.year, int(m.group(1)), int(m.group(2)))
        if d is not None and d < meeting:
            d = day(meeting.year + 1, d.month, d.day)
        return d
    if "weekday" in enabled and (m := re.match(r"^(再来週|来週)?の?[(（]?([月火水木金土日])(?:曜日?|[)）])?$", s)):
        if m.group(2) == "日" and not m.group(1) and s == "日":
            return None
        target = WEEKDAYS.index(m.group(2))
        if m.group(1):
            monday = meeting - dt.timedelta(days=meeting.weekday())
            return monday + dt.timedelta(days=(14 if m.group(1) == "再来週" else 7) + target)
        ahead = (target - meeting.weekday()) % 7 or 7
        return meeting + dt.timedelta(days=ahead)
    if "relative" in enabled and s in policy.relative:
        return meeting + dt.timedelta(days=policy.relative[s])
    return None


# ---------------------------------------------------------------- minutes

class Minutes:
    """One minutes file: its title, date and level-2 sections."""

    def __init__(self, rel, text):
        self.rel = rel
        self.lines = text.splitlines()
        self.title = next((l[2:].strip() for l in self.lines if l.startswith("# ")), "")
        heads = [(n, m.group(1).strip()) for n, l in enumerate(self.lines) if (m := re.match(r"^##\s+(.*)$", l))]
        self.span = {}
        for i, (n, title) in enumerate(heads):
            self.span.setdefault(title, (n + 1, heads[i + 1][0] if i + 1 < len(heads) else len(self.lines)))
        first = heads[0][0] if heads else len(self.lines)
        self.date = None
        for l in self.lines[:first]:
            if re.match(r"^\s*[-*]?\s*日時\s*[：:]", l):
                self.date = parse_date(l)
                break
        self.date = self.date or parse_date(self.title) or parse_date(os.path.basename(rel))
        self.meeting = self.title or rel

    def rows(self, section):
        """(line number, raw text, cells or None, header or None) of the list items and
        table data rows of a section."""
        if section not in self.span:
            return []
        a, b = self.span[section]
        out, header = [], None
        for n in range(a, b):
            s = self.lines[n].strip()
            if s.startswith("|"):
                if SEPARATOR.match(s):
                    continue
                cells = [c.strip() for c in re.split(r"(?<!\\)\|", s.strip("|"))]
                if n + 1 < b and SEPARATOR.match(self.lines[n + 1].strip()):
                    header = cells
                    continue
                if all(c in EMPTY for c in cells):
                    continue
                out.append((n + 1, s, cells, header))
            else:
                m = re.match(r"^\s*(?:[-*]|\d+\.)\s+(.*)$", self.lines[n])
                if m and m.group(1).strip() not in EMPTY:
                    out.append((n + 1, m.group(1).strip(), None, None))
        return out


def candidates(m, policy):
    """The items a minutes file carries: its 宿題 rows (actions) and 未決事項 items (questions)."""
    out = []
    cols = policy.columns
    for n, raw, cells, header in m.rows(policy.actions):
        written_owner = written_due = None
        time = None
        if cells is not None:
            at = {}
            if header:
                at = {k: header.index(v) for k, v in cols.items() if v in header}
            if "text" not in at and len(cells) >= 4:
                at = {"text": 0, "owner": 1, "due": 2, "time": 3}
            pick = lambda k: cells[at[k]].replace("\\|", "|") if k in at and at[k] < len(cells) else None  # noqa: E731
            text = pick("text") or cells[0]
            written_owner, written_due = pick("owner"), pick("due")
            time = time_of(pick("time")) or time_of(raw)
        else:
            text, time = raw, time_of(raw)
        text = norm(text)
        if text in EMPTY:
            continue
        out.append({"kind": "action", "text": text, "raw": raw, "owner_written": written_owner, "due_written": written_due, "time": time, "line": n})
    for n, raw, cells, _ in m.rows(policy.questions):
        text = norm(cells[0] if cells else raw)
        if text in EMPTY:
            continue
        out.append({"kind": "question", "text": text, "raw": raw, "owner_written": None, "due_written": None, "time": time_of(raw), "line": n})
    return out


def minutes_files(folder, policy):
    """The files the policy's globs name inside the folder, and those refused: a link on the
    way, a path outside the folder, not a plain file."""
    real_folder = os.path.realpath(folder)
    found, refused = [], []
    seen = set()
    for g in policy.minutes:
        for p in sorted(glob.glob(os.path.join(folder, g), recursive=True)):
            rel = os.path.relpath(p, folder).replace(os.sep, "/")
            if rel in seen:
                continue
            seen.add(rel)
            why = None
            if rel.startswith("../") or rel == "..":
                why = "outside the compartment folder"
            else:
                cur = folder
                for part in rel.split("/"):
                    cur = os.path.join(cur, part)
                    try:
                        st = os.lstat(cur)
                    except OSError as e:
                        why = str(e)
                        break
                    if stat.S_ISLNK(st.st_mode):
                        why = "a link: minutes are read only as plain files in the folder"
                        break
                if why is None:
                    real = os.path.realpath(p)
                    if not (real == real_folder or real.startswith(real_folder + os.sep)):
                        why = "outside the compartment folder"
                    elif not stat.S_ISREG(os.lstat(p).st_mode):
                        why = "not a plain file"
            if why:
                refused.append({"path": rel, "why": why})
            elif os.path.isfile(p):
                found.append(rel)
            if len(found) > MAX_FILES:
                fail(f"the policy's minutes globs name more than {MAX_FILES} files: narrow them")
    return sorted(found), refused


# ---------------------------------------------------------------- the ledger

def check_folder(folder):
    if not folder or not os.path.isabs(folder):
        fail("--folder is the compartment folder, an absolute path")
    if not os.path.isdir(folder):
        fail(f"{folder}: not a folder")
    return os.path.normpath(folder)


def inside(path, folder):
    real, root = os.path.realpath(path), os.path.realpath(folder)
    return real == root or real.startswith(root + os.sep)


def load_ledger(path, folder=None, create=False, today=None):
    """The ledger at `path` (an operator file, never a link, outside the compartment)."""
    if not path or not os.path.isabs(path):
        fail("--ledger is an absolute path")
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        st = None
    except OSError as e:
        fail(f"{path}: {e}")
    if st is None:
        if not create:
            fail(f"{path}: no ledger yet (run scan first)")
        if not os.path.isdir(os.path.dirname(path)):
            fail(f"{path}: its folder does not exist")
        led = {"schema": LEDGER, "folder": folder, "created": today, "items": [], "scans": [], "followups": [], "events": []}
    else:
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
            fail(f"{path}: the ledger is a plain file, not a link")
        led = load_record(path, LEDGER, MAX_LEDGER)
        for k in ("items", "scans", "followups", "events"):
            if not isinstance(led.setdefault(k, []), list):
                fail(f"{path}: {k} is a list")
        if folder is not None and led.get("folder") != folder:
            fail(f"{path}: this ledger is the one of {led.get('folder')!r}, not {folder!r}: keep one ledger per compartment")
    recorded = led.get("folder")
    if isinstance(recorded, str) and recorded and inside(path, recorded):
        fail(f"{path}: the ledger is inside the compartment folder; keep it outside, where sessions cannot write")
    return led


def save_ledger(path, led):
    data = (json.dumps(led, ensure_ascii=False, indent=1, sort_keys=True) + "\n").encode("utf-8")
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".actions-ledger-")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        if os.path.exists(path):
            os.chmod(tmp, stat.S_IMODE(os.stat(path).st_mode))
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def short(item_id_):
    return item_id_[:8]


def date_or_none(s):
    return dt.date.fromisoformat(s) if isinstance(s, str) and s else None


# ---------------------------------------------------------------- scan

def scan(cpt, folder, policy, ledger_path, today):
    del cpt  # scan reads only the files it is given; cpt is named for one way of calling both
    folder = check_folder(folder)
    led = load_ledger(ledger_path, folder, create=True, today=today.isoformat())
    files, refused = minutes_files(folder, policy)
    by_id = {i["id"]: i for i in led["items"] if isinstance(i, dict) and "id" in i}
    t = today.isoformat()
    parsed, report_files = [], []
    for rel in files:
        raw = read_bytes(os.path.join(folder, rel), MAX_MINUTES, "a minutes file")
        m = Minutes(rel, decode(raw, rel, "a minutes file"))
        m.sha256 = hashlib.sha256(raw).hexdigest()
        parsed.append(m)
    # Earlier meetings first: a later line can close or carry an earlier item.
    parsed.sort(key=lambda m: (m.date or dt.date.min, m.rel))

    def refers(item, text, section):
        k = match_key(text)
        if short(item["id"]) in text.lower():
            return True
        # The item's text without its notes in parentheses: 「開始日（…）」 is named by 「開始日」.
        key = match_key(re.sub(r"（[^）]*）|\([^)]*\)", "", nfkc(item["text"])))
        if len(key) < 3 or key not in k:
            return False
        return section != policy.actions or any(w in nfkc(text).lower() for w in policy.done_words)

    added, closed, carried, changed = [], [], [], False
    ids_in = {}
    for m in parsed:
        n_items = dups = 0
        ids_in.setdefault(m.rel, set())
        series = policy.series_of(m.title)
        for c in candidates(m, policy):
            # A 宿題 row saying an earlier item is done reports it; it is no new item.
            if c["kind"] == "action" and any(w in nfkc(c["raw"]).lower() for w in policy.done_words):
                if any(refers(i, c["raw"], policy.actions) for i in by_id.values() if earlier(i, m)):
                    continue
            iid = item_id(m.meeting, c["kind"], c["text"])
            ids_in[m.rel].add(iid)
            n_items += 1
            if iid in by_id:
                if by_id[iid]["source"] != m.rel:
                    dups += 1
                continue
            due = due_of(c["due_written"], m.date, policy)
            item = {
                "id": iid,
                "kind": c["kind"],
                "text": c["text"],
                "owner": policy.owner(c["owner_written"]),
                "owner_written": c["owner_written"],
                "due": due.isoformat() if due else None,
                "due_written": c["due_written"],
                "time": c["time"],
                "meeting": {"title": m.title, "date": m.date.isoformat() if m.date else None},
                "series": series,
                "source": m.rel,
                "line": c["line"],
                "first_seen": t,
                "status": "open",
                "closed": None,
                "carried_from": None,
                "carried_to": None,
                "in_source": True,
                "history": [{"at": t, "event": "added", "source": m.rel, "line": c["line"]}],
            }
            # The same open action written again at a later meeting of the series: carried over.
            if c["kind"] == "action":
                prior = [i for i in by_id.values() if i["kind"] == "action" and i["status"] == "open" and not i.get("carried_to")
                         and i.get("series") == series and earlier(i, m) and match_key(i["text"]) == match_key(c["text"])]
                if prior:
                    p = prior[-1]
                    p["carried_to"], item["carried_from"] = iid, p["id"]
                    p["history"].append({"at": t, "event": "carried", "to": iid, "source": m.rel})
                    carried.append({"from": p["id"], "to": iid})
            led["items"].append(item)
            by_id[iid] = item
            added.append(iid)
            changed = True
        report_files.append({"path": m.rel, "sha256": m.sha256, "meeting": m.title or None,
                             "date": m.date.isoformat() if m.date else None, "series": series, "items": n_items, "duplicates": dups})
    # Items whose minutes were read this time but no longer carry them.
    for i in by_id.values():
        if i["source"] in ids_in:
            now_in = i["id"] in ids_in[i["source"]]
            if bool(i.get("in_source", True)) != now_in:
                i["in_source"] = now_in
                i["history"].append({"at": t, "event": "in-source" if now_in else "left-source", "source": i["source"]})
                changed = True
    # Closing by the policy's rule: a later meeting's line in a close section naming the item.
    if policy.close_by_minutes:
        for m in parsed:
            for section in policy.close_sections:
                for n, raw, _, _ in m.rows(section):
                    for i in by_id.values():
                        if i["status"] != "open" or not earlier(i, m) or not refers(i, raw, section):
                            continue
                        i["status"] = "closed"
                        i["closed"] = {"by": "minutes", "at": t, "source": m.rel, "line": n, "section": section,
                                       "time": time_of(raw), "meeting_date": m.date.isoformat() if m.date else None}
                        i["history"].append({"at": t, "event": "closed", "by": "minutes", "source": m.rel, "line": n})
                        closed.append({"id": i["id"], "by": "minutes", "source": m.rel, "line": n})
                        changed = True
    if changed:
        led["scans"].append({"at": t, "files": [{"path": f["path"], "sha256": f["sha256"]} for f in report_files],
                             "added": added, "closed": [c["id"] for c in closed]})
        save_ledger(ledger_path, led)
    report = {
        "schema": "cpt.action-scan/1",
        "folder": folder,
        "policy": policy.name,
        "today": t,
        "files": report_files,
        "refused": refused,
        "added": added,
        "closed": closed,
        "carried": carried,
        "changed": changed,
        "counts": {
            "open": sum(1 for i in by_id.values() if i["status"] == "open"),
            "closed": sum(1 for i in by_id.values() if i["status"] == "closed"),
        },
    }
    print(json.dumps(report, ensure_ascii=False))
    return FOUND if refused else 0


def earlier(item, m):
    """Whether the item comes from a meeting before minutes `m` (both dates known)."""
    d = date_or_none((item.get("meeting") or {}).get("date"))
    return d is not None and m.date is not None and d < m.date


# ---------------------------------------------------------------- followup

GROUPS = [
    ("overdue", "期限切れ"),
    ("due_soon", "期限間近"),
    ("open", "未完了（期限まで余裕あり）"),
    ("unknown_due", "期限不明"),
    ("questions", "未決事項"),
    ("closed", "前回の追跡から完了したもの"),
]


def cell(s):
    return (s or "").replace("|", "\\|").replace("\n", " ") or "—"


def group_items(led, series, policy, today):
    items = [i for i in led["items"] if isinstance(i, dict) and i.get("series") == series]
    reported = set()
    for f in led["followups"]:
        if f.get("series") == series:
            reported.update(f.get("closed_reported") or [])
    g = {k: [] for k, _ in GROUPS}
    soon = today + dt.timedelta(days=policy.soon)
    for i in items:
        if i["status"] == "closed":
            if i["id"] not in reported:
                g["closed"].append(i)
            continue
        if i.get("carried_to"):
            continue  # the later item stands for it
        if i["kind"] == "question":
            g["questions"].append(i)
            continue
        due = date_or_none(i.get("due"))
        if due is None:
            g["unknown_due"].append(i)
        elif due < today:
            g["overdue"].append(i)
        elif due <= soon:
            g["due_soon"].append(i)
        else:
            g["open"].append(i)
    order = lambda i: (i.get("due") or "9999", (i.get("meeting") or {}).get("date") or "", i["source"], i["line"])  # noqa: E731
    for k in g:
        g[k].sort(key=order)
    return g


def bundle(compartment, series, prefix, policy, today, groups, previous):
    lines = [
        f"# 宿題の追跡：{series}（{today.isoformat()} 時点）",
        "",
        f"- コンパートメント：{compartment}",
        f"- シリーズ：{series}（件名が「{prefix}」で始まる会議）",
        f"- 基準日：{today.isoformat()}（期限まで {policy.soon} 日以内を「期限間近」とする）",
        f"- 前回の追跡：{previous or 'なし'}",
        "- この束は actions-ledger が台帳から機械的に作ったもの。完了と書いてよいのは「前回の追跡から完了したもの」の項目だけ。",
        "",
    ]
    for key, heading in GROUPS:
        rows = groups[key]
        lines.append(f"## {heading}")
        lines.append("")
        if not rows:
            lines += ["なし", ""]
            continue
        if key == "closed":
            lines += ["| ID | 内容 | 担当 | 出典 | 根拠の時刻 | 完了の根拠 |", "|---|---|---|---|---|---|"]
            for i in rows:
                c = i.get("closed") or {}
                if c.get("by") == "person":
                    why = f"人の印（{c.get('at')}）：{c.get('reason', '')}"
                else:
                    why = f"{c.get('source')} {c.get('line')}行目 {c.get('time') or ''}".strip()
                lines.append(f"| #{short(i['id'])} | {cell(i['text'])} | {cell(i.get('owner'))} | {cell(i['source'])} | {cell(i.get('time'))} | {cell(why)} |")
        elif key == "questions":
            lines += ["| ID | 内容 | 会議の日 | 出典 | 根拠の時刻 |", "|---|---|---|---|---|"]
            for i in rows:
                lines.append(f"| #{short(i['id'])} | {cell(i['text'])}{note(i)} | {cell((i.get('meeting') or {}).get('date'))} | {cell(i['source'])} | {cell(i.get('time'))} |")
        else:
            lines += ["| ID | 内容 | 担当 | 期限 | 出典 | 根拠の時刻 |", "|---|---|---|---|---|---|"]
            for i in rows:
                due = i.get("due") or f"期限不明（{i.get('due_written') or '記載なし'}）"
                lines.append(f"| #{short(i['id'])} | {cell(i['text'])}{note(i)} | {cell(i.get('owner') or '担当不明')} | {cell(due)} | {cell(i['source'])} | {cell(i.get('time'))} |")
        lines.append("")
    return "\n".join(lines)


def note(i):
    marks = []
    if i.get("carried_from"):
        marks.append(f"前回から持ち越し #{short(i['carried_from'])}")
    if not i.get("in_source", True):
        marks.append("【要確認】議事メモから消えた")
    return f"（{'、'.join(marks)}）" if marks else ""


def followup(cpt, folder, compartment, policy, ledger_path, series, today):
    folder = check_folder(folder)
    if not cpt or not os.path.isabs(cpt):
        fail("<cpt> is the cpt executable, an absolute path")
    if not compartment or any(ord(ch) < 32 for ch in compartment):
        fail("--compartment names the compartment")
    prefix = next((p for k, p in policy.series if k == series), None)
    if prefix is None:
        fail(f"series {series!r} is not in the policy ({', '.join(k for k, _ in policy.series) or 'none'})")
    led = load_ledger(ledger_path, folder)
    name = f"{series}-{today.strftime('%Y%m%d')}.md"

    def answer(status, code, **more):
        out = {"schema": "cpt.action-followup/1", "status": status, "series": series, "compartment": compartment, "name": name}
        out.update(more)
        print(json.dumps(out, ensure_ascii=False))
        return code

    done = next((f for f in led["followups"] if f.get("series") == series and f.get("name") == name), None)
    if done:
        return answer("already-recorded", 0, path=done.get("path"), sha256=done.get("sha256"), counts=done.get("counts"), items=done.get("items"))
    groups = group_items(led, series, policy, today)
    counts = {k: len(v) for k, v in groups.items()}
    listed = [i["id"] for k, _ in GROUPS for i in groups[k]]
    if not listed:
        return answer("nothing", 0, path=None, sha256=None, counts=counts, items=[])
    previous = max((f.get("name") for f in led["followups"] if f.get("series") == series and f.get("name")), default=None)
    text = bundle(compartment, series, prefix, policy, today, groups, previous)
    data = text.encode("utf-8")
    if len(data) > MAX_BUNDLE:
        fail(f"the bundle is {len(data)} bytes, more than cpt intake put takes ({MAX_BUNDLE}): close or narrow items first")
    sha = hashlib.sha256(data).hexdigest()
    status, path = "put", None
    try:
        client = Cpt(cpt, cwd=folder)
        where = client.call(["which", "."], "cpt.which/1", timeout=CPT_TIMEOUT).value
        if where.get("compartment") != compartment or os.path.realpath(where.get("label_dir") or "/") != os.path.realpath(folder):
            fail("--folder must be the folder of --compartment", "usage")
        with tempfile.TemporaryDirectory() as tmp:
            item = os.path.join(tmp, "bundle.md")
            with open(item, "xb") as f:
                f.write(data)
            a = client.call(["intake", "put", compartment, SOURCE, "--name", name, "--file", item], "cpt.intake-put/1", timeout=CPT_TIMEOUT)
        path = a.value.get("path")
    except CptError as e:
        if "is already there" in e.message:
            path = os.path.join(os.path.realpath(folder), "inbox", SOURCE, name)
            if (os.path.realpath(path) != path or not os.path.isfile(path)
                    or read_bytes(path, MAX_BUNDLE, "follow-up") != data):
                return answer("refused", FOUND, reason="existing follow-up differs", counts=counts, items=listed)
            status = "already-there"
        elif e.kind in ("spawn", "protocol", "timeout", "usage", "audit_log"):
            raise
        else:
            return answer("refused", FOUND, reason=f"{e.message} ({e.kind})", counts=counts, items=listed)
    # The put held: record it, so the next follow-up reports only what closed after it.
    led["followups"].append({"series": series, "name": name, "at": today.isoformat(), "path": path, "sha256": sha,
                             "status": status, "counts": counts, "items": listed, "closed_reported": [i["id"] for i in groups["closed"]]})
    save_ledger(ledger_path, led)
    return answer(status, 0, path=path, sha256=sha, counts=counts, items=listed)


# ---------------------------------------------------------------- close

def close(ledger_path, wanted, reason, by, today):
    if not reason or len(reason) > MAX_REASON or any(ord(ch) < 32 for ch in reason):
        fail(f"--reason is one line of at most {MAX_REASON} characters")
    if by is not None and (not by.strip() or len(by) > 100 or any(ord(ch) < 32 for ch in by)):
        fail("--by is a name of at most 100 characters")
    led = load_ledger(ledger_path)
    w = (wanted or "").lstrip("#").lower()
    if len(w) < 6 or not re.fullmatch(r"[0-9a-f]+", w):
        fail("<id> is an item's id (at least its first 6 characters, as #xxxxxxxx in the bundle)")
    found = [i for i in led["items"] if isinstance(i, dict) and str(i.get("id", "")).startswith(w)]
    if len(found) != 1:
        fail(f"{wanted}: {'no item' if not found else 'more than one item'} has this id", "not_found" if not found else "usage")
    i, t = found[0], today.isoformat()

    def answer(status, code):
        print(json.dumps({"schema": "cpt.action-close/1", "status": status, "id": i["id"], "text": i["text"], "closed": i.get("closed")}, ensure_ascii=False))
        return code

    if i["status"] == "closed":
        return answer("already-closed", FOUND)
    i["status"] = "closed"
    i["closed"] = {"by": "person", "who": by, "at": t, "reason": reason}
    i["history"].append({"at": t, "event": "closed", "by": "person", "who": by, "reason": reason})
    led["events"].append({"at": t, "event": "close", "id": i["id"], "by": "person", "who": by, "reason": reason})
    save_ledger(ledger_path, led)
    return answer("closed", 0)


# ---------------------------------------------------------------- arguments

def options(argv, known):
    """Positional words and --options (each takes one value) of argv."""
    words, opts = [], {}
    it = iter(argv)
    for a in it:
        if a.startswith("--"):
            k = a[2:]
            if k not in known:
                fail(f"unknown argument {a!r}", "usage")
            v = next(it, None)
            if v is None:
                fail(f"{a} needs a value", "usage")
            opts[k] = v
        else:
            words.append(a)
    return words, opts


def today_of(opts):
    if "today" not in opts:
        return dt.date.today()
    try:
        return dt.date.fromisoformat(opts["today"])
    except ValueError:
        fail("--today is a date, YYYY-MM-DD", "usage")


USAGE = __doc__.split("\n\n")[1]


def main(argv):
    if not argv:
        fail(USAGE, "usage")
    cmd, rest = argv[0], argv[1:]
    if cmd == "scan":
        words, o = options(rest, {"folder", "policy", "ledger", "today"})
        if len(words) != 1 or not {"folder", "policy", "ledger"} <= o.keys():
            fail(USAGE, "usage")
        return scan(words[0], o["folder"], load_policy(o["policy"]), o["ledger"], today_of(o))
    if cmd == "followup":
        words, o = options(rest, {"folder", "compartment", "policy", "ledger", "series", "today"})
        if len(words) != 1 or not {"folder", "compartment", "policy", "ledger", "series"} <= o.keys():
            fail(USAGE, "usage")
        return followup(words[0], o["folder"], o["compartment"], load_policy(o["policy"]), o["ledger"], o["series"], today_of(o))
    if cmd == "close":
        words, o = options(rest, {"reason", "by", "today"})
        if len(words) != 2 or "reason" not in o:
            fail(USAGE, "usage")
        return close(words[0], words[1], o["reason"], o.get("by"), today_of(o))
    fail(USAGE, "usage")


if __name__ == "__main__":
    run(main, sys.argv[1:])
