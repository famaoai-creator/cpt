"""Targeted mutation tests in a disposable copy. A build error never counts as a kill."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
# (source, unique fragment, replacement, test target, exact test)
CASES = {
    "publish_origin_retry": ("src/life.rs", "reserve_origin(&p.root, &p.compartment, dest, &tags, by)?;",
                             "if new { reserve_origin(&p.root, &p.compartment, dest, &tags, by)?; }",
                             "parts", "interrupted_publication_retries_without_losing_origins_or_duplicating_outputs"),
    "retract_origin_retry": ("src/life.rs", "reserve_origin(root, compartment, &dest, tags, by)?;",
                             "if new { reserve_origin(root, compartment, &dest, tags, by)?; }",
                             "parts", "interrupted_publication_retries_without_losing_origins_or_duplicating_outputs"),
    "decision_rollback": ("src/queue.rs", "if replaced { State::Closed } else { State::Open }",
                          "State::Open", "queue_parallel", "failed_decision_after_sync_leaves_exactly_one_open_question"),
    "review_generation": ("src/work.rs", "|| current.delivery_hash != seen.delivery_hash", "",
                          "formal_models", "stale_review_cannot_cross_redelivery_or_retraction"),
    "outbox_retry": ("src/store/sqlite/delivery.rs", "publish(&event, &id, attempted)?;",
                     "publish(&event, &id, false)?;", "client", "a_committed_write_recovers_its_audit_and_retries_only_once"),
    "late_job": ("src/mcp/external/delegate.rs", "if matches!(self, Self::Running) {", "if true {",
                 "--lib", "mcp::external::delegate::publication_tests::late_worker_cannot_resurrect_cancelled_job"),
}


def test(folder, target, case, mutant):
    args = ["cargo", "test", "--locked", "--offline", "-p", "cpt"]
    args += ["--lib"] if target == "--lib" else ["--test", target]
    args += ["--", "--exact", case]
    run = subprocess.run(args, cwd=folder, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, timeout=900, env=dict(os.environ, CARGO_TERM_COLOR="never", CARGO_TARGET_DIR=str(folder / "target")))
    expected = "FAILED" if mutant else "ok"
    if (f"test {case} ... {expected}" not in run.stdout.splitlines()
            or run.returncode != (101 if mutant else 0)
            or (mutant and f"thread '{case}'" not in run.stdout)):
        raise RuntimeError(f"{case}: expected {expected}, cargo returned {run.returncode}. "
                           "Check the clean test, mutation and build separately.")


def main():
    paths = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0")
    with tempfile.TemporaryDirectory(prefix="cpt-mutations-") as tmp:
        folder = Path(tmp).resolve()
        for name in filter(None, paths):
            src = ROOT / name
            if src.is_symlink() or not src.is_file():
                raise RuntimeError(f"regular tracked file required: {name}")
            dest = folder / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dest)
        for key, (file, before, after, target, case) in CASES.items():
            path = folder / file
            original = path.read_text(encoding="utf-8")
            if original.count(before) != 1:
                raise RuntimeError(f"update mutation selector: {key}")
            print(f"baseline {key}", flush=True)
            test(folder, target, case, False)
            path.write_text(original.replace(before, after), encoding="utf-8")
            test(folder, target, case, True)
            path.write_text(original, encoding="utf-8")
            print(f"killed {key}", flush=True)
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            print(f"### Core mutation testing\n\nDetected {len(CASES)}/{len(CASES)} selected Rust mutations.", file=out)
    print(json.dumps({"rust_mutations": len(CASES), "detected": len(CASES)}))


if __name__ == "__main__":
    main()
