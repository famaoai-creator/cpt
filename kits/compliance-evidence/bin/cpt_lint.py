"""The shared part of a kit's check of one Markdown artifact against a definition: reading
both, the sections and terms that must be there, the answer and the exit code. Each kit keeps
its own rules. Standard library only.

A finding is `{"rule", "message"}`, with `line` where there is one.

The canonical file is crates/cpt-client/python/cpt_lint.py. A kit that uses it carries a copy
in its bin/, with cpt_client.py; tests/python_client.rs checks every copy is this file.
"""
import json
from pathlib import Path
import re
import sys

from cpt_client import DONE, FOUND, read_text

__all__ = ["Artifact", "HEADING", "answer", "command", "strings"]

HEADING = re.compile(r"^(#{1,6})\s+(.+?)\s*$")


def strings(data, key, what, some=False, optional=False):
    """The list of non-empty strings `data[key]`; else a ValueError naming it as `what`'s.
    `some`: not an empty list. `optional`: a missing key is an empty list."""
    value = data.get(key, [] if optional else None)
    if not isinstance(value, list) or (some and not value) or any(not isinstance(x, str) or not x for x in value):
        raise ValueError(f"{what} {key} must be a {'non-empty list' if some else 'list of strings'}")
    return value


class Artifact:
    """The Markdown file: its `path`, `text`, `lower` (the text in lower case) and `lines`."""

    def __init__(self, path, limit):
        self.path = Path(path)
        if self.path.is_symlink() or not self.path.is_file():
            raise ValueError("artifact is not a plain file")
        self.text = read_text(self.path, limit, "artifact")
        self.lower = self.text.lower()
        self.lines = self.text.splitlines()

    def missing_sections(self, sections):
        """A finding for each section no heading starts with."""
        titles = [m.group(2) for line in self.lines if (m := HEADING.match(line))]
        return [{"rule": "required-section", "message": f"missing section: {s}"} for s in sections if not any(t.startswith(s) for t in titles)]

    def unnamed(self, terms, rule, message):
        """A finding for each term the text does not name, in any case."""
        return [{"rule": rule, "message": f"{message}: {t}"} for t in terms if t.lower() not in self.lower]


def answer(schema, findings, artifact, policy_path):
    return {"schema": schema, "ok": not findings, "findings": findings, "artifact": str(artifact.path), "policy": str(policy_path) if policy_path else None}


def command(lint, usage):
    """`<artifact> [cpt-def-show.json]` of the command line through `lint`: its answer as one
    JSON line, and the exit code (0 no findings, 1 findings)."""
    if len(sys.argv) not in (2, 3):
        raise ValueError(f"usage: {usage}")
    out = lint(*sys.argv[1:])
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    return DONE if out["ok"] else FOUND
