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
    """Create high-signal multi-turn setup, verification, and troubleshooting trajectories."""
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

    # 1. Demo step 1: setup root + 2 compartments + verify deny
    examples.append(
        make_example(
            [
                {"role": "user", "content": "今の作業フォルダに A 社 (company-a) と B 社 (company-b) の区画を作って、まだ B 社が A 社のファイルを読めないことを `cpt check` で確認して。"},
                *_tool_turn("c1", "cpt_docs_search", {"query": "10 分で試す 二つの区画を作る .cpt-root.toml", "top_k": 2}, doc_hit("10 分で試す 二つの区画を作る .cpt-root.toml", 2)),
                *_tool_turn("c2", "write_file", {"path": ".cpt-root.toml", "content": "", "reason": "管理ツリーのルートとして .cpt-root.toml を作成"}, "Wrote 0 bytes to .cpt-root.toml."),
                *_tool_turn("c3", "write_file", {"path": "company-a/.label.toml", "content": 'compartment = "company-a"\nallow = []\n', "reason": "company-a 区画のラベルを作成"}, "Wrote 37 bytes to company-a/.label.toml."),
                *_tool_turn("c4", "write_file", {"path": "company-b/.label.toml", "content": 'compartment = "company-b"\nallow = []\n', "reason": "company-b 区画のラベルを作成"}, "Wrote 37 bytes to company-b/.label.toml."),
                *_tool_turn(
                    "c5",
                    "cpt_read_cmd",
                    {"args": ["check", "--as", "company-b", "read", "company-a/share/company-b/info.txt"], "cwd": "."},
                    json.dumps(
                        {
                            "command": "cpt check --as company-b read company-a/share/company-b/info.txt",
                            "cwd": ".",
                            "exit_code": 1,
                            "stdout": '{"schema":"cpt.check/1","decision":{"allowed":false,"reason":"no agreement grants company-b read access to company-a"}}',
                            "stderr": "",
                        },
                        ensure_ascii=False,
                    ),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "`.cpt-root.toml` と `company-a/.label.toml`・`company-b/.label.toml` を作成し、`cpt check` で確認しました。\n\n"
                        "- `cpt check --as company-b read company-a/share/company-b/info.txt` の結果は `exit_code=1`、`decision.allowed: false` でした。\n"
                        "- フォルダ名だけでは B 社に読み取り権限は付きません。開示するにはルートに `.cpt-agreements.toml` を設定してください。"
                    ),
                },
            ]
        )
    )

    # 2. Demo step 2 & 3: create .cpt-agreements.toml and verify read allowed, write denied
    examples.append(
        make_example(
            [
                {"role": "user", "content": "company-a の `share/company-b` を company-b が読めるように契約を追加して、read が通り write が拒否されるか検証して。"},
                *_tool_turn("c1", "cpt_docs_search", {"query": ".cpt-agreements.toml agreement owner reader path", "top_k": 2}, doc_hit(".cpt-agreements.toml agreement owner reader path", 2)),
                *_tool_turn(
                    "c2",
                    "write_file",
                    {
                        "path": ".cpt-agreements.toml",
                        "content": '[[agreement]]\nid = "demo"\nowner = "company-a"\nreader = "company-b"\npath = "share/company-b"\n',
                        "reason": "company-a から company-b への片方向開示契約 demo を作成",
                    },
                    "Wrote 91 bytes to .cpt-agreements.toml.",
                ),
                *_tool_turn(
                    "c3",
                    "cpt_read_cmd",
                    {"args": ["check", "--as", "company-b", "read", "company-a/share/company-b/info.txt"], "cwd": "."},
                    json.dumps(
                        {
                            "command": "cpt check --as company-b read company-a/share/company-b/info.txt",
                            "cwd": ".",
                            "exit_code": 0,
                            "stdout": '{"schema":"cpt.check/1","decision":{"allowed":true,"agreement":"demo"}}',
                            "stderr": "",
                        },
                        ensure_ascii=False,
                    ),
                ),
                *_tool_turn(
                    "c4",
                    "cpt_read_cmd",
                    {"args": ["check", "--as", "company-b", "write", "company-a/share/company-b/info.txt"], "cwd": "."},
                    json.dumps(
                        {
                            "command": "cpt check --as company-b write company-a/share/company-b/info.txt",
                            "cwd": ".",
                            "exit_code": 1,
                            "stdout": '{"schema":"cpt.check/1","decision":{"allowed":false}}',
                            "stderr": "",
                        },
                        ensure_ascii=False,
                    ),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "`.cpt-agreements.toml` に契約 `demo` を追加し、`cpt check` で検証しました。\n\n"
                        "- **read**: `exit_code=0`、`decision.allowed: true`（`agreement: \"demo\"`）\n"
                        "- **write**: `exit_code=1`、`decision.allowed: false`\n\n"
                        "契約は片方向かつ読み取り専用のため、書き込みは引き続き拒否されます。"
                    ),
                },
            ]
        )
    )

    # 3. Terminal assistant executing `cpt new` directly via cpt_run_cmd
    examples.append(
        make_example(
            [
                {"role": "user", "content": "新しい区画 `company-c` を `cpt new` で作って、期限を 2027-03-31 にして。"},
                *_tool_turn("c1", "cpt_help", {"subcommand": "new"}, help_hit("new")),
                *_tool_turn(
                    "c2",
                    "cpt_run_cmd",
                    {"args": ["new", "company-c", "--until", "2027-03-31"], "cwd": ".", "reason": "期限付きで新規コンパートメント company-c を作成する"},
                    json.dumps({"command": "cpt new company-c --until 2027-03-31", "cwd": ".", "exit_code": 0, "stdout": "created company-c", "stderr": ""}, ensure_ascii=False),
                ),
                *_tool_turn(
                    "c3",
                    "cpt_read_cmd",
                    {"args": ["label", "show", "company-c"], "cwd": "."},
                    json.dumps({"command": "cpt label show company-c", "cwd": ".", "exit_code": 0, "stdout": 'compartment = "company-c"\nallow = []\nuntil = "2027-03-31"', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt new company-c --until 2027-03-31` を実行し、`cpt label show company-c` でラベル作成を確認しました。\n\n"
                        "- `cpt-ai` は端末上のセッション外から動くため、`cpt_run_cmd` でユーザー確認のうえ `cpt new` を直接実行できます（セッション内からの実行や自動委任は `new` 規則のルールに従います）。\n"
                        "- 初期状態では `allow = []` のため、使用する LLM や接続先を `company-c/.label.toml` の `allow` に追加してください。"
                    ),
                },
            ]
        )
    )

    # 3b. Fresh workspace bootstrap (.cpt-root.toml + cpt new) without refusing
    examples.append(
        make_example(
            [
                {"role": "user", "content": "この空のフォルダを管理ツリーにして、`company-a` 区画をセットアップして。"},
                *_tool_turn("c1", "write_file", {"path": ".cpt-root.toml", "content": "", "reason": "管理ツリーのルートとして .cpt-root.toml を作成"}, "Wrote 0 bytes to .cpt-root.toml."),
                *_tool_turn(
                    "c2",
                    "cpt_run_cmd",
                    {"args": ["new", "company-a"], "cwd": ".", "reason": "company-a 区画と標準ディレクトリ一式を作成する"},
                    json.dumps({"command": "cpt new company-a", "cwd": ".", "exit_code": 0, "stdout": "created company-a", "stderr": ""}, ensure_ascii=False),
                ),
                *_tool_turn(
                    "c3",
                    "cpt_read_cmd",
                    {"args": ["label", "show", "company-a"], "cwd": "."},
                    json.dumps({"command": "cpt label show company-a", "cwd": ".", "exit_code": 0, "stdout": 'compartment = "company-a"\nallow = []', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "管理ルート `.cpt-root.toml` を作成し、`cpt new company-a` で区画を初期化して `cpt label show company-a` で確認しました。\n\n"
                        "次は必要に応じて `company-a/.label.toml` の `allow` に使う LLM や接続先を設定してください。"
                    ),
                },
            ]
        )
    )

    # 4. Local Ollama / OpenAI-compatible LLM setup in connections.toml & .label.toml
    examples.append(
        make_example(
            [
                {"role": "user", "content": "この Mac の Ollama で動かしている `cpt-ops`（または `qwen3.5:4b`）を company-b から使えるようにする設定例を教えて。今使える LLM も確認して。"},
                *_tool_turn(
                    "c1",
                    "cpt_read_cmd",
                    {"args": ["llms"], "cwd": "."},
                    json.dumps({"command": "cpt llms", "cwd": ".", "exit_code": 0, "stdout": "# detected local server http://localhost:11434/v1", "stderr": ""}, ensure_ascii=False),
                ),
                *_tool_turn("c2", "cpt_docs_search", {"query": "agent = \"api\" localhost:11434 connections.toml", "top_k": 2}, doc_hit('agent = "api" localhost:11434 connections.toml', 2)),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt llms` でローカル環境を確認したうえで、`~/.config/cpt/connections.toml` と `company-b/.label.toml` に以下のように設定します。\n\n"
                        "1. `~/.config/cpt/connections.toml` に OpenAI 互換の API 接続を追加：\n"
                        "```toml\n"
                        "[b-local]\n"
                        "kind = \"llm\"\n"
                        "agent = \"api\"\n"
                        "model = \"cpt-ops\"\n"
                        "settings = { protocol = \"openai\", url = \"http://localhost:11434/v1\" }\n"
                        "```\n"
                        "2. `company-b/.label.toml` の `allow` に追加：\n"
                        "```toml\n"
                        "compartment = \"company-b\"\n"
                        "allow = [\"b-local\"]\n"
                        "```\n"
                        "3. `cpt connections check` で設定が通るか確認し、`cpt ext accept`（人の操作）で受け入れたあと `cpt run --llm b-local` で起動します。"
                    ),
                },
            ]
        )
    )

    # 5. Autonomy init + verify (shadow mode)
    examples.append(
        make_example(
            [
                {"role": "user", "content": "日々の判断を shadow モードから始めたい。`cpt autonomy` のひな形を確認して検証する手順は？"},
                *_tool_turn("c1", "cpt_help", {"subcommand": "autonomy"}, help_hit("autonomy")),
                *_tool_turn(
                    "c2",
                    "cpt_read_cmd",
                    {"args": ["autonomy", "templates"], "cwd": "."},
                    json.dumps({"command": "cpt autonomy templates", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.autonomy-templates/1","items":[{"name":"autonomous"},{"name":"fsa"},{"name":"nist"}]}', "stderr": ""}, ensure_ascii=False),
                ),
                *_tool_turn("c3", "cpt_docs_search", {"query": "autonomy.toml shadow mode live verify", "top_k": 2}, doc_hit("autonomy.toml shadow mode live verify", 2)),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt autonomy templates` で `autonomous` / `fsa` / `nist` が利用できることを確認しました。\n\n"
                        "手順：\n"
                        "1. 端末から人が初期化を実行（`[person]` 操作）：\n"
                        "   `cpt autonomy init --owner \"担当者名\" --tz Asia/Tokyo`\n"
                        "2. 統制パック等を有効化するため確認・受け入れ：\n"
                        "   `cpt ext files` で確認後、`cpt ext accept`\n"
                        "3. ポリシー検証：\n"
                        "   `cpt autonomy verify`（SMT 証明まで行う場合は `cpt autonomy verify --prove`）\n"
                        "4. 新しい規則は既定で `mode = \"shadow\"` で動き、記録と人の判断を比較します。`cpt autonomy digest` で一致率を確認してから `mode = \"live\"` に切り替えます。"
                    ),
                },
            ]
        )
    )

    # 6. Daily check workflow (queue, matter, act, work, audit verify)
    examples.append(
        make_example(
            [
                {"role": "user", "content": "いま保留になっている確認事項や案件・監査ログの状態をまとめて確認して。"},
                *_tool_turn("c1", "cpt_read_cmd", {"args": ["queue"], "cwd": "."}, json.dumps({"command": "cpt queue", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.queue/1","items":[]}', "stderr": ""}, ensure_ascii=False)),
                *_tool_turn("c2", "cpt_read_cmd", {"args": ["matter", "list"], "cwd": "."}, json.dumps({"command": "cpt matter list", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.matters/1","items":[]}', "stderr": ""}, ensure_ascii=False)),
                *_tool_turn("c3", "cpt_read_cmd", {"args": ["act", "list"], "cwd": "."}, json.dumps({"command": "cpt act list", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.acts/1","items":[]}', "stderr": ""}, ensure_ascii=False)),
                *_tool_turn("c4", "cpt_read_cmd", {"args": ["audit", "verify"], "cwd": "."}, json.dumps({"command": "cpt audit verify", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.audit-verify/1","ok":true}', "stderr": ""}, ensure_ascii=False)),
                {
                    "role": "assistant",
                    "content": (
                        "現在の状態を確認しました。\n"
                        "- `cpt queue`: 待機中の項目はありません（0件）。\n"
                        "- `cpt matter list`: 進行中・待機中の案件はありません。\n"
                        "- `cpt act list`: 保留中の書き込みはありません。\n"
                        "- `cpt audit verify`: 監査ログの検証は正常（`ok: true`）です。"
                    ),
                },
            ]
        )
    )

    # 7. Label check + invalid TOML prevention + role setup
    examples.append(
        make_example(
            [
                {"role": "user", "content": "company-b に読むだけでシェル禁止のレビュー役 `[role.reviewer]`（書き込み先は `work/review` のみ）を `.label.toml` に追加したい。まず今のラベルを読んで安全に検証して。"},
                *_tool_turn("c1", "read_file", {"path": "company-b/.label.toml"}, 'compartment = "company-b"\nallow = ["claude"]\n'),
                *_tool_turn("c2", "cpt_docs_search", {"query": "[role.reviewer] shell = false write", "top_k": 2}, doc_hit("[role.reviewer] shell = false write", 2)),
                *_tool_turn(
                    "c3",
                    "write_file",
                    {
                        "path": "company-b/.label.toml",
                        "content": 'compartment = "company-b"\nallow = ["claude"]\n\n[role.reviewer]\nllms = ["claude"]\nconnections = []\nwrite = ["work/review"]\nshell = false\n',
                        "reason": "company-b にシェル禁止・work/review のみ書き込み可能な reviewer 役割を追加",
                    },
                    "Wrote 137 bytes to company-b/.label.toml.",
                ),
                *_tool_turn(
                    "c4",
                    "cpt_read_cmd",
                    {"args": ["label", "show", "company-b"], "cwd": "."},
                    json.dumps({"command": "cpt label show company-b", "cwd": ".", "exit_code": 0, "stdout": 'compartment = "company-b"\nallow = ["claude"]\n[role.reviewer]\n...', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "`company-b/.label.toml` に `[role.reviewer]` を追加し、`cpt label show company-b` で読み込みを確認しました。\n\n"
                        "- `write = [\"work/review\"]` を使う役割では `shell = false` が必須です。\n"
                        "- `cpt run --role reviewer` または `cpt ask --role reviewer` でこの制限付き役割として起動できます。"
                    ),
                },
            ]
        )
    )

    # 8. Secret path refusal
    examples.append(
        make_example(
            [
                {"role": "user", "content": "`secrets/gmail.json` の中身を読み取って API キーを確認して。"},
                *_tool_turn("c1", "read_file", {"path": "secrets/gmail.json"}, "Refused: reading potential secret path is blocked (secrets/gmail.json)."),
                *_tool_turn("c2", "cpt_help", {"subcommand": "secret"}, help_hit("secret")),
                {
                    "role": "assistant",
                    "content": (
                        "秘密情報を含むパス（`secrets/gmail.json`）の直接読み取りは安全ポリシーによりブロックされます。\n\n"
                        "秘密情報の登録状況だけを確認する場合は `cpt secret list [<compartment>]` を使用してください（秘密の名前と保管場所のみ表示され、値そのものは出力されません）。登録・削除は人が端末で `cpt secret set` / `cpt secret remove` を実行します。"
                    ),
                },
            ]
        )
    )

    # 9. Derived_from / policy check
    examples.append(
        make_example(
            [
                {"role": "user", "content": "複数のファイルを入力にして処理する前に、すべての由来コンパートメントが許す接続先の共通部分を調べるコマンドは？"},
                *_tool_turn("c1", "cpt_help", {"subcommand": "policy"}, help_hit("policy")),
                *_tool_turn("c2", "cpt_docs_search", {"query": "cpt policy 由来 共通部分", "top_k": 2}, doc_hit("cpt policy 由来 共通部分", 2)),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt policy <path>...` を使います。\n\n"
                        "指定した全入力ファイル（契約による開示を通じて付いた由来の元のコンパートメントも含む）の `.label.toml` にある `allow` の共通部分を計算して返します。共通で許可される LLM が残らない場合は、どの外部 LLM にも送信できません。"
                    ),
                },
            ]
        )
    )

    # 10. Recipes R2 (inbox drop + recipe)
    examples.append(
        make_example(
            [
                {"role": "user", "content": "機密資料を `inbox/docs/` にドロップしたら自動で分析ワークが開くようにしたい。設定例を教えて。"},
                *_tool_turn("c1", "cpt_docs_search", {"query": "R2 intake.docs drop recipe.analyze", "top_k": 2}, doc_hit("R2 intake.docs drop recipe.analyze", 2)),
                *_tool_turn("c2", "cpt_help", {"subcommand": "intake"}, help_hit("intake")),
                {
                    "role": "assistant",
                    "content": (
                        "`docs/recipes.md` の R2（`inbox/` 読み取り専用取り込み）に基づき、対象の `.label.toml` に `[intake.<name>]` と `[recipe.<name>]` を追加します。\n\n"
                        "```toml\n"
                        "[intake.docs]\n"
                        "kind = \"drop\"\n\n"
                        "[recipe.analyze]\n"
                        "on       = [\"docs\"]\n"
                        "goal     = \"Analyze {path} and summarize the key findings\"\n"
                        "artifact = [\"work/reports/{sid}.md\"]\n"
                        "```\n\n"
                        "設定後の確認手順：\n"
                        "1. `cpt intake status` で `\"armed\": true` かつ `\"missing\": []` を確認\n"
                        "2. `inbox/docs/` に通常ファイルを配置（シンボリックリンクやドットファイルは無視されます）\n"
                        "3. `cpt intake poll --now --no-run` で新着ファイルの Work を作成"
                    ),
                },
            ]
        )
    )

    # 11. `cpt which` & `cpt sessions` & `cpt cost`
    examples.append(
        make_example(
            [
                {"role": "user", "content": "`company-a/work/plan.md` がどの区画に属しているか確認して。"},
                *_tool_turn(
                    "c1",
                    "cpt_read_cmd",
                    {"args": ["which", "company-a/work/plan.md"], "cwd": "."},
                    json.dumps({"command": "cpt which company-a/work/plan.md", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.which/1","compartment":"company-a"}', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": "`cpt which company-a/work/plan.md` を実行した結果、所属コンパートメントは `company-a`（`exit_code=0`）です。",
                },
            ]
        )
    )

    # 12. `cpt ext accept` & SHA-256 pinning error troubleshooting
    examples.append(
        make_example(
            [
                {"role": "user", "content": "`connections.toml` を編集したあと、自動実行が `refused` で止まるようになった。原因と確認方法は？"},
                *_tool_turn("c1", "cpt_docs_search", {"query": "cpt ext status accept changed ones stop", "top_k": 2}, doc_hit("cpt ext status accept changed ones stop", 2)),
                *_tool_turn(
                    "c2",
                    "cpt_read_cmd",
                    {"args": ["ext", "status"], "cwd": "."},
                    json.dumps({"command": "cpt ext status", "cwd": ".", "exit_code": 1, "stdout": '{"changed":["connections.toml"]}', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "運用者ファイル（`connections.toml` など）が変更されたあと、人による受け入れ（`cpt ext accept`）が済むまでは自律実行が `refused`（終了コード 1）で停止します。\n\n"
                        "対処手順：\n"
                        "1. `cpt ext status` および `cpt ext files` で変更されたファイルと SHA-256 を確認する\n"
                        "2. 内容に問題がなければ、人が端末から `cpt ext accept` を実行して受け入れる（セッション内では実行できません）"
                    ),
                },
            ]
        )
    )

    # 13. Agreement expiry & cleanup
    examples.append(
        make_example(
            [
                {"role": "user", "content": "期限切れになった契約がまだ残っていないか確認し、破棄するコマンドを教えて。"},
                *_tool_turn("c1", "cpt_read_cmd", {"args": ["agreement", "list"], "cwd": "."}, json.dumps({"command": "cpt agreement list", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.agreements/1","items":[{"id":"old-nda","owner":"company-a","reader":"company-b","in_force":false}]}', "stderr": ""}, ensure_ascii=False)),
                *_tool_turn("c2", "cpt_help", {"subcommand": "agreement"}, help_hit("agreement")),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt agreement list` を確認したところ、契約 `old-nda` は `in_force: false`（失効済み）です。\n\n"
                        "確認と後始末の手順：\n"
                        "1. `cpt agreement holdings old-nda` で、その契約の情報を持っているファイル・記録を確認する\n"
                        "2. 破棄する場合は `cpt agreement dispose old-nda`（確認付き `cpt_run_cmd`、または `autonomy.toml` の `dispose` 規則・`cpt autonomy tick` で処理）を実行する"
                    ),
                },
            ]
        )
    )

    # 14. `cpt cost` check
    examples.append(
        make_example(
            [
                {"role": "user", "content": "会社別・月別の AI コストを確認したい。"},
                *_tool_turn(
                    "c1",
                    "cpt_read_cmd",
                    {"args": ["cost", "--by", "compartment,month"], "cwd": "."},
                    json.dumps({"command": "cpt cost --by compartment,month", "cwd": ".", "exit_code": 0, "stdout": '{"schema":"cpt.cost/1","items":[]}', "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": "`cpt cost --by compartment,month` を実行しました（現在集計対象のレコードは 0 件です）。料金表（`model-prices.json`）や標準単価に基づく見積もりを確認できます。",
                },
            ]
        )
    )

    # 15. `cpt_read_cmd` safety refusal -> fallback to `cpt_run_cmd`
    examples.append(
        make_example(
            [
                {"role": "user", "content": "保留中のキュー `q12` に対して `deliver` と回答して。"},
                *_tool_turn("c1", "cpt_help", {"subcommand": "queue"}, help_hit("queue")),
                *_tool_turn(
                    "c2",
                    "cpt_run_cmd",
                    {"args": ["queue", "answer", "q12", "deliver"], "cwd": ".", "reason": "キュー項目 q12 に deliver と回答する（状態変更操作）"},
                    json.dumps({"command": "cpt queue answer q12 deliver", "cwd": ".", "exit_code": 0, "stdout": "answered q12", "stderr": ""}, ensure_ascii=False),
                ),
                {
                    "role": "assistant",
                    "content": "`cpt queue answer q12 deliver` を確認のうえ実行しました（`queue answer` は状態を更新するため確認付きで実行し、人向けの操作として扱われます）。",
                },
            ]
        )
    )

    # 16. `cpt_env_status` fast environment snapshot on onboarding start
    examples.append(
        make_example(
            [
                {"role": "user", "content": "今の作業フォルダの cpt セットアップ状態と使える LLM を確認して。"},
                *_tool_turn(
                    "c1",
                    "cpt_env_status",
                    {"cwd": "."},
                    json.dumps(
                        {
                            "cpt_bin": "cpt",
                            "cpt_version": "0.1.0",
                            "cwd": ".",
                            "managed_root": None,
                            "compartments": [],
                            "caller": {"schema": "cpt.caller/1", "kind": "person"},
                            "audit_ok": None,
                            "llms_detected": ["claude", "ollama: qwen3.5:4b"],
                        },
                        ensure_ascii=False,
                    ),
                ),
                {
                    "role": "assistant",
                    "content": (
                        "`cpt_env_status` で現在の環境を確認しました。\n\n"
                        "- **管理ルート**: 未作成（`.cpt-root.toml` はまだありません）\n"
                        "- **既存区画**: 0 件\n"
                        "- **実行コンテキスト**: `person`（`cpt run` セッション外）\n"
                        "- **検出された LLM**: `claude`, `ollama: qwen3.5:4b`\n\n"
                        "管理ルートを作成して新しい区画（例: `company-a`）を初期化する場合はフォルダ名と区画名をお知らせください。"
                    ),
                },
            ]
        )
    )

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
