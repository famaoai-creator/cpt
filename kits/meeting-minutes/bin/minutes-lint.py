#!/usr/bin/env python3
"""minutes-lint: the deterministic part of checking minutes against their format.

Usage:
  minutes-lint.py <minutes.md> --format <def> [--glossary <def>]...
                  [--review <round.json> --log <review-log.md>]
  minutes-lint.py <minutes.md> --review <round.json> --log <review-log.md>

<def> is a file holding a definition as `cpt def show <c> <type> <name>` prints it
(cpt.def-show/1 JSON; definitions come only through cpt, never as their TOML file): the
compartment's cpt.minutes-format/1 (required) and any cpt.glossary/1.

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

With --review (a review round, cpt.artifact-review/1, from inbox/reviews/) and --log (the
writer's work/minutes/<sid>.review-log.md), it also reports:
  - review-round-missing: the log has no "## Round N" heading for the round;
  - review-unanswered: a comment (C1, C2, ... in the round's order) or an edit (E1, ...)
    without its line ("- C1: ...") under that heading;
  - review-edit-not-applied: an edit whose "after" line is not in the minutes, while its
    log line does not say it was not applied (「変えない」, 「反映しない」, "not applied").
Without --format, only these are checked.

Prints cpt.minutes-lint/1 JSON. Exit 0 when nothing is found, 1 when something is, 2 on bad
input (cpt.error/1 on stderr). Standard library only."""
import json
import re
import os
import sys


# cpt's conventions (cpt_client.py) and what the kit's programs share (kitlib.py), next to this one.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, load_def, load_record, read_text, run, FOUND  # noqa: E402
from kitlib import list_of  # noqa: E402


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


NOT_APPLIED = ["変えない", "反映しない", "not applied"]


def review_findings(lines, round_doc, log_text, find):
    """Every comment and edit of the round answered in the log; applied edits in the minutes."""
    n = round_doc.get("round")
    if not isinstance(n, int):
        fail("the review round has no round number")
    section, inside = [], False
    for l in log_text.splitlines():
        m = re.match(r"^##\s+(?:Round|round)\s+(\d+)\b", l.strip())
        if m:
            inside = int(m.group(1)) == n
            continue
        if re.match(r"^#{1,2}\s", l.strip()):
            inside = False
        if inside:
            section.append(l)
    if not any(re.match(rf"^##\s+(?:Round|round)\s+{n}\b", l.strip()) for l in log_text.splitlines()):
        find("review-round-missing", None, f"the review log has no 「## Round {n}」: answer every comment and edit of round {n} there")
        return
    answers = {}
    for l in section:
        m = re.match(r"^\s*[-*]\s*(?:\*\*)?([CE])(\d+)(?:\*\*)?\s*[:：]\s*(.*)$", l, re.I)
        if m:
            answers[f"{m.group(1).upper()}{int(m.group(2))}"] = m.group(3)
    body = {l.strip() for l in lines}
    for i, c in enumerate(round_doc.get("comments") or [], 1):
        if f"C{i}" not in answers:
            quote = (c.get("quote") or "（行全体）") if isinstance(c, dict) else ""
            find("review-unanswered", None, f"round {n} comment C{i} on 「{quote}」 has no answer in the log (- C{i}: what changed, or 変えない and why)")
    for i, e in enumerate(round_doc.get("edits") or [], 1):
        key = f"E{i}"
        if key not in answers:
            find("review-unanswered", None, f"round {n} edit E{i} has no answer in the log (- E{i}: what changed, or 変えない and why)")
            continue
        after = str((e or {}).get("after", "")).strip()
        if after and after not in body and not any(w in answers[key] for w in NOT_APPLIED):
            find("review-edit-not-applied", None, f"round {n} edit E{i} 「{after}」 is not in the minutes, and the log does not say it was not applied")


def format_findings(lines, fmt, fmt_path, glossaries, glossary_paths, find):
    """The minutes against their format and glossaries."""
    def listed(key, default):
        return [str(s) for s in list_of(fmt, key, fmt_path)] if key in fmt else default

    sections = listed("sections", [])
    honorific = str(fmt.get("honorific", "さん"))
    unconfirmed = str(fmt.get("unconfirmed_mark", "（表記未確認）"))
    decision_section = str(fmt.get("decision_section", "決定事項"))
    cited = listed("cited_sections", [s for s in CITED if s in sections])
    silence = listed("silent_approval_phrases", SILENCE)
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
    for field in listed("header_fields", []):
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
    for g, path in zip(glossaries, glossary_paths):
        for term in list_of(g, "term", path):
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


def main(argv):
    args, fmt_path, glossary_paths = [], None, []
    review_path, log_path = None, None
    it = iter(argv)
    for a in it:
        if a == "--format":
            fmt_path = next(it, None) or fail("--format needs a file")
        elif a == "--glossary":
            glossary_paths.append(next(it, None) or fail("--glossary needs a file"))
        elif a == "--review":
            review_path = next(it, None) or fail("--review needs a file")
        elif a == "--log":
            log_path = next(it, None) or fail("--log needs a file")
        elif a.startswith("--"):
            fail(f"unknown argument {a!r}")
        else:
            args.append(a)
    if len(args) != 1 or not (fmt_path or review_path) or bool(review_path) != bool(log_path):
        fail("usage: minutes-lint.py <minutes.md> --format <def> [--glossary <def>]... [--review <round.json> --log <review-log.md>]")
    review = load_record(review_path, "cpt.artifact-review/1") if review_path else None
    # A log not written yet is an empty log: every comment is then unanswered.
    log_text = read_text(log_path, 4 * 1024 * 1024, "the review log") if log_path and os.path.exists(log_path) else ""
    fmt = load_def(fmt_path, "cpt.minutes-format/1") if fmt_path else None
    glossaries = [load_def(p, "cpt.glossary/1") for p in glossary_paths]
    lines = read_text(args[0], 4 * 1024 * 1024, "the minutes").splitlines()

    findings = []

    def find(rule, line, message):
        findings.append({"rule": rule, "line": line, "message": message})

    if review is not None:
        review_findings(lines, review, log_text, find)
    if fmt is not None:
        format_findings(lines, fmt, fmt_path, glossaries, glossary_paths, find)

    report = {
        "schema": "cpt.minutes-lint/1",
        "format": fmt.get("name") if fmt else None,
        "review": {"round": review.get("round"), "comments": len(review.get("comments") or []), "edits": len(review.get("edits") or [])} if review else None,
        "glossaries": [g.get("name") for g in glossaries],
        "findings": findings,
        "ok": not findings,
    }
    print(json.dumps(report, ensure_ascii=False))
    return FOUND if findings else 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
