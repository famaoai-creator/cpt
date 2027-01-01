#!/usr/bin/env python3
"""Deterministic checks for a Markdown deliverable pack."""
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import load_def, run  # noqa: E402
from cpt_lint import Artifact, HEADING, answer, command, strings  # noqa: E402

SCHEMA = "cpt.deliverable-lint/1"
MAX_BYTES = 512 * 1024
CITATION = re.compile(r"（[^）]*(`[^`]+`|sha256:[0-9a-f]{64}|inbox/|work/|knowledge/)[^）]*）|\[[^\]]+\]\(([^)]+)\)|`(?:inbox|work|knowledge)/[^`]+`")
PLACEHOLDER = re.compile(r"TODO|TBD|FIXME|PLACEHOLDER|<未記入>|ここに書く", re.IGNORECASE)


def load_policy(path):
    if path is None:
        return {"required_sections": ["Brief", "Outline", "Draft", "Evidence", "Review"], "citation_required": True}
    data = load_def(path, "cpt.deliverable-format/1")
    sections = strings(data, "required_sections", "format", some=True)
    return {"required_sections": sections, "citation_required": data.get("citation_required", True) is not False}


def lint(artifact, policy_path=None):
    pack = Artifact(artifact, MAX_BYTES)
    policy = load_policy(policy_path)
    findings = pack.missing_sections(policy["required_sections"])
    for number, line in enumerate(pack.lines, 1):
        if PLACEHOLDER.search(line):
            findings.append({"rule": "placeholder", "message": "placeholder text remains", "line": number})
    if policy["citation_required"]:
        draft_started = False
        draft_level = 0
        uncited = 0
        for number, line in enumerate(pack.lines, 1):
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
    if "human review: required" not in pack.lower:
        findings.append({"rule": "human-review", "message": "the pack must say: Human review: required"})
    return answer(SCHEMA, findings, pack, policy_path)


def main():
    return command(lint, "deliverable-lint.py <deliverable.md> [cpt-def-show.json]")


if __name__ == "__main__":
    run(main)
