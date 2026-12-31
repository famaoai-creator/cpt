#!/usr/bin/env python3
"""Check a compartment's decisions against what its files say (cpt.decision-conformance/1).

Usage: decision-conform.py /absolute/path/to/cpt /path/to/compartment <probes>
           [--markdown <file>] [--lock <file>] [--publish]

<probes> names the compartment's cpt.decision-probes/1 definition. The decisions come from
`cpt decisions list <case>` (cpt.decisions/1) and the probes from `cpt def show`; the only
files read directly are the ones the probes name, inside the compartment's folder. It reads,
and never records anything in the ledger: changing a decision stays with `cpt decisions`.

Exit 0: no conflict and nothing stale; 1: a conflict or a stale observation (the JSON is
still printed); 2: an error (cpt_client's conventions).
"""
import datetime as dt
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from cpt_client import FOUND, Cpt, CptError, run  # noqa: E402

try:
    import tomllib
except ImportError:  # Python before 3.11: TOML probes are refused, the rest still runs.
    tomllib = None

SCHEMA = "cpt.decision-conformance/1"
LOCK_SCHEMA = "cpt.decision-lock/1"
PROBES = "cpt.decision-probes/1"
SOURCE = "conformance"
MAX_ANSWER = 16 * 1024 * 1024
MAX_PROBES = 200
MAX_FILE = 1024 * 1024
# Python's re has no time limit: a short pattern over a bounded file keeps a run bounded.
MAX_PATTERN = 512
MAX_PATH = 1024
MAX_LITERAL = 4096
# cpt keeps a decided value of at most 16 KiB (src/ledger.rs VALUE_LIMIT): a bigger
# observation cannot equal one, and is shown by its hash only.
MAX_VALUE = 16 * 1024
MAX_INTAKE = 256 * 1024
CELL = 80
CASE_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}\Z")
ISSUE_ID = re.compile(r"I-[0-9]{1,16}\Z")
CAPTURES = ("string", "number", "boolean", "json", "list", "count", "exists")
EXTRACTORS = ("json_pointer", "toml_key", "regex", "literal")
# What each extractor can turn into a value, and its default.
ALLOWED = {
    "json_pointer": (CAPTURES, "json"),
    "toml_key": (CAPTURES, "json"),
    "regex": (CAPTURES, "string"),
    "literal": (("exists", "count"), "exists"),
}
VERDICTS = ("match", "conflict", "stale", "unprobed", "open")
USAGE = "usage: decision-conform.py /absolute/path/to/cpt /path/to/compartment <probes> [--markdown <file>] [--lock <file>] [--publish]"


class Unseen(Exception):
    """The probe could not observe a value (the check is unprobed, with this reason)."""


def canonical(v):
    """A value as cpt's JSON compares it: an integral float is the integer (30.0 == 30)."""
    if isinstance(v, float):
        if not math.isfinite(v):
            raise Unseen("not a finite number")
        return int(v) if v.is_integer() else v
    if isinstance(v, list):
        return [canonical(x) for x in v]
    if isinstance(v, dict):
        return {k: canonical(x) for k, x in v.items()}
    return v


def dumps(v):
    return json.dumps(v, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


# ---- the definition ----


def text_field(probe, key, at, limit):
    v = probe.get(key)
    if not isinstance(v, str) or not v or len(v) > limit or any(ord(c) < 32 for c in v):
        raise ValueError(f"{at}: {key} is one non-empty line of at most {limit} characters")
    return v


def compile_pattern(pattern, flags, at, key):
    if len(pattern) > MAX_PATTERN:
        raise ValueError(f"{at}: {key} is at most {MAX_PATTERN} characters")
    bits = 0
    for f in flags:
        bits |= {"i": re.IGNORECASE, "m": re.MULTILINE, "s": re.DOTALL}[f]
    try:
        return re.compile(pattern, bits)
    except re.error as e:
        raise ValueError(f"{at}: {key} is not a regular expression ({e})") from None


def relative_file(v, at):
    """A probe's file: a plain path inside the compartment's folder."""
    if not isinstance(v, str) or not v or len(v) > MAX_PATH or any(ord(c) < 32 for c in v):
        raise ValueError(f"{at}: file is a path of 1 to {MAX_PATH} characters")
    if v.startswith("/") or "\\" in v or (len(v) > 1 and v[1] == ":"):
        raise ValueError(f"{at}: file {v!r} must be relative to the compartment's folder")
    parts = v.split("/")
    for p in parts:
        if p in ("", ".", ".."):
            raise ValueError(f"{at}: file {v!r} is a plain relative path (no '..', '.' or empty parts)")
        # cpt's own markers, version control and .env files live in dot-folders: never read.
        if p.startswith("."):
            raise ValueError(f"{at}: file {v!r}: a hidden file or folder ({p}) is not read")
    return parts


def probes_of(content):
    """The checked probes of a cpt.decision-probes/1 definition's content."""
    case = content.get("case")
    if not isinstance(case, str) or not CASE_ID.match(case):
        raise ValueError("case is the ledger's case id (letters, digits, _ and -, up to 128)")
    raw = content.get("probe", [])
    if not isinstance(raw, list) or not all(isinstance(p, dict) for p in raw):
        raise ValueError("probe is an array of tables ([[probe]])")
    if len(raw) > MAX_PROBES:
        raise ValueError(f"at most {MAX_PROBES} probes in one definition (this has {len(raw)}): split the case's probes")
    probes = []
    for n, p in enumerate(raw, 1):
        at = f"probe {n}"
        issue = p.get("issue")
        if not isinstance(issue, str) or not ISSUE_ID.match(issue):
            raise ValueError(f"{at}: issue is the ledger's issue id (I-0001)")
        given = [k for k in EXTRACTORS if k in p]
        if len(given) != 1:
            raise ValueError(f"{at}: give exactly one of {', '.join(EXTRACTORS)}")
        kind = given[0]
        allowed, default = ALLOWED[kind]
        capture = p.get("capture", default)
        if capture not in allowed:
            raise ValueError(f"{at}: capture of {kind} is one of {', '.join(allowed)}")
        flags = p.get("flags", "")
        if not isinstance(flags, str) or len(flags) > 3 or set(flags) - set("ims"):
            raise ValueError(f"{at}: flags are some of i, m, s")
        probe = {"n": n, "issue": issue, "file": p.get("file"), "parts": relative_file(p.get("file"), at), "extract": kind, "capture": capture}
        if kind == "regex":
            probe["regex"] = compile_pattern(text_field(p, "regex", at, MAX_PATTERN), flags, at, "regex")
            groups = probe["regex"].groups
            if capture in ("exists", "count") and groups > 1 or capture not in ("exists", "count") and groups != 1:
                raise ValueError(f"{at}: the regex has exactly one capture group (none needed for exists and count)")
        elif kind == "literal":
            probe["literal"] = text_field(p, "literal", at, MAX_LITERAL)
        elif kind == "json_pointer":
            v = p["json_pointer"]
            if not isinstance(v, str) or len(v) > MAX_PATH or (v and not v.startswith("/")):
                raise ValueError(f"{at}: json_pointer is an RFC 6901 pointer (\"/a/0/b\", or \"\" for the whole document)")
            probe["path"] = [s.replace("~1", "/").replace("~0", "~") for s in v.split("/")[1:]]
        else:
            probe["path"] = text_field(p, "toml_key", at, MAX_PATH).split(".")
            if tomllib is None:
                raise ValueError(f"{at}: toml_key needs Python 3.11 or later (tomllib)")
        if "stale_if" in p:
            probe["stale_if"] = compile_pattern(text_field(p, "stale_if", at, MAX_PATTERN), flags, at, "stale_if")
        if "note" in p:
            probe["note"] = text_field(p, "note", at, 500)
        probes.append(probe)
    comparators = {}
    raw = content.get("comparator", {})
    if not isinstance(raw, dict):
        raise ValueError("comparator is a table of issues ([comparator.\"I-0001\"])")
    for issue, c in raw.items():
        if not ISSUE_ID.match(issue) or not isinstance(c, dict) or set(c) - {"ignore_case", "same"}:
            raise ValueError(f"comparator {issue!r}: an issue id with ignore_case and same")
        ignore = c.get("ignore_case", False)
        same = c.get("same", [])
        if not isinstance(ignore, bool) or not isinstance(same, list) or not all(
            isinstance(g, list) and len(g) >= 2 and all(isinstance(x, str) for x in g) for g in same
        ):
            raise ValueError(f"comparator {issue!r}: ignore_case is true or false; same is a list of lists of two or more strings")
        fold = (lambda s: s.casefold()) if ignore else (lambda s: s)
        comparators[issue] = (fold, {fold(x): fold(g[0]) for g in same for x in g})
    return case, probes, comparators


def normal(v, comparator):
    """A value under the issue's comparator: spellings it says are the same become one."""
    if comparator is None:
        return v
    fold, same = comparator
    if isinstance(v, str):
        return same.get(fold(v), fold(v))
    if isinstance(v, list):
        return [normal(x, comparator) for x in v]
    if isinstance(v, dict):
        return {k: normal(x, comparator) for k, x in v.items()}
    return v


# ---- reading the implementation ----


class Folder:
    """The compartment's folder; reads each probed file once, refusing links and big files."""

    def __init__(self, root):
        self.root = root
        self.cache = {}

    def read(self, parts):
        key = "/".join(parts)
        if key not in self.cache:
            self.cache[key] = self._read(parts, key)
        return self.cache[key]

    def _read(self, parts, key):
        here = self.root
        for i, part in enumerate(parts):
            here = here / part
            try:
                st = os.lstat(here)
            except FileNotFoundError:
                return None
            except OSError as e:
                raise ValueError(f"{key}: {e.strerror}") from None
            if stat.S_ISLNK(st.st_mode):
                raise ValueError(f"{key}: {here.relative_to(self.root)} is a link: a probe reads only the compartment's own files")
            last = i == len(parts) - 1
            if not last and not stat.S_ISDIR(st.st_mode):
                return None
            if last and not stat.S_ISREG(st.st_mode):
                raise ValueError(f"{key}: not a regular file")
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
        try:
            fd = os.open(here, flags)
        except OSError as e:
            raise ValueError(f"{key}: {e.strerror}") from None
        with os.fdopen(fd, "rb") as f:
            raw = f.read(MAX_FILE + 1)
        if len(raw) > MAX_FILE:
            raise ValueError(f"{key}: a probed file is at most {MAX_FILE // 1024} KiB")
        try:
            return raw.decode("utf-8")
        except UnicodeDecodeError as e:
            raise ValueError(f"{key}: not UTF-8 ({e.reason} at byte {e.start})") from None


def plain(v):
    """TOML's dates and times as their text, so the value is JSON."""
    if isinstance(v, (dt.datetime, dt.date, dt.time)):
        return v.isoformat()
    if isinstance(v, list):
        return [plain(x) for x in v]
    if isinstance(v, dict):
        return {k: plain(x) for k, x in v.items()}
    return v


def walk(doc, path):
    """The value at `path` in a parsed document, or Unseen."""
    for seg in path:
        if isinstance(doc, dict) and seg in doc:
            doc = doc[seg]
        elif isinstance(doc, list) and seg.isdigit() and (seg == "0" or not seg.startswith("0")) and int(seg) < len(doc):
            doc = doc[int(seg)]
        else:
            raise Unseen("no such key")
    return doc


def as_capture(v, capture):
    """A found document value as the probe's capture kind."""
    if capture == "json":
        return v
    if capture == "string" and isinstance(v, str):
        return v
    if capture == "number" and isinstance(v, (int, float)) and not isinstance(v, bool):
        return v
    if capture == "boolean" and isinstance(v, bool):
        return v
    if capture == "list" and isinstance(v, list):
        return v
    if capture == "count" and isinstance(v, (list, dict)):
        return len(v)
    raise Unseen(f"the value is not a {capture}")


def parse_capture(text, capture):
    """A regex capture's text as the probe's capture kind."""
    if capture == "string":
        return text
    if capture == "number":
        t = text.strip().replace("_", "")
        try:
            return int(t)
        except ValueError:
            try:
                return float(t)
            except ValueError:
                raise Unseen(f"{text[:CELL]!r} is not a number") from None
    if capture == "boolean":
        if text.strip().lower() in ("true", "false"):
            return text.strip().lower() == "true"
        raise Unseen(f"{text[:CELL]!r} is not true or false")
    try:
        return json.loads(text)
    except (ValueError, RecursionError):
        raise Unseen("the capture is not JSON") from None


def line_of(text, at):
    return text.count("\n", 0, at) + 1


def observe(probe, text):
    """(value, line) the probe sees in the file's text (None when the file is missing)."""
    capture = probe["capture"]
    kind = probe["extract"]
    if text is None:
        if capture == "exists":
            return False, None
        if capture == "count":
            return 0, None
        raise Unseen("the file is missing")
    if kind == "literal":
        found = text.find(probe["literal"])
        if capture == "exists":
            return found >= 0, line_of(text, found) if found >= 0 else None
        return text.count(probe["literal"]), line_of(text, found) if found >= 0 else None
    if kind == "regex":
        matches = probe["regex"].finditer(text)
        if capture == "count":
            n, first = 0, None
            for m in matches:
                n += 1
                first = first or m
            return n, line_of(text, first.start()) if first else None
        if capture == "list":
            seen = [m for m in matches]
            if not seen:
                raise Unseen("the regex does not match")
            return [m.group(1) for m in seen], line_of(text, seen[0].start())
        m = next(matches, None)
        if capture == "exists":
            return m is not None, line_of(text, m.start()) if m else None
        if m is None:
            raise Unseen("the regex does not match")
        if m.group(1) is None:
            raise Unseen("the capture group took no part in the match")
        return parse_capture(m.group(1), capture), line_of(text, m.start(1))
    try:
        if kind == "json_pointer":
            doc = json.loads(text)
        else:
            doc = plain(tomllib.loads(text))
    except (ValueError, RecursionError) as e:
        raise Unseen(f"the file is not {'JSON' if kind == 'json_pointer' else 'TOML'}: {str(e)[:CELL]}") from None
    try:
        v = walk(doc, probe["path"])
    except Unseen:
        if capture == "exists":
            return False, None
        raise
    if capture == "exists":
        return True, None
    return as_capture(v, capture), None


# ---- the check ----


def check(items, probes, comparators, folder):
    """One check per probe, and one for each issue no probe names."""
    by_issue = {i["issue"]: i for i in items}
    unknown = sorted({p["issue"] for p in probes} - set(by_issue))
    if unknown:
        raise ValueError(f"the probes name issues the case does not list (withdrawn, or a wrong id): {', '.join(unknown)}")
    checks = []
    for p in probes:
        item = by_issue[p["issue"]]
        c = {
            "issue": p["issue"],
            "title": item.get("title"),
            "state": item.get("state"),
            "probe": p["n"],
            "file": p["file"],
            "extract": p["extract"],
            "capture": p["capture"],
        }
        if "note" in p:
            c["note"] = p["note"]
        decided = item.get("state") == "decided"
        if decided:
            c["event"] = item.get("event")
            c["decided"] = item.get("value")
        text = folder.read(p["parts"])
        try:
            observed, line = observe(p, text)
            observed = canonical(plain(observed))
        except Unseen as e:
            c.update(verdict="open" if not decided else "unprobed", why=str(e))
            checks.append(c)
            continue
        size = len(dumps(observed).encode("utf-8"))
        if size > MAX_VALUE:
            c["observed_sha256"] = hashlib.sha256(dumps(observed).encode("utf-8")).hexdigest()
            c["observed_bytes"] = size
        else:
            c["observed"] = observed
        if line is not None:
            c["line"] = line
        if not decided:
            c.update(verdict="open", why=f"no decision stands ({item.get('state')})")
        elif text is not None and "stale_if" in p and p["stale_if"].search(text):
            c.update(verdict="stale", why="the file matches stale_if: it rests on what was decided before")
        else:
            comparator = comparators.get(p["issue"])
            want = normal(canonical(item.get("value")), comparator)
            same = size <= MAX_VALUE and dumps(want) == dumps(normal(observed, comparator))
            c.update(verdict="match" if same else "conflict", why="the file says what was decided" if same else "the file says otherwise")
        checks.append(c)
    probed = {p["issue"] for p in probes}
    for item in items:
        if item["issue"] in probed:
            continue
        c = {"issue": item["issue"], "title": item.get("title"), "state": item.get("state")}
        if item.get("state") == "decided":
            c.update(event=item.get("event"), decided=item.get("value"), verdict="unprobed", why="no probe names this issue")
        else:
            c.update(verdict="open", why=f"no decision stands ({item.get('state')})")
        checks.append(c)
    return checks


def tally(checks):
    return {v: sum(c["verdict"] == v for c in checks) for v in VERDICTS}


# ---- outputs ----


def cell(v):
    t = v if isinstance(v, str) else dumps(v)
    t = t.replace("\\", "\\\\").replace("|", "\\|").replace("\n", " ").replace("\r", " ")
    return t if len(t) <= CELL else t[: CELL - 1] + "…"


def markdown(out):
    t = out["tally"]
    lines = [
        f"# 決定と実装の照合：{out['case']}",
        "",
        f"- コンパートメント：{out['compartment']}",
        f"- 定義：{out['definition']['name']}（sha256 {out['definition']['sha256'][:12]}）",
        f"- 照合した時刻：{dt.datetime.fromtimestamp(out['checked_at_unix'], dt.timezone.utc).strftime('%Y-%m-%d %H:%M UTC')}",
        f"- 一致 {t['match']}・食い違い {t['conflict']}・古い根拠 {t['stale']}・未照合 {t['unprobed']}・未決 {t['open']}",
        "",
        "| 課題 | 題 | 判定 | 決定の値 | 実装の値 | 場所 | 理由 |",
        "|---|---|---|---|---|---|---|",
    ]
    for c in out["checks"]:
        where = ""
        if c.get("file"):
            where = c["file"] + (f":{c['line']}" if c.get("line") else "")
        seen = c["observed"] if "observed" in c else (f"sha256 {c['observed_sha256'][:12]}" if "observed_sha256" in c else "")
        decided = c["decided"] if "decided" in c else ""
        lines.append(
            f"| {cell(c['issue'])} | {cell(c.get('title') or '')} | {c['verdict']} | {cell(decided) if decided != '' else ''} | "
            f"{cell(seen) if seen != '' else ''} | {cell(where)} | {cell(c['why'])} |"
        )
    lines += [
        "",
        "判定：match＝決定どおり、conflict＝実装が決定と違う、stale＝実装が古い根拠を引いている、"
        "unprobed＝決定はあるが照合できていない、open＝決定がまだ無い。",
        "",
    ]
    return "\n".join(lines)


def lock(out, items):
    decided = [i for i in items if i.get("state") == "decided"]
    return {
        "schema": LOCK_SCHEMA,
        "compartment": out["compartment"],
        "case": out["case"],
        "generated_at_unix": out["checked_at_unix"],
        "definition": out["definition"],
        "decisions": [
            {"issue": i["issue"], "event": i.get("event"), "value_sha256": hashlib.sha256(dumps(canonical(i.get("value"))).encode("utf-8")).hexdigest()}
            for i in decided
        ],
        "tally": out["tally"],
    }


def write_file(path, data):
    """Replace `path` whole (a temporary file in its folder, then a rename)."""
    target = Path(path)
    fd, tmp = tempfile.mkstemp(prefix=".decision-conform-", dir=target.parent)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, target)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def publish(client, out):
    """Place the conflicts in the compartment's conformance drop source: one Work per set."""
    red = [c for c in out["checks"] if c["verdict"] in ("conflict", "stale")]
    if not red:
        return {"status": "nothing-to-publish", "source": SOURCE}
    item = {k: out[k] for k in ("schema", "compartment", "case", "definition", "checked_at_unix")}
    item["checks"] = red
    item["tally"] = tally(red)
    # The name hangs on what is wrong, not on when it was seen: the same conflicts found
    # again by the next timer run are already there and open no second Work.
    same = dumps([[c["issue"], c.get("event"), c.get("probe"), c.get("observed", c.get("observed_sha256")), c["verdict"]] for c in red])
    name = f"conformance-{hashlib.sha256((out['case'] + same).encode('utf-8')).hexdigest()[:16]}.json"
    data = (json.dumps(item, ensure_ascii=False, sort_keys=True) + "\n").encode("utf-8")
    if len(data) > MAX_INTAKE:
        raise ValueError("the conflicts exceed cpt intake put's 256 KiB: narrow the probes")
    fd, tmp = tempfile.mkstemp(prefix="cpt-conformance-", suffix=".json")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        try:
            answer = client.call(["intake", "put", out["compartment"], SOURCE, "--name", name, "--file", tmp], "cpt.intake-put/1", 1024 * 1024, timeout=30)
        except CptError as e:
            if "already there" in e.message:
                return {"status": "already-present", "name": name, "source": SOURCE}
            raise
    finally:
        try:
            os.unlink(tmp)
        except OSError:
            pass
    v = answer.value
    if not answer.held or v.get("compartment") != out["compartment"] or v.get("source") != SOURCE:
        raise ValueError("cpt did not confirm the conformance intake")
    return {"status": "published", "name": name, "source": SOURCE, "sha256": v.get("sha256")}


def conform(exe, folder, probes_name, publish_it=False):
    """Read the ledger and the probes through cpt, the probed files directly; the report."""
    if not os.path.isabs(exe):
        raise ValueError("the cpt executable must be an absolute path")
    scope = Path(folder).resolve(strict=True)
    client = Cpt(exe, cwd=str(scope))
    call = lambda args, schema: client.call(args, schema, MAX_ANSWER, timeout=60).value  # noqa: E731
    if call(["caller"], "cpt.caller/1").get("session"):
        raise ValueError("run decision-conform.py as an operator, outside cpt sessions")
    where = call(["which", "."], "cpt.which/1")
    compartment = where.get("compartment")
    if not compartment or not where.get("label_dir") or Path(where["label_dir"]).resolve() != scope:
        raise ValueError(f"{scope} is not a compartment's folder (give the folder its label is in)")
    shown = call(["def", "show", compartment, PROBES, probes_name], "cpt.def-show/1")
    content = shown.get("content")
    if not isinstance(content, dict) or content.get("schema") != PROBES:
        raise ValueError(f"{probes_name}: expected a {PROBES} definition ({shown.get('error') or 'it does not parse'})")
    case, probes, comparators = probes_of(content)
    items = call(["decisions", "list", case], "cpt.decisions/1").get("items")
    if not isinstance(items, list) or not all(isinstance(i, dict) and isinstance(i.get("issue"), str) for i in items):
        raise ValueError("cpt decisions list answered without items")
    checks = check(items, probes, comparators, Folder(scope))
    out = {
        "schema": SCHEMA,
        "compartment": compartment,
        "case": case,
        "definition": {"name": shown.get("name"), "sha256": shown.get("sha256")},
        "checked_at_unix": int(time.time()),
        "tally": tally(checks),
        "checks": checks,
    }
    if publish_it:
        out["publication"] = publish(client, out)
    return out, items


def main():
    args = sys.argv[1:]
    if len(args) < 3:
        raise ValueError(USAGE)
    exe, folder, name = args[:3]
    rest = args[3:]
    md = lock_path = None
    publish_it = False
    while rest:
        if rest[0] == "--markdown" and len(rest) >= 2 and md is None:
            md, rest = rest[1], rest[2:]
        elif rest[0] == "--lock" and len(rest) >= 2 and lock_path is None:
            lock_path, rest = rest[1], rest[2:]
        elif rest[0] == "--publish" and not publish_it:
            publish_it, rest = True, rest[1:]
        else:
            raise ValueError(USAGE)
    out, items = conform(exe, folder, name, publish_it)
    if md:
        write_file(md, markdown(out).encode("utf-8"))
    if lock_path:
        write_file(lock_path, (json.dumps(lock(out, items), ensure_ascii=False, sort_keys=True, indent=2) + "\n").encode("utf-8"))
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    return FOUND if out["tally"]["conflict"] or out["tally"]["stale"] else 0


if __name__ == "__main__":
    run(main)
