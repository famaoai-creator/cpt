#!/usr/bin/env python3
"""digest-lint: the deterministic part of checking a digest against its plan and bundle.

Usage:
  digest-lint.py <digest.md> --plan <def-show json> --bundle <bundle.md>

<def-show json> is a file holding `cpt def show <c> cpt.digest-plan/1 <plan>`'s answer; the
bundle is the item digest-collect.py put in inbox/digests/ (the Work's goal names it).

It reads only those three files, and reports:
  - section-missing / section-order: a section of the plan (a `## <section>` heading) absent,
    or out of the plan's order;
  - uncited: a bullet of a section that cites no item (`[item: <source>/<name>]`); a bullet
    that is only 「なし」 needs none;
  - unknown-item: an item cited that is not in the bundle;
  - too-many: a section with more bullets than the plan's max_bullets;
  - bundle-over: the bundle holds more items than the plan's max_items.
It cannot tell whether a line says what its item says, or whether an item needs action by
the plan's action_rule: that stays with the digest-check reviewer, who reads the bundle.

Prints cpt.digest-lint/1 JSON. Exit 0 when nothing is found, 1 when something is, 2 on bad
input (cpt.error/1 on stderr). Standard library only."""

import argparse
import json
import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import FOUND, fail, run, read_text  # noqa: E402
from digestlib import load_plan, parse_bundle  # noqa: E402

SCHEMA = "cpt.digest-lint/1"
MAX_DIGEST = 512 * 1024
MAX_BUNDLE_READ = 512 * 1024
CITE = re.compile(r"\[item: ([^\]/\s]+)/([^\]\s]+)\]")
BULLET = re.compile(r"^\s*(?:[-*+]|\d+\.)\s+(.*)$")
NONE = ("なし", "特になし", "該当なし", "none")


def lint(digest, plan, bundle_text):
    findings = []

    def find(rule, line, message):
        findings.append({"rule": rule, "line": line, "message": message})

    header, items = parse_bundle(bundle_text)
    if header.get("plan") not in (None, plan["name"]):
        fail(f"the bundle is plan {header.get('plan')!r}'s, not {plan['name']!r}")
    known = {(i["source"], i["name"]) for i in items}
    if len(items) > plan["max_items"]:
        find("bundle-over", None, f"the bundle holds {len(items)} items, more than the plan's max_items {plan['max_items']}")

    lines = digest.splitlines()
    heads = [(n, m.group(1).strip()) for n, l in enumerate(lines) if (m := re.match(r"^##\s+(.*?)\s*#*\s*$", l))]
    at = {}
    for n, title in heads:
        at.setdefault(title, n)
    order = [s for s in plan["sections"] if s in at]
    for s in plan["sections"]:
        if s not in at:
            find("section-missing", None, f"the section 「## {s}」 is missing (write 「- なし」 under it when empty)")
    if [at[s] for s in order] != sorted(at[s] for s in order):
        find("section-order", None, f"sections out of the plan's order: {' / '.join(plan['sections'])}")

    cited = set()
    in_fence = False
    for n, line in enumerate(lines):
        if line.strip().startswith(("```", "~~~")):
            in_fence = not in_fence
        if in_fence:
            continue
        for m in CITE.finditer(line):
            ref = (m.group(1), m.group(2))
            cited.add(ref)
            if ref not in known:
                find("unknown-item", n + 1, f"[item: {ref[0]}/{ref[1]}] is not in the bundle: cite only its items")

    bounds = sorted(n for n, _ in heads) + [len(lines)]
    for s in plan["sections"]:
        if s not in at:
            continue
        start = at[s]
        end = next(b for b in bounds if b > start)
        bullets = 0
        for n in range(start + 1, end):
            m = BULLET.match(lines[n])
            if not m:
                continue
            text = m.group(1).strip()
            if text.strip("。.").lower() in NONE:
                continue
            bullets += 1
            if not CITE.search(text):
                find("uncited", n + 1, f"「## {s}」: the line cites no item; add [item: <source>/<name>] from the bundle, or drop it")
        if bullets > plan["max_bullets"]:
            find("too-many", start + 1, f"「## {s}」 has {bullets} lines, more than the plan's max_bullets {plan['max_bullets']}")
    return {
        "schema": SCHEMA,
        "plan": plan["name"],
        "bundle": header.get("bundle"),
        "bundle_items": len(items),
        "cited_items": len(cited & known),
        "not_cited": sorted(f"{s}/{n}" for s, n in known - cited),
        "findings": findings,
        "ok": not findings,
    }


def main():
    p = argparse.ArgumentParser(description="Check a digest against its plan and bundle.")
    p.add_argument("digest")
    p.add_argument("--plan", required=True)
    p.add_argument("--bundle", required=True)
    try:
        args = p.parse_args()
    except SystemExit as e:
        if e.code:
            fail(f"usage: {p.prog} <digest.md> --plan <def-show json> --bundle <bundle.md>", "usage")
        raise
    plan = load_plan(args.plan)
    digest = read_text(args.digest, MAX_DIGEST, "a digest")
    bundle = read_text(args.bundle, MAX_BUNDLE_READ, "a bundle")
    if not parse_bundle(bundle)[0].get("cut_ns"):
        fail(f"{args.bundle}: not a bundle digest-collect put (no cut_ns in its header)")
    report = lint(digest, plan, bundle)
    print(json.dumps(report, ensure_ascii=False))
    return 0 if report["ok"] else FOUND


if __name__ == "__main__":
    run(main)
