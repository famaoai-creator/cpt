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
import hashlib
import html
import json
import os
import re
import sys


# cpt's conventions (cpt_client.py) and the page (cpt_page.py), next to this one.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, read_text, run  # noqa: E402
from cpt_page import inline as page_inline, load_design, markdown, page, plain_title  # noqa: E402


MAX_DOC = 4 * 1024 * 1024
CITE = re.compile(r"\s*\[source:\s*([^\]]*?)\s*\]")


def inline(text, hide_sources, unknown_mark):
    if hide_sources:
        text = CITE.sub("", text)
    out = page_inline(text)
    out = re.sub(r"\[source:\s*([^\]]*?)\s*\]", r'<span class="src">[source: \1]</span>', out)
    if unknown_mark:
        mark = html.escape(unknown_mark, quote=False)
        out = out.replace(mark, f'<span class="tbc">{mark}</span>')
    return out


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
    title = plain_title(lines, "Report", lambda text: inline(text, True, ""))
    css = ".src{color:var(--muted);font-size:.8em}.tbc{border-bottom:2px solid var(--accent)}"
    body = markdown(lines, lambda text: inline(text, hide_sources, unknown_mark))
    data = page(title, design, body, css).encode("utf-8")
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
