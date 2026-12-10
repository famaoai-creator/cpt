"""Shared cpt.design/1 tokens and pinned local assets for the minutes kit."""
import hashlib
import json
from pathlib import Path
import re
import struct
from dataclasses import dataclass

from kitlib import load_def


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


def digest(data):
    return hashlib.sha256(data).hexdigest()


def safe_token(value):
    text = str(value)
    if any(part in text.lower() for part in ("url(", "@import", "://", "expression(")):
        return None
    return text if SAFE_VALUE.fullmatch(text) else None


def local_name(value):
    return (
        isinstance(value, str) and 0 < len(value) <= 512
        and ":" not in value and "\\" not in value and not any(ord(c) < 32 for c in value)
        and all(part and not part.startswith(".") for part in value.split("/"))
    )


def line(value, field, limit=200):
    if not isinstance(value, str) or not value.strip() or len(value) > limit or not value.isprintable():
        raise ValueError(f"{field} must be a single line of at most {limit} characters")
    return value


@dataclass
class Logo:
    path: str
    sha256: str
    alt: str
    data: bytes
    width: int
    height: int


def load_logo(reference, asset_root):
    if not isinstance(reference, dict) or set(reference) != {"path", "sha256", "alt"}:
        raise ValueError("logo requires path, sha256 and alt")
    rel, sha = reference["path"], reference["sha256"]
    if not local_name(rel) or not rel.lower().endswith(".png"):
        raise ValueError("logo path must name a relative PNG inside --assets")
    if not isinstance(sha, str) or not SHA256.fullmatch(sha):
        raise ValueError("logo sha256 must be a lowercase SHA-256")
    alt = line(reference["alt"], "logo alt")
    if asset_root is None:
        raise ValueError("this design has a pinned logo; provide its local --assets directory")
    root = Path(asset_root).resolve(strict=True)
    path = root / rel
    if path.resolve(strict=True) != path or not path.is_file():
        raise ValueError("logo must be a plain file inside --assets")
    with path.open("rb") as file:
        data = file.read(1024 * 1024 + 1)
    if len(data) > 1024 * 1024 or digest(data) != sha:
        raise ValueError("logo does not match its pinned SHA-256 or exceeds 1 MiB")
    if len(data) < 33 or data[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR":
        raise ValueError("logo must be a PNG")
    width, height = struct.unpack(">II", data[16:24])
    if not 1 <= width <= 4096 or not 1 <= height <= 4096:
        raise ValueError("logo must be at most 4096 pixels wide and high")
    return Logo(rel, sha, alt, data, width, height)


class Brand:
    def __init__(self, definition=None, asset_root=None):
        definition = definition or {}
        self.name = definition.get("name")
        self.footer = str(definition.get("footer", ""))
        tokens = definition.get("tokens", {})
        if not isinstance(tokens, dict):
            raise ValueError("design tokens must be a table")
        self.tokens = {}
        self.ignored = []
        self.ignored_fields = sorted(set(definition) - FIELDS)
        for key, (_, default) in TOKENS.items():
            value = safe_token(tokens[key]) if key in tokens else default
            if value is None or (key.startswith("color_") and not HEX_COLOR.fullmatch(value)):
                self.ignored.append(key)
                value = default
            self.tokens[key] = value
        self.ignored.extend(key for key in tokens if key not in TOKENS)
        self.logo = load_logo(definition["logo"], asset_root) if "logo" in definition else None
        self.guidance = definition.get("guidance", {})
        if not isinstance(self.guidance, dict) or set(self.guidance) - {"tone", "principles", "avoid"}:
            raise ValueError("guidance accepts tone, principles and avoid")
        if "tone" in self.guidance:
            line(self.guidance["tone"], "guidance tone")
        for key in ("principles", "avoid"):
            items = self.guidance.get(key, [])
            if not isinstance(items, list) or len(items) > 20:
                raise ValueError(f"guidance {key} must be a list of at most 20 lines")
            for item in items:
                line(item, f"guidance {key}")
        self.examples = definition.get("examples", [])
        if not isinstance(self.examples, list) or len(self.examples) > 20:
            raise ValueError("examples must be a list of at most 20 pinned knowledge references")
        for example in self.examples:
            if not isinstance(example, dict) or set(example) != {"owner", "note", "sha256"}:
                raise ValueError("example requires owner, note and sha256")
            owner, note, sha = (example[key] for key in ("owner", "note", "sha256"))
            if not isinstance(owner, str) or not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", owner):
                raise ValueError("example owner must name a compartment")
            if not local_name(note) or not isinstance(sha, str) or not SHA256.fullmatch(sha):
                raise ValueError("example requires a relative note and lowercase SHA-256")

    def css(self):
        return "".join(f"{variable}: {self.tokens[key]};" for key, (variable, _) in TOKENS.items())

    def report(self):
        return {
            "design": self.name,
            "ignored_tokens": self.ignored,
            **({"ignored_fields": self.ignored_fields} if self.ignored_fields else {}),
            **({"logo_sha256": self.logo.sha256} if self.logo else {}),
        }


def load_brand(path, asset_root=None):
    return Brand(load_def(path, "cpt.design/1") if path else None, asset_root)
