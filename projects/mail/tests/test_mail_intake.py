import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest

sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "cpt-mail-intake.py"
    spec = importlib.util.spec_from_file_location("mail_intake", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MailIntakeTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def test_settings_refuse_other_compartments(self):
        from unittest.mock import Mock
        client = Mock()
        client.call.return_value.value = {"settings": {}, "scopes": ["company-b"]}
        with self.assertRaisesRegex(ValueError, "scopes"):
            self.mod.read_settings(client, "company-a")

    def fake_cpt(self, root, compartment, messages, outcome="ok"):
        exe = root / "fake-cpt"
        messages_json = json.dumps(messages)
        settings = repr({"connection": "mail", "query": "newer_than:2d", "source": "mail", "limit": 10})
        exe.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1', 'owner': 'you'}))
elif args == ['which', '.']:
    print(json.dumps({'schema': 'cpt.which/1', 'compartment': 'company-a', 'label_dir': LABEL}))
elif args == ['settings', 'mail']:
    print(json.dumps({'schema': 'cpt.settings/1', 'settings': SETTINGS, 'scopes': ['company-a']}))
elif args[:2] == ['act', 'read']:
    assert args[2] == 'company-a'
    assert 'mail:search_messages' in args
    assert '--ext' in args and 'mail' in args
    values = {'schema': 'cpt.mail-message-list/1', 'provider': 'fixture', 'messages': MESSAGES}
    ok = OUTCOME == 'ok'
    print(json.dumps({'schema': 'cpt.act-read/1', 'compartment': 'company-a', 'tool': 'mail:search_messages', 'outcome': OUTCOME, 'values': values if ok else None, 'error': None if ok else 'filtered'}))
    raise SystemExit(0 if ok else 1)
elif args[:2] == ['intake', 'put']:
    name = args[args.index('--name') + 1]
    file_name = args[args.index('--file') + 1]
    data = json.loads(open(file_name, encoding='utf-8').read())
    assert data['schema'] == 'cpt.mail-message/1'
    print(json.dumps({'schema': 'cpt.intake-put/1', 'compartment': args[2], 'source': args[3], 'sha256': 'a' * 64, 'name': name}))
else:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'error', 'message': 'unexpected ' + repr(args)}), file=sys.stderr)
    raise SystemExit(2)
""".replace("SETTINGS", settings).replace("MESSAGES", messages_json).replace("OUTCOME", repr(outcome)).replace("LABEL", repr(str(compartment / ".label.toml"))), encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_poll_puts_each_message_once_through_intake_put(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            exe = self.fake_cpt(root, compartment, [{"id": "m/1", "thread_id": "t", "from": "a@example.com", "to": ["b@example.com"], "subject": "Hello", "date_unix": 1, "body": "body"}])
            out = self.mod.collect(str(exe), str(compartment))
            self.assertEqual(out["status"], "ok")
            self.assertEqual(out["published"], 1)
            item = out["items"][0]
            self.assertEqual(item["status"], "published")
            self.assertTrue(item["name"].endswith(".json"))
            self.assertLessEqual(len(item["name"]), 100)
            self.assertNotIn("/", item["name"])

    def test_malformed_message_is_a_failed_item_not_a_silent_accept(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            exe = self.fake_cpt(root, compartment, [{"id": "bad", "date_unix": -1}])
            out = self.mod.collect(str(exe), str(compartment))
            self.assertEqual(out["status"], "partial-failure")
            self.assertEqual(out["failed"], 1)
            self.assertIn("date_unix", out["items"][0]["error"])

    def test_filtered_connector_answer_is_structured_not_read(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            exe = self.fake_cpt(root, compartment, [], outcome="filtered")
            out = self.mod.collect(str(exe), str(compartment))
            self.assertEqual(out["status"], "not-read")
            self.assertEqual(out["failed"], 1)
            self.assertEqual(out["error"], "filtered")

    def test_intake_names_are_safe_deterministic_and_bounded(self):
        first = self.mod.intake_name("bad/id with spaces")
        second = self.mod.intake_name("bad/id with spaces")
        other = self.mod.intake_name("bad/id with spaces2")
        self.assertEqual(first, second)
        self.assertNotEqual(first, other)
        self.assertRegex(first, r"[A-Za-z0-9][A-Za-z0-9._-]*\.json\Z")
        self.assertLessEqual(len(first), 100)


if __name__ == "__main__":
    unittest.main()
