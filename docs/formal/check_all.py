"""Run every model in docs/formal: each exits 0 when its invariants hold (and its known-bad
variants give counterexamples). Models that need z3 (`*_z3.py`) are skipped, and said so,
when z3 is not installed. Exit 0 only when every model that ran passed.

    python3 docs/formal/check_all.py

The software-factory kit runs it as one of the operator's checks for cpt's own changes."""
import importlib.util
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))


def models():
    for d, _, files in sorted(os.walk(HERE)):
        for f in sorted(files):
            if f.endswith(".py") and f not in ("check_all.py", "explore.py") and not f.startswith("_"):
                p = os.path.join(d, f)
                with open(p, encoding="utf-8") as fh:
                    if "__main__" in fh.read():
                        yield p


def main():
    z3 = importlib.util.find_spec("z3") is not None
    failed, ran, skipped = [], 0, []
    for p in models():
        rel = os.path.relpath(p, HERE)
        if "z3" in os.path.basename(p) and not z3:
            skipped.append(rel)
            continue
        r = subprocess.run([sys.executable, p], capture_output=True, text=True, timeout=900)
        ran += 1
        print(f"{'ok  ' if r.returncode == 0 else 'FAIL'} {rel}")
        if r.returncode != 0:
            failed.append(rel)
            print((r.stdout + r.stderr)[-2000:])
    if skipped:
        print(f"skipped (no z3): {', '.join(skipped)}")
    print(f"{ran} models, {len(failed)} failed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
