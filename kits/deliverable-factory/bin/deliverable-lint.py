#!/usr/bin/env python3
"""Deterministic checks for a Markdown deliverable pack."""
import json
import re
import sys
from pathlib import Path

sys.dont_write_bytecode = True
from cpt_client import load_def, read_text, run  # noqa: E402

SCHEMA = "cpt.deliverable-lint/1"
MAX_BYTES = 512 * 1024
HEADING = re.compile(r"^(#{1,6})\s+(.+?)\s*$")
CITATION = re.compile(r"（[^）]*(`[^`]+`|sha256:[0-9a-f]{64}|inbox/|work/|knowledge/)[^）]*）|\[[^\]]+\]\(([^)]+)\)|`(?:inbox|work|knowledge)/[^`]+`")
PLACEHOLDER = re.compile(r"TODO|TBD|FIXME|PLACEHOLDER|<未記入>|ここに書く", re.IGNORECASE)


def load_policy(path):
    if path is None:
        return {"required_sections": ["Brief", "Outline", "Draft", "Evidence", "Review"], "citation_required": True}
    data = load_def(path, "cpt.deliverable-format/1")
    sections = data.get("required_sections")
    if not isinstance(sections, list) or not sections or any(not isinstance(x, str) or not x for x in sections):
        raise ValueError("format required_sections must be a non-empty list")
    return {"required_sections": sections, "citation_required": data.get("citation_required", True) is not False}


def lint(artifact, policy_path=None):
    path = Path(artifact)
    if path.is_symlink() or not path.is_file():
        raise ValueError("artifact is not a plain file")
    text = read_text(path, MAX_BYTES, "artifact")
    policy = load_policy(policy_path)
    lines = text.splitlines()
    headings = [(i, m.group(2).strip()) for i, line in enumerate(lines, 1) if (m := HEADING.match(line))]
    findings = []
    for section in policy["required_sections"]:
        if not any(title == section or title.startswith(section) for _, title in headings):
            findings.append({"rule": "required-section", "message": f"missing section: {section}"})
    for number, line in enumerate(lines, 1):
        if PLACEHOLDER.search(line):
            findings.append({"rule": "placeholder", "message": "placeholder text remains", "line": number})
    if policy["citation_required"]:
        draft_started = False
        draft_level = 0
        uncited = 0
        for number, line in enumerate(lines, 1):
            heading = HEADING.match(line)
            if heading:
                level = len(heading.group(1))
                title = heading.group(2).strip()
                if title == "Draft" or title.startswith("Draft"):
                    draft_started = True
                    draft_level = level
                elif draft_started and level <= draft_level:
                    draft_started = False
                continue
            if draft_started and line.strip() and not line.lstrip().startswith(("#", "-", "|", ">", "```")) and not CITATION.search(line):
                uncited += 1
                if uncited <= 5:
                    findings.append({"rule": "citation", "message": "draft paragraph has no visible source citation", "line": number})
        if uncited > 5:
            findings.append({"rule": "citation", "message": f"{uncited} draft paragraphs have no visible source citation"})
    if "human review: required" not in text.lower():
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    return {"schema": SCHEMA, "ok": not findings, "findings": findings, "artifact": str(path), "policy": str(policy_path) if policy_path else None}


def main():
    if len(sys.argv) not in (2, 3):
        raise ValueError("usage: deliverable-lint.py <deliverable.md> [cpt-def-show.json]")
    out = lint(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if not out["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
