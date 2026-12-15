#!/usr/bin/env python3
"""Deterministic checks for a compliance evidence pack."""
import json
import re
import sys
from pathlib import Path

from cpt_client import run

SCHEMA = "cpt.evidence-lint/1"
MAX_BYTES = 512 * 1024
HEADING = re.compile(r"^#{1,6}\s+(.+?)\s*$")
SHA256 = re.compile(r"\b[0-9a-f]{64}\b")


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
        raise ValueError(f"definition content is not cpt.evidence-pack-format/1")
    return data


def load_policy(path):
    if path is None:
        return {"required_sections": ["Scope", "Audit integrity", "Autonomy and holds", "Queue and intake", "Backup and restore", "Costs", "Findings", "Review"], "controls": [], "required_evidence": []}
    data = load_definition(path, "cpt.evidence-pack-format/1")
    for key in ("required_sections", "controls"):
        if not isinstance(data.get(key), list) or any(not isinstance(x, str) or not x for x in data[key]):
            raise ValueError(f"format {key} must be a list of strings")
    required = data.get("required_evidence", [])
    if not isinstance(required, list) or any(not isinstance(x, str) or not x for x in required):
        raise ValueError("format required_evidence must be a list of strings")
    return {**data, "required_evidence": required}


def lint(artifact, policy_path=None):
    path = Path(artifact)
    if path.is_symlink() or not path.is_file():
        raise ValueError("artifact is not a plain file")
    data = read_capped(path, MAX_BYTES, "artifact")
    text = data.decode("utf-8")
    policy = load_policy(policy_path)
    lines = text.splitlines()
    headings = [(i, m.group(1).strip()) for i, line in enumerate(lines, 1) if (m := HEADING.match(line))]
    findings = []
    for section in policy["required_sections"]:
        if not any(title == section or title.startswith(section) for _, title in headings):
            findings.append({"rule": "required-section", "message": f"missing section: {section}"})
    lower = text.lower()
    for control in policy["controls"]:
        if control.lower() not in lower:
            findings.append({"rule": "control", "message": f"control not addressed: {control}"})
    for evidence in policy.get("required_evidence", []):
        if evidence.lower() not in lower:
            findings.append({"rule": "required-evidence", "message": f"required evidence not named: {evidence}"})
    if not SHA256.search(text):
        findings.append({"rule": "hash", "message": "no sha256 or audit head hash is recorded"})
    if "audit verify: ok" not in lower and "audit verify ok: true" not in lower:
        findings.append({"rule": "audit-verify", "message": "the pack must state whether audit verify is ok"})
    if "human review: required" not in lower:
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    if re.search(r"\b(no findings|zero findings|finding(s)?\s*[:：]?\s*0)\b", lower) and re.search(r"\b(open queue|holds? active|unrestored|failed restore)\b", lower):
        findings.append({"rule": "finding-consistency", "message": "the pack says there are no findings but also names unresolved findings"})
    return {"schema": SCHEMA, "ok": not findings, "findings": findings, "artifact": str(path), "policy": str(policy_path) if policy_path else None}


def main():
    if len(sys.argv) not in (2, 3):
        raise ValueError("usage: evidence-lint.py <evidence-pack.md> [cpt-def-show.json]")
    out = lint(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if not out["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
