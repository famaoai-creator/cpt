import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

BIN = (Path(__file__).parents[1] / "bin").resolve()
sys.path.insert(0, str(BIN))

from cpt_client import CptError, DONE, FOUND  # noqa: E402


def load():
    spec = importlib.util.spec_from_file_location("cpt_inbox", BIN / "cpt-inbox.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def make_fake_cpt(root, behavior):
    """Create a fake executable cpt binary driven by a Python script snippet."""
    path = root / "fake-cpt"
    path.write_text(f"#!{sys.executable}\nimport json, sys\nargs = sys.argv[1:]\n{behavior}\n", encoding="utf-8")
    path.chmod(0o755)
    return path


class InboxCliTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def run_cli(self, argv, stdin_bytes=b""):
        buf = io.StringIO()
        fake_stdin = io.TextIOWrapper(io.BytesIO(stdin_bytes), encoding="utf-8")
        with patch.object(sys, "stdout", buf), patch.object(sys, "stdin", fake_stdin):
            code = self.mod.dispatch_cli(argv)
        return code, buf.getvalue()

    def test_session_caller_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = make_fake_cpt(root, """
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1', 'session': 's-1'}))
else:
    raise SystemExit(2)
""")
            with self.assertRaisesRegex(ValueError, "outside CPT sessions"):
                self.run_cli([str(exe), str(root), "status"])

    def test_settings_not_found_uses_defaults_but_refused_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe_missing = make_fake_cpt(root, """
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1'}))
elif args == ['settings', 'inbox']:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}), file=sys.stderr)
    raise SystemExit(2)
elif args == ['intake', 'status']:
    print(json.dumps({'schema': 'cpt.intake-status/1', 'items': []}))
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe_missing), str(root), "status", "--json"])
            self.assertEqual(code, DONE)
            self.assertEqual(json.loads(out)["personal"], "self")

            exe_refused = make_fake_cpt(root, """
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1'}))
elif args == ['settings', 'inbox']:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'refused', 'error': 'run cpt ext accept'}), file=sys.stderr)
    raise SystemExit(2)
else:
    raise SystemExit(2)
""")
            with self.assertRaises(CptError) as err:
                self.run_cli([str(exe_refused), str(root), "status"])
            self.assertEqual(err.exception.kind, "refused")

    def test_settings_reject_unknown_keys_and_common_alias(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for label, settings in [
                ("unknown", {"bogus": 1}),
                ("common_personal", {"personal": "common"}),
                ("common_alias", {"aliases": {"c": "common"}}),
                ("bad_poll_type", {"default_poll": "yes"}),
            ]:
                with self.subTest(label=label):
                    exe = make_fake_cpt(root, f"""
if args == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1'}}))
elif args == ['settings', 'inbox']:
    print(json.dumps({{'schema': 'cpt.settings/1', 'settings': {settings!r}, 'scopes': ['*']}}))
else:
    raise SystemExit(2)
""")
                    with self.assertRaises(ValueError):
                        self.run_cli([str(exe), str(root), "status"])

    def test_put_validation_symlink_oversize_empty_control(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = make_fake_cpt(root, """
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1'}))
elif args == ['settings', 'inbox']:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}), file=sys.stderr)
    raise SystemExit(2)
else:
    raise SystemExit(2)
""")
            real = root / "real.md"
            real.write_text("hello", encoding="utf-8")
            link = root / "link.md"
            link.symlink_to(real)
            with self.assertRaisesRegex(ValueError, "symlink"):
                self.run_cli([str(exe), str(root), "put", "--file", str(link)])

            big = root / "big.md"
            big.write_bytes(b"a" * (256 * 1024 + 1))
            with self.assertRaisesRegex(ValueError, "exceeds"):
                self.run_cli([str(exe), str(root), "put", "--file", str(big)])

            with self.assertRaisesRegex(ValueError, "empty"):
                self.run_cli([str(exe), str(root), "put", "   "])

            with self.assertRaisesRegex(ValueError, "control"):
                self.run_cli([str(exe), str(root), "put", "bad\x00text"])

            with self.assertRaisesRegex(ValueError, "only one"):
                self.run_cli([str(exe), str(root), "put", "--stdin", "hello"])

            with self.assertRaisesRegex(ValueError, "exceeds"):
                self.run_cli([str(exe), str(root), "put", "--stdin"], stdin_bytes=b"b" * (256 * 1024 + 1))

            with self.assertRaisesRegex(ValueError, "filename"):
                self.run_cli([str(exe), str(root), "put", "--name", "../bad.md", "hello"])

            with self.assertRaisesRegex(ValueError, "control"):
                self.run_cli([str(exe), str(root), "put", "--subject", "a\nb", "hello"])

            with self.assertRaisesRegex(ValueError, "control"):
                self.run_cli([str(exe), str(root), "put", "bad\x7ftext"])

            with self.assertRaisesRegex(ValueError, "control"):
                self.run_cli([str(exe), str(root), "put", "--subject", "bad\x85subj", "hello"])

    def test_put_enriches_exact_pending_item_id_when_held_or_proposed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sha = "c" * 64
            exe = make_fake_cpt(root, f"""
if args == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1'}}))
elif args == ['settings', 'inbox']:
    print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}}), file=sys.stderr)
    raise SystemExit(2)
elif args == ['intake', 'status']:
    print(json.dumps({{'schema': 'cpt.intake-status/1', 'items': [{{'compartment': 'self', 'source': 'inbox', 'kind': 'drop', 'armed': True}}]}}))
elif args[:4] == ['intake', 'put', 'self', 'inbox']:
    print(json.dumps({{'schema': 'cpt.intake-put/1', 'compartment': 'self', 'source': 'inbox', 'path': 'inbox/inbox/item.md', 'sha256': '{sha}'}}))
elif args[:2] == ['intake', 'poll']:
    print(json.dumps({{
        'schema': 'cpt.intake-poll/1', 'at': '2026-12-30T00:00:00Z',
        'sources': [{{'compartment': 'self', 'source': 'inbox', 'ok': True, 'held_routes': {{'company-b': 1}}, 'routed': {{'company-a': 1}}}}],
        'classified': [], 'handed': [], 'waiting': [], 'scouted': [], 'autonomy': None,
    }}))
elif args == ['intake', 'dispatch']:
    print(json.dumps({{
        'schema': 'cpt.intake-dispatch/1',
        'items': [{{'item': 'self/inbox/item-1234', 'path': '/tmp/self/inbox/inbox/item.md', 'state': 'held by a filter', 'held_for': 'company-b'}}],
    }}))
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe), str(root), "put", "--name", "item.md", "--json", "secret"])
            self.assertEqual(code, DONE)
            data = json.loads(out)
            self.assertEqual(data["fate"], "held")
            self.assertEqual(data["held_for"], ["company-b"])
            self.assertIn(f"filter pass company-b {sha[:12]}", data["next"])

    def test_put_direct_to_human_message_says_delivered(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sha = "d" * 64
            exe = make_fake_cpt(root, f"""
if args == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1'}}))
elif args == ['settings', 'inbox']:
    print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}}), file=sys.stderr)
    raise SystemExit(2)
elif args == ['intake', 'status']:
    print(json.dumps({{'schema': 'cpt.intake-status/1', 'items': [{{'compartment': 'company-a', 'source': 'direct', 'kind': 'drop', 'armed': True}}]}}))
elif args[:4] == ['intake', 'put', 'company-a', 'direct']:
    print(json.dumps({{'schema': 'cpt.intake-put/1', 'compartment': 'company-a', 'source': 'direct', 'path': 'inbox/direct/d.md', 'sha256': '{sha}'}}))
elif args[:2] == ['intake', 'poll']:
    print(json.dumps({{
        'schema': 'cpt.intake-poll/1', 'at': '2026-12-30T00:00:00Z',
        'sources': [{{'compartment': 'company-a', 'source': 'direct', 'ok': True, 'landed': 1, 'works': ['company-a:w1']}}],
        'classified': [], 'handed': [], 'waiting': [], 'scouted': [], 'autonomy': None,
    }}))
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe), str(root), "put", "--to", "company-a", "--name", "d.md", "task"])
            self.assertEqual(code, DONE)
            self.assertIn("delivered to company-a/direct", out)

    def test_source_autodiscovery_zero_one_multiple(self):
        with self.assertRaisesRegex(ValueError, "no drop source"):
            self.mod.discover_drop_source([], "self")
        self.assertEqual(
            self.mod.discover_drop_source(
                [
                    {"compartment": "self", "source": "inbox", "kind": "drop"},
                    {"compartment": "self", "source": "mail", "kind": "pull"},
                ],
                "self",
            ),
            "inbox",
        )
        with self.assertRaisesRegex(ValueError, "multiple drop sources"):
            self.mod.discover_drop_source(
                [
                    {"compartment": "self", "source": "a", "kind": "drop"},
                    {"compartment": "self", "source": "b", "kind": "drop"},
                ],
                "self",
            )

    def test_put_partial_failure_poll_error_exits_found_with_retry_hint(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sha = "a" * 64
            exe = make_fake_cpt(root, f"""
if args == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1'}}))
elif args == ['settings', 'inbox']:
    print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}}), file=sys.stderr)
    raise SystemExit(2)
elif args == ['intake', 'status']:
    print(json.dumps({{'schema': 'cpt.intake-status/1', 'items': [{{'compartment': 'self', 'source': 'inbox', 'kind': 'drop', 'armed': True}}]}}))
elif args[:4] == ['intake', 'put', 'self', 'inbox']:
    name = args[args.index('--name') + 1]
    print(json.dumps({{'schema': 'cpt.intake-put/1', 'compartment': 'self', 'source': 'inbox', 'path': 'inbox/inbox/' + name, 'sha256': '{sha}'}}))
elif args[:2] == ['intake', 'poll']:
    print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'refused', 'error': 'another poll is running'}}), file=sys.stderr)
    raise SystemExit(1)
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe), str(root), "put", "--json", "hello"])
            self.assertEqual(code, FOUND)
            data = json.loads(out)
            self.assertEqual(data["schema"], "cpt.inbox-put/1")
            self.assertEqual(data["put"], "ok")
            self.assertEqual(data["poll"], "failed")
            self.assertEqual(data["fate"], "poll_failed")
            self.assertIn("intake poll --compartment self", data["next"])

    def test_put_poll_exit1_from_unrelated_source_still_reports_routed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sha = "b" * 64
            exe = make_fake_cpt(root, f"""
if args == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1'}}))
elif args == ['settings', 'inbox']:
    print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'not_found', 'error': 'none'}}), file=sys.stderr)
    raise SystemExit(2)
elif args == ['intake', 'status']:
    print(json.dumps({{'schema': 'cpt.intake-status/1', 'items': [{{'compartment': 'self', 'source': 'inbox', 'kind': 'drop', 'armed': True}}]}}))
elif args[:4] == ['intake', 'put', 'self', 'inbox']:
    print(json.dumps({{'schema': 'cpt.intake-put/1', 'compartment': 'self', 'source': 'inbox', 'path': 'inbox/inbox/n.md', 'sha256': '{sha}'}}))
elif args[:2] == ['intake', 'poll']:
    print(json.dumps({{
        'schema': 'cpt.intake-poll/1', 'at': '2026-12-30T00:00:00Z',
        'sources': [
            {{'compartment': 'self', 'source': 'mail', 'ok': False, 'error': 'network'}},
            {{'compartment': 'self', 'source': 'inbox', 'ok': True, 'routed': {{'company-b': 1}}, 'works': ['company-b:w1']}},
        ],
        'classified': [], 'handed': [], 'waiting': [], 'scouted': [], 'autonomy': None,
    }}))
    raise SystemExit(1)
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe), str(root), "put", "--name", "n.md", "--json", "beta"])
            self.assertEqual(code, DONE)
            data = json.loads(out)
            self.assertEqual(data["fate"], "routed")
            self.assertEqual(data["routed_to"], ["company-b"])
            self.assertEqual(data["works"], ["company-b:w1"])

    def test_alias_never_overrides_exact_compartment_and_dispatch_triage_pending(self):
        self.assertEqual(
            self.mod.resolve_target("company-a", {"company-a": "company-b"}, {"company-a", "company-b"}),
            "company-a",
        )
        self.assertEqual(
            self.mod.resolve_target("b", {"b": "company-b"}, {"company-a", "company-b"}),
            "company-b",
        )

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = make_fake_cpt(root, """
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1'}))
elif args == ['settings', 'inbox']:
    print(json.dumps({'schema': 'cpt.settings/1', 'settings': {'aliases': {'b': 'company-b'}}, 'scopes': ['*']}))
elif args == ['intake', 'status']:
    print(json.dumps({'schema': 'cpt.intake-status/1', 'items': [{'compartment': 'company-b', 'source': 'from-me', 'kind': 'routed', 'from': 'self/inbox', 'armed': True, 'classified': 'propose'}]}))
elif args == ['intake', 'dispatch']:
    print(json.dumps({'schema': 'cpt.intake-dispatch/1', 'items': [{'item': 'self/inbox/n-1', 'state': 'proposed', 'proposed': 'company-b', 'may_go_to': ['company-b']}]}))
elif args == ['intake', 'dispatch', 'self/inbox/n-1', 'company-b']:
    print(json.dumps({'schema': 'cpt.intake-dispatch/1', 'item': 'self/inbox/n-1', 'sent': 'company-b'}))
elif args == ['intake', 'dispatch', 'self/inbox/n-2', '--keep']:
    print(json.dumps({'schema': 'cpt.intake-dispatch/1', 'item': 'self/inbox/n-2', 'kept': 'self'}))
elif args == ['intake', 'triage', 'me', '--compartment', 'company-b']:
    print(json.dumps({'schema': 'cpt.intake-triage/1', 'items': [{'compartment': 'company-b', 'who': 'me', 'due': '2026-12-31', 'todo': 'Review'}]}))
else:
    raise SystemExit(2)
""")
            code, out = self.run_cli([str(exe), str(root), "pending", "--json"])
            self.assertEqual(code, DONE)
            self.assertEqual(json.loads(out)["schema"], "cpt.inbox-pending/1")

            code, out = self.run_cli([str(exe), str(root), "dispatch", "self/inbox/n-1", "b", "--json"])
            self.assertEqual(code, DONE)
            self.assertEqual(json.loads(out)["sent"], "company-b")

            code, out = self.run_cli([str(exe), str(root), "dispatch", "self/inbox/n-2", "--keep", "--json"])
            self.assertEqual(code, DONE)
            self.assertEqual(json.loads(out)["kept"], "self")

            code, out = self.run_cli([str(exe), str(root), "triage", "me", "--compartment", "b", "--json"])
            self.assertEqual(code, DONE)
            data = json.loads(out)
            self.assertEqual(data["compartment"], "company-b")
            self.assertEqual(data["items"][0]["todo"], "Review")

    def test_real_cpt_end_to_end(self):
        env_bin = os.environ.get("CPT_TEST_BIN")
        cpt_bin = Path(env_bin) if env_bin else Path(__file__).resolve().parents[3] / "target" / "debug" / "cpt"
        if not cpt_bin.is_file():
            self.skipTest(f"cpt binary not found at {cpt_bin}")

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            tree = base / "tree"
            config = base / "config"
            state = base / "state"
            for folder in (tree, config, state):
                folder.mkdir(parents=True, exist_ok=True)
            (tree / ".cpt-root.toml").write_text("", encoding="utf-8")
            env = {
                "PATH": os.environ.get("PATH", ""),
                "HOME": os.environ.get("HOME", str(base)),
                "CPT_CONFIG_DIR": str(config),
                "CPT_STATE_DIR": str(state),
            }

            (tree / "self").mkdir()
            (tree / "self" / ".label.toml").write_text("""compartment = "self"
personal = true
[intake.inbox]
kind = "drop"
[[intake.inbox.route]]
to = "company-a"
field = "/from"
domains = ["a.example"]
[[intake.inbox.route]]
to = "company-b"
field = "/text"
any = ["beta"]
[recipe.local]
on = ["inbox"]
goal = "Handle {path}"
artifact = ["work/{sid}.md"]
""", encoding="utf-8")

            for comp, extra in [
                ("company-a", '[intake.direct]\nkind = "drop"\n'),
                ("company-b", ""),
            ]:
                (tree / comp).mkdir()
                (tree / comp / ".label.toml").write_text(f"""compartment = "{comp}"
[intake.from-me]
kind = "routed"
from = "self/inbox"
{extra}[recipe.handle]
on = ["from-me"]
goal = "Read {{path}}"
artifact = ["work/{{sid}}.md"]
""", encoding="utf-8")

            def run_inbox(*cli_args, stdin_text=None):
                proc = subprocess.run(
                    [sys.executable, "-B", str(BIN / "cpt-inbox.py"), str(cpt_bin), str(tree), *cli_args],
                    cwd=tree, env=env, input=stdin_text, capture_output=True, text=True, timeout=30,
                )
                return proc

            # 1. status
            st = run_inbox("status", "--json")
            self.assertEqual(st.returncode, 0, st.stderr + st.stdout)
            st_data = json.loads(st.stdout)
            self.assertEqual(st_data["schema"], "cpt.inbox-status/1")
            self.assertEqual(len(st_data["drops"]), 1)
            self.assertEqual(len(st_data["receivers"]), 2)
            self.assertTrue(st_data["drops"][0]["armed"])

            # 2. Markdown text routed to company-b preserving .md
            p_b = run_inbox("put", "--json", "Please review beta milestone")
            self.assertEqual(p_b.returncode, 0, p_b.stderr + p_b.stdout)
            d_b = json.loads(p_b.stdout)
            self.assertEqual(d_b["schema"], "cpt.inbox-put/1")
            self.assertEqual(d_b["fate"], "routed")
            self.assertEqual(d_b["routed_to"], ["company-b"])
            self.assertTrue(d_b["name"].endswith(".md"))
            b_files = list((tree / "company-b" / "inbox" / "from-me").iterdir())
            self.assertEqual(len(b_files), 1)
            self.assertEqual(b_files[0].suffix, ".md")
            self.assertFalse((tree / "self" / "inbox" / "inbox" / d_b["name"]).exists())

            # 3. Structured --from JSON routed to company-a preserving .json
            p_a = run_inbox("put", "--from", "alice@a.example", "--subject", "Invoice", "--json", "Check Q4")
            self.assertEqual(p_a.returncode, 0, p_a.stderr + p_a.stdout)
            d_a = json.loads(p_a.stdout)
            self.assertEqual(d_a["fate"], "routed")
            self.assertEqual(d_a["routed_to"], ["company-a"])
            self.assertTrue(d_a["name"].endswith(".json"))
            a_files = list((tree / "company-a" / "inbox" / "from-me").iterdir())
            self.assertEqual(len(a_files), 1)
            self.assertEqual(a_files[0].suffix, ".json")

            # 4. Unmatched item stays in self
            p_s = run_inbox("put", "--json", "Personal dentist reminder")
            self.assertEqual(p_s.returncode, 0, p_s.stderr + p_s.stdout)
            d_s = json.loads(p_s.stdout)
            self.assertEqual(d_s["fate"], "kept_local")
            self.assertTrue((tree / "self" / "inbox" / "inbox" / d_s["name"]).exists())

            # 5. Direct --to company-a bypasses self
            p_d = run_inbox("put", "--to", "company-a", "--no-poll", "--json", "Direct task")
            self.assertEqual(p_d.returncode, 0, p_d.stderr + p_d.stdout)
            d_d = json.loads(p_d.stdout)
            self.assertEqual(d_d["compartment"], "company-a")
            self.assertEqual(d_d["source"], "direct")
            self.assertEqual(d_d["fate"], "queued")
            self.assertTrue((tree / "company-a" / "inbox" / "direct" / d_d["name"]).exists())


if __name__ == "__main__":
    unittest.main()
