"""Safe tool definitions and executors for cpt-ai."""

from __future__ import annotations

import difflib
import json
import re
import shlex
import subprocess
import tomllib
from pathlib import Path
from typing import Any, Callable
from urllib.parse import urlparse

from cpt_ai import DEFAULT_INDEX_PATH, resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import build_index, is_index_stale, search_index

MAX_OUTPUT_CHARS = 8000
MAX_READ_BYTES = 128 * 1024

CPT_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,62}$")
WINDOWS_RESERVED_NAMES = {
    "con",
    "prn",
    "aux",
    "nul",
    *(f"com{i}" for i in range(1, 10)),
    *(f"lpt{i}" for i in range(1, 10)),
}
SHA256_HEX_RE = re.compile(r"^[0-9a-fA-F]{64}$")

SECRET_REDACT_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\bsk-[A-Za-z0-9_-]{16,}\b"), "[REDACTED_API_KEY]"),
    (re.compile(r"\bAIza[A-Za-z0-9_-]{20,}\b"), "[REDACTED_API_KEY]"),
    (re.compile(r"\bgh[oprsu]_[A-Za-z0-9]{20,}\b"), "[REDACTED_TOKEN]"),
    (re.compile(r"(?i)\bBearer\s+[A-Za-z0-9._-]{16,}"), "Bearer [REDACTED_TOKEN]"),
)

TOOL_SCHEMAS: list[dict[str, Any]] = [
    {
        "type": "function",
        "function": {
            "name": "cpt_env_status",
            "description": (
                "Inspect the current workspace and `cpt` environment in one read-only snapshot "
                "(cpt binary/version, nearest .cpt-root.toml, existing compartments, caller status, "
                "audit health, and detected local LLMs)."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "cwd": {
                        "type": "string",
                        "description": "Workspace directory to inspect (default: current workspace).",
                    }
                },
                "required": [],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "cpt_help",
            "description": (
                "Run `cpt help <subcommand>` (or `cpt --help` if empty) to inspect "
                "the exact CLI subcommands, arguments, and flags."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "subcommand": {
                        "type": "string",
                        "description": "Subcommand name, e.g. 'check', 'run', 'new', 'autonomy'. Leave empty for overview.",
                    }
                },
                "required": [],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "cpt_docs_search",
            "description": (
                "Search the cpt documentation, reference manuals, kit guides, and JSON schemas "
                "for rules, TOML formats, and operational workflows."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query in Japanese or English/CLI terms, e.g. '契約 開示', 'autonomy.toml shadow', '.label.toml allow'.",
                    },
                    "top_k": {
                        "type": "integer",
                        "description": "Number of matching sections to return (1-10, default 5).",
                    },
                },
                "required": ["query"],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "cpt_read_cmd",
            "description": (
                "Execute a read-only `cpt` verification/inspection command automatically "
                "(e.g. check, which, label show, agreement list, audit verify, llms, queue, work list, autonomy verify)."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "args": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Arguments passed to `cpt`, e.g. ['check', '--as', 'company-b', 'read', 'company-a/share/info.txt'].",
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Working directory for the command (default: current workspace).",
                    },
                },
                "required": ["args"],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "cpt_run_cmd",
            "description": (
                "Execute a mutating or setup `cpt` command (requires user [y/N] confirmation before running). "
                "`cpt-ai` runs on the user's terminal outside `cpt run` sessions, so setup/management commands "
                "such as `cpt new`, `cpt autonomy init`, `cpt ext accept`, `cpt close`, `cpt share`, and `cpt release` "
                "can be executed directly via this tool after user confirmation."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "args": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Arguments passed to `cpt`, e.g. ['new', 'company-a'].",
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Working directory for the command (default: current workspace).",
                    },
                    "reason": {
                        "type": "string",
                        "description": "Short explanation shown to the user before confirmation.",
                    },
                },
                "required": ["args", "reason"],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "read_file",
            "description": "Read a UTF-8 text file such as .label.toml, .cpt-agreements.toml, or connections.toml.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the file (relative to current cwd or absolute).",
                    },
                    "max_lines": {
                        "type": "integer",
                        "description": "Maximum number of lines to read (default 200).",
                    },
                },
                "required": ["path"],
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "write_file",
            "description": (
                "Create or update a file (e.g. .cpt-root.toml, .label.toml, .cpt-agreements.toml). "
                "Validates .toml syntax automatically and shows a diff for user [y/N] confirmation."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Destination file path (relative to current cwd or absolute).",
                    },
                    "content": {
                        "type": "string",
                        "description": "Full text content to write.",
                    },
                    "reason": {
                        "type": "string",
                        "description": "Short explanation of why this file is being created or updated.",
                    },
                },
                "required": ["path", "content", "reason"],
            },
        },
    },
]

# Read-only commands allowed in `cpt_read_cmd`.
READ_ONLY_SUBCOMMANDS: dict[str, set[str] | None] = {
    "which": None,
    "caller": None,
    "check": None,
    "policy": None,
    "sessions": None,
    "llms": None,
    "models": None,
    "agents": None,
    "cost": None,
    "help": None,
    "connections": {"", "list", "check"},
    "label": {"show", "check"},
    "def": {"list", "show"},
    "agreement": {"list", "holdings"},
    "queue": {"", "list"},
    "process": {"check", "list"},
    "kit": {"check", "status", "list"},
    "work": {"list", "show", "status", "stats"},
    "matter": {"list", "show", "status"},
    "act": {"list", "show"},
    "autonomy": {"", "show", "digest", "samples", "templates", "doubtful", "verify", "schema", "status"},
    "audit": {"verify", "show", "stats", "follow"},
    "intake": {"", "status", "triage"},
    "secret": {"", "list"},
    "connectors": {"", "detect", "chatgpt", "claude-ai"},
    "device": {"", "list", "status"},
    "update": {"", "list"},
    "ext": {"points", "list", "check", "status", "files"},
    "decisions": {"", "list", "show", "affected", "policy"},
    "hold": {"", "list"},
    "loop": {"", "list", "status"},
    "context": None,
}

# Mutating verbs rejected anywhere in positional args for each command.
FORBIDDEN_MUTATING_VERBS: dict[str, set[str]] = {
    "audit": {"prune", "restore", "seal"},
    "autonomy": {"init", "check", "tick", "propose"},
    "ext": {"accept", "propose", "register"},
    "label": {"set", "propose"},
    "queue": {"answer", "post", "auto"},
    "agenda": {"add", "change", "done", "reopen", "cancel", "accept", "decline"},
    "decisions": {"raise", "propose", "decide", "confirm", "reopen", "withdraw", "correct"},
    "agreement": {"dispose"},
    "intake": {"poll", "watch", "put", "dispatch", "scout", "schedule", "done"},
    "def": {"add", "change", "remove"},
    "kit": {"install", "detach", "reattach"},
    "work": {"open", "deliver", "evidence", "basis", "review", "rounds", "run", "retract"},
    "matter": {"tick", "move", "abandon"},
    "act": {"request", "read", "deliver", "withdraw", "settle"},
    "secret": {"set", "remove"},
    "device": {"doctor", "capture"},
    "update": {"run"},
    "loop": {"run", "schedule", "watch"},
}

SECRET_PATH_SEGMENTS = {"secrets", ".ssh", ".aws", ".gnupg"}
SECRET_FILENAMES = {"id_rsa", "id_ed25519", "credentials.json", ".credentials.json", "auth.json"}
SECRET_SUFFIXES = (".key", ".pem", ".p12", ".pfx")


def redact_secrets(text: str) -> str:
    """Mask common API keys and bearer tokens before logging or saving traces."""
    out = text
    for pattern, repl in SECRET_REDACT_PATTERNS:
        out = pattern.sub(repl, out)
    return out


def _truncate(text: str, limit: int = MAX_OUTPUT_CHARS) -> str:
    if len(text) <= limit:
        return text
    return text[:limit] + f"\n... [truncated {len(text) - limit} chars]"


def _first_positional_tokens(args: list[str]) -> list[str]:
    """Extract non-flag positional tokens."""
    pos: list[str] = []
    skip_next = False
    flags_with_values = {
        "--as",
        "--compartment",
        "--from",
        "--to",
        "--since",
        "--until",
        "--type",
        "--judge",
        "--status",
        "--by",
        "--dir",
        "--solver",
        "--against",
        "--agreement",
        "-n",
        "--over",
        "--ref",
    }
    for tok in args:
        if skip_next:
            skip_next = False
            continue
        if tok in flags_with_values:
            skip_next = True
            continue
        if tok.startswith("-"):
            continue
        pos.append(tok)
    return pos


def is_read_only_cpt_args(args: list[str]) -> tuple[bool, str]:
    """Return (allowed, reason_if_rejected) for `cpt_read_cmd`."""
    if not args:
        return False, "Empty command arguments."

    cleaned = args[1:] if args[0] == "cpt" else list(args)
    if not cleaned:
        return False, "Empty cpt arguments."

    if cleaned[0] in {"--help", "-h", "--version", "-V"}:
        return True, ""

    cmd = cleaned[0]
    pos = _first_positional_tokens(cleaned[1:])
    sub = pos[0] if pos else ""

    forbidden = FORBIDDEN_MUTATING_VERBS.get(cmd, set())
    for tok in pos:
        if tok in forbidden:
            return False, f"`cpt {cmd} {tok}` mutates state; use `cpt_run_cmd` instead."

    if cmd == "audit" and sub == "follow" and "--until-now" not in cleaned:
        return (
            False,
            "`cpt audit follow` blocks indefinitely without `--until-now`; pass `--until-now` or use `cpt audit show`.",
        )

    if cmd == "agenda":
        return True, ""

    if cmd == "intake" and sub == "triage":
        return True, ""

    if cmd not in READ_ONLY_SUBCOMMANDS:
        return False, f"`cpt {cmd}` is not in the read-only allowlist; use `cpt_run_cmd` instead."

    allowed_subs = READ_ONLY_SUBCOMMANDS[cmd]
    if allowed_subs is None:
        return True, ""

    if sub in allowed_subs:
        return True, ""

    cmd_label = f"cpt {cmd} {sub}".strip()
    return (
        False,
        f"`{cmd_label}` is not allowed in `cpt_read_cmd`; use `cpt_run_cmd` instead.",
    )


def _is_secret_path(path: Path) -> bool:
    parts_lower = {p.lower() for p in path.parts}
    if parts_lower & SECRET_PATH_SEGMENTS:
        return True
    name_lower = path.name.lower()
    if name_lower in SECRET_FILENAMES:
        return True
    if name_lower == ".env" or name_lower.startswith(".env."):
        return True
    if name_lower.endswith(SECRET_SUFFIXES):
        return True
    return False


def _is_internal_cpt_state(path: Path) -> bool:
    return ".cpt" in path.parts


def _find_sha256_warnings(node: Any, prefix: str = "") -> list[str]:
    warnings: list[str] = []
    if isinstance(node, dict):
        for key, val in node.items():
            full_key = f"{prefix}.{key}" if prefix else str(key)
            if key in {"sha256", "adapter_sha256", "driver_sha256"} and isinstance(val, str):
                if not SHA256_HEX_RE.fullmatch(val):
                    warnings.append(
                        f"Warning: `{full_key}` must be 64 hex digits (`shasum -a 256 <program>`)."
                    )
            else:
                warnings.extend(_find_sha256_warnings(val, full_key))
    elif isinstance(node, list):
        for idx, item in enumerate(node):
            warnings.extend(_find_sha256_warnings(item, f"{prefix}[{idx}]"))
    return warnings


def validate_cpt_toml(content: str, filename: str = "") -> tuple[bool, str]:
    """Validate TOML syntax and return structural hints for cpt files."""
    try:
        parsed = tomllib.loads(content)
    except tomllib.TOMLDecodeError as exc:
        label = f" in {Path(filename).name}" if filename else ""
        return False, f"TOML syntax error{label}: {exc}"

    name = Path(filename).name.lower() if filename else ""
    hints: list[str] = []

    if name == ".label.toml":
        comp = parsed.get("compartment")
        if not isinstance(comp, str) or not comp.strip():
            hints.append("Warning: .label.toml normally requires a non-empty string `compartment`.")
        else:
            if not CPT_NAME_RE.fullmatch(comp) or comp.lower() in WINDOWS_RESERVED_NAMES:
                hints.append(
                    f"Warning: compartment name `{comp}` must match ^[a-z0-9][a-z0-9_-]{{0,62}}$ and avoid Windows reserved names."
                )
        roles = parsed.get("role")
        if isinstance(roles, dict):
            for role_name, role_cfg in roles.items():
                if isinstance(role_cfg, dict):
                    write_list = role_cfg.get("write")
                    if isinstance(write_list, list) and write_list and role_cfg.get("shell") is not False:
                        hints.append(
                            f"Warning: [role.{role_name}] sets `write` so `shell = false` is required."
                        )

    elif name == ".cpt-agreements.toml":
        agreements = parsed.get("agreement")
        if not isinstance(agreements, list):
            hints.append("Warning: .cpt-agreements.toml expects `[[agreement]]` array of tables.")
        else:
            for idx, item in enumerate(agreements, 1):
                if not isinstance(item, dict):
                    hints.append(f"Warning: agreement[{idx}] must be a table.")
                    continue
                missing = [k for k in ("id", "owner", "reader", "path") if not item.get(k)]
                if missing:
                    hints.append(
                        f"Warning: agreement[{idx}] is missing recommended keys: {', '.join(missing)}."
                    )

    elif name == "connections.toml":
        for conn_name, cfg in parsed.items():
            if not isinstance(cfg, dict):
                continue
            settings = cfg.get("settings")
            if isinstance(settings, dict):
                url = settings.get("url")
                if isinstance(url, str) and url.startswith("http://"):
                    host = (urlparse(url).hostname or "").lower()
                    if host not in {"localhost", "127.0.0.1", "::1"}:
                        hints.append(
                            f"Warning: [{conn_name}] settings.url `{url}` uses http:// for non-localhost; cpt requires https:// or localhost."
                        )
        hints.extend(_find_sha256_warnings(parsed))

    elif name == "autonomy.toml":
        rules = parsed.get("rule")
        if isinstance(rules, list) and rules:
            owner = parsed.get("owner")
            if not isinstance(owner, str) or not owner.strip():
                hints.append("Warning: autonomy.toml requires top-level `owner` when `[[rule]]` is present.")
            for idx, rule in enumerate(rules, 1):
                if isinstance(rule, dict) and rule.get("decision") == "release":
                    keys = rule.get("keys")
                    if not isinstance(keys, list) or not keys:
                        hints.append(
                            f"Warning: rule[{idx}] (decision = \"release\") requires non-empty `keys`."
                        )
        tz = parsed.get("tz")
        if isinstance(tz, str) and ("+-" in tz or "-+" in tz):
            hints.append(f"Warning: invalid tz sign `{tz}` (use a single leading +/- or IANA zone).")

    if hints:
        return True, "Valid TOML.\n" + "\n".join(hints)
    return True, "Valid TOML."


def _default_confirm(prompt_text: str) -> bool:
    print(prompt_text)
    try:
        ans = input("Execute? [y/N]: ").strip().lower()
    except (EOFError, KeyboardInterrupt):
        print()
        return False
    return ans in {"y", "yes"}


class ToolExecutor:
    """Executes cpt-ai tools with safety checks and user confirmation."""

    def __init__(
        self,
        default_cwd: Path | str | None = None,
        cpt_bin: str | None = None,
        repo_dir: Path | None = None,
        index_path: Path | None = None,
        dry_run: bool = False,
        confirm_fn: Callable[[str], bool] | None = None,
    ) -> None:
        self.default_cwd = Path(default_cwd or Path.cwd()).resolve()
        self.cpt_bin = cpt_bin or resolve_cpt_bin()
        self.repo_dir = (repo_dir or resolve_cpt_repo()).resolve()
        self.index_path = (index_path or DEFAULT_INDEX_PATH).resolve()
        self.dry_run = dry_run
        self.confirm_fn = confirm_fn or _default_confirm

    def _resolve_cwd(self, cwd: str | None) -> Path:
        if not cwd or cwd == ".":
            return self.default_cwd
        p = Path(cwd).expanduser()
        if not p.is_absolute():
            p = self.default_cwd / p
        return p.resolve()

    def _resolve_path(self, path_str: str) -> Path:
        p = Path(path_str).expanduser()
        if not p.is_absolute():
            p = self.default_cwd / p
        return p.resolve()

    def execute(self, name: str, arguments: dict[str, Any]) -> str:
        """Dispatch a tool call by name and return a text result."""
        try:
            if name == "cpt_env_status":
                return self.cpt_env_status(cwd=str(arguments.get("cwd", ".")))
            if name == "cpt_help":
                return self.cpt_help(str(arguments.get("subcommand", "")))
            if name == "cpt_docs_search":
                return self.cpt_docs_search(
                    query=str(arguments.get("query", "")),
                    top_k=int(arguments.get("top_k", 5)),
                )
            if name == "cpt_read_cmd":
                raw_args = arguments.get("args", [])
                if not isinstance(raw_args, list):
                    return "Error: `args` must be a list of strings."
                return self.cpt_read_cmd(
                    args=[str(a) for a in raw_args],
                    cwd=str(arguments.get("cwd", ".")),
                )
            if name == "cpt_run_cmd":
                raw_args = arguments.get("args", [])
                if not isinstance(raw_args, list):
                    return "Error: `args` must be a list of strings."
                return self.cpt_run_cmd(
                    args=[str(a) for a in raw_args],
                    cwd=str(arguments.get("cwd", ".")),
                    reason=str(arguments.get("reason", "")),
                )
            if name == "read_file":
                return self.read_file(
                    path=str(arguments.get("path", "")),
                    max_lines=int(arguments.get("max_lines", 200)),
                )
            if name == "write_file":
                return self.write_file(
                    path=str(arguments.get("path", "")),
                    content=str(arguments.get("content", "")),
                    reason=str(arguments.get("reason", "")),
                )
            return f"Error: unknown tool '{name}'."
        except Exception as exc:  # noqa: BLE001
            return f"Error executing {name}: {exc}"

    def _quick_cmd(self, args: list[str], cwd: Path, timeout: int = 5) -> subprocess.CompletedProcess[str] | None:
        try:
            return subprocess.run(
                [self.cpt_bin, *args],
                cwd=str(cwd),
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=timeout,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            return None

    def cpt_env_status(self, cwd: str = ".") -> str:
        """Return a fast read-only JSON snapshot of the workspace and cpt setup."""
        target = self._resolve_cwd(cwd)
        if not target.is_dir():
            return f"Error: directory does not exist: {target}"

        managed_root: Path | None = None
        for candidate in (target, *target.parents):
            if (candidate / ".cpt-root.toml").is_file():
                managed_root = candidate
                break

        compartments: list[str] = []
        scan_root = managed_root or target
        try:
            for child in sorted(scan_root.iterdir()):
                if child.is_dir() and (child / ".label.toml").is_file():
                    compartments.append(child.name)
        except OSError:
            pass

        ver_proc = self._quick_cmd(["--version"], target, timeout=5)
        caller_proc = self._quick_cmd(["caller"], target, timeout=5)
        llms_proc = self._quick_cmd(["llms"], target, timeout=5)

        audit_ok: bool | None = None
        if managed_root is not None:
            audit_proc = self._quick_cmd(["audit", "verify"], managed_root, timeout=5)
            if audit_proc is not None:
                audit_ok = audit_proc.returncode == 0

        caller_val: Any = caller_proc.stdout.strip() if caller_proc else None
        if isinstance(caller_val, str) and caller_val.startswith("{"):
            try:
                caller_val = json.loads(caller_val)
            except json.JSONDecodeError:
                pass

        llms_out = (llms_proc.stdout.strip() if llms_proc else "")
        llms_lines = [l for l in llms_out.splitlines() if l.strip()][:20]

        snapshot = {
            "cpt_bin": self.cpt_bin,
            "cpt_version": ver_proc.stdout.strip() if ver_proc else None,
            "cwd": str(target),
            "managed_root": str(managed_root) if managed_root else None,
            "compartments": compartments,
            "caller": caller_val,
            "audit_ok": audit_ok,
            "llms_detected": llms_lines,
        }
        return _truncate(json.dumps(snapshot, ensure_ascii=False, indent=2))

    def cpt_help(self, subcommand: str = "") -> str:
        tokens = shlex.split(subcommand.strip()) if subcommand.strip() else []
        if tokens and tokens[0] == "cpt":
            tokens = tokens[1:]
        cmd = [self.cpt_bin, "help", *tokens] if tokens else [self.cpt_bin, "--help"]
        proc = subprocess.run(
            cmd,
            cwd=str(self.default_cwd),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        out = (proc.stdout or "") + ("\n" + proc.stderr if proc.stderr else "")
        return _truncate(f"exit_code={proc.returncode}\n{out.strip()}")

    def cpt_docs_search(self, query: str, top_k: int = 5) -> str:
        if not query.strip():
            return "Error: `query` must not be empty."
        top_k = max(1, min(10, top_k))
        if is_index_stale(self.index_path, self.repo_dir):
            build_index(self.repo_dir, self.cpt_bin, self.index_path)
        hits = search_index(self.index_path, query, top_k=top_k)
        if not hits:
            return f"No documentation matches found for: {query}"
        parts: list[str] = []
        for idx, hit in enumerate(hits, 1):
            parts.append(
                f"[{idx}] {hit['source']} | {hit['heading']} (score={hit['score']})\n"
                f"{hit['content']}"
            )
        return _truncate("\n\n---\n\n".join(parts))

    def _run_cpt(
        self,
        args: list[str],
        cwd: Path,
        inherit_stdin: bool = False,
        stdin_text: str | None = None,
        timeout: int = 30,
    ) -> str:
        cleaned = args[1:] if args and args[0] == "cpt" else list(args)
        if not cwd.is_dir():
            return f"Error: working directory does not exist: {cwd}"

        run_kwargs: dict[str, Any] = {
            "cwd": str(cwd),
            "capture_output": True,
            "text": True,
            "timeout": timeout,
            "check": False,
        }
        if stdin_text is not None:
            run_kwargs["input"] = stdin_text
        elif not inherit_stdin:
            run_kwargs["stdin"] = subprocess.DEVNULL
        # When inherit_stdin=True (used by cpt_run_cmd), stdin is inherited so `cpt`
        # sees `stdin.is_terminal()` when cpt-ai runs from the user's terminal.

        try:
            proc = subprocess.run([self.cpt_bin, *cleaned], **run_kwargs)
        except subprocess.TimeoutExpired:
            return f"Error: command timed out after {timeout}s: cpt {' '.join(shlex.quote(a) for a in cleaned)}"

        payload = {
            "command": f"cpt {' '.join(shlex.quote(a) for a in cleaned)}",
            "cwd": str(cwd),
            "exit_code": proc.returncode,
            "stdout": proc.stdout.strip(),
            "stderr": proc.stderr.strip(),
        }
        return _truncate(json.dumps(payload, ensure_ascii=False, indent=2))

    def cpt_read_cmd(self, args: list[str], cwd: str = ".") -> str:
        allowed, reason = is_read_only_cpt_args(args)
        if not allowed:
            return f"Refused by cpt_read_cmd policy: {reason}"
        return self._run_cpt(args, self._resolve_cwd(cwd), inherit_stdin=False)

    def cpt_run_cmd(self, args: list[str], cwd: str = ".", reason: str = "") -> str:
        cleaned = args[1:] if args and args[0] == "cpt" else list(args)
        if not cleaned:
            return "Error: empty command arguments."
        resolved_cwd = self._resolve_cwd(cwd)
        cmd_preview = f"cpt {' '.join(shlex.quote(a) for a in cleaned)}"

        if self.dry_run:
            return json.dumps(
                {
                    "dry_run": True,
                    "would_run": cmd_preview,
                    "cwd": str(resolved_cwd),
                    "reason": reason,
                },
                ensure_ascii=False,
                indent=2,
            )

        prompt = (
            f"\n[Confirm cpt_run_cmd]\n"
            f"  Command: {cmd_preview}\n"
            f"  CWD:     {resolved_cwd}\n"
            f"  Reason:  {reason or '(none)'}"
        )
        if not self.confirm_fn(prompt):
            return f"Cancelled by user: {cmd_preview}"

        return self._run_cpt(cleaned, resolved_cwd, inherit_stdin=True)

    def read_file(self, path: str, max_lines: int = 200) -> str:
        if not path.strip():
            return "Error: `path` must not be empty."
        target = self._resolve_path(path)
        if _is_secret_path(target):
            return f"Refused: reading potential secret path is blocked ({target})."
        if not target.is_file():
            return f"Error: file not found: {target}"
        raw = target.read_bytes()
        if len(raw) > MAX_READ_BYTES:
            raw = raw[:MAX_READ_BYTES]
            truncated_bytes = True
        else:
            truncated_bytes = False
        text = raw.decode("utf-8", errors="replace")
        lines = text.splitlines()
        max_lines = max(1, min(500, max_lines))
        clipped = lines[:max_lines]
        out = "\n".join(clipped)
        if len(lines) > max_lines or truncated_bytes:
            out += f"\n... [showing {len(clipped)} lines; total lines={len(lines)}]"
        return _truncate(out)

    def write_file(self, path: str, content: str, reason: str = "") -> str:
        if not path.strip():
            return "Error: `path` must not be empty."
        target = self._resolve_path(path)
        if _is_secret_path(target):
            return f"Refused: writing to potential secret path is blocked ({target})."
        if _is_internal_cpt_state(target):
            return f"Refused: writing directly to internal .cpt state directory is blocked ({target})."

        if target.suffix.lower() == ".toml":
            ok, msg = validate_cpt_toml(content, target.name)
            if not ok:
                return msg

        old_text = ""
        existed = target.is_file()
        if existed:
            old_text = target.read_text(encoding="utf-8", errors="replace")
            diff_lines = list(
                difflib.unified_diff(
                    old_text.splitlines(),
                    content.splitlines(),
                    fromfile=f"a/{target.name}",
                    tofile=f"b/{target.name}",
                    lineterm="",
                )
            )
            preview = "\n".join(diff_lines) if diff_lines else "(no content change)"
        else:
            preview = content

        if self.dry_run:
            return json.dumps(
                {
                    "dry_run": True,
                    "would_write": str(target),
                    "existed": existed,
                    "bytes": len(content.encode("utf-8")),
                    "reason": reason,
                },
                ensure_ascii=False,
                indent=2,
            )

        prompt = (
            f"\n[Confirm write_file]\n"
            f"  Path:   {target} ({'update' if existed else 'new file'})\n"
            f"  Reason: {reason or '(none)'}\n"
            f"--- preview ---\n{_truncate(preview, 2500)}\n--- end ---"
        )
        if not self.confirm_fn(prompt):
            return f"Cancelled by user: write_file {target}"

        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
        return f"Wrote {len(content.encode('utf-8'))} bytes to {target}."
