#!/usr/bin/env python3
"""Deterministic checks for a contract review artifact."""
import json
import re
import sys
from pathlib import Path

from cpt_client import run

SCHEMA = "cpt.contract-lint/1"
MAX_BYTES = 384 * 1024
HEADING = re.compile(r"^#{1,6}\s+(.+?)\s*$")
CLAUSE_REF = re.compile(r"(clause|条項|section)\s*[0-9ivxIVX]+", re.IGNORECASE)
SEVERITY = re.compile(r"severity\s*[:：]\s*(critical|high|medium|low|info|重大|高|中|低)", re.IGNORECASE)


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
        raise ValueError(f"definition content is not cpt.contract-playbook/1")
    return data


def load_policy(path):
    if path is None:
        return {"review_sections": ["Clause map", "Issues", "Questions", "Redline guidance", "Human judgment"], "required_clauses": [], "prohibited_clauses": []}
    data = load_definition(path, "cpt.contract-playbook/1")
    for key in ("review_sections", "required_clauses", "prohibited_clauses"):
        if not isinstance(data.get(key), list) or any(not isinstance(x, str) or not x for x in data[key]):
            raise ValueError(f"playbook {key} must be a list of strings")
    return data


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
    for section in policy["review_sections"]:
        if not any(title == section or title.startswith(section) for _, title in headings):
            findings.append({"rule": "required-section", "message": f"missing section: {section}"})
    lower = text.lower()
    for clause in policy["required_clauses"]:
        if clause.lower() not in lower:
            findings.append({"rule": "required-clause", "message": f"playbook required clause not assessed: {clause}"})
    for clause in policy["prohibited_clauses"]:
        if clause.lower() not in lower:
            findings.append({"rule": "prohibited-clause", "message": f"playbook prohibited clause not assessed: {clause}"})
    if not CLAUSE_REF.search(text):
        findings.append({"rule": "clause-evidence", "message": "no clause or section reference is cited"})
    issue_lines = [line for line in lines if line.lstrip().startswith(("-", "*")) and ("severity" in line.lower() or "重要度" in line)]
    if issue_lines and not any(SEVERITY.search(line) for line in issue_lines):
        findings.append({"rule": "severity", "message": "issue list does not use a recognized severity"})
    if "not legal advice" not in lower and "法務判断ではありません" not in text:
        findings.append({"rule": "legal-judgment", "message": "the review must state it is not final legal advice"})
    if "human decision: required" not in lower:
        findings.append({"rule": "human-decision", "message": "the review must say: Human decision: required"})
    if re.search(r"\b(we accept|agreed to accept|受諾しました|承諾済み)\b", lower):
        findings.append({"rule": "no-acceptance", "message": "the review must not claim terms were accepted"})
    return {"schema": SCHEMA, "ok": not findings, "findings": findings, "artifact": str(path), "policy": str(policy_path) if policy_path else None}


def main():
    if len(sys.argv) not in (2, 3):
        raise ValueError("usage: contract-lint.py <contract-review.md> [cpt-def-show.json]")
    out = lint(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if not out["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
