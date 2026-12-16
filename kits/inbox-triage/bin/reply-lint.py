#!/usr/bin/env python3
"""Deterministic checks for an inbox-triage reply pack.

Usage: reply-lint.py <reply-pack.md> [cpt-def-show.json]
Exit 0 means no findings; 1 means review findings; 2 means an error.
"""
import json
import re
import sys
from pathlib import Path

from cpt_client import run

SCHEMA = "cpt.inbox-reply-lint/1"
MAX_BYTES = 256 * 1024
SECRET_MARKERS = [
    "-----BEGIN PRIVATE KEY-----",
    "-----BEGIN OPENSSH PRIVATE KEY-----",
    "xoxb-",
    "sk-ant-",
    "sk-proj-",
]
DEFAULT_SECTIONS = ["Triage", "Proposed reply", "Facts used", "Open questions", "Human review"]
HEADING = re.compile(r"^#{1,6}\s+(.+?)\s*$")


MAX_DEF = 1024 * 1024


def read_capped(path, limit, what):
    with open(path, "rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{what} exceeds {limit // 1024} KiB")
    return data


def load_definition(path, want):
    """The content of one definition as `cpt def show` prints it (cpt.def-show/1)."""
    raw = read_capped(path, MAX_DEF, "definition answer")
    try:
        shown = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise ValueError("definition file is not cpt def show's JSON answer") from None
    if not isinstance(shown, dict) or shown.get("schema") != "cpt.def-show/1":
        raise ValueError("definition file is not cpt def show's JSON answer")
    data = shown.get("content")
    if not isinstance(data, dict) or data.get("schema") != want:
        raise ValueError(f"definition content is not cpt.reply-policy/1")
    return data


def load_policy(path):
    if path is None:
        return {"required_sections": DEFAULT_SECTIONS, "forbidden_phrases": []}
    data = load_definition(path, "cpt.reply-policy/1")
    sections = data.get("required_sections")
    if not isinstance(sections, list) or not sections or any(not isinstance(x, str) or not x for x in sections):
        raise ValueError("policy required_sections must be a non-empty list")
    forbidden = data.get("forbidden_phrases", [])
    if not isinstance(forbidden, list) or len(forbidden) > 100 or any(not isinstance(x, str) or not x or len(x) > 200 for x in forbidden):
        raise ValueError("policy forbidden_phrases must be at most 100 short strings")
    return {"required_sections": sections, "forbidden_phrases": forbidden}


def lint(artifact, policy_path=None):
    path = Path(artifact)
    if path.is_symlink() or not path.is_file():
        raise ValueError("artifact is not a plain file")
    data = read_capped(path, MAX_BYTES, "artifact")
    text = data.decode("utf-8")
    policy = load_policy(policy_path)
    findings = []
    headings = []
    for number, line in enumerate(text.splitlines(), 1):
        match = HEADING.match(line)
        if match:
            headings.append((number, match.group(1).strip()))
    for section in policy["required_sections"]:
        if not any(title == section or title.startswith(section) for _, title in headings):
            findings.append({"rule": "required-section", "message": f"missing section: {section}"})
    lowered = text.lower()
    for phrase in policy["forbidden_phrases"]:
        if phrase.lower() in lowered:
            line = next((i for i, row in enumerate(text.splitlines(), 1) if phrase.lower() in row.lower()), None)
            findings.append({"rule": "forbidden-phrase", "message": f"forbidden phrase appears: {phrase}", "line": line})
    for marker in SECRET_MARKERS:
        if marker.lower() in lowered:
            findings.append({"rule": "secret-marker", "message": "the reply pack appears to contain a secret"})
    if "human review: required" not in lowered:
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    if re.search(r"\b(i sent|i have sent|送信しました|送信済みです)\b", lowered):
        findings.append({"rule": "not-sent", "message": "the pack must not claim an unreviewed reply was sent"})
    return {"schema": SCHEMA, "ok": not findings, "findings": findings, "artifact": str(path), "policy": str(policy_path) if policy_path else None}


def main():
    if len(sys.argv) not in (2, 3):
        raise ValueError("usage: reply-lint.py <reply-pack.md> [cpt-def-show.json]")
    out = lint(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if not out["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
