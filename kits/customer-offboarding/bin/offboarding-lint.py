#!/usr/bin/env python3
"""Deterministic checks for a customer-offboarding handover pack."""
import json
import re
import sys
from pathlib import Path

from cpt_client import run

SCHEMA = "cpt.offboarding-lint/1"
MAX_BYTES = 256 * 1024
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
        raise ValueError(f"definition content is not cpt.offboarding-policy/1")
    return data


def policy(path):
    if path is None:
        return {"required_sections": ["Inventory", "Handover plan", "Handover pack", "Verification", "Close decision"], "inventory_categories": [], "required_evidence": [], "close_requires": []}
    data = load_definition(path, "cpt.offboarding-policy/1")
    for key in ("required_sections", "inventory_categories", "required_evidence"):
        if not isinstance(data.get(key), list) or any(not isinstance(x, str) or not x for x in data[key]):
            raise ValueError(f"policy {key} must be a list of strings")
    close = data.get("close_requires", [])
    if not isinstance(close, list) or any(not isinstance(x, str) or not x for x in close):
        raise ValueError("policy close_requires must be a list of strings")
    return data


def lint(artifact, policy_path=None):
    path = Path(artifact)
    if path.is_symlink() or not path.is_file():
        raise ValueError("artifact is not a plain file")
    data = read_capped(path, MAX_BYTES, "artifact")
    text = data.decode("utf-8")
    p = policy(policy_path)
    findings = []
    lines = text.splitlines()
    headings = [(i, m.group(1).strip()) for i, line in enumerate(lines, 1) if (m := HEADING.match(line))]
    for section in p["required_sections"]:
        if not any(title == section or title.startswith(section) for _, title in headings):
            findings.append({"rule": "required-section", "message": f"missing section: {section}"})
    lower = text.lower()
    for category in p["inventory_categories"]:
        if category.lower() not in lower:
            findings.append({"rule": "inventory-category", "message": f"inventory does not cover: {category}"})
    for evidence in p["required_evidence"]:
        if evidence.lower() not in lower:
            findings.append({"rule": "required-evidence", "message": f"handover evidence missing: {evidence}"})
    if not SHA256.search(text):
        findings.append({"rule": "evidence-hash", "message": "no sha256 evidence digest is recorded"})
    for required in p.get("close_requires", []):
        if required.lower() not in lower:
            findings.append({"rule": "close-requirement", "message": f"close criterion not addressed: {required}"})
    if re.search(r"close decision:\s*close\b", lower) and ("open work: unresolved" in lower or "unsent items: unresolved" in lower):
        findings.append({"rule": "close-blocked", "message": "close is recommended while open work or unsent items are unresolved"})
    if "human decision: required" not in lower:
        findings.append({"rule": "human-decision", "message": "the pack must say: Human decision: required"})
    return {"schema": SCHEMA, "ok": not findings, "findings": findings, "artifact": str(path), "policy": str(policy_path) if policy_path else None}


def main():
    if len(sys.argv) not in (2, 3):
        raise ValueError("usage: offboarding-lint.py <handover-pack.md> [cpt-def-show.json]")
    out = lint(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if not out["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
