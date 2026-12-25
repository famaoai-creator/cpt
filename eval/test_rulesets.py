"""The required checks in .github/rulesets name jobs that CI runs.

A required check with no job stays pending and blocks every merge, so a renamed
job must be renamed in the ruleset too (.github/rulesets/README.md).
"""
import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CI = ROOT / ".github" / "workflows" / "ci.yml"
RULESETS = ROOT / ".github" / "rulesets"


def check_names(ci_text):
    """Check names the jobs of a workflow report, with `matrix.os` expanded.

    Reads only the shape ci.yml uses (two-space job keys, a `name:` and an
    optional inline `os: [...]` matrix), so no YAML library is needed in CI.
    """
    jobs, job = [], None
    in_jobs = False
    for line in ci_text.splitlines():
        if line.startswith("jobs:"):
            in_jobs = True
            continue
        if not in_jobs:
            continue
        if re.match(r"^\S", line):
            break
        key = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if key:
            job = {"id": key.group(1), "name": key.group(1), "os": []}
            jobs.append(job)
            continue
        name = re.match(r"^    name:\s*(.+?)\s*$", line)
        if name and job:
            job["name"] = name.group(1).strip("'\"")
            continue
        os = re.match(r"^\s+os:\s*\[(.*)\]\s*$", line)
        if os and job:
            job["os"] = [o.strip().strip("'\"") for o in os.group(1).split(",") if o.strip()]
    names = set()
    for j in jobs:
        if "${{ matrix.os }}" in j["name"]:
            names.update(j["name"].replace("${{ matrix.os }}", o) for o in j["os"])
        else:
            names.add(j["name"])
    return names


def required_checks(ruleset):
    return [
        c["context"]
        for rule in ruleset.get("rules", [])
        if rule.get("type") == "required_status_checks"
        for c in rule["parameters"]["required_status_checks"]
    ]


class Rulesets(unittest.TestCase):
    def test_matrix_names_expand_and_plain_names_are_kept(self):
        ci = (
            "on: push\n"
            "jobs:\n"
            "  fmt:\n"
            "    name: Format\n"
            "    steps:\n"
            "      - name: not a job\n"
            "  rust:\n"
            "    name: Rust (${{ matrix.os }})\n"
            "    strategy:\n"
            "      matrix:\n"
            "        os: [ubuntu-latest, windows-latest]\n"
            "  bare:\n"
            "    runs-on: ubuntu-latest\n"
        )
        self.assertEqual(
            check_names(ci),
            {"Format", "Rust (ubuntu-latest)", "Rust (windows-latest)", "bare"},
        )

    def test_every_required_check_is_a_ci_job(self):
        names = check_names(CI.read_text(encoding="utf-8"))
        files = sorted(RULESETS.glob("*.json"))
        self.assertTrue(files, "no ruleset in .github/rulesets")
        for path in files:
            checks = required_checks(json.loads(path.read_text(encoding="utf-8")))
            missing = [c for c in checks if c not in names]
            self.assertEqual(missing, [], f"{path.name}: required checks with no job in ci.yml")

    def test_ci_cancels_superseded_runs_of_the_same_pr_or_branch(self):
        block = """concurrency:
  group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: true
"""
        self.assertIn(block, CI.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
