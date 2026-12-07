"""Generate real PNG output through the network-disabled CPT command engine."""

import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time


def pilot(cpt, runner, model, additional_runtime, folder):
    config = folder / "config"
    config.mkdir()
    tree = folder / "tree"
    work = tree / "design"
    work.mkdir(parents=True)
    (tree / ".cpt-root.toml").touch()
    label = work / ".label.toml"
    label.write_text('compartment = "design"\nallow = []\n')
    (work / "prompt.txt").write_text("A single red apple on a white plate, studio still life")
    adapter = Path(__file__).resolve().parents[1] / "adapters/generation/macos/mflux.py"
    argv = list(map(str, [Path(sys.executable).resolve(), adapter, runner, model, "{in}", "{out}"]))
    reads = {adapter, runner.parent.parent, model, *additional_runtime}
    reads.update(file.resolve(strict=True) for file in model.rglob("*") if file.is_symlink())
    paths = "\n".join(f"path_{i} = {json.dumps(str(path))}" for i, path in enumerate(sorted(reads)))
    (config / "connections.toml").write_text(f'''
[mflux-local]
kind = "engine"
verb = "image"
exts = ["txt"]
platforms = ["darwin"]
network = false
command = {json.dumps(argv)}
[mflux-local.options]
{paths}
''')
    env = {key: value for key, value in os.environ.items() if not key.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(folder / "state"))
    command = [cpt, "generate", "image", "prompt.txt", "-o", "output.png", "--engine", "mflux-local"]
    denied = subprocess.run(command, cwd=work, env=env, capture_output=True, text=True, timeout=30)
    output = work / "output.png"
    assert denied.returncode != 0 and "allow list" in denied.stderr and not output.exists(), denied.stderr
    label.write_text('compartment = "design"\nallow = ["mflux-local"]\n')
    started = time.monotonic()
    run = subprocess.run(command, cwd=work, env=env, capture_output=True, text=True, timeout=300)
    assert run.returncode == 0, run.stderr
    with output.open("rb") as image:
        header = image.read(24)
        assert header[:8] == b"\x89PNG\r\n\x1a\n" and header[12:16] == b"IHDR"
        assert struct.unpack(">II", header[16:24]) == (512, 512)
    return {"width": 512, "height": 512, "seconds": round(time.monotonic() - started, 1),
            "missing_label_allow": "refused"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpt", type=Path)
    parser.add_argument("mflux_generate", type=Path)
    parser.add_argument("local_model", type=Path)
    parser.add_argument("--read-path", type=Path, action="append", default=[],
                        help="additional read-only model or runtime dependencies")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this pilot requires Apple Silicon macOS")
    with tempfile.TemporaryDirectory(prefix="cpt-mflux-") as temporary:
        print(json.dumps(pilot(
            args.cpt.resolve(strict=True), args.mflux_generate.resolve(strict=True),
            args.local_model.resolve(strict=True),
            [path.resolve(strict=True) for path in args.read_path], Path(temporary).resolve(),
        )))
