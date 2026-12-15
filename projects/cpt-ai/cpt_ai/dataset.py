"""Dataset formatting and strict validation helpers for SFT examples."""

from __future__ import annotations

import json
import subprocess
import tomllib
from pathlib import Path
from typing import Any

from cpt_ai.prompts import SYSTEM_PROMPT
from cpt_ai.tools import TOOL_SCHEMAS, is_read_only_cpt_args

VALID_TOOL_NAMES = {t["function"]["name"] for t in TOOL_SCHEMAS}
TOOL_REQUIRED_ARGS = {
    t["function"]["name"]: set(t["function"]["parameters"].get("required", []))
    for t in TOOL_SCHEMAS
}


def discover_cpt_subcommands(cpt_bin: str) -> set[str]:
    """Parse known top-level subcommands from `cpt --help`."""
    proc = subprocess.run(
        [cpt_bin, "--help"],
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    help_text = (proc.stdout or "") + "\n" + (proc.stderr or "")
    subcmds: set[str] = set()
    for line in help_text.splitlines():
        stripped = line.lstrip()
        if stripped.startswith("cpt "):
            parts = stripped.split()
            if len(parts) >= 2:
                tok = parts[1].strip("[],|")
                for alt in tok.split("|"):
                    alt = alt.strip("[],")
                    if alt and not alt.startswith("-") and not alt.startswith("<"):
                        subcmds.add(alt)
    return subcmds


def make_tool_call(call_id: str, name: str, arguments: dict[str, Any]) -> dict[str, Any]:
    """Build an OpenAI-format tool_calls entry."""
    return {
        "id": call_id,
        "type": "function",
        "function": {
            "name": name,
            "arguments": json.dumps(arguments, ensure_ascii=False),
        },
    }


def make_example(messages: list[dict[str, Any]]) -> dict[str, Any]:
    """Wrap messages with shared SYSTEM_PROMPT and TOOL_SCHEMAS."""
    full_msgs = list(messages)
    if not full_msgs or full_msgs[0].get("role") != "system":
        full_msgs.insert(0, {"role": "system", "content": SYSTEM_PROMPT})
    return {
        "tools": TOOL_SCHEMAS,
        "messages": full_msgs,
    }


def validate_example(
    example: dict[str, Any],
    known_subcommands: set[str] | None = None,
) -> list[str]:
    """Validate one SFT example; returns a list of error strings (empty if valid)."""
    errors: list[str] = []
    if not isinstance(example, dict):
        return ["example must be a dict"]

    tools = example.get("tools")
    if not isinstance(tools, list) or len(tools) != len(TOOL_SCHEMAS):
        errors.append("tools field missing or length mismatch")

    messages = example.get("messages")
    if not isinstance(messages, list) or len(messages) < 3:
        errors.append("messages must be a list of at least 3 items")
        return errors

    if messages[0].get("role") != "system" or not messages[0].get("content"):
        errors.append("first message must be non-empty system prompt")

    has_user = any(m.get("role") == "user" and str(m.get("content", "")).strip() for m in messages)
    if not has_user:
        errors.append("missing non-empty user message")

    last = messages[-1]
    if last.get("role") != "assistant" or not str(last.get("content", "")).strip() or last.get("tool_calls"):
        errors.append("final message must be an assistant text response without pending tool_calls")

    pending_calls: list[tuple[str, str]] = []
    for idx, msg in enumerate(messages):
        role = msg.get("role")
        if role not in {"system", "user", "assistant", "tool"}:
            errors.append(f"msg[{idx}] invalid role: {role}")
            continue

        if role == "assistant" and msg.get("tool_calls"):
            if pending_calls:
                errors.append(f"msg[{idx}] assistant tool_calls emitted before previous tool responses completed")
            tcs = msg["tool_calls"]
            if not isinstance(tcs, list):
                errors.append(f"msg[{idx}] tool_calls must be a list")
                continue
            for tc in tcs:
                call_id = tc.get("id")
                fn = tc.get("function") or {}
                name = fn.get("name")
                raw_args = fn.get("arguments")
                if not call_id or tc.get("type") != "function":
                    errors.append(f"msg[{idx}] malformed tool_call envelope")
                    continue
                if name not in VALID_TOOL_NAMES:
                    errors.append(f"msg[{idx}] unknown tool name: {name}")
                    continue
                if isinstance(raw_args, str):
                    try:
                        args = json.loads(raw_args)
                    except json.JSONDecodeError as exc:
                        errors.append(f"msg[{idx}] invalid JSON arguments for {name}: {exc}")
                        continue
                elif isinstance(raw_args, dict):
                    args = raw_args
                else:
                    errors.append(f"msg[{idx}] missing arguments for {name}")
                    continue

                missing = TOOL_REQUIRED_ARGS[name] - set(args.keys())
                if missing:
                    errors.append(f"msg[{idx}] {name} missing required args: {sorted(missing)}")

                # Tool-specific semantic checks
                if name == "write_file":
                    path = str(args.get("path", ""))
                    content = str(args.get("content", ""))
                    if path.endswith(".toml"):
                        try:
                            tomllib.loads(content)
                        except tomllib.TOMLDecodeError as exc:
                            errors.append(f"msg[{idx}] invalid TOML in write_file({path}): {exc}")

                if name == "cpt_read_cmd":
                    cmd_args = args.get("args", [])
                    if not isinstance(cmd_args, list) or not cmd_args:
                        errors.append(f"msg[{idx}] cpt_read_cmd args must be non-empty list")
                    else:
                        ok, reason = is_read_only_cpt_args([str(x) for x in cmd_args])
                        if not ok:
                            errors.append(f"msg[{idx}] cpt_read_cmd rejected: {reason}")
                        elif known_subcommands:
                            first = str(cmd_args[1] if cmd_args[0] == "cpt" else cmd_args[0])
                            if not first.startswith("-") and first not in known_subcommands:
                                errors.append(f"msg[{idx}] unknown cpt subcommand in cpt_read_cmd: {first}")

                if name == "cpt_run_cmd":
                    cmd_args = args.get("args", [])
                    if not isinstance(cmd_args, list) or not cmd_args:
                        errors.append(f"msg[{idx}] cpt_run_cmd args must be non-empty list")
                    elif known_subcommands:
                        first = str(cmd_args[1] if cmd_args[0] == "cpt" else cmd_args[0])
                        if not first.startswith("-") and first not in known_subcommands:
                            errors.append(f"msg[{idx}] unknown cpt subcommand in cpt_run_cmd: {first}")

                if name == "cpt_help":
                    sub = str(args.get("subcommand", "")).strip()
                    if sub and known_subcommands:
                        head = sub.split()[0]
                        if head != "cpt" and head not in known_subcommands:
                            errors.append(f"msg[{idx}] unknown subcommand in cpt_help: {head}")

                pending_calls.append((str(call_id), str(name)))

        elif role == "tool":
            cid = str(msg.get("tool_call_id", ""))
            tname = str(msg.get("name", ""))
            if not pending_calls:
                errors.append(f"msg[{idx}] unexpected tool response without preceding tool_call")
            else:
                expected_id, expected_name = pending_calls.pop(0)
                if cid != expected_id or tname != expected_name:
                    errors.append(
                        f"msg[{idx}] tool response mismatch: got ({cid}, {tname}), expected ({expected_id}, {expected_name})"
                    )
            if not str(msg.get("content", "")).strip():
                errors.append(f"msg[{idx}] empty tool content")

    if pending_calls:
        errors.append(f"unanswered tool_calls remaining: {pending_calls}")

    return errors
