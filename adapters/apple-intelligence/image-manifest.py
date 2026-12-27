"""Print an unregistered generation extension for a locally built worker."""
import hashlib
import json
from pathlib import Path

program = Path(__file__).resolve().parents[2] / "target/cpt-apple-ai"
with program.open("rb") as handle:
    data = handle.read(64 * 1024 * 1024 + 1)
if not data or len(data) > 64 * 1024 * 1024:
    raise SystemExit("Build the worker first (maximum 64 MiB).")
print(json.dumps({
    "schema": "cpt.generation-extension/1", "id": "apple-illustration", "backend": "model-tool",
    "capability": "image", "network": False,
    "transport": {"kind": "command", "argv": [str(program), "image-file", "{in}", "{out}"],
                  "sha256": hashlib.sha256(data).hexdigest()},
}))
