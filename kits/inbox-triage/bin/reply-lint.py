#!/usr/bin/env python3
"""Deterministic checks for an inbox-triage reply pack.

Usage: reply-lint.py <reply-pack.md> [cpt-def-show.json]
Exit 0 means no findings; 1 means review findings; 2 means an error.
"""
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import load_def, run  # noqa: E402
from cpt_lint import Artifact, answer, command, strings  # noqa: E402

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


def load_policy(path):
    if path is None:
        return {"required_sections": DEFAULT_SECTIONS, "forbidden_phrases": []}
    data = load_def(path, "cpt.reply-policy/1")
    sections = strings(data, "required_sections", "policy", some=True)
    forbidden = data.get("forbidden_phrases", [])
    if not isinstance(forbidden, list) or len(forbidden) > 100 or any(not isinstance(x, str) or not x or len(x) > 200 for x in forbidden):
        raise ValueError("policy forbidden_phrases must be at most 100 short strings")
    return {"required_sections": sections, "forbidden_phrases": forbidden}


def lint(artifact, policy_path=None):
    pack = Artifact(artifact, MAX_BYTES)
    policy = load_policy(policy_path)
    findings = pack.missing_sections(policy["required_sections"])
    for phrase in policy["forbidden_phrases"]:
        if phrase.lower() in pack.lower:
            line = next((i for i, row in enumerate(pack.lines, 1) if phrase.lower() in row.lower()), None)
            findings.append({"rule": "forbidden-phrase", "message": f"forbidden phrase appears: {phrase}", "line": line})
    for marker in SECRET_MARKERS:
        if marker.lower() in pack.lower:
            findings.append({"rule": "secret-marker", "message": "the reply pack appears to contain a secret"})
    if "human review: required" not in pack.lower:
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    if re.search(r"\b(i sent|i have sent|送信しました|送信済みです)\b", pack.lower):
        findings.append({"rule": "not-sent", "message": "the pack must not claim an unreviewed reply was sent"})
    return answer(SCHEMA, findings, pack, policy_path)


def main():
    return command(lint, "reply-lint.py <reply-pack.md> [cpt-def-show.json]")


if __name__ == "__main__":
    run(main)
