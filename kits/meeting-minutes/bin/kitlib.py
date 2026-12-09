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


def run(main, *args):
    """Run a program's `main`: what it returns is the exit code; anything it did not expect is
    an error (exit 2, cpt.error/1), never a finding."""
    try:
        code = main(*args)
    except (SystemExit, KeyboardInterrupt):
        raise
    except Exception as e:  # noqa: BLE001 - the last guard: an error, not a traceback
        fail(f"unexpected {type(e).__name__}: {e}")
    sys.exit(code or DONE)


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


def list_of(content, key, path):
    """The list at `key` of a definition (empty when absent); an error when it is not a list."""
    v = content.get(key, [])
    if v is None:
        return []
    if not isinstance(v, list):
        fail(f"{path}: {key} is a list")
    return v


def load_def(path, want):
    """The content of definition `path` of type `want` (e.g. cpt.minutes-format/1; None: any
    JSON or TOML): cpt def show's JSON (its `content`), or the definition's TOML."""
    text = read_text(path, MAX_DEF, "a definition")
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
    if want is not None and (not isinstance(content, dict) or content.get("schema") != want):
        fail(f"{path}: expected a {want} definition")
    return content
