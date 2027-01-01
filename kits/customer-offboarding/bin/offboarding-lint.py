#!/usr/bin/env python3
"""Deterministic checks for a customer-offboarding handover pack."""
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import load_def, run  # noqa: E402
from cpt_lint import Artifact, answer, command, strings  # noqa: E402

SCHEMA = "cpt.offboarding-lint/1"
MAX_BYTES = 256 * 1024
SHA256 = re.compile(r"\b[0-9a-f]{64}\b")


def policy(path):
    if path is None:
        return {"required_sections": ["Inventory", "Handover plan", "Handover pack", "Verification", "Close decision"], "inventory_categories": [], "required_evidence": [], "close_requires": []}
    data = load_def(path, "cpt.offboarding-policy/1")
    for key in ("required_sections", "inventory_categories", "required_evidence"):
        strings(data, key, "policy")
    strings(data, "close_requires", "policy", optional=True)
    return data


def lint(artifact, policy_path=None):
    pack = Artifact(artifact, MAX_BYTES)
    p = policy(policy_path)
    findings = pack.missing_sections(p["required_sections"])
    findings += pack.unnamed(p["inventory_categories"], "inventory-category", "inventory does not cover")
    findings += pack.unnamed(p["required_evidence"], "required-evidence", "handover evidence missing")
    if not SHA256.search(pack.text):
        findings.append({"rule": "evidence-hash", "message": "no sha256 evidence digest is recorded"})
    findings += pack.unnamed(p.get("close_requires", []), "close-requirement", "close criterion not addressed")
    if re.search(r"close decision:\s*close\b", pack.lower) and ("open work: unresolved" in pack.lower or "unsent items: unresolved" in pack.lower):
        findings.append({"rule": "close-blocked", "message": "close is recommended while open work or unsent items are unresolved"})
    if "human decision: required" not in pack.lower:
        findings.append({"rule": "human-decision", "message": "the pack must say: Human decision: required"})
    return answer(SCHEMA, findings, pack, policy_path)


def main():
    return command(lint, "offboarding-lint.py <handover-pack.md> [cpt-def-show.json]")


if __name__ == "__main__":
    run(main)
