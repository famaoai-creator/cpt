"""cpt_page for Python: a Markdown document as one self-contained HTML page, in a design
(cpt.design/1). Standard library only.

  * `load_design(path, assets)` reads a design as `cpt def show` prints it: colors, fonts, the
    footer and an optional pinned logo. A value that would load something is not used and is
    reported; a logo that is not the pinned file is an error (cpt_client's `fail`);
  * `markdown(lines, inline)` makes the body's HTML: headings, paragraphs, lists, tables,
    quotes and fenced code; `inline(text)` is the part within a line;
  * `page(title, design, body, css)` is the whole page. It fetches nothing: links are shown
    as text, and the Content Security Policy blocks external resources.

The canonical file is crates/cpt-client/python/cpt_page.py. A kit that uses it carries a copy
in its bin/, with cpt_client.py; tests/python_client.rs checks every copy is this file.
"""

import base64
from dataclasses import dataclass
import hashlib
import html
import os
import re
import struct

from cpt_client import fail, load_def

__all__ = ["Design", "Logo", "TOKENS", "inline", "is_sha256", "load_design", "local_name", "markdown", "one_line", "page", "plain_title"]

# cpt.design/1 tokens: the CSS variable each sets and its default.
TOKENS = {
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
FIELDS = {"schema", "name", "description", "footer", "tokens", "guidance", "examples", "logo"}
MAX_LOGO = 1024 * 1024
_SAFE_VALUE = re.compile(r"[#\w\s,.'\"%()-]{1,120}")
_HEX_COLOR = re.compile(r"#[0-9a-fA-F]{3}(?:[0-9a-fA-F]{3})?")
_SHA256 = re.compile(r"[0-9a-f]{64}")


def is_sha256(value):
    return isinstance(value, str) and _SHA256.fullmatch(value) is not None


def local_name(value):
    """Whether `value` is a relative path below a folder: no parent, hidden part or drive."""
    return (
        isinstance(value, str) and 0 < len(value) <= 512
        and ":" not in value and "\\" not in value and not any(ord(c) < 32 for c in value)
        and all(part and not part.startswith(".") for part in value.split("/"))
    )


def one_line(value, field, limit=200):
    if not isinstance(value, str) or not value.strip() or len(value) > limit or not value.isprintable():
        fail(f"{field} must be a single line of at most {limit} characters")
    return value


def _safe_token(value):
    """The token's text when it loads nothing and fits a CSS value; else None."""
    text = str(value)
    if any(part in text.lower() for part in ("url(", "@import", "://", "expression(")):
        return None
    return text if _SAFE_VALUE.fullmatch(text) else None


@dataclass
class Logo:
    path: str
    sha256: str
    alt: str
    data: bytes
    width: int
    height: int


def _load_logo(reference, assets):
    """The pinned PNG of a design: a plain file inside `assets` matching its SHA-256, at most
    1 MiB and 4096 pixels each way."""
    if not isinstance(reference, dict) or set(reference) != {"path", "sha256", "alt"}:
        fail("design logo requires path, sha256 and alt")
    rel, sha = reference["path"], reference["sha256"]
    if not local_name(rel) or not rel.lower().endswith(".png"):
        fail("design logo path must name a relative PNG inside --assets")
    if not is_sha256(sha):
        fail("design logo sha256 must be a lowercase SHA-256")
    alt = one_line(reference["alt"], "design logo alt")
    if assets is None:
        fail("this design has a pinned logo; provide its local --assets directory")
    path = os.path.join(os.path.realpath(assets), *rel.split("/"))
    if os.path.realpath(path) != path or not os.path.isfile(path):
        fail("design logo must be a plain file inside --assets")
    with open(path, "rb") as f:
        data = f.read(MAX_LOGO + 1)
    if len(data) > MAX_LOGO or hashlib.sha256(data).hexdigest() != sha:
        fail("design logo does not match its pinned SHA-256 or exceeds 1 MiB")
    if len(data) < 33 or data[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR":
        fail("design logo must be a PNG")
    width, height = struct.unpack(">II", data[16:24])
    if not 1 <= width <= 4096 or not 1 <= height <= 4096:
        fail("design logo must be at most 4096 pixels wide and high")
    return Logo(rel, sha, alt, data, width, height)


class Design:
    """A cpt.design/1 definition as a page uses it: tokens that load nothing, the footer and
    the pinned logo. Values that would load something, bad colors and unknown tokens fall
    back to the default and are reported in `ignored`."""

    def __init__(self, definition=None, assets=None):
        definition = definition or {}
        self.name = definition.get("name")
        self.footer = str(definition.get("footer", ""))
        tokens = definition.get("tokens", {})
        if not isinstance(tokens, dict):
            fail("design tokens must be a table")
        self.tokens, self.ignored = {}, []
        self.ignored_fields = sorted(set(definition) - FIELDS)
        for key, (_, default) in TOKENS.items():
            value = _safe_token(tokens[key]) if key in tokens else default
            if value is None or (key.startswith("color_") and not _HEX_COLOR.fullmatch(value)):
                self.ignored.append(key)
                value = default
            self.tokens[key] = value
        self.ignored.extend(key for key in tokens if key not in TOKENS)
        self.logo = _load_logo(definition["logo"], assets) if "logo" in definition else None

    def css(self):
        return "".join(f"{variable}: {self.tokens[key]};" for key, (variable, _) in TOKENS.items())

    def report(self):
        """What a program says of the design it applied."""
        return {
            "design": self.name,
            "ignored_tokens": self.ignored,
            **({"ignored_fields": self.ignored_fields} if self.ignored_fields else {}),
            **({"logo_sha256": self.logo.sha256} if self.logo else {}),
        }


def load_design(path, assets=None, kind=Design):
    """The design (`kind`: Design or the kit's own subclass) in file `path`, or the plain one."""
    return kind(load_def(path, "cpt.design/1") if path else None, assets)


def inline(text):
    # Links and images become text: the page loads nothing and links nowhere.
    text = re.sub(r"!\[([^\]]*)\]\(([^)]*)\)", lambda m: f"[image: {m.group(1)}]", text)
    text = re.sub(r"\[([^\]]+)\]\(([^)]*)\)", lambda m: m.group(1), text)
    out = html.escape(text, quote=False)
    out = re.sub(r"`([^`]+)`", r"<code>\1</code>", out)
    out = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", out)
    return re.sub(r"(?<!\*)\*([^*]+)\*(?!\*)", r"<em>\1</em>", out)


def markdown(lines, inline=inline, code=lambda text: html.escape(text, quote=False)):
    """The HTML of a document's lines. `inline` makes the HTML of the text within a line,
    `code` that of a fenced block's text."""
    body, para, lists, table = [], [], [], []

    def flush_para():
        if para:
            body.append("<p>" + " ".join(inline(p) for p in para) + "</p>")
            para.clear()

    def flush_lists():
        while lists:
            body.append(f"</{lists.pop()}>")

    def flush_table():
        if not table:
            return
        rows = [r for r in table if not re.match(r"^\|?\s*:?-{2,}", r.strip())]
        cells = lambda r: [c.strip() for c in r.strip().strip("|").split("|")]
        if rows:
            body.append("<table><thead><tr>" + "".join(f"<th>{inline(c)}</th>" for c in cells(rows[0])) + "</tr></thead><tbody>")
            for r in rows[1:]:
                body.append("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in cells(r)) + "</tr>")
            body.append("</tbody></table>")
        table.clear()

    def flush_code(fenced):
        body.append("<pre><code>" + code("\n".join(fenced)) + "</code></pre>")

    fenced = None
    for line in lines:
        if line.strip().startswith("```"):
            flush_para(); flush_lists(); flush_table()
            if fenced is None:
                fenced = []
            else:
                flush_code(fenced)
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
            body.append(f"<h{n}>{inline(h.group(2))}</h{n}>")
        elif li:
            flush_para()
            kind = "ol" if li.group(1)[0].isdigit() else "ul"
            if not lists or lists[-1] != kind:
                flush_lists()
                body.append(f"<{kind}>")
                lists.append(kind)
            body.append(f"<li>{inline(li.group(2))}</li>")
        elif line.startswith(">"):
            flush_para(); flush_lists()
            body.append(f"<blockquote>{inline(line.lstrip('> '))}</blockquote>")
        elif not line.strip():
            flush_para(); flush_lists()
        else:
            flush_lists()
            para.append(line.strip())
    if fenced is not None:
        flush_code(fenced)
    flush_para(); flush_lists(); flush_table()
    return "\n".join(body)


def plain_title(lines, default, inline=inline):
    """The document's first level-1 heading as plain text."""
    title = next((re.sub(r"^#\s+", "", l) for l in lines if l.startswith("# ")), default)
    return html.unescape(re.sub(r"<[^>]*>", "", inline(title)))


def page(title, design, body, css=""):
    """The whole page: `body` is HTML, `css` the program's own rules."""
    if design.logo:
        data = base64.b64encode(design.logo.data).decode("ascii")
        logo = f'<img class="brand-logo" alt="{html.escape(design.logo.alt)}" src="data:image/png;base64,{data}">\n'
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
        + css
        + "footer{color:var(--muted);border-top:1px solid var(--rule);margin-top:3em;font-size:.85em}"
        + (".brand-logo{display:block;max-width:7em;max-height:4em;margin-bottom:1em;object-fit:contain}" if design.logo else "")
        + "@media print{body{margin:0;max-width:none}h2{break-after:avoid}}"
    )
    return (
        "<!DOCTYPE html>\n<html lang=\"ja\"><head><meta charset=\"utf-8\">"
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'"
        + ("; img-src data:" if design.logo else "") + "\">"
        f"<title>{html.escape(title)}</title><style>{style}</style></head><body>\n"
        + logo + body
        + (f"\n<footer>{html.escape(design.footer)}</footer>" if design.footer else "")
        + "\n</body></html>\n"
    )
