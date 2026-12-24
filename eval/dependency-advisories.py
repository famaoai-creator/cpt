#!/usr/bin/env python3
"""Decide a `cargo audit --json` report: fail only on what an update fixes.

    cargo audit --json | python3 eval/dependency-advisories.py

Every vulnerability of a locked dependency is printed. The exit code is 1 when at
least one of them has a patched version (updating the dependency removes it), and
0 otherwise: an advisory nobody has fixed yet cannot be acted on in a pull request,
so it is shown and does not block. Warnings (unmaintained, yanked) are counted only.
A report that cannot be read is an error (2): no report is not a clean one.
"""
import json
import sys


def decide(report):
    """(lines to print, exit code) for one parsed report."""
    found = report["vulnerabilities"]["list"]
    lines, fixable = [], 0
    for v in found:
        advisory, package = v["advisory"], v["package"]
        patched = v.get("versions", {}).get("patched", [])
        fixable += bool(patched)
        fix = "fixed in " + ", ".join(patched) if patched else "no fixed version yet"
        lines.append(f"{advisory['id']} {package['name']} {package['version']}: {advisory.get('title', '')} ({fix})")
    warnings = sum(len(w) for w in report.get("warnings", {}).values())
    lines.append(f"{len(found)} vulnerabilities ({fixable} with a fixed version), {warnings} warnings")
    return lines, 1 if fixable else 0


def main():
    try:
        report = json.load(sys.stdin)
        lines, code = decide(report)
    except (ValueError, KeyError, TypeError, AttributeError) as e:
        print(f"cannot read the cargo audit report: {e!r}", file=sys.stderr)
        return 2
    print("\n".join(lines))
    return code


if __name__ == "__main__":
    sys.exit(main())
