#!/usr/bin/env python3
"""render-report: a Markdown document -> one self-contained HTML file.

Usage:
  render-report.py <report.md> <out.html> [--design <def>] [--assets <dir>] [--hide-sources]
                   [--unknown-mark <mark>]

<def> is a file holding a definition as `cpt def show <c> cpt.design/1 <name>` prints it
(cpt.def-show/1 JSON; definitions come only through cpt, never as their TOML file). The
design gives colors, fonts, the footer and an optional pinned logo, by the same tokens as
the meeting-minutes kit's design; without it the HTML is plain.

The page fetches nothing: links in the document are shown as text. A pinned local PNG from
--assets can be embedded; Content Security Policy blocks external resources. Design values
that would load something (url(), @import, "://") are ignored and reported.

Citations [source: <name>] are shown small, or left out with --hide-sources (a copy for
readers who do not need them). Unknown marks (default 【要確認】) stand out and are counted.

Prints cpt.report-render/1 JSON: the output path, its sha256, what was applied.
Standard library only."""
import base64
import hashlib
import html
import json
import os
import re
import sys


# cpt's conventions (cpt_client.py) and what the kit's programs share (reportlib.py), next to this one.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, run  # noqa: E402
from reportlib import load_design, read_text  # noqa: E402


MAX_DOC = 4 * 1024 * 1024
CITE = re.compile(r"\s*\[source:\s*([^\]]*?)\s*\]")


def inline(text, hide_sources, unknown_mark):
    if hide_sources:
        text = CITE.sub("", text)
    # Links and images become text: the page loads nothing and links nowhere.
    text = re.sub(r"!\[([^\]]*)\]\(([^)]*)\)", lambda m: f"[image: {m.group(1)}]", text)
    text = re.sub(r"\[([^\]]+)\]\(([^)]*)\)", lambda m: m.group(1), text)
    out = html.escape(text, quote=False)
    out = re.sub(r"`([^`]+)`", r"<code>\1</code>", out)
    out = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", out)
    out = re.sub(r"(?<!\*)\*([^*]+)\*(?!\*)", r"<em>\1</em>", out)
    out = re.sub(r"\[source:\s*([^\]]*?)\s*\]", r'<span class="src">[source: \1]</span>', out)
    if unknown_mark:
        mark = html.escape(unknown_mark, quote=False)
        out = out.replace(mark, f'<span class="tbc">{mark}</span>')
    return out


def markdown(lines, hide_sources, unknown_mark):
    body, para, lists, table = [], [], [], []

    def inline_(text):
        return inline(text, hide_sources, unknown_mark)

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
        rows = [r for r in table if not re.match(r"^\|?\s*:?-{2,}", r.strip())]
        cells = lambda r: [c.strip() for c in r.strip().strip("|").split("|")]
        body.append("<table><thead><tr>" + "".join(f"<th>{inline_(c)}</th>" for c in cells(rows[0])) + "</tr></thead><tbody>")
        for r in rows[1:]:
            body.append("<tr>" + "".join(f"<td>{inline_(c)}</td>" for c in cells(r)) + "</tr>")
        body.append("</tbody></table>")
        table.clear()

    fenced = None
    for line in lines:
        if line.strip().startswith("```"):
            flush_para(); flush_lists(); flush_table()
            if fenced is None:
                fenced = []
            else:
                body.append("<pre><code>" + html.escape("\n".join(fenced), quote=False) + "</code></pre>")
                fenced = None
            continue
        if fenced is not None:
            fenced.append(line)
            continue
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
    if fenced is not None:
        body.append("<pre><code>" + html.escape("\n".join(fenced), quote=False) + "</code></pre>")
    flush_para(); flush_lists(); flush_table()
    return "\n".join(body)


def main(argv):
    args, opts, hide_sources = [], {}, False
    it = iter(argv)
    for a in it:
        if a in ("--design", "--assets", "--unknown-mark"):
            opts[a[2:]] = next(it, None) or fail(f"{a} needs a value")
        elif a == "--hide-sources":
            hide_sources = True
        elif a.startswith("--"):
            fail(f"unknown argument {a!r}")
        else:
            args.append(a)
    if len(args) != 2:
        fail("usage: render-report.py <report.md> <out.html> [--design <def>] [--assets <dir>] [--hide-sources] [--unknown-mark <mark>]")
    source, target = args
    lines = read_text(source, MAX_DOC, "the document").splitlines()
    design = load_design(opts.get("design"), opts.get("assets"))
    unknown_mark = opts.get("unknown-mark", "【要確認】")
    title = next((re.sub(r"^#\s+", "", l) for l in lines if l.startswith("# ")), "Report")
    title = html.unescape(re.sub(r"<[^>]*>", "", inline(title, True, "")))
    if design.logo:
        logo_data = base64.b64encode(design.logo["data"]).decode("ascii")
        logo = f'<img class="brand-logo" alt="{html.escape(design.logo["alt"])}" src="data:image/png;base64,{logo_data}">\n'
    else:
        logo = ""
    style = (
        ":root{" + design.css() + "}"
        "body{font-family:var(--font-body);font-size:var(--size);color:var(--text);background:var(--bg);max-width:52em;margin:2em auto;padding:0 1em;line-height:1.7}"
        "h1,h2,h3,h4{font-family:var(--font-heading);color:var(--accent)}"
        "h2{border-bottom:1px solid var(--rule);padding-bottom:.2em}"
        "table{border-collapse:collapse;width:100%}th,td{border:1px solid var(--rule);padding:.3em .5em;text-align:left;vertical-align:top}"
        "code,pre{font-family:var(--font-mono)}"
        "blockquote{color:var(--muted);border-left:3px solid var(--rule);margin-left:0;padding-left:1em}"
        ".src{color:var(--muted);font-size:.8em}"
        ".tbc{border-bottom:2px solid var(--accent)}"
        "footer{color:var(--muted);border-top:1px solid var(--rule);margin-top:3em;font-size:.85em}"
        + (".brand-logo{display:block;max-width:7em;max-height:4em;margin-bottom:1em;object-fit:contain}" if design.logo else "")
        + "@media print{body{margin:0;max-width:none}h2{break-after:avoid}}"
    )
    page = (
        "<!DOCTYPE html>\n<html lang=\"ja\"><head><meta charset=\"utf-8\">"
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'"
        + ("; img-src data:" if design.logo else "") + "\">"
        f"<title>{html.escape(title)}</title><style>{style}</style></head><body>\n"
        + logo
        + markdown(lines, hide_sources, unknown_mark)
        + (f"\n<footer>{html.escape(design.footer)}</footer>" if design.footer else "")
        + "\n</body></html>\n"
    )
    data = page.encode("utf-8")
    try:
        with open(target, "wb") as f:
            f.write(data)
    except OSError as e:
        fail(f"{target}: {e}")
    print(json.dumps({
        "schema": "cpt.report-render/1",
        "out": target,
        "sha256": hashlib.sha256(data).hexdigest(),
        **design.report(),
        "sources_shown": not hide_sources,
        "unknowns": sum(l.count(unknown_mark) for l in lines),
    }, ensure_ascii=False))


if __name__ == "__main__":
    run(main, sys.argv[1:])
