#!/usr/bin/env python3
"""Build verified multi-turn Tool-Calling seed dataset (train_seed.jsonl / val_seed.jsonl)."""

from __future__ import annotations

import argparse
import json
import random
import subprocess
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import DEFAULT_INDEX_PATH, PACKAGE_ROOT, resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import build_index, search_index
from cpt_ai.dataset import discover_cpt_subcommands, make_example, make_tool_call, validate_example


def _tool_turn(
    call_id: str,
    name: str,
    arguments: dict[str, Any],
    tool_output: str,
) -> list[dict[str, Any]]:
    return [
        {"role": "assistant", "content": "", "tool_calls": [make_tool_call(call_id, name, arguments)]},
        {"role": "tool", "tool_call_id": call_id, "name": name, "content": tool_output},
    ]


def build_curated_examples(cpt_bin: str, index_path: Path) -> list[dict[str, Any]]:
    """Materialize curated multi-turn setup, verification, and troubleshooting trajectories."""
    specs_path = PACKAGE_ROOT / "data" / "curated_specs.json"
    specs = json.loads(specs_path.read_text(encoding="utf-8"))
    examples: list[dict[str, Any]] = []

    def doc_hit(q: str, top_k: int = 2) -> str:
        hits = search_index(index_path, q, top_k=top_k)
        return "\n\n---\n\n".join(
            f"[{i}] {h['source']} | {h['heading']} (score={h['score']})\n{h['content']}"
            for i, h in enumerate(hits, 1)
        )

    def help_hit(sub: str) -> str:
        args = [cpt_bin, "help", sub] if sub else [cpt_bin, "--help"]
        proc = subprocess.run(args, capture_output=True, text=True, timeout=10, check=False)
        out = (proc.stdout or "") + ("\n" + proc.stderr if proc.stderr else "")
        return f"exit_code={proc.returncode}\n{out.strip()}"

    for spec in specs:
        messages: list[dict[str, Any]] = [{"role": "user", "content": spec["user"]}]
        for step in spec["steps"]:
            raw_out = step["output"]
            if isinstance(raw_out, dict) and "from_docs_search" in raw_out:
                q_spec = raw_out["from_docs_search"]
                out_str = doc_hit(str(q_spec["query"]), int(q_spec.get("top_k", 2)))
            elif isinstance(raw_out, dict) and "from_help" in raw_out:
                out_str = help_hit(str(raw_out["from_help"]))
            elif isinstance(raw_out, (dict, list)):
                out_str = json.dumps(raw_out, ensure_ascii=False)
            else:
                out_str = str(raw_out)
            messages.extend(_tool_turn(step["id"], step["tool"], step["arguments"], out_str))
        messages.append({"role": "assistant", "content": spec["assistant"]})
        examples.append(make_example(messages))

    return examples


def _parse_help_entries(help_text: str) -> list[tuple[str, str, str]]:
    """Parse (subcommand, usage_line, description) blocks from `cpt --help`."""
    entries: list[tuple[str, str, str]] = []
    lines = help_text.splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        stripped = line.lstrip()
        if line.startswith("  cpt ") and not stripped.startswith("cpt help |"):
            usage_parts = [stripped]
            # Collect continuation lines that are part of usage or description
            j = i + 1
            while j < len(lines):
                nxt = lines[j]
                if not nxt.strip() or nxt.startswith("  cpt ") or (nxt and not nxt[0].isspace()):
                    break
                usage_parts.append(nxt.strip())
                j += 1
            block = " ".join(usage_parts)
            tokens = stripped.split()
            if len(tokens) >= 2:
                raw_sub = tokens[1].strip("[],")
                for sub in raw_sub.split("|"):
                    sub = sub.strip("[],")
                    if sub and not sub.startswith("-") and not sub.startswith("<"):
                        entries.append((sub, stripped, block))
            i = j
            continue
        i += 1
    return entries


def build_help_qa_examples(cpt_bin: str) -> list[dict[str, Any]]:
    """Generate grounded `cpt_help` tool-calling trajectories from live `cpt --help`."""
    proc = subprocess.run([cpt_bin, "--help"], capture_output=True, text=True, timeout=10, check=False)
    help_text = (proc.stdout or "") + "\n" + (proc.stderr or "")
    entries = _parse_help_entries(help_text)

    seen_subs: set[str] = set()
    help_cache: dict[str, str] = {}
    examples: list[dict[str, Any]] = []

    question_templates = [
        ("usage", "`cpt {sub}` コマンドの正確な使い方とオプションを確認して教えて。"),
        ("when", "cpt で `{sub}` サブコマンドはどんな時に使いますか？公式ヘルプを確認して要約して。"),
        ("safety", "`cpt {sub}` を実行する前に必要な前提や引数を確認したい。"),
    ]

    for sub, usage_line, block in entries:
        if sub in seen_subs:
            continue
        seen_subs.add(sub)
        if sub not in help_cache:
            hproc = subprocess.run([cpt_bin, "help", sub], capture_output=True, text=True, timeout=10, check=False)
            hout = (hproc.stdout or "") + ("\n" + hproc.stderr if hproc.stderr else "")
            if hproc.returncode != 0 or not hout.strip():
                continue
            help_cache[sub] = f"exit_code={hproc.returncode}\n{hout.strip()}"

        tool_out = help_cache[sub]
        first_lines = "\n".join(tool_out.splitlines()[1:8]).strip()
        is_outside_only = "[person" in tool_out or "Outside sessions" in block

        for kind, tmpl in question_templates:
            user_q = tmpl.format(sub=sub)
            if kind == "usage":
                ans = (
                    f"`cpt help {sub}` を確認した構文は以下のとおりです：\n\n"
                    f"```sh\n{first_lines}\n```\n\n"
                    + (
                        "※ `cpt-ai` は端末上のセッション外から動作するため、ユーザー確認のうえ `cpt_run_cmd` で実行できます（`cpt run` セッション内では `people_only` で拒否されます）。"
                        if is_outside_only
                        else "必要に応じて `cpt_docs_search` で関連リファレンスも確認できます。"
                    )
                )
            elif kind == "when":
                ans = (
                    f"`cpt help {sub}` の内容に基づく用途は次のとおりです：\n\n"
                    f"```\n{first_lines}\n```\n\n"
                    f"実際の運用では引数をこの構文に合わせて指定してください。"
                )
            else:
                ans = (
                    f"`cpt help {sub}` で確認した構文・注意点は以下のとおりです：\n\n"
                    f"```\n{first_lines}\n```\n\n"
                    + (
                        "セッション外（端末や対応する `autonomy.toml` 規則）から実行するコマンドです。`cpt-ai` からは確認プロンプト付きの `cpt_run_cmd` で実行できます。"
                        if is_outside_only
                        else "読み取り系であれば `cpt_read_cmd` でそのまま確認でき、変更系は確認プロンプト付きで実行します。"
                    )
                )
            examples.append(
                make_example(
                    [
                        {"role": "user", "content": user_q},
                        *_tool_turn("h1", "cpt_help", {"subcommand": sub}, tool_out),
                        {"role": "assistant", "content": ans},
                    ]
                )
            )

    return examples


def build_docs_qa_examples(index_path: Path) -> list[dict[str, Any]]:
    """Generate grounded `cpt_docs_search` trajectories from real docs index hits."""
    topics: list[tuple[str, str]] = [
        ("cpt の『コンパートメント（区画）』と `.label.toml` の基本的な置き方を教えて。", "置き方 .label.toml .cpt-root.toml"),
        ("契約（`.cpt-agreements.toml`）で期限付き・片方向開示を設定するにはどう書く？", "契約 .cpt-agreements.toml until"),
        ("開示された情報の『由来の追跡（derived_from）』と又貸し防止の仕組みを教えて。", "由来の追跡 derived_from 又貸し"),
        ("監査ログを検証するコマンドと、壊れていた場合の復旧方法は？", "cpt audit verify restore"),
        ("`.label.toml` の `allow` に書ける接続先名の意味を教えて。", "接続先 allow claude web ドット入り"),
        ("Claude Code を `cpt run` で起動したときのサンドボックスとフックの仕組みは？", "cpt run サンドボックス Seatbelt フック"),
        ("Codex を `cpt run --llm codex` で動かすときの制約や注意点は？", "Codex で動かす CODEX_HOME サンドボックス"),
        ("ローカルの Ollama や LM Studio を `connections.toml` に設定するにはどうする？", "connections.toml agent api localhost 11434"),
        ("`cpt llms` コマンドは何を調べて何を表示するの？", "cpt llms localhost モデル一覧"),
        ("`cpt autonomy` の影モード（shadow）と live の違いを教えて。", "影モード shadow live autonomy"),
        ("`cpt autonomy init` の `autonomous`、`fsa`、`nist` ひな形の違いは？", "autonomy init autonomous fsa nist"),
        ("`cpt hold` と `cpt unhold` のスコープ（`all`、`compartment:` など）を教えて。", "cpt hold unhold scope breaker"),
        ("`doubtful.toml` と『疑わしい判断（went-ahead / keys-disagree）』の通知とは？", "doubtful.toml went-ahead keys-disagree"),
        ("規則に任せられず『人に残る判断』には何がある？", "人に残る判断 autonomy init ext accept"),
        ("`cpt ext accept` や `cpt ext status` が必要なタイミングを教えて。", "cpt ext status accept"),
        ("`connections.toml` や `autonomy.toml` で SHA-256 ピンを書くときの形式とエラー対策は？", "SHA-256 64 hex digits ピン"),
        ("`cpt queue` で待機する項目と `cpt queue answer` の使い方は？", "cpt queue answer 質問"),
        ("案件（matter）と工程（process）の進み方・`cpt matter tick` の役割は？", "cpt matter list tick 工程"),
        ("コネクタへの書き込み（`cpt act`）の pending と `settle` について教えて。", "cpt act list deliver settle"),
        ("`cpt talk` で複数エージェントを会話させるときの由来の引き継ぎ方は？", "cpt talk 由来の印"),
        ("`[role.<名前>]` で役割ごとに権限・書けるフォルダを絞る方法は？", "role.reviewer write shell false"),
        ("シェルのない役割がファイル一覧や形状を調べる MCP ツールは？", "MCP ツール list inspect"),
        ("未管理のソースツリーをコピーせずに読むレシピ R1 の手順は？", "R1 Analyze unmanaged source path"),
        ("機密データを `inbox/` に置いて読むレシピ R2 の手順は？", "R2 inbox read-only"),
        ("ソースのコピーを編集・テストするレシピ R3 の手順は？", "R3 Analyze and edit copy work"),
        ("全コンパートメント共通の読み取り専用フォルダ `common/`（R5）の使い方は？", "R5 common read-only"),
        ("`cpt work run` と `cpt work review` の流れを教えて。", "cpt work run review list"),
        ("`cpt intake poll` と `cpt intake status` の役割は？", "cpt intake poll status"),
        ("`cpt loop` の設定（`loops.toml`）とスケジュール登録について教えて。", "cpt loop schedule loops.toml"),
        ("`cpt backup` と `cpt restore` の手順と注意点を教えて。", "cpt backup plan pack restore"),
        ("`cpt handover` でコンパートメントを引き渡す手順を教えて。", "cpt handover plan pack verify"),
        ("`until` と `grace` を使ったコンパートメントの期限管理（closing/closed）は？", "until grace closing closed lifecycle"),
        ("`cpt secret set` と `key_secret` で API キーをコンパートメントごとに分ける方法は？", "key_secret cpt secret set"),
        ("`claude-ai` コネクタと `[reads]`・`[confirm]` の使い分けを教えて。", "claude-ai reads confirm"),
        ("`chatgpt` アプリを Codex セッションから使うときの `allow` の書き方は？", "chatgpt アプリ codex_apps"),
        ("`cpt ask` でプログラムからエージェントを呼び出すときの引数は？", "cpt ask carries"),
        ("`cpt send` と `[channel.<name>]` でコンパートメント外にメッセージを送る仕組みは？", "cpt send channel.toml"),
        ("`cpt decisions`（決定台帳）で論点を記録・確定する流れは？", "cpt decisions raise propose decide"),
        ("`cpt filter check` と `filters.toml` の検査タイミングは？", "cpt filter check filters.toml"),
        ("`cpt knowledge promote` でメモを `common/knowledge/` に昇格するルールは？", "cpt knowledge promote common"),
        ("`cpt kit check` と `cpt kit install` でキットを導入する手順は？", "cpt kit check install status"),
        ("`cpt def add` で型付き定義（`defs/`）を追加する方法は？", "cpt def add defs"),
        ("`cpt agenda` で予定・期限・リマインダーを管理するコマンドは？", "cpt agenda add done"),
        ("`cpt device capture` と `cpt focus` の関係を教えて。", "cpt focus device capture"),
        ("`cpt read` / `listen` / `watch` と `cpt document` の使い分けは？", "cpt read listen document pdf"),
        ("`cpt cost` の `model-prices.json` と予算チェックの仕様は？", "model-prices.json cpt cost"),
        ("`people_only` エラー（終了コード 1）が出るのはどんな操作のとき？", "people_only 終了コード 1"),
        ("入れ子のコンパートメント（`inner`）を `.label.toml` に書くときのルールは？", "inner 入れ子 .label.toml"),
        ("`cpt caller` で `unclear` と判定されたときの確認項目は？", "cpt caller unclear launches parents"),
        ("`cpt box` でエージェント実行用サンドボックスを点検する方法は？", "cpt box box.toml"),
        ("`cpt tools install` とピン固定（SHA-256）の役割は？", "cpt tools install pin"),
        ("`cpt context` で会話のコンテキスト使用率を確認する方法は？", "cpt context over"),
        ("`cpt gate replay` でゲートポリシーを事前検証する方法は？", "cpt gate replay cedar"),
        ("`cpt judgment stats` でレビュー役の成績を確認する方法は？", "cpt judgment stats settled.json"),
        ("`cpt update` でビルド更新を安全に適用する流れは？", "cpt update list run updates.toml"),
        ("`cpt stop` と `cpt tell` で実行中セッションを制御する方法は？", "cpt stop tell run"),
        ("`cpt work retract` で受理済み成果物を取り下げる手順は？", "cpt work retract"),
        ("`cpt console grant` の用途と制限は？", "cpt console grant"),
        ("`cpt store` と `cpt dialog` はどんなプログラムが使う？", "cpt store dialog"),
        ("`cpt mcp` と `cpt __mcp-bridge` の JSON-RPC 制限（64MiB 等）は？", "mcp-bridge 64MiB -32600"),
    ]

    examples: list[dict[str, Any]] = []
    for question, query in topics:
        hits = search_index(index_path, query, top_k=2)
        if not hits:
            continue
        tool_out = "\n\n---\n\n".join(
            f"[{i}] {h['source']} | {h['heading']} (score={h['score']})\n{h['content']}"
            for i, h in enumerate(hits, 1)
        )
        top = hits[0]
        snippet = str(top["content"]).strip()
        if len(snippet) > 900:
            snippet = snippet[:900].rstrip() + "..."
        answer = (
            f"公式ドキュメント（`{top['source']}` / `{top['heading']}`）の検索結果に基づく回答です。\n\n"
            f"{snippet}\n\n"
            f"詳細は `cpt_docs_search` または `cpt_help` で該当セクション・コマンドを確認しながら進めてください。"
        )
        examples.append(
            make_example(
                [
                    {"role": "user", "content": question},
                    *_tool_turn("d1", "cpt_docs_search", {"query": query, "top_k": 2}, tool_out),
                    {"role": "assistant", "content": answer},
                ]
            )
        )
    return examples


def main() -> int:
    parser = argparse.ArgumentParser(description="Build validated SFT seed dataset.")
    parser.add_argument("--repo", type=Path, default=None, help="Path to cpt repository")
    parser.add_argument("--index", type=Path, default=DEFAULT_INDEX_PATH, help="Docs SQLite index path")
    parser.add_argument("--out-dir", type=Path, default=PACKAGE_ROOT / "data", help="Output directory")
    parser.add_argument("--val-ratio", type=float, default=0.1, help="Validation split ratio")
    parser.add_argument("--seed", type=int, default=42, help="Random seed")
    args = parser.parse_args()

    repo_dir = args.repo.resolve() if args.repo else resolve_cpt_repo()
    cpt_bin = resolve_cpt_bin()

    if not args.index.is_file():
        build_index(repo_dir, cpt_bin, args.index)

    known_subcommands = discover_cpt_subcommands(cpt_bin)
    curated = build_curated_examples(cpt_bin, args.index)
    help_qa = build_help_qa_examples(cpt_bin)
    docs_qa = build_docs_qa_examples(args.index)

    all_examples = curated + help_qa + docs_qa
    valid_examples: list[dict[str, Any]] = []
    validation_errors: list[tuple[int, list[str]]] = []

    for idx, ex in enumerate(all_examples):
        errs = validate_example(ex, known_subcommands=known_subcommands)
        if errs:
            validation_errors.append((idx, errs))
        else:
            valid_examples.append(ex)

    if validation_errors:
        print(f"Validation errors found ({len(validation_errors)}):", file=sys.stderr)
        for idx, errs in validation_errors[:10]:
            print(f"  example #{idx}: {errs}", file=sys.stderr)
        return 1

    rng = random.Random(args.seed)
    rng.shuffle(valid_examples)
    val_count = max(1, int(round(len(valid_examples) * args.val_ratio)))
    val_examples = valid_examples[:val_count]
    train_examples = valid_examples[val_count:]

    args.out_dir.mkdir(parents=True, exist_ok=True)
    train_path = args.out_dir / "train_seed.jsonl"
    val_path = args.out_dir / "val_seed.jsonl"

    with train_path.open("w", encoding="utf-8") as fh:
        for ex in train_examples:
            fh.write(json.dumps(ex, ensure_ascii=False) + "\n")
    with val_path.open("w", encoding="utf-8") as fh:
        for ex in val_examples:
            fh.write(json.dumps(ex, ensure_ascii=False) + "\n")

    print(
        f"Seed dataset built cleanly: total={len(valid_examples)} "
        f"(curated={len(curated)}, help_qa={len(help_qa)}, docs_qa={len(docs_qa)})"
    )
    print(f"  train -> {train_path} ({len(train_examples)} examples)")
    print(f"  val   -> {val_path} ({len(val_examples)} examples)")
    print(f"  validation_errors = 0")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
