#!/usr/bin/env python3
"""Extract cpt documentation, schemas, and live CLI help into corpus_chunks.jsonl."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import PACKAGE_ROOT, resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import CorpusChunk, collect_corpus_chunks

SUBCOMMANDS_FOR_HELP = [
    "new",
    "run",
    "sessions",
    "llms",
    "connections",
    "models",
    "agents",
    "agenda",
    "label",
    "def",
    "agreement",
    "queue",
    "process",
    "kit",
    "filter",
    "judgment",
    "matter",
    "act",
    "fact",
    "knowledge",
    "decisions",
    "ext",
    "config",
    "send",
    "channel",
    "ask",
    "talk",
    "stop",
    "tell",
    "hold",
    "unhold",
    "work",
    "audit",
    "context",
    "cost",
    "close",
    "share",
    "handover",
    "backup",
    "restore",
    "release",
    "autonomy",
    "gate",
    "read",
    "listen",
    "watch",
    "document",
    "intake",
    "loop",
    "update",
    "focus",
    "device",
    "connectors",
    "secret",
    "which",
    "caller",
    "check",
    "policy",
]


def collect_subcommand_helps(cpt_bin: str) -> list[CorpusChunk]:
    """Run `cpt help <subcmd>` for each major subcommand."""
    chunks: list[CorpusChunk] = []
    for sub in SUBCOMMANDS_FOR_HELP:
        try:
            proc = subprocess.run(
                [cpt_bin, "help", sub],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            out = (proc.stdout or "").strip()
            if proc.returncode == 0 and out:
                chunks.append(
                    CorpusChunk(
                        source=f"cpt help {sub}",
                        heading=f"CLI Help: cpt {sub}",
                        content=out,
                    )
                )
        except (OSError, subprocess.SubprocessError):
            continue
    return chunks


def main() -> int:
    parser = argparse.ArgumentParser(description="Extract cpt corpus chunks to JSONL.")
    parser.add_argument("--repo", type=Path, default=None, help="Path to cpt repository")
    parser.add_argument(
        "--out",
        type=Path,
        default=PACKAGE_ROOT / "data" / "corpus_chunks.jsonl",
        help="Output JSONL path",
    )
    args = parser.parse_args()

    repo_dir = args.repo.resolve() if args.repo else resolve_cpt_repo()
    try:
        cpt_bin = resolve_cpt_bin()
    except FileNotFoundError:
        cpt_bin = None

    chunks = collect_corpus_chunks(repo_dir, cpt_bin)
    if cpt_bin:
        chunks.extend(collect_subcommand_helps(cpt_bin))

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("w", encoding="utf-8") as fh:
        for idx, chunk in enumerate(chunks, start=1):
            row = {
                "id": idx,
                "source": chunk.source,
                "heading": chunk.heading,
                "content": chunk.content,
            }
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")

    print(f"Extracted {len(chunks)} chunks -> {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
