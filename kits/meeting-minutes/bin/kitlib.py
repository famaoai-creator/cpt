"""What the meeting-minutes kit's programs share beyond cpt_client: reading the files they are
given — text, a JSON record of a schema, and a definition as `cpt def show` prints it.

cpt's conventions (exit codes 0 done / 1 found / 2 error, one `cpt.error/1` line on stderr,
calling cpt) are cpt_client's (cpt_client.py, next to this one: a copy of
crates/cpt-client/python/cpt_client.py).

A definition comes only through cpt: `cpt def show <c> <type> <name>` (cpt.def-show/1). Its
TOML file is not read directly, so what a program uses is what cpt checked and shows.
"""

import json

from cpt_client import fail

# The most of a definition a program reads: cpt def show's JSON carries the definition's
# text (at most 256 KiB) and its content as JSON.
MAX_DEF = 1024 * 1024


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


def load_record(path, want, limit=4 * 1024 * 1024, hint=""):
    """The JSON object in file `path` whose `schema` is `want`; else an error (`hint` says
    where such a record comes from)."""
    text = read_text(path, limit, f"a {want} record")
    try:
        doc = json.loads(text)
    except json.JSONDecodeError as e:
        fail(f"{path}: not JSON ({e}); expected a {want} record{hint}")
    if not isinstance(doc, dict) or doc.get("schema") != want:
        fail(f"{path}: expected a {want} record{hint}")
    return doc


def load_def(path, want):
    """The content of the definition of type `want` (e.g. cpt.minutes-format/1) in file
    `path`, which holds `cpt def show`'s answer (cpt.def-show/1)."""
    how = f" (cpt def show <c> {want} <name> > file)"
    shown = load_record(path, "cpt.def-show/1", MAX_DEF, how)
    content = shown.get("content")
    if not isinstance(content, dict) or content.get("schema") != want:
        fail(f"{path}: expected a {want} definition{how}")
    return content
