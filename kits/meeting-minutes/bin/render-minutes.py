#!/usr/bin/env python3
"""render-minutes: Markdown minutes -> one self-contained HTML file.

Usage:
  render-minutes.py <minutes.md> <out.html> [--design <def>] [--assets <dir>] [--edition <def>]
                    [--history <history.json>]

<def> is a file holding a definition as `cpt def show <c> <type> <name>` prints it
(cpt.def-show/1 JSON; definitions come only through cpt, never as their TOML file). The design (cpt.design/1) gives colors and fonts;
without it the HTML is plain. The edition (cpt.edition/1) says what an edition leaves out.

The page fetches nothing: links in the minutes are shown as text. A pinned local PNG from
--assets can be embedded; Content Security Policy blocks external resources. Design values
that would load something (url(), @import, "://") are ignored.

--history takes the minutes' review history (cpt.artifact-review-history/1, as
`cpt-console review <c> <work>` prints it) and shows one line above the minutes: the latest
review round, when, and how many rounds the writer has answered. Text only.

Prints cpt.minutes-render/1 JSON: the output path, its sha256, what was applied.
Standard library only."""
import hashlib
import html
import json
import re
import os
import sys


# cpt's conventions (cpt_client.py) and what the kit's programs share (kitlib.py), next to this one.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, load_def, load_record, read_text, run  # noqa: E402
from kitlib import list_of  # noqa: E402
from cpt_page import inline as page_inline, load_design, markdown, page, plain_title  # noqa: E402


def redact(fragment, terms, mark):
    """`fragment` (HTML that inline() made) with each of `terms` in its text replaced by
    `mark`: matched in the text as read, so emphasis or code inside a term (プロジェクト**青葉**)
    does not keep it. The tags stay; a term's text in later tags is emptied."""
    if not terms:
        return fragment
    parts = re.split(r"(<[^>]*>)", fragment)
    texts = [i for i in range(0, len(parts), 2)]
    plain = [html.unescape(parts[i]) for i in texts]
    joined = "".join(plain)
    # Where each text part starts in the joined text.
    starts, at = [], 0
    for p in plain:
        starts.append(at)
        at += len(p)
    spans, pos = [], 0
    while True:
        hits = [(joined.find(t, pos), t) for t in terms if t and joined.find(t, pos) >= 0]
        if not hits:
            break
        i, t = min(hits, key=lambda h: (h[0], -len(h[1])))
        spans.append((i, i + len(t)))
        pos = i + len(t)
    if not spans:
        return fragment
    out = []
    for k, p in enumerate(plain):
        a, b = starts[k], starts[k] + len(p)
        new = []
        for j, ch in enumerate(p):
            g = a + j
            span = next((s for s in spans if s[0] <= g < s[1]), None)
            if span is None:
                new.append(ch)
            elif g == span[0]:
                new.append(mark)
        out.append("".join(new))
    for k, i in enumerate(texts):
        parts[i] = html.escape(out[k], quote=False)
    return "".join(parts)


def inline(text, terms=(), mark=""):
    out = page_inline(text)
    # Time citations [12:34] or [00:12:34] stand out.
    out = re.sub(r"\[(\d{1,2}:\d{2}(?::\d{2})?)\]", r'<span class="t">[\1]</span>', out)
    return redact(out, terms, mark)


def apply_edition(lines, edition, path):
    """Drop sections the edition leaves out, and blocks marked for another audience (its
    redact_terms are redacted when the lines are made HTML)."""
    drop = set(str(s) for s in list_of(edition, "drop_sections", path))
    marked = [str(s) for s in list_of(edition, "drop_marked", path)]
    out, skipping, skip_level, in_marked, fenced = [], False, 0, None, False
    for line in lines:
        if line.strip().startswith("```"):
            fenced = not fenced
        m = re.match(r"^(#{1,6})\s+(.*)$", line)
        if m:
            level, title = len(m.group(1)), m.group(2).strip()
            # A line of a code block that looks like a heading ends no section left out.
            if skipping and level <= skip_level and not fenced:
                skipping = False
            if not skipping and title in drop:
                skipping, skip_level = True, level
                continue
        mm = re.match(r"^<!--\s*(/?)([\w-]+)\s*-->\s*$", line.strip())
        if mm and mm.group(2) in marked:
            in_marked = None if mm.group(1) else mm.group(2)
            continue
        if skipping or in_marked:
            continue
        out.append(line)
    return out


def review_meta(path):
    """One line from a review history: the latest round, when, and how many are answered."""
    doc = load_record(path, "cpt.artifact-review-history/1", 1024 * 1024, " (cpt-console review <c> <work>)")
    rounds = [r for r in doc.get("rounds") or [] if isinstance(r, dict)]
    if not rounds:
        return "レビュー：まだありません"
    last = rounds[-1]
    done = sum(1 for r in rounds if r.get("answered"))
    at = str(last.get("at") or "")[:16].replace("T", " ")
    return f"レビュー：第{last.get('round')}回（{at} UTC）まで・対応済み {done}/{len(rounds)} 回"


def main(argv):
    args, opts = [], {}
    it = iter(argv)
    for a in it:
        if a in ("--design", "--assets", "--edition", "--history"):
            opts[a[2:]] = next(it, None) or fail(f"{a} needs a file")
        else:
            args.append(a)
    if len(args) != 2:
        fail("usage: render-minutes.py <minutes.md> <out.html> [--design <def>] [--assets <dir>] [--edition <def>] [--history <history.json>]")
    source, target = args
    lines = read_text(source, 4 * 1024 * 1024, "the minutes").splitlines()
    brand = load_design(opts.get("design"), opts.get("assets"))
    edition = load_def(opts["edition"], "cpt.edition/1") if "edition" in opts else None
    if edition:
        lines = apply_edition(lines, edition, opts["edition"])
    terms = [str(t) for t in list_of(edition, "redact_terms", opts["edition"]) if str(t)] if edition else []
    mark = str((edition or {}).get("redact_with", "■■■"))

    def inline_(text):
        return inline(text, terms, mark)

    title = plain_title(lines, "Minutes", inline_)
    banner = (edition or {}).get("banner") or ""
    review_line = review_meta(opts["history"]) if "history" in opts else ""
    body = (
        (f"<p class=\"banner\">{html.escape(str(banner))}</p>\n" if banner else "")
        + (f"<p class=\"meta\">{html.escape(review_line)}</p>\n" if review_line else "")
        # A fenced block's text is redacted as any other text is.
        + markdown(lines, inline_, lambda text: redact(html.escape(text, quote=False), terms, mark))
    )
    css = (
        ".t{color:var(--muted);font-family:var(--font-mono)}"
        ".banner{border:1px solid var(--accent);color:var(--accent);padding:.3em .6em;display:inline-block}"
        ".meta{color:var(--muted);font-size:.85em}"
    )
    data = page(title, brand, body, css).encode("utf-8")
    with open(target, "wb") as f:
        f.write(data)
    print(json.dumps({
        "schema": "cpt.minutes-render/1",
        "out": target,
        "sha256": hashlib.sha256(data).hexdigest(),
        "edition": (edition or {}).get("name"),
        **brand.report(),
        "review": review_line or None,
    }, ensure_ascii=False))


if __name__ == "__main__":
    run(main, sys.argv[1:])
