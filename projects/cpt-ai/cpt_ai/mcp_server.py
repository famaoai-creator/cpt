#!/usr/bin/env python3
"""Zero-dependency stdio MCP server exposing cpt onboarding & verification tools."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from cpt_ai import PACKAGE_ROOT, resolve_cpt_repo
from cpt_ai.cpt_connector import INVALID_PARAMS, METHOD_NOT_FOUND, Refusal, serve, text, unknown_tool
from cpt_ai.tools import TOOL_SCHEMAS, ToolExecutor, validate_cpt_toml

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


def _prompt(method: str, params: dict[str, Any]) -> dict[str, Any]:
    """Answer the prompt methods this server offers besides tools."""
    if method == "prompts/list":
        return {"prompts": [ONBOARD_PROMPT_INFO]}
    if method != "prompts/get":
        raise Refusal(METHOD_NOT_FOUND, f"Method not found: {method}")
    if params.get("name") != ONBOARD_PROMPT_INFO["name"]:
        raise Refusal(INVALID_PARAMS, f"Unknown prompt: {params.get('name', '')}")
    arguments = params.get("arguments") or {}
    if not isinstance(arguments, dict):
        raise Refusal(INVALID_PARAMS, "Prompt arguments must be an object")
    said = _load_onboarding_prompt_text(str(arguments.get("workspace", "")))
    return {
        "description": ONBOARD_PROMPT_INFO["description"],
        "messages": [{"role": "user", "content": {"type": "text", "text": said}}],
    }


def _call(executor: ToolExecutor, name: str, arguments: dict[str, Any]) -> dict[str, Any]:
    if name == "cpt_validate_toml":
        ok, said = validate_cpt_toml(str(arguments.get("content", "")), str(arguments.get("filename", "")), executor.cpt_bin)
        return text(said, failed=not ok)
    if name not in MCP_TOOL_NAMES:
        raise unknown_tool()
    said = executor.execute(name, arguments)
    return text(said, failed=said.startswith(("Error:", "Error executing ", "Refused by ")))


def serve_stdio(executor: ToolExecutor) -> int:
    try:
        serve(
            "cpt-onboarding",
            "0.2.0",
            build_mcp_tools(),
            lambda name, arguments: _call(executor, name, arguments),
            more=_prompt,
            capabilities={"prompts": {}},
        )
    except KeyboardInterrupt:
        pass
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="cpt-onboarding stdio MCP server.")
    parser.add_argument("--cwd", default=".", help="Default working directory for cpt commands")
    parser.add_argument("--repo", type=Path, default=None, help="Path to cpt repository")
    parser.add_argument("--index", type=Path, default=None, help="Docs SQLite index path")
    args = parser.parse_args()

    repo_dir = resolve_cpt_repo(args.repo)
    executor = ToolExecutor(
        default_cwd=args.cwd,
        repo_dir=repo_dir,
        index_path=args.index,
        dry_run=True,
    )
    return serve_stdio(executor)


if __name__ == "__main__":
    raise SystemExit(main())
