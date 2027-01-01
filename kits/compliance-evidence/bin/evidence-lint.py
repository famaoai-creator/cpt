#!/usr/bin/env python3
"""Deterministic checks for a compliance evidence pack."""
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import load_def, run  # noqa: E402
from cpt_lint import Artifact, answer, command, strings  # noqa: E402

SCHEMA = "cpt.evidence-lint/1"
MAX_BYTES = 512 * 1024
SHA256 = re.compile(r"\b[0-9a-f]{64}\b")


def load_policy(path):
    if path is None:
        return {"required_sections": ["Scope", "Audit integrity", "Autonomy and holds", "Queue and intake", "Backup and restore", "Costs", "Findings", "Review"], "controls": [], "required_evidence": []}
    data = load_def(path, "cpt.evidence-pack-format/1")
    for key in ("required_sections", "controls"):
        strings(data, key, "format")
    return {**data, "required_evidence": strings(data, "required_evidence", "format", optional=True)}


def lint(artifact, policy_path=None):
    pack = Artifact(artifact, MAX_BYTES)
    policy = load_policy(policy_path)
    findings = pack.missing_sections(policy["required_sections"])
    findings += pack.unnamed(policy["controls"], "control", "control not addressed")
    findings += pack.unnamed(policy.get("required_evidence", []), "required-evidence", "required evidence not named")
    if not SHA256.search(pack.text):
        findings.append({"rule": "hash", "message": "no sha256 or audit head hash is recorded"})
    if "audit verify: ok" not in pack.lower and "audit verify ok: true" not in pack.lower:
        findings.append({"rule": "audit-verify", "message": "the pack must state whether audit verify is ok"})
    if "human review: required" not in pack.lower:
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    if re.search(r"\b(no findings|zero findings|finding(s)?\s*[:：]?\s*0)\b", pack.lower) and re.search(r"\b(open queue|holds? active|unrestored|failed restore)\b", pack.lower):
        findings.append({"rule": "finding-consistency", "message": "the pack says there are no findings but also names unresolved findings"})
    return answer(SCHEMA, findings, pack, policy_path)


def main():
    return command(lint, "evidence-lint.py <evidence-pack.md> [cpt-def-show.json]")


if __name__ == "__main__":
    run(main)
