#!/usr/bin/env python3
"""Deterministic checks for a contract review artifact."""
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import load_def, run  # noqa: E402
from cpt_lint import Artifact, answer, command, strings  # noqa: E402

SCHEMA = "cpt.contract-lint/1"
MAX_BYTES = 384 * 1024
CLAUSE_REF = re.compile(r"(clause|条項|section)\s*[0-9ivxIVX]+", re.IGNORECASE)
SEVERITY = re.compile(r"severity\s*[:：]\s*(critical|high|medium|low|info|重大|高|中|低)", re.IGNORECASE)


def load_policy(path):
    if path is None:
        return {"review_sections": ["Clause map", "Issues", "Questions", "Redline guidance", "Human judgment"], "required_clauses": [], "prohibited_clauses": []}
    data = load_def(path, "cpt.contract-playbook/1")
    for key in ("review_sections", "required_clauses", "prohibited_clauses"):
        strings(data, key, "playbook")
    return data


def lint(artifact, policy_path=None):
    pack = Artifact(artifact, MAX_BYTES)
    policy = load_policy(policy_path)
    findings = pack.missing_sections(policy["review_sections"])
    findings += pack.unnamed(policy["required_clauses"], "required-clause", "playbook required clause not assessed")
    findings += pack.unnamed(policy["prohibited_clauses"], "prohibited-clause", "playbook prohibited clause not assessed")
    if not CLAUSE_REF.search(pack.text):
        findings.append({"rule": "clause-evidence", "message": "no clause or section reference is cited"})
    issue_lines = [line for line in pack.lines if line.lstrip().startswith(("-", "*")) and ("severity" in line.lower() or "重要度" in line)]
    if issue_lines and not any(SEVERITY.search(line) for line in issue_lines):
        findings.append({"rule": "severity", "message": "issue list does not use a recognized severity"})
    if "not legal advice" not in pack.lower and "法務判断ではありません" not in pack.text:
        findings.append({"rule": "legal-judgment", "message": "the review must state it is not final legal advice"})
    if "human decision: required" not in pack.lower:
        findings.append({"rule": "human-decision", "message": "the review must say: Human decision: required"})
    if re.search(r"\b(we accept|agreed to accept|受諾しました|承諾済み)\b", pack.lower):
        findings.append({"rule": "no-acceptance", "message": "the review must not claim terms were accepted"})
    return answer(SCHEMA, findings, pack, policy_path)


def main():
    return command(lint, "contract-lint.py <contract-review.md> [cpt-def-show.json]")


if __name__ == "__main__":
    run(main)
