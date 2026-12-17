"""What the report-writing kit's programs share beyond cpt_client: reading the files they
are given (text, a definition as `cpt def show` prints it) and the design (cpt.design/1).

cpt's conventions (exit codes 0 done / 1 found / 2 error, one `cpt.error/1` line on stderr)
are cpt_client's (cpt_client.py, next to this one: a copy of
crates/cpt-client/python/cpt_client.py).

A definition comes only through cpt: `cpt def show <c> <type> <name>` (cpt.def-show/1). Its
TOML file is not read directly, so what a program uses is what cpt checked and shows.

The design reads the same tokens, footer and pinned logo as the meeting-minutes kit's
renderer (kits are installed apart, so this is the kit's own small copy of those rules).
"""

import hashlib
import json
import os
import re
import struct

from cpt_client import fail

# The most of a definition a program reads (cpt def show's JSON: text and content).
MAX_DEF = 1024 * 1024
MAX_LOGO = 1024 * 1024


def read_text(path, limit, what):
    """The text of file `path` (UTF-8, at most `limit` bytes); else an error naming `what`."""
    try:
        with open(path, "rb") as f:
            raw = f.read(limit + 1)
    except OSError as e:
        fail(f"{path}: {e}")
    if len(raw) > limit:
        fail(f"{path}: {what} is at most {limit // 1024} KiB")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"{path}: {what} is not UTF-8 ({e.reason} at byte {e.start})")


def strings(content, key, path, default=()):
    """The list of strings at `key` of a definition (`default` when absent)."""
    if key not in content or content[key] is None:
        return list(default)
    v = content[key]
    if not isinstance(v, list) or not all(isinstance(s, str) for s in v):
        fail(f"{path}: {key} is a list of strings")
    return v


def table(content, key, path):
    """The table at `key` of a definition (empty when absent)."""
    v = content.get(key, {})
    if not isinstance(v, dict):
        fail(f"{path}: {key} is a table")
    return v


def load_def(path, want):
    """The content of the definition of type `want` in file `path`, which holds
    `cpt def show`'s answer (cpt.def-show/1)."""
    how = f" (cpt def show <c> {want} <name> > file)"
    text = read_text(path, MAX_DEF, f"a {want} definition")
    try:
        shown = json.loads(text)
    except json.JSONDecodeError as e:
        fail(f"{path}: not JSON ({e}); expected cpt def show's answer{how}")
    if not isinstance(shown, dict) or shown.get("schema") != "cpt.def-show/1":
        fail(f"{path}: expected cpt def show's answer (cpt.def-show/1){how}; a definition's TOML is not read directly")
    content = shown.get("content")
    if not isinstance(content, dict) or content.get("schema") != want:
        fail(f"{path}: expected a {want} definition{how}")
    return content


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
SAFE_VALUE = re.compile(r"^[#\w\s,.'\"%()-]{1,120}$")
HEX_COLOR = re.compile(r"#[0-9a-fA-F]{3}(?:[0-9a-fA-F]{3})?")
SHA256 = re.compile(r"[0-9a-f]{64}")
FIELDS = {"schema", "name", "description", "footer", "tokens", "guidance", "examples", "logo"}


def safe_token(value):
    """The token's text when it loads nothing and fits a CSS value; else None."""
    text = str(value)
    if any(part in text.lower() for part in ("url(", "@import", "://", "expression(")):
        return None
    return text if SAFE_VALUE.fullmatch(text) else None


def load_logo(reference, assets):
    """The pinned PNG (bytes, sha256, alt) of a design: a plain file inside `assets`
    matching its SHA-256, at most 1 MiB and 4096 pixels each way."""
    if not isinstance(reference, dict) or set(reference) != {"path", "sha256", "alt"}:
        fail("design logo requires path, sha256 and alt")
    rel, sha, alt = reference["path"], reference["sha256"], reference["alt"]
    parts = rel.split("/") if isinstance(rel, str) else []
    if not parts or len(rel) > 512 or ":" in rel or "\\" in rel or any(not p or p.startswith(".") for p in parts) or not rel.lower().endswith(".png"):
        fail("design logo path must name a relative PNG inside --assets")
    if not isinstance(sha, str) or not SHA256.fullmatch(sha):
        fail("design logo sha256 must be a lowercase SHA-256")
    if not isinstance(alt, str) or not alt.strip() or len(alt) > 200 or not alt.isprintable():
        fail("design logo alt must be a single line of at most 200 characters")
    if assets is None:
        fail("this design has a pinned logo; provide its local --assets directory")
    root = os.path.realpath(assets)
    path = os.path.join(root, *parts)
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
    return {"data": data, "sha256": sha, "alt": alt}


class Design:
    """A cpt.design/1 definition as the HTML uses it: tokens that load nothing, the footer
    and the pinned logo. Values that would load something, bad colors and unknown tokens
    fall back to the default and are reported in ignored_tokens."""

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
            value = safe_token(tokens[key]) if key in tokens else default
            if value is None or (key.startswith("color_") and not HEX_COLOR.fullmatch(value)):
                self.ignored.append(key)
                value = default
            self.tokens[key] = value
        self.ignored.extend(key for key in tokens if key not in TOKENS)
        self.logo = load_logo(definition["logo"], assets) if "logo" in definition else None

    def css(self):
        return "".join(f"{variable}: {self.tokens[key]};" for key, (variable, _) in TOKENS.items())

    def report(self):
        return {
            "design": self.name,
            "ignored_tokens": self.ignored,
            **({"ignored_fields": self.ignored_fields} if self.ignored_fields else {}),
            **({"logo_sha256": self.logo["sha256"]} if self.logo else {}),
        }


def load_design(path, assets=None):
    return Design(load_def(path, "cpt.design/1") if path else None, assets)
