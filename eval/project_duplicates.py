"""List cross-project copies for review. Never print source text or run project code."""
from collections import defaultdict
from itertools import combinations
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WINDOW = 8


def windows(path):
    lines = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line and not line.startswith(("//", "#" if path.suffix == ".py" else "#[")):
            lines.append(line)
    return {tuple(lines[i:i + WINDOW]) for i in range(len(lines) - WINDOW + 1)}


def inventory():
    copies = defaultdict(set)
    tracked = subprocess.check_output(
        ["git", "ls-files", "-z", "projects"], cwd=ROOT
    ).decode().split("\0")
    for name in tracked:
        path = Path(name)
        if path.suffix not in {".rs", ".py"} or path.name == "cpt_client.py":
            continue
        if "tests" in path.parts or path.name.startswith("test_") or path.name.endswith("_test.rs"):
            continue
        if (ROOT / path).is_file() and not (ROOT / path).is_symlink():
            for block in windows(ROOT / path):
                copies[block].add(path)
    pairs = defaultdict(int)
    for paths in copies.values():
        for left, right in combinations(sorted(paths), 2):
            if left.parts[1] != right.parts[1]:
                pairs[left, right] += 1
    return sorted(pairs.items(), key=lambda item: (-item[1], item[0]))


if __name__ == "__main__":
    for (a, b), count in inventory():
        print(f"{count}\t{a}\t{b}")
