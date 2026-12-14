#!/usr/bin/env python3
"""How much the core changed to bring outside work in: the measure of "the core stays put".

For each commit in a range, the lines it changed in the core (`src/`, cpt-core, the client and the
adapter seam) and outside it (shared services, `projects/`, `kits/`, `adapters/`, and the bundled adapter,
document, perception and driver implementations), and which of the commits that changed
something outside also had to change the core. A feature that lands with 0 core lines is
one the core's integration features already carried; one that needed core lines names the
general integration feature that was missing (see docs/core-surface.md).

    python3 eval/core-churn.py                    # origin/main..HEAD
    python3 eval/core-churn.py --last 60          # the last 60 commits
    python3 eval/core-churn.py main~20..main --json
    python3 eval/core-churn.py --max-core-lines 0 # exit 1 if a commit outside also changed the core

Standard library only; reads `git log --numstat`. Merge commits are skipped (their
changes are counted in the commits merged).
"""
import argparse
import json
import subprocess
import sys

SERVICES = ("crates/cpt-work/", "crates/cpt-services/")
OUTSIDE = (
    *SERVICES,
    "projects/",
    "kits/",
    "adapters/",
    "drivers/",
    "crates/cpt-document/",
    "crates/cpt-perception/",
    "crates/cpt-cpal/",
    "crates/cpt-adapter/src/builtin/",
    "crates/cpt-adapter/src/driver/",
    "crates/cpt-adapter/src/ask_event.rs",
    "crates/cpt-adapter/src/detect.rs",
    "crates/cpt-adapter/src/llm_api.rs",
    "crates/cpt-adapter/src/mcp_configs.rs",
    "crates/cpt-adapter/tool-runtimes/",
)
# The adapter crate's public contract is core; its bundled implementations above are not.
CORE = ("src/", "crates/cpt-core/", "crates/cpt-client/", "crates/cpt-adapter/src/lib.rs", "crates/cpt-adapter/src/wire.rs", "crates/cpt-adapter/src/driver.rs", "crates/cpt-adapter/src/hosted.rs")


def area(path):
    if path.startswith(CORE):
        return "core"
    if path.startswith(OUTSIDE):
        return "outside"
    return "other"  # docs, tests, schemas, eval, CI


def commits(rev_args):
    out = subprocess.run(
        ["git", "log", "--no-merges", "--no-renames", "--numstat", "--format=@@%h%x09%ad%x09%s", "--date=short", *rev_args],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    rows, cur = [], None
    for line in out.splitlines():
        if line.startswith("@@"):
            sha, date, subject = line[2:].split("\t", 2)
            cur = {"commit": sha, "date": date, "subject": subject, "core": 0, "outside": 0, "services": 0, "other": 0, "core_files": []}
            rows.append(cur)
        elif line.strip() and cur is not None:
            added, deleted, path = line.split("\t", 2)
            n = (int(added) if added.isdigit() else 0) + (int(deleted) if deleted.isdigit() else 0)
            a = area(path)
            cur[a] += n
            if path.startswith(SERVICES):
                cur["services"] += n  # subset of outside
            if a == "core" and path not in cur["core_files"]:
                cur["core_files"].append(path)
    return rows


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("range", nargs="?", default=None, help="a git revision range (default origin/main..HEAD)")
    p.add_argument("--last", type=int, help="the last N commits of HEAD instead of a range")
    p.add_argument("--json", action="store_true", help="one JSON object (schema cpt.core-churn/1)")
    p.add_argument("--max-core-lines", type=int, default=None, help="exit 1 if a commit that changed something outside changed more core lines than this")
    a = p.parse_args()
    rev = f"the last {a.last} commits" if a.last else (a.range or "origin/main..HEAD")
    try:
        rows = commits(["-n", str(a.last), "HEAD"] if a.last else [rev])
    except subprocess.CalledProcessError as e:
        print(f"core-churn: git log {rev} failed: {e.stderr.strip()}", file=sys.stderr)
        return 2
    outside = [r for r in rows if r["outside"]]
    with_core = [r for r in outside if r["core"]]
    summary = {
        "range": rev,
        "commits": len(rows),
        "outside_commits": len(outside),
        "outside_commits_with_core": len(with_core),
        "core_lines_for_outside": sum(r["core"] for r in with_core),
        "service_lines": sum(r["services"] for r in rows),
        "core_lines": sum(r["core"] for r in rows),
    }
    over = [r for r in with_core if a.max_core_lines is not None and r["core"] > a.max_core_lines]
    if a.json:
        print(json.dumps({"schema": "cpt.core-churn/1", "summary": summary, "items": rows, "over": [r["commit"] for r in over]}, ensure_ascii=False, indent=2))
    else:
        print(f"{'commit':9} {'date':10} {'core':>6} {'outside':>8} {'services':>8}  subject")
        for r in rows:
            mark = "*" if r["outside"] and r["core"] else " "
            print(f"{r['commit']:9} {r['date']:10} {r['core']:6} {r['outside']:8} {r['services']:8} {mark} {r['subject'][:70]}")
        share = f"{len(with_core) / len(outside):.0%}" if outside else "-"
        print(
            f"\n{rev}: {len(rows)} commits; {len(outside)} changed something outside the core, "
            f"{len(with_core)} of them ({share}) also changed the core, by {summary['core_lines_for_outside']} lines (* above)."
        )
        for r in over:
            print(f"over --max-core-lines {a.max_core_lines}: {r['commit']} {r['subject'][:60]} ({r['core']} core lines: {', '.join(r['core_files'])})", file=sys.stderr)
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main())
