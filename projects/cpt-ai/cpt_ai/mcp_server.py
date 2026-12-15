#!/usr/bin/env python3
"""Zero-dependency stdio MCP server exposing cpt onboarding & verification tools."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import DEFAULT_INDEX_PATH, PACKAGE_ROOT, resolve_cpt_repo
from cpt_ai.tools import TOOL_SCHEMAS, ToolExecutor, validate_cpt_toml

MAX_LINE_BYTES = 1_048_576  # 1 MiB limit per JSON-RPC line
MCP_TOOL_NAMES = {"cpt_env_status", "cpt_docs_search", "cpt_help", "cpt_read_cmd"}

VALIDATE_TOML_SCHEMA: dict[str, Any] = {
    "name": "cpt_validate_toml",
    "description": (
        "Validate TOML syntax and check structural rules for cpt config files "
        "(.label.toml, .cpt-agreements.toml, connections.toml, autonomy.toml)."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {
            "content": {
                "type": "string",
                "description": "TOML text content to validate.",
            },
            "filename": {
                "type": "string",
                "description": "Optional filename such as '.label.toml' or '.cpt-agreements.toml' for structural checks.",
            },
        },
        "required": ["content"],
    },
}

ONBOARD_PROMPT_INFO: dict[str, Any] = {
    "name": "cpt-onboard",
    "description": "Interactive step-by-step cpt setup & onboarding workflow.",
    "arguments": [
        {
            "name": "workspace",
            "description": "Optional target root folder path for cpt setup.",
            "required": False,
        }
    ],
}


def _load_onboarding_prompt_text(workspace: str = "") -> str:
    skill_path = PACKAGE_ROOT / "skills" / "cpt-onboarding" / "SKILL.md"
    if not skill_path.is_file():
        body = (
            "Guide the user through cpt setup using `cpt_env_status`, `cpt_docs_search`, "
            "`cpt_help`, `cpt_validate_toml`, and `cpt_read_cmd`."
        )
    else:
        raw = skill_path.read_text(encoding="utf-8")
        if raw.startswith("---\n"):
            end_idx = raw.find("\n---\n", 4)
            body = raw[end_idx + 5 :].strip() if end_idx != -1 else raw
        else:
            body = raw.strip()
    if workspace.strip():
        return f"Target workspace: {workspace.strip()}\n\n{body}"
    return body


def build_mcp_tools() -> list[dict[str, Any]]:
    """Convert selected TOOL_SCHEMAS entries into MCP tool definitions."""
    tools: list[dict[str, Any]] = []
    for schema in TOOL_SCHEMAS:
        fn = schema["function"]
        if fn["name"] in MCP_TOOL_NAMES:
            tools.append(
                {
                    "name": fn["name"],
                    "description": fn["description"],
                    "inputSchema": fn["parameters"],
                }
            )
    tools.append(VALIDATE_TOML_SCHEMA)
    return tools


def _jsonrpc_result(req_id: Any, result: dict[str, Any]) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": req_id, "result": result}


def _jsonrpc_error(req_id: Any, code: int, message: str) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}}


def _is_valid_id(req_id: Any) -> bool:
    return not isinstance(req_id, bool) and isinstance(req_id, (str, int))


def handle_request(
    req: dict[str, Any],
    executor: ToolExecutor,
    mcp_tools: list[dict[str, Any]],
) -> dict[str, Any] | None:
    """Handle one JSON-RPC 2.0 request; return None for notifications."""
    method = req.get("method")

    # Notifications have no id (or null id with notifications/* method)
    if "id" not in req or (
        req.get("id") is None and isinstance(method, str) and method.startswith("notifications/")
    ):
        return None

    req_id = req.get("id")
    if not _is_valid_id(req_id):
        return _jsonrpc_error(None, -32600, "Invalid Request: id must be a string or integer")

    if not isinstance(method, str):
        return _jsonrpc_error(req_id, -32600, "Invalid Request: missing method")

    params = req.get("params")
    if params is None:
        params = {}
    if not isinstance(params, dict):
        return _jsonrpc_error(req_id, -32602, "Invalid params: expected object")

    if method == "initialize":
        client_ver = params.get("protocolVersion")
        proto = client_ver if isinstance(client_ver, str) and client_ver else "2025-03-26"
        return _jsonrpc_result(
            req_id,
            {
                "protocolVersion": proto,
                "capabilities": {"tools": {}, "prompts": {}},
                "serverInfo": {"name": "cpt-onboarding", "version": "0.2.0"},
            },
        )

    if method == "ping":
        return _jsonrpc_result(req_id, {})

    if method == "tools/list":
        return _jsonrpc_result(req_id, {"tools": mcp_tools})

    if method == "prompts/list":
        return _jsonrpc_result(req_id, {"prompts": [ONBOARD_PROMPT_INFO]})

    if method == "prompts/get":
        pname = str(params.get("name", ""))
        if pname != ONBOARD_PROMPT_INFO["name"]:
            return _jsonrpc_error(req_id, -32602, f"Unknown prompt: {pname}")
        pargs = params.get("arguments") or {}
        if not isinstance(pargs, dict):
            return _jsonrpc_error(req_id, -32602, "Prompt arguments must be an object")
        workspace = str(pargs.get("workspace", ""))
        return _jsonrpc_result(
            req_id,
            {
                "description": ONBOARD_PROMPT_INFO["description"],
                "messages": [
                    {
                        "role": "user",
                        "content": {"type": "text", "text": _load_onboarding_prompt_text(workspace)},
                    }
                ],
            },
        )

    if method == "tools/call":
        name = str(params.get("name", ""))
        args = params.get("arguments") or {}
        if not isinstance(args, dict):
            return _jsonrpc_error(req_id, -32602, "Tool arguments must be an object")

        if name == "cpt_validate_toml":
            content = str(args.get("content", ""))
            filename = str(args.get("filename", ""))
            ok, msg = validate_cpt_toml(content, filename)
            return _jsonrpc_result(
                req_id,
                {"content": [{"type": "text", "text": msg}], "isError": not ok},
            )

        if name in MCP_TOOL_NAMES:
            text = executor.execute(name, args)
            is_err = text.startswith(("Error:", "Error executing ", "Refused by "))
            return _jsonrpc_result(
                req_id,
                {"content": [{"type": "text", "text": text}], "isError": is_err},
            )

        return _jsonrpc_result(
            req_id,
            {"content": [{"type": "text", "text": f"Unknown tool: {name}"}], "isError": True},
        )

    return _jsonrpc_error(req_id, -32601, f"Method not found: {method}")


def _write_json_line(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def serve_stdio(executor: ToolExecutor) -> int:
    """Run bounded newline-delimited JSON-RPC loop over stdin/stdout."""
    mcp_tools = build_mcp_tools()
    buf_in = sys.stdin.buffer
    try:
        while True:
            raw_bytes = buf_in.readline(MAX_LINE_BYTES + 1)
            if not raw_bytes:
                break
            if len(raw_bytes) > MAX_LINE_BYTES and not raw_bytes.endswith(b"\n"):
                # Drain remainder of oversized line
                while True:
                    chunk = buf_in.readline(65536)
                    if not chunk or chunk.endswith(b"\n"):
                        break
                _write_json_line(
                    _jsonrpc_error(None, -32600, f"Invalid Request: line exceeds {MAX_LINE_BYTES} bytes")
                )
                continue

            line = raw_bytes.decode("utf-8", errors="replace").strip()
            if not line:
                continue

            try:
                msg = json.loads(line)
            except json.JSONDecodeError as exc:
                _write_json_line(_jsonrpc_error(None, -32700, f"Parse error: {exc}"))
                continue

            if not isinstance(msg, dict):
                _write_json_line(_jsonrpc_error(None, -32600, "Invalid Request: expected JSON object"))
                continue

            resp = handle_request(msg, executor, mcp_tools)
            if resp is not None:
                _write_json_line(resp)
    except (BrokenPipeError, KeyboardInterrupt):
        return 0
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="cpt-onboarding stdio MCP server.")
    parser.add_argument("--cwd", default=".", help="Default working directory for cpt commands")
    parser.add_argument("--repo", type=Path, default=None, help="Path to cpt repository")
    parser.add_argument("--index", type=Path, default=DEFAULT_INDEX_PATH, help="Docs SQLite index path")
    args = parser.parse_args()

    repo_dir = args.repo.resolve() if args.repo else resolve_cpt_repo()
    executor = ToolExecutor(
        default_cwd=args.cwd,
        repo_dir=repo_dir,
        index_path=args.index,
        dry_run=True,
    )
    return serve_stdio(executor)


if __name__ == "__main__":
    raise SystemExit(main())
