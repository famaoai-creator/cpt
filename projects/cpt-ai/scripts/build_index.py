#!/usr/bin/env python3
"""Build the cpt documentation & schema SQLite search index."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import default_index_path, resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import build_index, search_current


def main() -> int:
    parser = argparse.ArgumentParser(description="Build cpt-ai documentation search index.")
    parser.add_argument("--repo", type=Path, default=None, help="Path to cpt repository")
    parser.add_argument("--out", type=Path, default=None, help="Output SQLite path")
    parser.add_argument("--query", type=str, default=None, help="Optional test query after building")
    parser.add_argument("--top-k", type=int, default=5, help="Results to show for --query")
    args = parser.parse_args()

    repo_dir = resolve_cpt_repo(args.repo)
    args.out = args.out or default_index_path(repo_dir)
    try:
        cpt_bin = resolve_cpt_bin(repo_dir)
    except FileNotFoundError:
        cpt_bin = None

    stats = build_index(repo_dir=repo_dir, cpt_bin=cpt_bin, db_path=args.out)
    print(f"Built index: {args.out} (chunks={stats['chunks']}, postings={stats['postings']})")

    if args.query:
        print(f"\nQuery: {args.query}")
        results = search_current(repo_dir, cpt_bin, args.out, args.query, top_k=args.top_k)
        for i, item in enumerate(results, 1):
            print(f"\n--- [{i}] score={item['score']} | {item['source']} | {item['heading']} ---")
            print(str(item["content"])[:500])

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
