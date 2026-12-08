#!/usr/bin/env python3
"""minutes-lint: the deterministic part of checking minutes against their format.

Usage:
  minutes-lint.py <minutes.md> --format <def> [--glossary <def>]...

<def> is a definition as `cpt def show <c> <type> <name>` prints it (cpt.def-show/1 JSON, its
"content") or the definition's TOML file: the compartment's cpt.minutes-format/1 (required)
and any cpt.glossary/1.

It reads only the minutes and the definitions it is given, and reports:
  - section-missing / section-order: a section of the format absent, or out of its order;
  - header-missing: a header field of the format absent before the first section;
  - no-time: an item of a decision, action or open-question section without a time in the
    format's time_citation form;
  - unstated-approval: a decision resting on silence ("反対なし", "no objection", ...)
    outside a quoted utterance;
  - no-approver: a decision naming neither a quoted utterance (「...」) nor a known person;
  - unknown-name: a person (<name><honorific>) neither an attendee (the 出席者 field) nor in
    a glossary, and not marked unconfirmed;
  - glossary-spelling: a glossary's misheard form ("say") left in the minutes.
It cannot tell whether a cited time says what the line claims: that stays with the
minutes-check reviewer, who reads the transcript.

Prints cpt.minutes-lint/1 JSON. Exit 0 when nothing is found, 1 when something is, 2 on bad
input (cpt.error/1 on stderr). Standard library only."""
import json
import re
import os
import sys


# What the kit's programs share (kitlib.py, next to this one).
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kitlib import fail, load_def, FOUND  # noqa: E402


SILENCE = [
    "反対なし", "反対は出なかった", "反対が出なかった", "反対意見なし", "反対意見は出なかった",
    "異論なし", "異論は出なかった", "異議なし", "異議は出なかった", "特に意見なし", "意見は出なかった",
    "黙認", "沈黙", "no objection", "nobody objected", "no one objected",
]
CITED = ["決定事項", "宿題", "未決事項"]
NAME_CHARS = "一-龥々〆ヵヶァ-ヴーA-Za-z"


def time_pattern(form):
    p = re.escape(form)
    for token, rx in (("HH", r"\d{1,2}"), ("MM", r"\d{2}"), ("SS", r"\d{2}")):
        p = p.replace(token, rx)
    return re.compile(p)


def unquoted(line):
    """The line without its quoted utterances 「...」 (what someone said, verbatim)."""
    return re.sub(r"「[^」]*」", "", line)


def items(lines, start, end):
    """(line number, text) of the list items and table data rows in lines[start:end]."""
    out = []
    for n in range(start, end):
        line = lines[n]
        s = line.strip()
        if s.startswith("|"):
            if re.match(r"^\|?\s*:?-{2,}", s):
                continue
            # The header row of a table: the row right before its separator.
            if n + 1 < end and re.match(r"^\|?\s*:?-{2,}", lines[n + 1].strip()):
                continue
            cells = [c.strip() for c in s.strip("|").split("|")]
            if all(c in ("", "なし", "-") for c in cells):
                continue
            out.append((n + 1, s))
        else:
            m = re.match(r"^\s*(?:[-*]|\d+\.)\s+(.*)$", line)
            if m and m.group(1).strip() not in ("なし", ""):
                out.append((n + 1, m.group(1).strip()))
    return out


def main(argv):
    args, fmt_path, glossary_paths = [], None, []
    it = iter(argv)
    for a in it:
        if a == "--format":
            fmt_path = next(it, None) or fail("--format needs a file")
        elif a == "--glossary":
            glossary_paths.append(next(it, None) or fail("--glossary needs a file"))
        elif a.startswith("--"):
            fail(f"unknown argument {a!r}")
        else:
            args.append(a)
    if len(args) != 1 or not fmt_path:
        fail("usage: minutes-lint.py <minutes.md> --format <def> [--glossary <def>]...")
    fmt = load_def(fmt_path, "cpt.minutes-format/1")
    glossaries = [load_def(p, "cpt.glossary/1") for p in glossary_paths]
    try:
        with open(args[0], "rb") as f:
            raw = f.read(4 * 1024 * 1024 + 1)
    except OSError as e:
        fail(f"{args[0]}: {e}")
    if len(raw) > 4 * 1024 * 1024:
        fail("minutes are at most 4 MiB")
    lines = raw.decode("utf-8").splitlines()

    findings = []

    def find(rule, line, message):
        findings.append({"rule": rule, "line": line, "message": message})

    sections = [str(s) for s in fmt.get("sections", [])]
    honorific = str(fmt.get("honorific", "さん"))
    unconfirmed = str(fmt.get("unconfirmed_mark", "（表記未確認）"))
    decision_section = str(fmt.get("decision_section", "決定事項"))
    cited = [str(s) for s in fmt.get("cited_sections", [s for s in CITED if s in sections])]
    silence = [str(s) for s in fmt.get("silent_approval_phrases", SILENCE)]
    when = time_pattern(str(fmt.get("time_citation", "[HH:MM]")))

    # Sections (level-2 headings) and where each runs.
    heads = [(n, m.group(1).strip()) for n, l in enumerate(lines) if (m := re.match(r"^##\s+(.*)$", l))]
    span = {}
    for i, (n, title) in enumerate(heads):
        span.setdefault(title, (n + 1, heads[i + 1][0] if i + 1 < len(heads) else len(lines)))
    found_order = list(dict.fromkeys(t for _, t in heads if t in sections))
    for s in sections:
        if s not in span:
            find("section-missing", None, f"the format's section 「{s}」 is missing (write it with なし when empty)")
    expected_order = [s for s in sections if s in span]
    if found_order != expected_order:
        find("section-order", None, "sections are not in the format's order: " + "、".join(sections))

    # Header fields: before the first section.
    first = heads[0][0] if heads else len(lines)
    header = lines[:first]
    for field in [str(f) for f in fmt.get("header_fields", [])]:
        if not any(re.match(rf"^\s*[-*]?\s*{re.escape(field)}\s*[：:]", l) for l in header):
            find("header-missing", None, f"the header field 「{field}」 is missing")

    # Who is known: the attendees, and the glossaries' people.
    known = set()
    for l in header:
        m = re.match(r"^\s*[-*]?\s*出席者\s*[：:](.*)$", l)
        if m:
            for name in re.split(r"[、,，]", m.group(1)):
                name = re.sub(r"（[^）]*）|\([^)]*\)", "", name).strip()
                name = re.sub(rf"{re.escape(honorific)}$", "", name).strip()
                if name and not re.match(r"^\d", name):
                    known.add(name)
    misheard = []
    for g in glossaries:
        for term in g.get("term", []):
            if not isinstance(term, dict):
                continue
            means, say = str(term.get("means", "")), str(term.get("say", ""))
            if term.get("kind") == "person" and means:
                known.add(means)
            if say and means and say != means:
                misheard.append((say, means))

    # Cited sections: every item has a time; decisions rest on a stated approval.
    for title in cited:
        if title not in span:
            continue
        a, b = span[title]
        for n, text in items(lines, a, b):
            if not when.search(text):
                find("no-time", n, f"「{title}」 item without a time citation ({fmt.get('time_citation', '[HH:MM]')}): it does not go in this section uncited")
            if title != decision_section:
                continue
            bare = unquoted(text)
            if any(p.lower() in bare.lower() for p in silence):
                find("unstated-approval", n, "a decision resting on silence or no objection: move it to the open questions and say what approval is missing")
            elif not re.search(r"「[^」]+」", text) and not any(k + honorific in text for k in known):
                find("no-approver", n, "a decision naming neither who approved (a known person) nor the utterance (「...」)")

    # Names: every <name><honorific> is an attendee, in a glossary, or marked unconfirmed.
    name_rx = re.compile(rf"([{NAME_CHARS}]{{1,12}}){re.escape(honorific)}")
    for n, line in enumerate(lines):
        if n < first:
            continue
        bare = unquoted(line)
        for m in name_rx.finditer(bare):
            name = m.group(1)
            if any(name.endswith(k) for k in known):
                continue
            if bare[m.end():].startswith(unconfirmed):
                continue
            find("unknown-name", n + 1, f"「{name}{honorific}」 is not an attendee or in the glossary: confirm it, or mark it {unconfirmed}")
        for say, means in misheard:
            if say in bare:
                find("glossary-spelling", n + 1, f"「{say}」 is written 「{means}」 (glossary)")

    report = {
        "schema": "cpt.minutes-lint/1",
        "format": fmt.get("name"),
        "glossaries": [g.get("name") for g in glossaries],
        "findings": findings,
        "ok": not findings,
    }
    print(json.dumps(report, ensure_ascii=False))
    sys.exit(FOUND if findings else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
