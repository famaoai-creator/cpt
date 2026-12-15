#!/usr/bin/env python3
"""Local OpenAI-compatible CLI runner for cpt-ai (Ollama / llama-server)."""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai.dataset import validate_example
from cpt_ai.prompts import SYSTEM_PROMPT, build_system_prompt
from cpt_ai.tools import TOOL_SCHEMAS, ToolExecutor, redact_secrets

THINK_BLOCK_RE = re.compile(r"<think>.*?</think>", re.DOTALL | re.IGNORECASE)
XML_TOOL_CALL_RE = re.compile(r"<tool_call>\s*(\{.*?\})\s*</tool_call>", re.DOTALL)


@dataclass
class ToolTrace:
    """Record of a single tool invocation during a turn."""

    name: str
    arguments: dict[str, Any]
    result: str
    duration_ms: int


@dataclass
class TurnResult:
    """Result of one user-query turn (possibly spanning multiple tool loops)."""

    answer: str
    thinking: str
    traces: list[ToolTrace] = field(default_factory=list)
    prompt_tokens: int = 0
    completion_tokens: int = 0
    elapsed_ms: int = 0


def strip_thinking(text: str) -> tuple[str, str]:
    """Return (visible_text, extracted_thinking) from model output."""
    if not text:
        return "", ""
    thoughts = [m.group(0) for m in THINK_BLOCK_RE.finditer(text)]
    cleaned = THINK_BLOCK_RE.sub("", text).strip()
    return cleaned, "\n".join(thoughts).strip()


def extract_tool_calls(message: dict[str, Any]) -> tuple[list[dict[str, Any]], str]:
    """Extract OpenAI structured tool_calls or fallback XML <tool_call> blocks."""
    structured = message.get("tool_calls")
    raw_content = message.get("content") or ""
    if isinstance(structured, list) and structured:
        parsed: list[dict[str, Any]] = []
        for idx, tc in enumerate(structured):
            fn = tc.get("function") or {}
            name = str(fn.get("name", ""))
            raw_args = fn.get("arguments", {})
            if isinstance(raw_args, str):
                try:
                    args = json.loads(raw_args) if raw_args.strip() else {}
                except json.JSONDecodeError:
                    args = {"_raw": raw_args}
            elif isinstance(raw_args, dict):
                args = raw_args
            else:
                args = {}
            parsed.append(
                {
                    "id": tc.get("id") or f"call_{idx}",
                    "name": name,
                    "arguments": args,
                    "raw_arguments": raw_args if isinstance(raw_args, str) else json.dumps(args, ensure_ascii=False),
                }
            )
        return parsed, raw_content

    # Fallback: parse <tool_call>{...}</tool_call> from text content
    visible, _ = strip_thinking(raw_content)
    xml_calls: list[dict[str, Any]] = []
    for idx, match in enumerate(XML_TOOL_CALL_RE.finditer(visible)):
        try:
            obj = json.loads(match.group(1))
        except json.JSONDecodeError:
            continue
        if not isinstance(obj, dict) or "name" not in obj:
            continue
        args = obj.get("arguments", {})
        if isinstance(args, str):
            try:
                args = json.loads(args)
            except json.JSONDecodeError:
                args = {}
        if not isinstance(args, dict):
            args = {}
        xml_calls.append(
            {
                "id": f"xml_call_{idx}",
                "name": str(obj["name"]),
                "arguments": args,
                "raw_arguments": json.dumps(args, ensure_ascii=False),
            }
        )

    cleaned_content = XML_TOOL_CALL_RE.sub("", raw_content).strip() if xml_calls else raw_content
    return xml_calls, cleaned_content


def format_endpoint_error(url: str, model: str, exc: Exception) -> str:
    """Format HTTP/connection errors into actionable Japanese guidance."""
    if isinstance(exc, urllib.error.HTTPError):
        detail = exc.read().decode("utf-8", errors="replace")
        if exc.code == 404:
            return (
                f"モデル '{model}' が見つかりません (HTTP 404 at {url})。\n"
                f"Ollama の場合は `ollama list` で確認し、未取得なら `ollama pull {model}` を実行してください。\n"
                f"詳細: {detail}"
            )
        return f"API エラー HTTP {exc.code} ({url}): {detail}"
    if isinstance(exc, urllib.error.URLError):
        return (
            f"ローカル LLM サーバー ({url}) に接続できませんでした ({exc.reason})。\n"
            "Ollama (`ollama serve`) または `llama-server` が起動しているか確認するか、`--base-url` を指定してください。"
        )
    return str(exc)


def chat_completion(
    base_url: str,
    model: str,
    messages: list[dict[str, Any]],
    tools: list[dict[str, Any]] | None = None,
    temperature: float = 0.2,
    api_key: str = "ollama",
    timeout: int = 120,
) -> dict[str, Any]:
    """Call an OpenAI-compatible /v1/chat/completions endpoint via urllib."""
    url = base_url.rstrip("/") + "/chat/completions"
    payload: dict[str, Any] = {
        "model": model,
        "messages": messages,
        "temperature": temperature,
        "stream": False,
    }
    if tools:
        payload["tools"] = tools

    body = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {api_key}",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except (urllib.error.HTTPError, urllib.error.URLError) as exc:
        raise RuntimeError(format_endpoint_error(url, model, exc)) from exc


def _redact_obj(obj: Any) -> Any:
    if isinstance(obj, str):
        return redact_secrets(obj)
    if isinstance(obj, list):
        return [_redact_obj(x) for x in obj]
    if isinstance(obj, dict):
        return {k: _redact_obj(v) for k, v in obj.items()}
    return obj


def append_trace_record(
    trace_path: Path,
    history: list[dict[str, Any]],
) -> bool:
    """Normalize `history` with SYSTEM_PROMPT, redact secrets, and append a validated SFT JSONL row."""
    if len(history) < 3:
        return False
    normalized_msgs = [_redact_obj(dict(m)) for m in history]
    if normalized_msgs[0].get("role") == "system":
        normalized_msgs[0]["content"] = SYSTEM_PROMPT
    else:
        normalized_msgs.insert(0, {"role": "system", "content": SYSTEM_PROMPT})

    record = {
        "tools": TOOL_SCHEMAS,
        "messages": normalized_msgs,
    }
    if validate_example(record):
        return False

    trace_path.parent.mkdir(parents=True, exist_ok=True)
    with trace_path.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(record, ensure_ascii=False) + "\n")
    return True


def run_conversation_turn(
    user_text: str,
    history: list[dict[str, Any]],
    executor: ToolExecutor,
    base_url: str,
    model: str,
    max_turns: int = 8,
    temperature: float = 0.2,
    api_key: str = "ollama",
    trace_cb: Callable[[ToolTrace], None] | None = None,
    system_prompt: str = SYSTEM_PROMPT,
) -> TurnResult:
    """Execute one user request through the model + tool loop, updating `history`."""
    t_start = time.monotonic()
    if not history:
        history.append({"role": "system", "content": system_prompt})
    history.append({"role": "user", "content": user_text})

    traces: list[ToolTrace] = []
    prompt_tokens = 0
    completion_tokens = 0
    all_thinking: list[str] = []

    for step in range(max_turns):
        resp = chat_completion(
            base_url=base_url,
            model=model,
            messages=history,
            tools=TOOL_SCHEMAS,
            temperature=temperature,
            api_key=api_key,
        )
        usage = resp.get("usage") or {}
        prompt_tokens += int(usage.get("prompt_tokens", 0) or 0)
        completion_tokens += int(usage.get("completion_tokens", 0) or 0)

        choices = resp.get("choices") or []
        if not choices:
            raise RuntimeError(f"No choices in model response: {resp}")
        msg = choices[0].get("message") or {}

        calls, cleaned_content = extract_tool_calls(msg)
        visible_text, thinking_text = strip_thinking(cleaned_content)
        if thinking_text:
            all_thinking.append(thinking_text)

        if not calls:
            history.append({"role": "assistant", "content": visible_text})
            elapsed_ms = int((time.monotonic() - t_start) * 1000)
            return TurnResult(
                answer=visible_text,
                thinking="\n".join(all_thinking).strip(),
                traces=traces,
                prompt_tokens=prompt_tokens,
                completion_tokens=completion_tokens,
                elapsed_ms=elapsed_ms,
            )

        assistant_msg: dict[str, Any] = {
            "role": "assistant",
            "content": visible_text or "",
            "tool_calls": [
                {
                    "id": c["id"],
                    "type": "function",
                    "function": {
                        "name": c["name"],
                        "arguments": c["raw_arguments"],
                    },
                }
                for c in calls
            ],
        }
        history.append(assistant_msg)

        for call in calls:
            t0 = time.monotonic()
            result = executor.execute(call["name"], call["arguments"])
            dur_ms = int((time.monotonic() - t0) * 1000)
            trace = ToolTrace(
                name=call["name"],
                arguments=call["arguments"],
                result=result,
                duration_ms=dur_ms,
            )
            traces.append(trace)
            if trace_cb is not None:
                trace_cb(trace)
            history.append(
                {
                    "role": "tool",
                    "tool_call_id": call["id"],
                    "name": call["name"],
                    "content": result,
                }
            )

        if step == max_turns - 1:
            break

    elapsed_ms = int((time.monotonic() - t_start) * 1000)
    fallback = "（ツール呼び出し回数の上限に達しました。得られた情報をもとに確認を続けてください。）"
    history.append({"role": "assistant", "content": fallback})
    return TurnResult(
        answer=fallback,
        thinking="\n".join(all_thinking).strip(),
        traces=traces,
        prompt_tokens=prompt_tokens,
        completion_tokens=completion_tokens,
        elapsed_ms=elapsed_ms,
    )


def _print_trace(trace: ToolTrace) -> None:
    args_str = json.dumps(trace.arguments, ensure_ascii=False)
    if len(args_str) > 120:
        args_str = args_str[:120] + "..."
    first_line = (trace.result.splitlines()[0] if trace.result else "").strip()
    if len(first_line) > 120:
        first_line = first_line[:120] + "..."
    print(f"  [tool] {trace.name}({args_str}) -> {first_line} ({trace.duration_ms}ms)")


def main() -> int:
    parser = argparse.ArgumentParser(description="Local cpt AI assistant CLI runner.")
    parser.add_argument(
        "--base-url",
        default=os.environ.get("CPT_AI_BASE_URL", "http://localhost:11434/v1"),
        help="OpenAI-compatible API base URL (default: http://localhost:11434/v1)",
    )
    parser.add_argument(
        "--model",
        default=os.environ.get("CPT_AI_MODEL", "cpt-ops"),
        help="Model name (e.g. cpt-ops, qwen3.5:4b, hf.co/unsloth/Qwen3.5-4B-GGUF:Q4_K_M)",
    )
    parser.add_argument("--cwd", default=".", help="Target workspace directory for cpt commands")
    parser.add_argument("--max-turns", type=int, default=8, help="Max tool iterations per user turn")
    parser.add_argument("--temperature", type=float, default=0.2, help="Sampling temperature")
    parser.add_argument("--show-think", action="store_true", help="Print <think> blocks if emitted")
    parser.add_argument("--dry-run", action="store_true", help="Do not mutate files or run mutating cpt commands")
    parser.add_argument("--onboard", action="store_true", help="Enable guided step-by-step onboarding mode")
    parser.add_argument(
        "--save-trace",
        type=Path,
        default=None,
        help="Append validated SFT conversation traces to a JSONL file",
    )
    parser.add_argument("--prompt", type=str, default=None, help="Single-shot prompt (skip REPL)")
    args = parser.parse_args()

    api_key = os.environ.get("CPT_AI_API_KEY", "ollama")
    active_prompt = build_system_prompt(onboard=args.onboard)
    executor = ToolExecutor(default_cwd=args.cwd, dry_run=args.dry_run)
    history: list[dict[str, Any]] = []

    if args.prompt is not None:
        res = run_conversation_turn(
            user_text=args.prompt,
            history=history,
            executor=executor,
            base_url=args.base_url,
            model=args.model,
            max_turns=args.max_turns,
            temperature=args.temperature,
            api_key=api_key,
            trace_cb=_print_trace,
            system_prompt=active_prompt,
        )
        if args.save_trace is not None and res.traces:
            if append_trace_record(args.save_trace, history):
                print(f"[trace saved -> {args.save_trace}]")
        if args.show_think and res.thinking:
            print(f"\n[think]\n{res.thinking}\n")
        print(f"\n{res.answer}")
        return 0

    print(f"cpt-ai ready (model={args.model}, base_url={args.base_url}, cwd={executor.default_cwd}, dry_run={executor.dry_run})")
    if args.onboard:
        print(
            "\n[オンボーディングモード]\n"
            "初期セットアップを順番に進めます。まずは次を教えてください:\n"
            "  1) 管理ツリーにするフォルダ（現在の --cwd を使う場合はその旨）\n"
            "  2) 作りたい区画（例: company-a, company-b）と使いたい LLM（例: claude, b-local）"
        )
    print("Commands: /help, /status, /cwd <path>, /dry-run, /reset, /quit")
    while True:
        try:
            user_text = input("\ncpt-ai> ").strip()
        except (EOFError, KeyboardInterrupt):
            print()
            break
        if not user_text:
            continue
        if user_text.lower() in {"exit", "quit", ":q", "/quit"}:
            break
        if user_text == "/help":
            print(
                "Slash commands:\n"
                "  /status       現在のワークスペースと cpt 環境を即座に表示 (LLM 呼び出しなし)\n"
                "  /cwd <path>   作業ディレクトリを切り替え\n"
                "  /dry-run      書き込み・実行の dry-run モードを切り替え\n"
                "  /reset        会話履歴をクリア\n"
                "  /quit         終了"
            )
            continue
        if user_text == "/status":
            print(executor.cpt_env_status())
            continue
        if user_text == "/dry-run":
            executor.dry_run = not executor.dry_run
            print(f"dry_run = {executor.dry_run}")
            continue
        if user_text.startswith("/cwd "):
            new_dir = Path(user_text[5:].strip()).expanduser().resolve()
            if not new_dir.is_dir():
                print(f"[error] directory does not exist: {new_dir}")
            else:
                executor.default_cwd = new_dir
                print(f"cwd = {executor.default_cwd}")
            continue
        if user_text == "/reset":
            history.clear()
            print("Conversation history cleared.")
            continue
        try:
            res = run_conversation_turn(
                user_text=user_text,
                history=history,
                executor=executor,
                base_url=args.base_url,
                model=args.model,
                max_turns=args.max_turns,
                temperature=args.temperature,
                api_key=api_key,
                trace_cb=_print_trace,
                system_prompt=active_prompt,
            )
            if args.save_trace is not None and res.traces:
                if append_trace_record(args.save_trace, history):
                    print(f"[trace saved -> {args.save_trace}]")
        except Exception as exc:  # noqa: BLE001
            print(f"[error] {exc}")
            continue
        if args.show_think and res.thinking:
            print(f"\n[think]\n{res.thinking}\n")
        print(f"\n{res.answer}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
