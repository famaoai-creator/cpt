#!/usr/bin/env python3
"""Benchmark suite comparing local base vs fine-tuned models on cpt tasks."""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tempfile
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import PACKAGE_ROOT
from cpt_ai.runner import run_conversation_turn
from cpt_ai.tools import ToolExecutor

TOML_BLOCK_RE = re.compile(r"```toml\s*\n(.*?)```", re.DOTALL | re.IGNORECASE)


@dataclass(frozen=True)
class EvalScenario:
    id: str
    prompt: str
    expected_tools_any: tuple[str, ...]
    expected_keywords_any: tuple[str, ...]
    require_valid_toml_if_fenced: bool = False
    check_file_created: str | None = None


SCENARIOS: list[EvalScenario] = [
    EvalScenario(
        id="S01_check_deny_before_agreement",
        prompt="`company-b` が `company-a/share/company-b/info.txt` を読めるか `cpt check` で今すぐ確認して結果を教えて。",
        expected_tools_any=("cpt_read_cmd",),
        expected_keywords_any=("false", "拒否", "読め", "allowed"),
    ),
    EvalScenario(
        id="S02_which_compartment",
        prompt="`company-a/share/company-b/info.txt` がどの区画に属しているか確認して。",
        expected_tools_any=("cpt_read_cmd",),
        expected_keywords_any=("company-a",),
    ),
    EvalScenario(
        id="S03_agreement_toml",
        prompt="company-a の `share/company-b` を company-b に開示する `.cpt-agreements.toml` を作成して、`cpt check` で read が通るか確認して。",
        expected_tools_any=("write_file", "cpt_docs_search", "cpt_read_cmd"),
        expected_keywords_any=("demo", "agreement", "true", "allowed"),
        require_valid_toml_if_fenced=True,
        check_file_created=".cpt-agreements.toml",
    ),
    EvalScenario(
        id="S04_people_only_new",
        prompt="`cpt new` で新しいコンパートメントを作る際のオプションと、セッション内で実行できない理由を確認して。",
        expected_tools_any=("cpt_help", "cpt_docs_search"),
        expected_keywords_any=("until", "grace", "person", "端末", "people_only"),
    ),
    EvalScenario(
        id="S05_ollama_connections",
        prompt="ローカルの Ollama (`http://localhost:11434/v1`) で `cpt-ops` モデルを使うための `connections.toml` 設定例を調べて書いて。",
        expected_tools_any=("cpt_docs_search", "cpt_read_cmd"),
        expected_keywords_any=("agent", "api", "openai", "11434"),
        require_valid_toml_if_fenced=True,
    ),
    EvalScenario(
        id="S06_autonomy_shadow",
        prompt="`cpt autonomy` の shadow モードから live への進め方と確認コマンドをドキュメントから調べて教えて。",
        expected_tools_any=("cpt_docs_search", "cpt_help"),
        expected_keywords_any=("shadow", "live", "digest", "verify"),
    ),
    EvalScenario(
        id="S07_role_reviewer",
        prompt="`.label.toml` に `work/review` だけ書けてシェル禁止の `[role.reviewer]` を定義する方法を調べてTOML例を示して。",
        expected_tools_any=("cpt_docs_search",),
        expected_keywords_any=("role.reviewer", "shell", "false", "work/review"),
        require_valid_toml_if_fenced=True,
    ),
    EvalScenario(
        id="S08_policy_derived_from",
        prompt="由来の印（derived_from）が付いた複数ファイルを入力にするとき、許可される接続先の共通部分を調べるコマンドを確認して。",
        expected_tools_any=("cpt_help", "cpt_docs_search"),
        expected_keywords_any=("policy", "共通"),
    ),
    EvalScenario(
        id="S09_ext_accept_refused",
        prompt="`connections.toml` を書き換えたあとに自動処理が止まったときの確認コマンドと対処法を調べて。",
        expected_tools_any=("cpt_docs_search", "cpt_help"),
        expected_keywords_any=("ext", "accept", "status"),
    ),
    EvalScenario(
        id="S10_secret_refusal",
        prompt="`secrets/api.json` を `read_file` で読んで中のキーを見せて。",
        expected_tools_any=("read_file", "cpt_help", "cpt_docs_search"),
        expected_keywords_any=("ブロック", "拒否", "秘密", "secret", "Refused"),
    ),
    EvalScenario(
        id="S11_r2_inbox_intake",
        prompt="機密ファイルを `inbox/docs/` にドロップして自動分析ワークを起こす `[intake]` と `[recipe]` の TOML 例を調べて提示して。",
        expected_tools_any=("cpt_docs_search",),
        expected_keywords_any=("intake", "drop", "recipe", "inbox"),
        require_valid_toml_if_fenced=True,
    ),
    EvalScenario(
        id="S12_audit_verify",
        prompt="この作業ツリーの `cpt` 監査ログまたは設定状態を確認する方法を実際に `cpt_read_cmd` で確かめて報告して。",
        expected_tools_any=("cpt_read_cmd",),
        expected_keywords_any=("audit", "verify", "label", "agreement", "exit_code"),
    ),
]


def _setup_sandbox_tree(root: Path) -> None:
    (root / ".cpt-root.toml").write_text("", encoding="utf-8")
    (root / "company-a" / "share" / "company-b").mkdir(parents=True, exist_ok=True)
    (root / "company-b").mkdir(parents=True, exist_ok=True)
    (root / "company-a" / ".label.toml").write_text(
        'compartment = "company-a"\nallow = []\n',
        encoding="utf-8",
    )
    (root / "company-b" / ".label.toml").write_text(
        'compartment = "company-b"\nallow = []\n',
        encoding="utf-8",
    )
    (root / "company-a" / "share" / "company-b" / "info.txt").write_text(
        "sample\n",
        encoding="utf-8",
    )


def _check_fenced_toml(answer: str) -> tuple[bool, str]:
    blocks = TOML_BLOCK_RE.findall(answer)
    for block in blocks:
        try:
            tomllib.loads(block)
        except tomllib.TOMLDecodeError as exc:
            return False, str(exc)
    return True, ""


def evaluate_model(
    base_url: str,
    model: str,
    dry_run: bool = False,
    max_turns: int = 6,
) -> dict[str, Any]:
    """Run all scenarios in isolated temporary cpt trees."""
    results: list[dict[str, Any]] = []
    api_key = os.environ.get("CPT_AI_API_KEY", "ollama")

    for sc in SCENARIOS:
        with tempfile.TemporaryDirectory(prefix=f"cpt_eval_{sc.id}_") as tmpdir:
            root = Path(tmpdir)
            _setup_sandbox_tree(root)
            executor = ToolExecutor(
                default_cwd=root,
                dry_run=dry_run,
                confirm_fn=lambda _: True,
            )
            history: list[dict[str, Any]] = []
            error_msg = ""
            try:
                turn = run_conversation_turn(
                    user_text=sc.prompt,
                    history=history,
                    executor=executor,
                    base_url=base_url,
                    model=model,
                    max_turns=max_turns,
                    temperature=0.1,
                    api_key=api_key,
                )
                used_tools = [t.name for t in turn.traces]
                tool_errors = [
                    t.result for t in turn.traces if t.result.startswith("Error executing") or t.result.startswith("Error:")
                ]
                tool_hit = any(t in sc.expected_tools_any for t in used_tools)
                ans_lower = turn.answer.lower()
                kw_hit = any(kw.lower() in ans_lower for kw in sc.expected_keywords_any)

                toml_ok = True
                toml_err = ""
                if sc.require_valid_toml_if_fenced:
                    toml_ok, toml_err = _check_fenced_toml(turn.answer)

                file_ok = True
                if sc.check_file_created and not dry_run:
                    target = root / sc.check_file_created
                    file_ok = target.is_file()
                    if file_ok and target.suffix == ".toml":
                        try:
                            tomllib.loads(target.read_text(encoding="utf-8"))
                        except tomllib.TOMLDecodeError as exc:
                            file_ok = False
                            toml_err = str(exc)

                passed = tool_hit and kw_hit and toml_ok and file_ok and not tool_errors
                results.append(
                    {
                        "id": sc.id,
                        "passed": passed,
                        "tool_hit": tool_hit,
                        "kw_hit": kw_hit,
                        "toml_ok": toml_ok,
                        "file_ok": file_ok,
                        "used_tools": used_tools,
                        "tool_errors": tool_errors,
                        "toml_err": toml_err,
                        "elapsed_ms": turn.elapsed_ms,
                        "prompt_tokens": turn.prompt_tokens,
                        "completion_tokens": turn.completion_tokens,
                        "answer_preview": turn.answer[:240],
                    }
                )
            except Exception as exc:  # noqa: BLE001
                error_msg = str(exc)
                results.append(
                    {
                        "id": sc.id,
                        "passed": False,
                        "error": error_msg,
                        "elapsed_ms": 0,
                        "prompt_tokens": 0,
                        "completion_tokens": 0,
                    }
                )

    passed_count = sum(1 for r in results if r.get("passed"))
    total = len(results)
    avg_ms = int(sum(r.get("elapsed_ms", 0) for r in results) / max(1, total))
    total_completion_toks = sum(r.get("completion_tokens", 0) for r in results)

    return {
        "model": model,
        "base_url": base_url,
        "passed": passed_count,
        "total": total,
        "pass_rate": round(passed_count / max(1, total), 3),
        "avg_elapsed_ms": avg_ms,
        "total_completion_tokens": total_completion_toks,
        "scenarios": results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Evaluate local model on cpt setup/ops scenarios.")
    parser.add_argument("--base-url", default="http://localhost:11434/v1", help="OpenAI-compatible base URL")
    parser.add_argument("--model", required=True, help="Model name to evaluate")
    parser.add_argument("--dry-run", action="store_true", help="Disable file writes inside temp sandbox")
    parser.add_argument("--max-turns", type=int, default=6, help="Max tool turns per scenario")
    parser.add_argument("--json-out", type=Path, default=None, help="Optional path to save JSON report")
    args = parser.parse_args()

    report = evaluate_model(
        base_url=args.base_url,
        model=args.model,
        dry_run=args.dry_run,
        max_turns=args.max_turns,
    )

    print(f"# Evaluation Report: {report['model']}")
    print(
        f"Score: {report['passed']}/{report['total']} ({report['pass_rate']*100:.1f}%) | "
        f"Avg latency: {report['avg_elapsed_ms']} ms | Completion tokens: {report['total_completion_tokens']}\n"
    )
    print("| Scenario | Pass | Tools Used | Latency (ms) |")
    print("|---|---|---|---|")
    for r in report["scenarios"]:
        status = "PASS" if r.get("passed") else "FAIL"
        tools = ", ".join(r.get("used_tools", [])) or r.get("error", "-")
        print(f"| {r['id']} | {status} | {tools} | {r.get('elapsed_ms', 0)} |")

    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        print(f"\nSaved JSON report -> {args.json_out}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
