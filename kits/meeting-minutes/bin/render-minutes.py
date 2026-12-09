#!/usr/bin/env python3
"""render-minutes: Markdown minutes -> one self-contained HTML file.

Usage:
  render-minutes.py <minutes.md> <out.html> [--design <def>] [--edition <def>]
                    [--history <history.json>]

<def> is a file holding a definition as `cpt def show <c> <type> <name>` prints it
(cpt.def-show/1 JSON; definitions come only through cpt, never as their TOML file). The design (cpt.design/1) gives colors and fonts;
without it the HTML is plain. The edition (cpt.edition/1) says what an edition leaves out.

The page fetches nothing: no links to stylesheets, scripts, fonts or images; a Content
Security Policy forbids loading anything; links in the minutes are shown as text. Design
values that would load something (url(), @import, "://") are ignored.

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
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, run  # noqa: E402
from kitlib import list_of, load_def, load_record, read_text  # noqa: E402


TOKENS = {
    # token: (CSS variable, default)
    "color_text": ("--text", "#1a1a1a"),
    "color_background": ("--bg", "#ffffff"),
    "color_accent": ("--accent", "#1a1a1a"),
    "color_muted": ("--muted", "#666666"),
    "color_rule": ("--rule", "#cccccc"),
    "font_body": ("--font-body", "sans-serif"),
    "font_heading": ("--font-heading", "sans-serif"),
    "font_mono": ("--font-mono", "monospace"),
    "size_base": ("--size", "15px"),
}
SAFE_VALUE = re.compile(r"^[#\w\s,.'\"%()-]{1,120}$")


def safe(value):
    v = str(value)
    low = v.lower()
    if "url(" in low or "@import" in low or "://" in low or "expression(" in low or not SAFE_VALUE.match(v):
        return None
    return v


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
    # Links and images become text: the page loads nothing and links nowhere.
    text = re.sub(r"!\[([^\]]*)\]\(([^)]*)\)", lambda m: f"[image: {m.group(1)}]", text)
    text = re.sub(r"\[([^\]]+)\]\(([^)]*)\)", lambda m: m.group(1), text)
    out = html.escape(text, quote=False)
    out = re.sub(r"`([^`]+)`", r"<code>\1</code>", out)
    out = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", out)
    out = re.sub(r"(?<!\*)\*([^*]+)\*(?!\*)", r"<em>\1</em>", out)
    # Time citations [12:34] or [00:12:34] stand out.
    out = re.sub(r"\[(\d{1,2}:\d{2}(?::\d{2})?)\]", r'<span class="t">[\1]</span>', out)
    return redact(out, terms, mark)


def apply_edition(lines, edition, path):
    """Drop sections the edition leaves out, and blocks marked for another audience (its
    redact_terms are redacted when the lines are made HTML)."""
    drop = set(str(s) for s in list_of(edition, "drop_sections", path))
    marked = [str(s) for s in list_of(edition, "drop_marked", path)]
    out, skipping, skip_level, in_marked = [], False, 0, None
    for line in lines:
        m = re.match(r"^(#{1,6})\s+(.*)$", line)
        if m:
            level, title = len(m.group(1)), m.group(2).strip()
            if skipping and level <= skip_level:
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


def markdown(lines, terms=(), mark=""):
    body, para, lists, table = [], [], [], []

    def inline_(text):
        return inline(text, terms, mark)

    def flush_para():
        if para:
            body.append("<p>" + " ".join(inline_(p) for p in para) + "</p>")
            para.clear()

    def flush_lists():
        while lists:
            body.append(f"</{lists.pop()}>")

    def flush_table():
        if not table:
            return
        rows = [r for r in table if not re.match(r"^\|?\s*:?-{2,}", r)]
        cells = lambda r: [c.strip() for c in r.strip().strip("|").split("|")]
        body.append("<table><thead><tr>" + "".join(f"<th>{inline_(c)}</th>" for c in cells(rows[0])) + "</tr></thead><tbody>")
        for r in rows[1:]:
            body.append("<tr>" + "".join(f"<td>{inline_(c)}</td>" for c in cells(r)) + "</tr>")
        body.append("</tbody></table>")
        table.clear()

    for line in lines:
        if line.strip().startswith("<!--"):
            continue
        if line.lstrip().startswith("|"):
            flush_para(); flush_lists()
            table.append(line)
            continue
        flush_table()
        h = re.match(r"^(#{1,6})\s+(.*)$", line)
        li = re.match(r"^\s*([-*]|\d+\.)\s+(.*)$", line)
        if h:
            flush_para(); flush_lists()
            n = len(h.group(1))
            body.append(f"<h{n}>{inline_(h.group(2))}</h{n}>")
        elif li:
            flush_para()
            kind = "ol" if li.group(1)[0].isdigit() else "ul"
            if not lists or lists[-1] != kind:
                flush_lists()
                body.append(f"<{kind}>")
                lists.append(kind)
            body.append(f"<li>{inline_(li.group(2))}</li>")
        elif line.startswith(">"):
            flush_para(); flush_lists()
            body.append(f"<blockquote>{inline_(line.lstrip('> '))}</blockquote>")
        elif not line.strip():
            flush_para(); flush_lists()
        else:
            flush_lists()
            para.append(line.strip())
    flush_para(); flush_lists(); flush_table()
    return "\n".join(body)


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
        if a in ("--design", "--edition", "--history"):
            opts[a[2:]] = next(it, None) or fail(f"{a} needs a file")
        else:
            args.append(a)
    if len(args) != 2:
        fail("usage: render-minutes.py <minutes.md> <out.html> [--design <def>] [--edition <def>] [--history <history.json>]")
    source, target = args
    lines = read_text(source, 4 * 1024 * 1024, "the minutes").splitlines()
    design = load_def(opts["design"], "cpt.design/1") if "design" in opts else None
    edition = load_def(opts["edition"], "cpt.edition/1") if "edition" in opts else None
    if edition:
        lines = apply_edition(lines, edition, opts["edition"])
    terms = [str(t) for t in list_of(edition, "redact_terms", opts["edition"]) if str(t)] if edition else []
    mark = str((edition or {}).get("redact_with", "■■■"))
    tokens = (design or {}).get("tokens", {})
    ignored = []
    css_vars = []
    for key, (var, default) in TOKENS.items():
        value = default
        if key in tokens:
            v = safe(tokens[key])
            if v is None:
                ignored.append(key)
            else:
                value = v
        css_vars.append(f"{var}: {value};")
    ignored += [k for k in tokens if k not in TOKENS]
    title = next((re.sub(r"^#\s+", "", l) for l in lines if l.startswith("# ")), "Minutes")
    title = html.unescape(re.sub(r"<[^>]*>", "", inline(title, terms, mark)))
    banner = (edition or {}).get("banner") or ""
    review_line = review_meta(opts["history"]) if "history" in opts else ""
    footer = str((design or {}).get("footer", ""))
    style = (
        ":root{" + "".join(css_vars) + "}"
        "body{font-family:var(--font-body);font-size:var(--size);color:var(--text);background:var(--bg);max-width:52em;margin:2em auto;padding:0 1em;line-height:1.7}"
        "h1,h2,h3,h4{font-family:var(--font-heading);color:var(--accent)}"
        "h2{border-bottom:1px solid var(--rule);padding-bottom:.2em}"
        "table{border-collapse:collapse;width:100%}th,td{border:1px solid var(--rule);padding:.3em .5em;text-align:left;vertical-align:top}"
        "code{font-family:var(--font-mono)}.t{color:var(--muted);font-family:var(--font-mono)}"
        "blockquote{color:var(--muted);border-left:3px solid var(--rule);margin-left:0;padding-left:1em}"
        ".banner{border:1px solid var(--accent);color:var(--accent);padding:.3em .6em;display:inline-block}"
        ".meta{color:var(--muted);font-size:.85em}"
        "footer{color:var(--muted);border-top:1px solid var(--rule);margin-top:3em;font-size:.85em}"
        "@media print{body{margin:0;max-width:none}}"
    )
    page = (
        "<!DOCTYPE html>\n<html lang=\"ja\"><head><meta charset=\"utf-8\">"
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">"
        f"<title>{html.escape(title)}</title><style>{style}</style></head><body>\n"
        + (f"<p class=\"banner\">{html.escape(str(banner))}</p>\n" if banner else "")
        + (f"<p class=\"meta\">{html.escape(review_line)}</p>\n" if review_line else "")
        + markdown(lines, terms, mark)
        + (f"\n<footer>{html.escape(footer)}</footer>" if footer else "")
        + "\n</body></html>\n"
    )
    data = page.encode("utf-8")
    with open(target, "wb") as f:
        f.write(data)
    print(json.dumps({
        "schema": "cpt.minutes-render/1",
        "out": target,
        "sha256": hashlib.sha256(data).hexdigest(),
        "design": (design or {}).get("name"),
        "edition": (edition or {}).get("name"),
        "ignored_tokens": ignored,
        "review": review_line or None,
    }, ensure_ascii=False))


if __name__ == "__main__":
    run(main, sys.argv[1:])
