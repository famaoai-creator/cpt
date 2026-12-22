"""Measure end-to-end latency with identical pinned modules at separate paths."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def measure(binary, count, trials):
    module = (Path(__file__).resolve().parents[1] / "tests/fixtures/claude-wasm.wasm").read_bytes()
    pin = hashlib.sha256(module).hexdigest()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "SystemRoot", "TEMP", "TMP")}
        env.update(HOME=tmp, CPT_CONFIG_DIR=tmp, CPT_STATE_DIR=str(root / "state"))
        with (root / "connections.toml").open("w", encoding="utf-8") as config:
            for i in range(count):
                (root / f"demo{i}.wasm").write_bytes(module)
                config.write(f"[demo{i}]\nkind='llm'\nadapter='demo{i}.wasm'\nadapter_sha256='{pin}'\n")
        result = {"paths": count, "samples": trials}
        for args in (["ext", "check"], ["hook", "llm", "demo0"]):
            elapsed = []
            for _ in range(trials + 1):
                start = time.perf_counter()
                run = subprocess.run([binary, *args], cwd=root, env=env, capture_output=True,
                                     input=b'{"hook_event_name":"SessionEnd"}', check=True, timeout=60)
                elapsed.append((time.perf_counter() - start) * 1000)
                if args[0] == "ext" and json.loads(run.stdout)["ok"] is not True:
                    raise RuntimeError("unexpected check result")
                if args[0] == "hook" and run.stdout.strip():
                    raise RuntimeError("unexpected SessionEnd response")
            result[args[0] + "_median_ms"] = round(statistics.median(elapsed[1:]), 1)
        return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    for count in (1, 12):
        print(json.dumps(measure(args.binary.resolve(strict=True), count, 5)))
