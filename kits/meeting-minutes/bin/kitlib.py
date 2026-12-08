"""What the meeting-minutes kit's programs share: cpt's conventions for answers and errors,
and reading a definition (`cpt def show`'s JSON, or the TOML file itself).

Exit codes as cpt's own: 0 done, 1 found something (findings, warnings, refused), 2 an
error. An error is one `cpt.error/1` line on stderr; stdout carries only the answer.
"""

import json
import sys

try:
    import tomllib
except ImportError:  # Python < 3.11: TOML definitions need cpt def show's JSON.
    tomllib = None

# Exit codes.
DONE = 0
FOUND = 1
ERROR = 2

# The most of a definition a program reads.
MAX_DEF = 256 * 1024


def fail(message):
    """An error: one cpt.error/1 line on stderr, exit 2."""
    sys.stderr.write(json.dumps({"schema": "cpt.error/1", "kind": "error", "error": message}, ensure_ascii=False) + "\n")
    sys.exit(ERROR)


def load_def(path, want):
    """The content of definition `path` of type `want` (e.g. cpt.minutes-format/1): cpt def
    show's JSON (its `content`), or the definition's TOML."""
    try:
        with open(path, "rb") as f:
            raw = f.read(MAX_DEF + 1)
    except OSError as e:
        fail(f"{path}: {e}")
    if len(raw) > MAX_DEF:
        fail(f"{path}: a definition is at most 256 KiB")
    text = raw.decode("utf-8")
    try:
        doc = json.loads(text)
        content = doc.get("content") if isinstance(doc, dict) and "content" in doc else doc
    except json.JSONDecodeError:
        if tomllib is None:
            fail(f"{path}: give cpt def show's JSON (this Python reads no TOML)")
        try:
            content = tomllib.loads(text)
        except tomllib.TOMLDecodeError as e:
            fail(f"{path}: {e}")
    if not isinstance(content, dict) or content.get("schema") != want:
        fail(f"{path}: expected a {want} definition")
    return content
