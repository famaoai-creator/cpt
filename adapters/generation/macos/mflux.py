#!/usr/bin/env python3
"""Use a preinstalled MFLUX runtime and local FLUX.1-schnell weights."""

import os
from pathlib import Path
import platform
import sys


def main():
    if sys.platform != "darwin" or platform.machine() != "arm64":
        raise ValueError("this MFLUX adapter requires Apple Silicon macOS")
    if len(sys.argv) != 5:
        raise ValueError("expected <mflux-generate> <local-model> <prompt-file> <output-png>")
    program, model, prompt, output = map(Path, sys.argv[1:])
    if not program.is_absolute() or not program.is_file():
        raise ValueError("configure an absolute path to mflux-generate")
    if not model.is_absolute() or not model.is_dir():
        raise ValueError("configure an existing absolute local model directory")
    if output.suffix.lower() != ".png" or output.exists():
        raise ValueError("MFLUX needs a new .png output path")

    env = dict(os.environ, HF_HUB_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1")
    os.execve(program, [
        str(program), "--model", str(model), "--base-model", "schnell",
        "--prompt-file", str(prompt), "--output", str(output),
        "--width", "512", "--height", "512", "--steps", "4", "--no-metadata",
    ], env)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        detail = error if isinstance(error, ValueError) else type(error).__name__
        sys.exit(f"MFLUX: {detail}")
