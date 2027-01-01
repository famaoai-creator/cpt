#!/usr/bin/env python3
"""report-lint: the deterministic part of checking a document against its report style.

Usage:
  report-lint.py <report.md> --style <def> [--kind <kind>] [--sources <dir>]...
                 [--meeting-date YYYY-MM-DD]

<def> is a file holding a definition as `cpt def show <c> cpt.report-style/1 <name>` prints
it (cpt.def-show/1 JSON; definitions come only through cpt, never as their TOML file).
The kind is --kind, else the document's kind field (default 種類) in its header, else the
style's only kind. --sources names the folders a citation [source: <name>] may name a file
of (inbox/sources/, and inbox/briefs/ when the brief itself is cited); without it, the
citations are not looked up. The meeting date is --meeting-date, else the header's meeting
date field (default 会議日).

It reads only the document, the definition and the cited files, and reports:
  - title-missing / title-too-long: no "# " title, or one longer than title.max_chars;
  - header-missing: a header field of the style absent before the first section;
  - kind-unknown: the header names a kind the style does not have;
  - section-missing / section-order: a section of the kind absent, or out of its order;
  - too-many-sections: more sections than the kind's max_sections;
  - summary-not-first: summary_first, and the first section is not summary_section;
  - banned-phrase / alarm-word: a banned phrase, or an alarm word of tone.alarm_words,
    outside a quotation 「...」;
  - no-source: a line with a number and no [source: ...] (a line marked unknown is exempt);
  - unknown-source: a citation naming no file in the --sources folders;
  - number-not-in-source: numbers.as_in_sources, and a number of the line in none of the
    files it cites (numbers compared as written, commas and leading zeros aside);
  - done-no-source / done-not-in-source: a done statement (claims.done_words, not followed by
    a plan word such as 予定) without a citation, or whose cited files state no done word;
  - date-before-meeting: dates.not_before_meeting, and a date in one of the kind's
    schedule_sections before the meeting date.
It also counts the unknown marks (default 【要確認】) left in the document. Subjects and
objects, one idea per section, what leads, and whether a cited file says what the line
claims stay with the report-check reviewer.

Prints cpt.report-lint/1 JSON. Exit 0 when nothing is found, 1 when something is, 2 on bad
input (cpt.error/1 on stderr). Standard library only."""
import datetime
import json
import os
import re
import sys
import unicodedata


# cpt's conventions (cpt_client.py) and what the kit's programs share (reportlib.py), next to this one.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, run, FOUND, load_def, read_text  # noqa: E402
from reportlib import strings, table  # noqa: E402


MAX_DOC = 4 * 1024 * 1024
MAX_SOURCE = 4 * 1024 * 1024
CITE = re.compile(r"\[source:\s*([^\]]*?)\s*\]")
NUMBER = re.compile(r"\d+(?:[.,]\d+)*")
DATE = re.compile(r"(\d{4})\s*[-/年]\s*(\d{1,2})\s*[-/月]\s*(\d{1,2})")
LIST_MARK = re.compile(r"^\s*(?:[-*]|\d+\.)\s+")
TABLE_RULE = re.compile(r"^\|?\s*:?-{2,}")
DONE_WORDS = ["完了", "済み", "実施済", "done", "completed"]
PLAN_WORDS = ["予定", "計画", "方針", "見込み"]


def unquoted(line):
    """The line without its quotations 「...」."""
    return re.sub(r"「[^」]*」", "", line)


def numbers(text):
    """The numbers written in `text`, compared as written: NFKC, commas and leading zeros aside."""
    out = []
    for n in NUMBER.findall(unicodedata.normalize("NFKC", text)):
        n = n.replace(",", "")
        out.append((n.lstrip("0") or "0") if n.isdigit() else n)
    return out


def dates(text):
    out = []
    for y, m, d in DATE.findall(unicodedata.normalize("NFKC", text)):
        try:
            out.append(datetime.date(int(y), int(m), int(d)))
        except ValueError:
            continue
    return out


def states_done(text, done_words, plan_words):
    """Whether `text` says something is done: a done word not followed by a plan word (完了予定)."""
    low = text.lower()
    for w in done_words:
        at = low.find(w.lower())
        while at >= 0:
            rest = low[at + len(w):].lstrip()
            if not any(rest.startswith(p.lower()) for p in plan_words):
                return True
            at = low.find(w.lower(), at + 1)
    return False


class Sources:
    """The files citations may name: inside the --sources folders, read once each."""

    def __init__(self, dirs):
        self.dirs = [os.path.realpath(d) for d in dirs]
        for d, given in zip(self.dirs, dirs):
            if not os.path.isdir(d):
                fail(f"{given}: --sources is a folder")
        self.texts = {}

    def find(self, name):
        """The path of the cited file, or None. A name is a relative path in a folder."""
        parts = name.split("/")
        if not name or name.startswith("/") or "\\" in name or any(p in ("", ".", "..") for p in parts):
            return None
        for d in self.dirs:
            p = os.path.realpath(os.path.join(d, *parts))
            if p.startswith(d + os.sep) and os.path.isfile(p):
                return p
        return None

    def text(self, path):
        """The cited file's text, or None when it is not UTF-8 text of at most 4 MiB."""
        if path not in self.texts:
            try:
                with open(path, "rb") as f:
                    raw = f.read(MAX_SOURCE + 1)
                self.texts[path] = raw.decode("utf-8") if len(raw) <= MAX_SOURCE else None
            except (OSError, UnicodeDecodeError):
                self.texts[path] = None
        return self.texts[path]


def kinds_of(style, path):
    out = {}
    raw = style.get("kind", [])
    if not isinstance(raw, list) or not raw:
        fail(f"{path}: the style has no [[kind]]")
    for k in raw:
        if not isinstance(k, dict) or not isinstance(k.get("name"), str) or not k["name"]:
            fail(f"{path}: every [[kind]] has a name")
        if "max_sections" in k and (not isinstance(k["max_sections"], int) or isinstance(k["max_sections"], bool) or k["max_sections"] < 1):
            fail(f"{path}: kind {k['name']}: max_sections is a positive integer")
        strings(k, "sections", path)
        strings(k, "schedule_sections", path)
        out[k["name"]] = k
    return out


def field_value(header, field):
    for line in header:
        m = re.match(rf"^\s*[-*]?\s*{re.escape(field)}\s*[：:]\s*(.*?)\s*$", line)
        if m:
            return m.group(1)
    return None


def main(argv):
    args, style_path, kind, source_dirs, meeting = [], None, None, [], None
    it = iter(argv)
    for a in it:
        if a == "--style":
            style_path = next(it, None) or fail("--style needs a file")
        elif a == "--kind":
            kind = next(it, None) or fail("--kind needs a kind")
        elif a == "--sources":
            source_dirs.append(next(it, None) or fail("--sources needs a folder"))
        elif a == "--meeting-date":
            meeting = next(it, None) or fail("--meeting-date needs YYYY-MM-DD")
        elif a.startswith("--"):
            fail(f"unknown argument {a!r}")
        else:
            args.append(a)
    if len(args) != 1 or not style_path:
        fail("usage: report-lint.py <report.md> --style <def> [--kind <kind>] [--sources <dir>]... [--meeting-date YYYY-MM-DD]")
    style = load_def(style_path, "cpt.report-style/1")
    kinds = kinds_of(style, style_path)
    sources = Sources(source_dirs)
    if meeting is not None:
        found = dates(meeting)
        if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", meeting) or not found:
            fail(f"--meeting-date {meeting!r} is not a date YYYY-MM-DD")
        meeting = found[0]
    lines = read_text(args[0], MAX_DOC, "the document").splitlines()

    title_rules = table(style, "title", style_path)
    claims = table(style, "claims", style_path)
    tone = table(style, "tone", style_path)
    date_rules = table(style, "dates", style_path)
    number_rules = table(style, "numbers", style_path)
    summary = str(style.get("summary_section", "要旨"))
    unknown_mark = str(style.get("unknown_mark", "【要確認】"))
    banned = strings(style, "banned_phrases", style_path)
    alarm = strings(tone, "alarm_words", style_path)
    done_words = strings(claims, "done_words", style_path, DONE_WORDS)
    plan_words = strings(claims, "plan_words", style_path, PLAN_WORDS)

    findings = []

    def find(rule, line, message):
        findings.append({"rule": rule, "line": line, "message": message})

    # The title, the header (before the first section) and the sections (level-2 headings).
    title_at = next((n for n, l in enumerate(lines) if re.match(r"^#\s+\S", l)), None)
    title = re.sub(r"^#\s+", "", lines[title_at]).strip() if title_at is not None else None
    heads = [(n, m.group(1).strip()) for n, l in enumerate(lines) if (m := re.match(r"^##\s+(.*)$", l))]
    first = heads[0][0] if heads else len(lines)
    header = lines[:first]
    if title is None:
        find("title-missing", None, "the document has no title (a first-level heading 「# ...」)")
    elif isinstance(title_rules.get("max_chars"), int) and len(title) > title_rules["max_chars"]:
        find("title-too-long", title_at + 1, f"the title is {len(title)} characters; the style allows {title_rules['max_chars']}: shorten it")
    for field in strings(style, "header_fields", style_path):
        if field_value(header, field) is None:
            find("header-missing", None, f"the header field 「{field}」 is missing")

    # The kind: --kind, the header's kind field, or the style's only kind.
    declared = field_value(header, str(style.get("kind_field", "種類")))
    if kind is not None and kind not in kinds:
        fail(f"--kind {kind!r} is not a kind of the style ({', '.join(kinds)})")
    if kind is None and declared:
        kind = declared if declared in kinds else None
        if kind is None:
            find("kind-unknown", None, f"the header names the kind 「{declared}」, which the style does not have ({', '.join(kinds)})")
    if kind is None and not declared:
        if len(kinds) != 1:
            fail(f"which kind is the document? give --kind ({', '.join(kinds)}) or write it in the header")
        kind = next(iter(kinds))
    spec = kinds.get(kind)

    titles = [t for _, t in heads]
    if spec is not None:
        sections = strings(spec, "sections", style_path)
        for s in sections:
            if s not in titles:
                find("section-missing", None, f"the {kind} section 「{s}」 is missing")
        found_order = list(dict.fromkeys(t for t in titles if t in sections))
        if found_order != [s for s in sections if s in titles]:
            find("section-order", None, f"sections are not in the {kind} order: " + "、".join(sections))
        most = spec.get("max_sections")
        if most is not None and len(heads) > most:
            find("too-many-sections", heads[most][0] + 1, f"{len(heads)} sections; a {kind} has at most {most}: merge or cut")
    if style.get("summary_first") and (not titles or titles[0] != summary):
        find("summary-not-first", heads[0][0] + 1 if heads else None, f"the conclusion comes first: the first section is 「{summary}」")

    # Every line: banned phrases and alarm words.
    for n, line in enumerate(lines):
        bare = unquoted(CITE.sub("", line))
        for p in banned:
            if p and p in bare:
                find("banned-phrase", n + 1, f"「{p}」 is not used in this compartment's documents: say the fact itself")
        for w in alarm:
            if w and w in bare:
                find("alarm-word", n + 1, f"「{w}」 is alarm emphasis: state the fact and the response instead")

    # The body: citations, numbers, done statements, dates.
    if meeting is None:
        meeting = next(iter(dates(field_value(header, str(style.get("meeting_date_field", "会議日"))) or "")), None)
    schedule = set(strings(spec, "schedule_sections", style_path)) if spec else set()
    section, fenced = None, False
    for n in range(first, len(lines)):
        line = lines[n]
        s = line.strip()
        if s.startswith("```"):
            fenced = not fenced
            continue
        h = re.match(r"^#{1,6}\s+(.*)$", line)
        if h:
            if line.startswith("## "):
                section = h.group(1).strip()
            continue
        if fenced or not s or s.startswith("<!--"):
            continue
        if s.startswith("|") and (TABLE_RULE.match(s) or (n + 1 < len(lines) and TABLE_RULE.match(lines[n + 1].strip()))):
            continue  # a table's separator, or its header row
        cites = CITE.findall(line)
        bare = LIST_MARK.sub("", CITE.sub("", line))
        nums = numbers(bare)
        paths = []
        for name in cites:
            if not source_dirs:
                continue
            p = sources.find(name)
            if p is None:
                find("unknown-source", n + 1, f"[source: {name}] names no file in {', '.join(source_dirs)}")
            else:
                paths.append(p)
        texts = [t for t in (sources.text(p) for p in paths) if t is not None]
        if nums and not cites and unknown_mark not in line:
            find("no-source", n + 1, f"a line with numbers ({', '.join(nums)}) and no [source: <name>]: cite where each number comes from, or mark it {unknown_mark}")
        if number_rules.get("as_in_sources") and nums and texts:
            have = set()
            for t in texts:
                have.update(numbers(t))
            missing = [x for x in dict.fromkeys(nums) if x not in have]
            if missing:
                find("number-not-in-source", n + 1, f"{', '.join(missing)} is not in the cited source: write numbers as the source does, never computed or rounded")
        if states_done(unquoted(bare), done_words, plan_words):
            if not cites:
                find("done-no-source", n + 1, "a done statement without [source: <name>]: write done only where a source says it is done")
            elif texts and len(texts) == len(cites) and not any(states_done(t, done_words, plan_words) for t in texts):
                find("done-not-in-source", n + 1, "the cited source does not say it is done: a plan is not an implementation")
        if date_rules.get("not_before_meeting") and meeting and section in schedule:
            early = [d.isoformat() for d in dates(bare) if d < meeting]
            if early:
                find("date-before-meeting", n + 1, f"{', '.join(early)} is before the meeting ({meeting.isoformat()}): a schedule date is on or after it")

    report = {
        "schema": "cpt.report-lint/1",
        "style": style.get("name"),
        "kind": kind,
        "title": title,
        "sections": titles,
        "meeting_date": meeting.isoformat() if meeting else None,
        "sources": source_dirs,
        "unknowns": sum(l.count(unknown_mark) for l in lines),
        "findings": findings,
        "ok": not findings,
    }
    print(json.dumps(report, ensure_ascii=False))
    return FOUND if findings else 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
