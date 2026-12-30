"""Select supplementary checks for a local change or a PR. See docs/development-checks.md."""
import argparse
from fnmatch import fnmatchcase
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]

# Only fixed commands are executed. Diff paths never become arguments or workflow output.
RULES = [
    ("local-ai", ("crates/cpt-client/src/raster.rs", "eval/local_ai_fixture.py", "eval/local-ai-contract.py",
                  "projects/local-ai/*", "adapters/apple-intelligence/*", "projects/voice/adapters/macos/*", "projects/voice/src/meeting_summary.rs"),
     ("cargo test --locked -p cpt-local-ai -p cpt-voice", "cargo build --locked -p cpt-local-ai", "python3 -B eval/local-ai-contract.py")),
    ("tooling", ("eval/*", ".github/*", "AGENTS.md", "docs/development*.md"),
     ("python3 -B eval/test_development_checks.py", "python3 -B eval/test_rulesets.py", "python3 -B eval/test_core_churn.py")),
    ("browser", ("projects/browser/*", ".github/workflows/ci.yml"),
     ("node --test projects/browser/tests/sidepanel.test.mjs projects/browser/tests/worker.test.mjs",)),
    ("browser-host", ("projects/browser/*",), ("cargo test --locked -p cpt-browser",)),
    ("console", ("projects/console/*",), ("cargo test --locked -p cpt-console", "node --test projects/console/tests/explore.test.mjs projects/console/tests/grade.test.mjs projects/console/tests/setup.test.mjs")),
    ("contracts", ("src/*", "crates/*", "schemas/*", "projects/*/schemas/*", "docs/core-surface.md"),
     ("cargo test --locked -p cpt --test boundaries --test schemas",)),
    ("onboarding", ("src/*secrets.rs", "src/cli/setup.rs", "tests/secrets.rs", "tests/guide.rs"),
     ("cargo test --locked -p cpt --test secrets --test guide",)),
    ("memory", ("src/memory.rs", "src/life.rs", "src/cli/setup.rs", "tests/memory.rs"),
     ("cargo test --locked -p cpt --test memory --test life",)),
    ("delegation", ("src/autonomy*", "src/remember.rs", "src/proposal.rs", "src/cli/messages.rs", "src/cli/autonomy.rs", "tests/remember.rs"),
     ("cargo test --locked -p cpt --test remember --test autonomy",)),
    ("audit", ("src/audit*", "src/cli/records.rs", "tests/agreements_and_audit.rs"),
     ("cargo test --locked -p cpt --test agreements_and_audit",)),
    ("formal", ("docs/formal/*", "tests/formal_models.rs", "src/*", "crates/*", "projects/*/src/*", ".github/workflows/ci.yml"),
     ("cargo test --locked -p cpt --test formal_models", "python3 -B docs/formal/check_all.py --require-all")),
    ("search", ("README.md", "docs/*.md", "kits/*/README.md", "schemas/*.json", "src/main.rs", "src/cli/*", "projects/cpt-ai/*"),
     ("cargo build --locked -p cpt --bin cpt", "python3 -B -m unittest discover -s projects/cpt-ai/tests")),
]


def changed(base, root=ROOT):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=root, timeout=60)

    start = git("merge-base", "HEAD", "--", base).decode("ascii").strip()
    tracked = git("diff", "--no-renames", "--name-only", "-z", start, "--")
    new = git("ls-files", "--others", "--exclude-standard", "-z")
    return {os.fsdecode(p) for p in (tracked + new).split(b"\0") if p}


def select(paths):
    return [(name, commands) for name, patterns, commands in RULES
            if any(fnmatchcase(p, pattern) for p in paths for pattern in patterns)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="origin/main")
    parser.add_argument("--run", action="store_true", help="run the selected checks, stopping at the first failure")
    args = parser.parse_args()
    paths = changed(args.base)
    checks = select(paths)
    print(f"{len(paths)} changed paths. Review applicability and add any missing tests.")
    if not checks:
        print("No matching group. Choose tests for the changed component.")
    for name, commands in checks:
        print(f"[{name}]")
        for command in commands:
            print(command, flush=True)
            if not args.run:
                continue
            argv = shlex.split(command)
            if argv[0] == "python3":
                argv[0] = sys.executable
            env = os.environ.copy()
            with tempfile.TemporaryDirectory() as tmp:
                if name == "search" and argv[0] == sys.executable:
                    target = ROOT / env.get("CARGO_TARGET_DIR", "target")
                    env["CPT_BIN"] = str(target / "debug" / ("cpt.exe" if os.name == "nt" else "cpt"))
                    env["XDG_STATE_HOME"] = tmp
                subprocess.run(argv, cwd=ROOT, env=env, check=True)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"Failed ({error.returncode}): {shlex.join(error.cmd)}")
    except (OSError, subprocess.TimeoutExpired) as error:
        sys.exit(str(error))
