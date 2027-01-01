"""Automated test suite for cpt-ai."""

from __future__ import annotations

import ast
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

PACKAGE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PACKAGE_ROOT))

from cpt_ai import resolve_cpt_bin, resolve_cpt_repo
from cpt_ai.corpus import KINDS, build_index, is_index_stale, kind_of, search_index
from cpt_ai.dataset import discover_cpt_subcommands, validate_example
from cpt_ai.prompts import SYSTEM_PROMPT, build_system_prompt
from cpt_ai.runner import append_trace_record, format_endpoint_error, run_conversation_turn, strip_thinking
from cpt_ai.tools import ToolExecutor, is_read_only_cpt_args, validate_cpt_toml


class CorpusSearchTests(unittest.TestCase):
    def test_checkout_identity_edits_deletions_and_concurrent_readers(self) -> None:
        from concurrent.futures import ThreadPoolExecutor
        from cpt_ai import default_index_path
        from cpt_ai.corpus import search_current
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            db = root / "shared.sqlite"
            binary = resolve_cpt_bin()
            a, b = root / "a", root / "b"
            for repo, word in [(a, "alphazz"), (b, "betazz")]:
                repo.mkdir()
                path = repo / "README.md"
                path.write_text(word)
                os.utime(path, (1, 1))
            if not os.getenv("CPT_AI_INDEX"):
                self.assertNotEqual(default_index_path(a), default_index_path(b))
            build_index(a, None, db)
            self.assertTrue(is_index_stale(db, b))
            path = a / "README.md"
            path.write_text("changed")
            os.utime(path, (1, 1))
            self.assertTrue(is_index_stale(db, a))
            build_index(a, None, db)
            path.unlink()
            self.assertTrue(is_index_stale(db, a))
            path.write_text("alphazz")

            def read(repo):
                hits = search_current(repo, binary, db, "alphazz betazz", 5)
                return [hit["content"] for hit in hits if hit["source"] == "README.md"]
            with ThreadPoolExecutor(max_workers=2) as pool:
                for repo, hits in zip([a, b], pool.map(read, [a, b])):
                    self.assertEqual(hits, [(repo / "README.md").read_text()])

    def test_rejects_invalid_explicit_repo_and_binary(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            with self.assertRaises(FileNotFoundError):
                resolve_cpt_repo(Path(tmpdir))
            with self.assertRaises(FileNotFoundError):
                resolve_cpt_bin(explicit=tmpdir)
            (Path(tmpdir) / "Cargo.toml").write_text('[package]\nname="cpt"\nversion="999.0.0"')
            with self.assertRaises(ValueError):
                resolve_cpt_bin(Path(tmpdir), resolve_cpt_bin())

    def test_build_and_search_japanese_and_cli(self) -> None:
        repo = resolve_cpt_repo()
        cpt_bin = resolve_cpt_bin()
        with tempfile.TemporaryDirectory() as tmpdir:
            db_path = Path(tmpdir) / "index.sqlite"
            stats = build_index(repo, cpt_bin, db_path)
            self.assertGreater(stats["chunks"], 100)
            self.assertGreater(stats["postings"], 1000)

            hits_jp = search_index(db_path, "契約 開示", top_k=5)
            self.assertTrue(hits_jp)
            sources = {str(h["source"]) for h in hits_jp}
            self.assertTrue(
                any(s in sources for s in ("README.md", "docs/reference/access.md")),
                f"Unexpected sources: {sources}",
            )

            hits_auto = search_index(db_path, "autonomy.toml shadow", top_k=5)
            self.assertTrue(hits_auto)
            self.assertTrue(
                any("autonomy.md" in str(h["source"]) for h in hits_auto),
                f"Expected autonomy.md in {[h['source'] for h in hits_auto]}",
            )

            # A plan is not an answer about how CPT works now, whatever its words.
            for query in ("承認を任せる", "復元 replace", "通知が来ない"):
                for kind in KINDS:
                    hits = search_index(db_path, query, top_k=10, kind=kind)
                    self.assertTrue(hits, (query, kind))
                    self.assertEqual({kind_of(str(h["source"])) for h in hits}, {kind}, (query, hits))
            with self.assertRaises(ValueError):
                search_index(db_path, "承認", kind="all")

    def test_documents_about_making_cpt_are_not_how_it_works(self) -> None:
        for source in ("docs/development/roadmap.md", "docs/development-policy.md", "docs/changes/README.md", "docs/formal/README.md"):
            self.assertEqual(kind_of(source), "development", source)
        for source in ("README.md", "docs/reference/work.md", "docs/operations.md", "schemas/cpt.kit-2.schema.json", "cpt --help"):
            self.assertEqual(kind_of(source), "usage", source)


class ToolsSafetyTests(unittest.TestCase):
    def test_read_only_allowlist(self) -> None:
        self.assertTrue(is_read_only_cpt_args(["check", "--as", "b", "read", "x"])[0])
        self.assertTrue(is_read_only_cpt_args(["which", "a/x.txt"])[0])
        self.assertTrue(is_read_only_cpt_args(["label", "show"])[0])
        self.assertTrue(is_read_only_cpt_args(["guide", "--compartment", "company-a"])[0])
        for cmd in (["audit", "verify"], ["llms"], ["caller"]):
            self.assertFalse(is_read_only_cpt_args(cmd)[0])
        self.assertTrue(is_read_only_cpt_args(["audit", "snapshot"])[0])
        self.assertTrue(is_read_only_cpt_args(["autonomy", "verify"])[0])
        self.assertTrue(is_read_only_cpt_args(["queue", "list"])[0])
        self.assertTrue(is_read_only_cpt_args(["agenda", "--compartment", "a"])[0])

        # Mutating commands must be rejected
        self.assertFalse(is_read_only_cpt_args(["new", "company-a"])[0])
        self.assertFalse(is_read_only_cpt_args(["label", "set", "company-a"])[0])
        self.assertFalse(is_read_only_cpt_args(["queue", "answer", "q1", "deliver"])[0])
        self.assertFalse(is_read_only_cpt_args(["autonomy", "init", "--owner", "x"])[0])
        self.assertFalse(is_read_only_cpt_args(["autonomy", "check", "1", "agree"])[0])
        self.assertFalse(is_read_only_cpt_args(["agenda", "add", "--compartment", "a"])[0])
        self.assertFalse(is_read_only_cpt_args(["ext", "accept"])[0])

    def test_real_cpt_check_and_write_file_flow(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            (root / "company-a" / "share" / "company-b").mkdir(parents=True)
            (root / "company-b").mkdir()
            (root / "company-a" / "share" / "company-b" / "info.txt").write_text("hi\n", encoding="utf-8")

            # Test confirmation cancellation
            denied_exec = ToolExecutor(default_cwd=root, confirm_fn=lambda _: False)
            cancel_res = denied_exec.write_file(".cpt-root.toml", "", reason="test")
            self.assertIn("Cancelled", cancel_res)
            self.assertFalse((root / ".cpt-root.toml").exists())

            # Test approved executor + TOML validation
            ok_exec = ToolExecutor(default_cwd=root, confirm_fn=lambda _: True)
            bad_toml = ok_exec.write_file("company-a/.label.toml", 'compartment = "broken', reason="bad")
            self.assertIn("TOML syntax error", bad_toml)
            self.assertFalse((root / "company-a" / ".label.toml").exists())

            self.assertIn("Wrote", ok_exec.write_file(".cpt-root.toml", "", reason="root"))
            self.assertIn(
                "Wrote",
                ok_exec.write_file("company-a/.label.toml", 'compartment = "company-a"\n', reason="a"),
            )
            self.assertIn(
                "Wrote",
                ok_exec.write_file("company-b/.label.toml", 'compartment = "company-b"\n', reason="b"),
            )

            # Before agreement -> exit_code 1
            res1 = json.loads(
                ok_exec.cpt_read_cmd(["check", "--as", "company-b", "read", "company-a/share/company-b/info.txt"])
            )
            self.assertEqual(res1["exit_code"], 1)

            # Add agreement -> read exit_code 0, write exit_code 1
            ok_exec.write_file(
                ".cpt-agreements.toml",
                '[[agreement]]\nid = "demo"\nowner = "company-a"\nreader = "company-b"\npath = "share/company-b"\n',
                reason="demo agreement",
            )
            res2 = json.loads(
                ok_exec.cpt_read_cmd(["check", "--as", "company-b", "read", "company-a/share/company-b/info.txt"])
            )
            self.assertEqual(res2["exit_code"], 0)
            self.assertIn("demo", res2["stdout"])

            res3 = json.loads(
                ok_exec.cpt_read_cmd(["check", "--as", "company-b", "write", "company-a/share/company-b/info.txt"])
            )
            self.assertEqual(res3["exit_code"], 1)

            # Help & secret path protection
            help_res = ok_exec.cpt_help("check")
            self.assertIn("cpt check", help_res)
            secret_res = ok_exec.read_file("secrets/gmail.json")
            self.assertIn("Refused", secret_res)


class RunnerMockServerTests(unittest.TestCase):
    def _run_with_mock(self, responses: list[dict[str, Any]], prompt: str) -> Any:
        state = {"idx": 0}

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                length = int(self.headers.get("Content-Length", "0"))
                _ = self.rfile.read(length)
                i = min(state["idx"], len(responses) - 1)
                state["idx"] += 1
                body = json.dumps(responses[i]).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, fmt: str, *args: Any) -> None:
                return

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        port = server.server_address[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as tmpdir:
                executor = ToolExecutor(default_cwd=tmpdir, dry_run=True)
                history: list[dict[str, Any]] = []
                return run_conversation_turn(
                    user_text=prompt,
                    history=history,
                    executor=executor,
                    base_url=f"http://127.0.0.1:{port}/v1",
                    model="mock-qwen",
                    max_turns=5,
                )
        finally:
            server.shutdown()
            server.server_close()

    def test_structured_tool_calls_and_think_stripping(self) -> None:
        res = self._run_with_mock(
            responses=[
                {
                    "choices": [
                        {
                            "message": {
                                "role": "assistant",
                                "content": "<think>まず cpt help check を確認しよう</think>",
                                "tool_calls": [
                                    {
                                        "id": "call_1",
                                        "type": "function",
                                        "function": {
                                            "name": "cpt_help",
                                            "arguments": json.dumps({"subcommand": "check"}),
                                        },
                                    }
                                ],
                            }
                        }
                    ],
                    "usage": {"prompt_tokens": 50, "completion_tokens": 20},
                },
                {
                    "choices": [
                        {
                            "message": {
                                "role": "assistant",
                                "content": "<think>確認完了</think>`cpt check --as <id> <read|write> <path>` を使います。",
                            }
                        }
                    ],
                    "usage": {"prompt_tokens": 90, "completion_tokens": 30},
                },
            ],
            prompt="cpt check の書式を教えて",
        )
        self.assertEqual(len(res.traces), 1)
        self.assertEqual(res.traces[0].name, "cpt_help")
        self.assertIn("cpt check", res.traces[0].result)
        self.assertNotIn("<think>", res.answer)
        self.assertIn("cpt check", res.answer)
        self.assertIn("確認完了", res.thinking)

    def test_xml_tool_call_fallback(self) -> None:
        res = self._run_with_mock(
            responses=[
                {
                    "choices": [
                        {
                            "message": {
                                "role": "assistant",
                                "content": (
                                    "<think>ヘルプを呼ぶ</think>\n"
                                    '<tool_call>\n{"name": "cpt_help", "arguments": {"subcommand": "which"}}\n</tool_call>'
                                ),
                            }
                        }
                    ]
                },
                {
                    "choices": [
                        {
                            "message": {
                                "role": "assistant",
                                "content": "`cpt which <path>` で所属区画を確認できます。",
                            }
                        }
                    ]
                },
            ],
            prompt="パスがどの区画か調べるコマンドは？",
        )
        self.assertEqual(len(res.traces), 1)
        self.assertEqual(res.traces[0].name, "cpt_help")
        self.assertIn("cpt which", res.traces[0].result)
        self.assertIn("cpt which", res.answer)

    def test_strip_thinking_helper(self) -> None:
        visible, think = strip_thinking("<think>abc\ndef</think>\nHello")
        self.assertEqual(visible, "Hello")
        self.assertEqual(think, "<think>abc\ndef</think>")


class DatasetAndArtifactsTests(unittest.TestCase):
    def test_seed_dataset_exists_and_valid(self) -> None:
        train_path = PACKAGE_ROOT / "data" / "train_seed.jsonl"
        val_path = PACKAGE_ROOT / "data" / "val_seed.jsonl"
        if not train_path.is_file() or not val_path.is_file():
            proc = subprocess.run(
                [sys.executable, str(PACKAGE_ROOT / "scripts" / "build_seed_dataset.py")],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)

        known_subcommands = discover_cpt_subcommands(resolve_cpt_bin())
        train_rows = [json.loads(l) for l in train_path.read_text(encoding="utf-8").splitlines() if l.strip()]
        val_rows = [json.loads(l) for l in val_path.read_text(encoding="utf-8").splitlines() if l.strip()]
        self.assertGreaterEqual(len(train_rows) + len(val_rows), 150)
        self.assertGreater(len(val_rows), 0)

        for row in train_rows + val_rows:
            errs = validate_example(row, known_subcommands=known_subcommands)
            self.assertEqual(errs, [], f"Validation failed: {errs}")

    def test_colab_notebook_valid_json_and_python_syntax(self) -> None:
        nb_path = PACKAGE_ROOT / "colab" / "train_qwen35_4b_cpt.ipynb"
        nb = json.loads(nb_path.read_text(encoding="utf-8"))
        self.assertEqual(nb.get("nbformat"), 4)
        code_cells = [c for c in nb["cells"] if c.get("cell_type") == "code"]
        self.assertGreaterEqual(len(code_cells), 6)

        for idx, cell in enumerate(code_cells):
            lines = cell.get("source", [])
            py_lines = [
                line for line in lines if not line.lstrip().startswith(("!", "%"))
            ]
            src = "".join(py_lines)
            ast.parse(src, filename=f"colab_cell_{idx}")

    def test_ollama_modelfile_template_syntax(self) -> None:
        tmpl = (PACKAGE_ROOT / "ollama" / "Modelfile.template").read_text(encoding="utf-8")
        self.assertIn("FROM {{GGUF_PATH}}", tmpl)
        self.assertIn("TEMPLATE", tmpl)
        self.assertIn("{{ end }}", tmpl)
        self.assertNotIn("{% endif %}", tmpl)


class McpServerTests(unittest.TestCase):
    def test_stdio_mcp_server_protocol_and_tools(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            (root / ".cpt-root.toml").write_text("", encoding="utf-8")
            (root / "company-a").mkdir()
            (root / "company-a" / ".label.toml").write_text(
                'compartment = "company-a"\nallow = []\n',
                encoding="utf-8",
            )

            requests = [
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test"}},
                },
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "ping"},
                {"jsonrpc": "2.0", "id": 3, "method": "tools/list"},
                {
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": {"name": "cpt_docs_search", "arguments": {"query": "契約 開示", "top_k": 2}},
                },
                {
                    "jsonrpc": "2.0",
                    "id": 5,
                    "method": "tools/call",
                    "params": {"name": "cpt_help", "arguments": {"subcommand": "check"}},
                },
                {
                    "jsonrpc": "2.0",
                    "id": 6,
                    "method": "tools/call",
                    "params": {"name": "cpt_read_cmd", "arguments": {"args": ["label", "show", "company-a"]}},
                },
                {
                    "jsonrpc": "2.0",
                    "id": 7,
                    "method": "tools/call",
                    "params": {"name": "cpt_read_cmd", "arguments": {"args": ["new", "company-b"]}},
                },
                {
                    "jsonrpc": "2.0",
                    "id": 8,
                    "method": "tools/call",
                    "params": {
                        "name": "cpt_validate_toml",
                        "arguments": {
                            "filename": ".cpt-agreements.toml",
                            "content": '[[agreement]]\nid = "demo"\nowner = "company-a"\nreader = "company-b"\npath = "share/company-b"\n',
                        },
                    },
                },
                {
                    "jsonrpc": "2.0",
                    "id": 9,
                    "method": "tools/call",
                    "params": {
                        "name": "cpt_validate_toml",
                        "arguments": {"filename": ".label.toml", "content": 'compartment = "broken'},
                    },
                },
                {"jsonrpc": "2.0", "id": 10, "method": "unknown/method"},
            ]
            stdin_payload = "\n".join(json.dumps(r, ensure_ascii=False) for r in requests) + "\n"

            proc = subprocess.run(
                [sys.executable, str(PACKAGE_ROOT / "cpt_ai" / "mcp_server.py"), "--cwd", str(root)],
                input=stdin_payload,
                capture_output=True,
                text=True,
                timeout=20,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            lines = [l for l in proc.stdout.splitlines() if l.strip()]
            # Notification has no response -> 10 responses for ids 1..10
            self.assertEqual(len(lines), 10, f"Unexpected stdout lines: {lines}")
            by_id = {json.loads(l)["id"]: json.loads(l) for l in lines}

            self.assertEqual(by_id[1]["result"]["serverInfo"]["name"], "cpt-onboarding")
            self.assertEqual(by_id[2]["result"], {})

            tool_names = {t["name"] for t in by_id[3]["result"]["tools"]}
            self.assertEqual(
                tool_names,
                {"cpt_env_status", "cpt_docs_search", "cpt_help", "cpt_read_cmd", "cpt_validate_toml"},
            )
            for t in by_id[3]["result"]["tools"]:
                self.assertIn("inputSchema", t)

            self.assertFalse(by_id[4]["result"]["isError"])
            self.assertIn("agreement", by_id[4]["result"]["content"][0]["text"])

            self.assertFalse(by_id[5]["result"]["isError"])
            self.assertIn("cpt check", by_id[5]["result"]["content"][0]["text"])

            self.assertFalse(by_id[6]["result"]["isError"])
            self.assertIn("company-a", by_id[6]["result"]["content"][0]["text"])

            self.assertTrue(by_id[7]["result"]["isError"])
            self.assertIn("Refused", by_id[7]["result"]["content"][0]["text"])

            self.assertFalse(by_id[8]["result"]["isError"])
            self.assertIn("Valid TOML", by_id[8]["result"]["content"][0]["text"])

            self.assertTrue(by_id[9]["result"]["isError"])
            self.assertIn("TOML syntax error", by_id[9]["result"]["content"][0]["text"])

            self.assertEqual(by_id[10]["error"]["code"], -32601)

    def test_validate_cpt_toml_role_warning(self) -> None:
        ok, msg = validate_cpt_toml(
            'compartment = "b"\n[role.reviewer]\nwrite = ["work/review"]\n',
            ".label.toml",
        )
        self.assertTrue(ok)
        self.assertIn("shell = false", msg)


class OnboardingAndTraceTests(unittest.TestCase):
    def test_onboarding_prompt_and_trace_saving(self) -> None:
        onboard_prompt = build_system_prompt(onboard=True)
        self.assertIn(SYSTEM_PROMPT, onboard_prompt)
        self.assertIn("オンボーディングモード", onboard_prompt)

        responses = [
            {
                "choices": [
                    {
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [
                                {
                                    "id": "call_1",
                                    "type": "function",
                                    "function": {
                                        "name": "cpt_help",
                                        "arguments": json.dumps({"subcommand": "new"}),
                                    },
                                }
                            ],
                        }
                    }
                ]
            },
            {
                "choices": [
                    {
                        "message": {
                            "role": "assistant",
                            "content": "`cpt new <compartment>` で区画を作成できます。",
                        }
                    }
                ]
            },
        ]
        state = {"idx": 0}

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                length = int(self.headers.get("Content-Length", "0"))
                _ = self.rfile.read(length)
                i = min(state["idx"], len(responses) - 1)
                state["idx"] += 1
                body = json.dumps(responses[i]).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, fmt: str, *args: Any) -> None:
                return

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        port = server.server_address[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as tmpdir:
                executor = ToolExecutor(default_cwd=tmpdir, dry_run=True)
                history: list[dict[str, Any]] = []
                res = run_conversation_turn(
                    user_text="cpt new の使い方を確認して",
                    history=history,
                    executor=executor,
                    base_url=f"http://127.0.0.1:{port}/v1",
                    model="mock-qwen",
                    system_prompt=onboard_prompt,
                )
                self.assertEqual(len(res.traces), 1)
                trace_file = Path(tmpdir) / "traces.jsonl"
                saved = append_trace_record(trace_file, history)
                self.assertTrue(saved)
                row = json.loads(trace_file.read_text(encoding="utf-8").splitlines()[0])
                self.assertEqual(row["messages"][0]["content"], SYSTEM_PROMPT)
                known = discover_cpt_subcommands(resolve_cpt_bin())
                self.assertEqual(validate_example(row, known_subcommands=known), [])
        finally:
            server.shutdown()
            server.server_close()


class SkillArtifactTests(unittest.TestCase):
    def test_skill_frontmatter_and_mcp_refs(self) -> None:
        skill_path = PACKAGE_ROOT / "skills" / "cpt-onboarding" / "SKILL.md"
        text = skill_path.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("---\n"))
        self.assertIn("name: cpt-onboarding", text)
        self.assertIn("cpt_env_status", text)
        self.assertIn("cpt_docs_search", text)
        self.assertIn("cpt_help", text)
        self.assertIn("cpt_read_cmd", text)
        self.assertIn("cpt_validate_toml", text)


class ReviewHardeningTests(unittest.TestCase):
    def test_stale_index_detection_and_auto_rebuild(self) -> None:
        cpt_bin = resolve_cpt_bin()
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            fake_repo = root / "repo"
            (fake_repo / "docs").mkdir(parents=True)
            doc_file = fake_repo / "docs" / "guide.md"
            doc_file.write_text("## Setup\n\nInitial text.\n", encoding="utf-8")
            db_path = root / "index.sqlite"

            build_index(fake_repo, None, db_path)
            self.assertFalse(is_index_stale(db_path, fake_repo))

            # Advance doc mtime past db_mtime
            future = time.time() + 5.0
            doc_file.write_text("## Setup\n\nUpdated keyword xyzzy.\n", encoding="utf-8")
            os.utime(doc_file, (future, future))
            self.assertTrue(is_index_stale(db_path, fake_repo))

            executor = ToolExecutor(
                default_cwd=root,
                cpt_bin=cpt_bin,
                repo_dir=fake_repo,
                index_path=db_path,
                dry_run=True,
            )
            res = executor.cpt_docs_search("xyzzy", top_k=3)
            self.assertIn("xyzzy", res)
            self.assertFalse(is_index_stale(db_path, fake_repo))

    def test_read_cmd_tight_allowlist_and_non_blocking_stdin(self) -> None:
        self.assertFalse(is_read_only_cpt_args(["audit", "follow"])[0])
        self.assertTrue(is_read_only_cpt_args(["audit", "follow", "--until-now"])[0])
        self.assertFalse(is_read_only_cpt_args(["audit", "show", "prune"])[0])
        self.assertFalse(is_read_only_cpt_args(["label", "show", "set"])[0])
        self.assertFalse(is_read_only_cpt_args(["work", "list", "open"])[0])

        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            (root / ".cpt-root.toml").write_text("", encoding="utf-8")
            (root / "company-a").mkdir()
            (root / "company-a" / ".label.toml").write_text('compartment = "company-a"\n', encoding="utf-8")
            executor = ToolExecutor(default_cwd=root, dry_run=True)
            # `cpt label check` expects JSON on stdin; with stdin=DEVNULL it must return promptly, not hang.
            out = executor.cpt_read_cmd(["label", "check", "company-a"])
            self.assertIn("command", out)

    def test_validate_cpt_toml_enhanced_rules(self) -> None:
        from unittest.mock import patch
        with patch("cpt_ai.cli.check_name", return_value={"valid": False, "rule": "client rule"}) as check:
            for name in ("Company-A", "con", "com0", "lpt0"):
                ok, msg = validate_cpt_toml(f'compartment = "{name}"', ".label.toml", "binary")
                self.assertTrue(ok)
                self.assertIn("client rule", msg)
                check.assert_called_with("binary", name)

        ok, msg = validate_cpt_toml(
            '[bad]\nkind = "llm"\nsha256 = "nothex"\nsettings = { url = "http://example.com/v1" }\n',
            "connections.toml",
        )
        self.assertTrue(ok)
        self.assertIn("https://", msg)
        self.assertIn("64 hex digits", msg)

        ok, msg = validate_cpt_toml(
            'tz = "+-09:00"\n[[rule]]\ndecision = "release"\ncompartment = "*"\n',
            "autonomy.toml",
        )
        self.assertTrue(ok)
        self.assertIn("owner", msg)
        self.assertIn("keys", msg)
        self.assertIn("tz", msg)

    def test_write_file_blocks_internal_cpt_and_secrets(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            executor = ToolExecutor(default_cwd=tmpdir, confirm_fn=lambda _: True)
            self.assertIn("Refused", executor.write_file(".cpt/audit.log", "x", reason="tamper"))
            self.assertIn("Refused", executor.read_file("id_rsa"))
            self.assertIn("Refused", executor.read_file("credentials.json"))
            self.assertIn("Refused", executor.read_file(".env.local"))

    def test_cpt_env_status_snapshot(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            (root / ".cpt-root.toml").write_text("", encoding="utf-8")
            (root / "directory").mkdir()
            (root / "directory" / ".label.toml").write_text('compartment = "label-id"\n', encoding="utf-8")
            executor = ToolExecutor(default_cwd=root, dry_run=True)
            before = set(root.rglob("*"))
            snap = json.loads(executor.cpt_env_status("."))
            self.assertEqual(snap["managed_root"], str(root.resolve()))
            self.assertEqual(snap["compartments"], ["label-id"])
            self.assertIn("cpt_version", snap)
            self.assertEqual(before, set(root.rglob("*")))
            self.assertTrue(snap["audit_ok"])
            self.assertIn("caller", snap)
            self.assertIn("llms_detected", snap)
            self.assertEqual(snap["guide"]["compartment"], "label-id")
            self.assertIn("work open", snap["guide"]["manual"])

    def test_mcp_prompts_and_protocol_limits(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            (root / ".cpt-root.toml").write_text("", encoding="utf-8")
            requests = [
                {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}},
                {"jsonrpc": "2.0", "id": 2, "method": "prompts/list"},
                {"jsonrpc": "2.0", "id": 3, "method": "prompts/get", "params": {"name": "cpt-onboard", "arguments": {"workspace": "/tmp/demo"}}},
                {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "cpt_env_status", "arguments": {"cwd": "."}}},
                {"jsonrpc": "2.0", "id": 1.5, "method": "ping"},
            ]
            oversized = json.dumps({"jsonrpc": "2.0", "id": 5, "method": "ping", "pad": "x" * 1_100_000})
            stdin_payload = "\n".join(json.dumps(r) for r in requests) + "\n" + oversized + "\n"

            proc = subprocess.run(
                [sys.executable, str(PACKAGE_ROOT / "cpt_ai" / "mcp_server.py"), "--cwd", str(root)],
                input=stdin_payload,
                capture_output=True,
                text=True,
                timeout=20,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            resps = [json.loads(l) for l in proc.stdout.splitlines() if l.strip()]
            self.assertEqual(len(resps), 6, f"Expected 6 responses, got {len(resps)}")
            self.assertIn("prompts", resps[0]["result"]["capabilities"])
            self.assertEqual(resps[1]["result"]["prompts"][0]["name"], "cpt-onboard")
            self.assertIn("Target workspace: /tmp/demo", resps[2]["result"]["messages"][0]["content"]["text"])
            self.assertFalse(resps[3]["result"]["isError"])
            self.assertIn("managed_root", resps[3]["result"]["content"][0]["text"])
            self.assertEqual(resps[4]["error"]["code"], -32600)
            self.assertEqual(resps[5]["error"]["code"], -32600)

    def test_trace_redaction_and_friendly_errors(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            trace_file = Path(tmpdir) / "traces.jsonl"
            history = [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": "キー sk-1234567890abcdef1234 と gho_abcdefghij1234567890abcd で試して"},
                {"role": "assistant", "content": "Bearer secret_token_1234567890 は保存しません。"},
            ]
            self.assertTrue(append_trace_record(trace_file, history))
            saved = trace_file.read_text(encoding="utf-8")
            self.assertNotIn("sk-1234567890abcdef1234", saved)
            self.assertNotIn("gho_abcdefghij1234567890abcd", saved)
            self.assertNotIn("secret_token_1234567890", saved)
            self.assertIn("[REDACTED_API_KEY]", saved)
            self.assertIn("[REDACTED_TOKEN]", saved)

        err_404 = urllib.error.HTTPError(
            "http://localhost:11434/v1/chat/completions",
            404,
            "Not Found",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b'{"error":"model not found"}'),
        )
        try:
            msg_404 = format_endpoint_error("http://localhost:11434/v1/chat/completions", "cpt-ops", err_404)
            self.assertIn("ollama pull cpt-ops", msg_404)
        finally:
            err_404.close()

        err_conn = urllib.error.URLError("Connection refused")
        msg_conn = format_endpoint_error("http://localhost:11434/v1/chat/completions", "cpt-ops", err_conn)
        self.assertIn("ollama serve", msg_conn)


if __name__ == "__main__":
    unittest.main()
