#!/usr/bin/env python3
"""Render a reviewed Markdown/design deliverable through `cpt document render`.

Usage: render-deliverable.py /absolute/path/to/cpt <input.md|design.json> <output> --to pptx|docx|xlsx|pdf
The output must not already exist; cpt performs the audited write.
"""
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from cpt_client import Cpt, run  # noqa: E402

SCHEMA = "cpt.deliverable-render/1"
TARGETS = {"pptx", "docx", "xlsx", "pdf"}
MAX_INPUT = 4 * 1024 * 1024


def main():
    args = sys.argv[1:]
    if len(args) != 5 or args[3] != "--to":
        raise ValueError("usage: render-deliverable.py /absolute/path/to/cpt <input.md|design.json> <output> --to pptx|docx|xlsx|pdf")
    exe, input_name, output_name, _flag, target = args
    if target not in TARGETS:
        raise ValueError("--to must be pptx, docx, xlsx or pdf")
    cpt_path = Path(exe)
    if not cpt_path.is_absolute():
        raise ValueError("the cpt executable must be an absolute path")
    source = Path(input_name)
    output = Path(output_name)
    if not source.is_absolute() or not output.is_absolute():
        raise ValueError("input and output must be absolute paths")
    if source.is_symlink() or not source.is_file() or source.stat().st_size > MAX_INPUT:
        raise ValueError("input must be a plain file of at most 4 MiB")
    if output.exists() or output.is_symlink():
        raise ValueError("output already exists; choose a new file (never overwrite deliverables here)")
    client = Cpt(str(cpt_path), cwd=source.parent)
    caller = client.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        raise ValueError("run deliverable rendering as an operator, outside CPT sessions")
    answer = client.call(["document", "render", str(source), "--to", target, "--out", str(output)], "cpt.document-op/1", 4 * 1024 * 1024, timeout=120)
    if not answer.held:
        raise ValueError("cpt document render did not complete")
    print(json.dumps({"schema": SCHEMA, "ok": True, "input": str(source), "output": str(output), "target": target, "document": answer.value}, ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    run(main)
