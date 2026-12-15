#!/usr/bin/env python3
"""Optional LLM-powered synthesizer to expand SFT data from corpus_chunks.jsonl."""

from __future__ import annotations

import argparse
import json
import os
import random
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import DEFAULT_INDEX_PATH, PACKAGE_ROOT, resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import build_index
from cpt_ai.dataset import discover_cpt_subcommands, make_example, make_tool_call, validate_example
from cpt_ai.tools import ToolExecutor

SYNTH_PROMPT = """あなたは `cpt` 専門アシスタント用の学習データ作成者です。
以下の公式ドキュメント抜粋に基づき、日本のユーザーが実際に聞きそうな自然な質問と、アシスタントのツール呼び出し＋回答のシナリオを {n} 件 JSON 配列で作成してください。

利用可能なツール:
- `cpt_help(subcommand)`: CLI のヘルプを確認する
- `cpt_docs_search(query, top_k=2)`: ドキュメント検索を行う
- `cpt_read_cmd(args, cwd=".")`: 読み取り専用 `cpt` コマンドを実行する（`check`, `which`, `label show`, `agreement list`, `audit verify`, `llms`, `queue`, `work list`, `matter list`, `autonomy verify` 等）
- `write_file(path, content, reason)`: `.label.toml` や `.cpt-agreements.toml` 等を書く（`.toml` は正しい TOML 構文にすること）
- `cpt_run_cmd(args, cwd=".", reason)`: 状態変更を伴う `cpt` コマンドを確認付きで実行する

出力形式（厳守、コードブロックなしの純粋な JSON 配列）:
[
  {{
    "user": "ユーザーの日本語質問",
    "steps": [
      {{"tool": "cpt_docs_search", "arguments": {{"query": "...", "top_k": 2}}}},
      {{"tool": "write_file", "arguments": {{"path": "company-a/.label.toml", "content": "...", "reason": "..."}}}}
    ],
    "final_answer": "ツール結果を踏まえた簡潔で正確な日本語の最終回答"
  }}
]

ドキュメント抜粋:
Source: {source}
Heading: {heading}
---
{content}
"""


def _post_chat(api_url: str, api_key: str, model: str, prompt: str) -> str:
    url = api_url.rstrip("/")
    if not url.endswith("/chat/completions"):
        url += "/chat/completions"
    payload = {
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.7,
    }
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {api_key}",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=90) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    return str(data["choices"][0]["message"]["content"])


def _strip_json_fences(raw: str) -> str:
    text = raw.strip()
    if text.startswith("```"):
        lines = text.splitlines()
        if lines and lines[0].startswith("```"):
            lines = lines[1:]
        if lines and lines[-1].strip() == "```":
            lines = lines[:-1]
        text = "\n".join(lines).strip()
    return text


def _materialize_candidate(
    item: dict[str, Any],
    executor: ToolExecutor,
) -> dict[str, Any] | None:
    user_q = str(item.get("user", "")).strip()
    final_ans = str(item.get("final_answer", "")).strip()
    steps = item.get("steps")
    if not user_q or not final_ans or not isinstance(steps, list) or not steps:
        return None

    messages: list[dict[str, Any]] = [{"role": "user", "content": user_q}]
    for idx, step in enumerate(steps, 1):
        if not isinstance(step, dict):
            return None
        tool_name = str(step.get("tool", ""))
        args = step.get("arguments")
        if not isinstance(args, dict):
            return None
        call_id = f"s{idx}"
        if tool_name in {"cpt_help", "cpt_docs_search"}:
            tool_out = executor.execute(tool_name, args)
        elif tool_name == "cpt_read_cmd":
            tool_out = json.dumps(
                {"command": f"cpt {' '.join(str(a) for a in args.get('args', []))}", "exit_code": 0, "stdout": "(verified)", "stderr": ""},
                ensure_ascii=False,
            )
        elif tool_name == "cpt_run_cmd":
            tool_out = json.dumps(
                {"command": f"cpt {' '.join(str(a) for a in args.get('args', []))}", "exit_code": 0, "stdout": "(executed)", "stderr": ""},
                ensure_ascii=False,
            )
        elif tool_name == "write_file":
            tool_out = f"Wrote {len(str(args.get('content', '')).encode('utf-8'))} bytes to {args.get('path', '')}."
        elif tool_name == "read_file":
            tool_out = "(file contents)"
        else:
            return None

        messages.append(
            {"role": "assistant", "content": "", "tool_calls": [make_tool_call(call_id, tool_name, args)]}
        )
        messages.append(
            {"role": "tool", "tool_call_id": call_id, "name": tool_name, "content": tool_out}
        )

    messages.append({"role": "assistant", "content": final_ans})
    return make_example(messages)


def main() -> int:
    parser = argparse.ArgumentParser(description="Synthesize additional SFT data using an LLM API.")
    parser.add_argument(
        "--api-url",
        default="https://generativelanguage.googleapis.com/v1beta/openai",
        help="OpenAI-compatible API base URL",
    )
    parser.add_argument("--api-key-env", default="GEMINI_API_KEY", help="Env var holding the API key")
    parser.add_argument("--model", default="gemini-2.5-flash", help="Teacher model name")
    parser.add_argument("--target-count", type=int, default=1500, help="Target synthesized examples")
    parser.add_argument("--per-chunk", type=int, default=3, help="Examples requested per chunk")
    parser.add_argument(
        "--chunks",
        type=Path,
        default=PACKAGE_ROOT / "data" / "corpus_chunks.jsonl",
        help="Input corpus chunks JSONL",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=PACKAGE_ROOT / "data",
        help="Output directory for train.jsonl and val.jsonl",
    )
    parser.add_argument("--seed", type=int, default=42, help="Random seed")
    args = parser.parse_args()

    api_key = os.environ.get(args.api_key_env, "").strip()
    if not api_key:
        print(
            f"Error: environment variable {args.api_key_env} is not set.\n"
            f"Export it first or use data/train_seed.jsonl directly without synthesis.",
            file=sys.stderr,
        )
        return 2

    if not args.chunks.is_file():
        print(f"Error: chunks file not found: {args.chunks}. Run extract_corpus.py first.", file=sys.stderr)
        return 2

    repo_dir = resolve_cpt_repo()
    cpt_bin = resolve_cpt_bin()
    if not DEFAULT_INDEX_PATH.is_file():
        build_index(repo_dir, cpt_bin, DEFAULT_INDEX_PATH)

    executor = ToolExecutor(default_cwd=repo_dir, cpt_bin=cpt_bin, repo_dir=repo_dir, dry_run=True)
    known_subcommands = discover_cpt_subcommands(cpt_bin)

    chunks = [json.loads(line) for line in args.chunks.read_text(encoding="utf-8").splitlines() if line.strip()]
    rng = random.Random(args.seed)
    rng.shuffle(chunks)

    synthesized: list[dict[str, Any]] = []
    rejected = 0

    for chunk in chunks:
        if len(synthesized) >= args.target_count:
            break
        prompt = SYNTH_PROMPT.format(
            n=args.per_chunk,
            source=chunk["source"],
            heading=chunk["heading"],
            content=chunk["content"][:1800],
        )
        try:
            raw = _post_chat(args.api_url, api_key, args.model, prompt)
            items = json.loads(_strip_json_fences(raw))
        except (urllib.error.URLError, json.JSONDecodeError, KeyError, IndexError) as exc:
            print(f"[warn] chunk {chunk['id']} skipped: {exc}", file=sys.stderr)
            continue

        if not isinstance(items, list):
            continue
        for item in items:
            if not isinstance(item, dict):
                continue
            ex = _materialize_candidate(item, executor)
            if ex is None:
                rejected += 1
                continue
            errs = validate_example(ex, known_subcommands=known_subcommands)
            if errs:
                rejected += 1
                continue
            synthesized.append(ex)
            if len(synthesized) >= args.target_count:
                break

        if len(synthesized) % 30 == 0 and synthesized:
            print(f"Progress: {len(synthesized)}/{args.target_count} valid (rejected={rejected})")

    # Merge with seed dataset if present
    seed_train = args.out_dir / "train_seed.jsonl"
    seed_val = args.out_dir / "val_seed.jsonl"
    combined = list(synthesized)
    for sp in (seed_train, seed_val):
        if sp.is_file():
            for line in sp.read_text(encoding="utf-8").splitlines():
                if line.strip():
                    combined.append(json.loads(line))

    rng.shuffle(combined)
    val_count = max(1, int(round(len(combined) * 0.1)))
    val_rows = combined[:val_count]
    train_rows = combined[val_count:]

    train_out = args.out_dir / "train.jsonl"
    val_out = args.out_dir / "val.jsonl"
    with train_out.open("w", encoding="utf-8") as fh:
        for ex in train_rows:
            fh.write(json.dumps(ex, ensure_ascii=False) + "\n")
    with val_out.open("w", encoding="utf-8") as fh:
        for ex in val_rows:
            fh.write(json.dumps(ex, ensure_ascii=False) + "\n")

    print(
        f"Synthesis done: synthesized={len(synthesized)}, rejected={rejected}, "
        f"total_merged={len(combined)} -> train={len(train_rows)}, val={len(val_rows)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
