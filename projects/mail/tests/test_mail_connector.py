import base64
import importlib.util
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest


def load():
    path = Path(__file__).parents[1] / "bin" / "cpt-mail-mcp.py"
    spec = importlib.util.spec_from_file_location("mail_connector", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MailConnectorTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def test_invalid_bearer_is_rejected_without_echoing_it(self):
        self.mod.TOKEN = "private-value\n"
        with self.assertRaises(ValueError) as error:
            self.mod.ask("example.invalid", "/")
        self.assertNotIn("private-value", str(error.exception))
        self.assertIn("TOKEN", str(error.exception))

    def fixture(self, messages):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        fixture = root / "mail.json"
        drafts = root / "drafts.jsonl"
        fixture.write_text(json.dumps({"messages": messages}), encoding="utf-8")
        old = (self.mod.TRANSPORT, self.mod.FIXTURE, self.mod.DRAFTS)
        self.mod.TRANSPORT = "fixture"
        self.mod.FIXTURE = str(fixture)
        self.mod.DRAFTS = str(drafts)
        self.addCleanup(setattr, self.mod, "TRANSPORT", old[0])
        self.addCleanup(setattr, self.mod, "FIXTURE", old[1])
        self.addCleanup(setattr, self.mod, "DRAFTS", old[2])
        return drafts

    def test_fixture_search_and_get(self):
        self.fixture([
            {"id": "1", "subject": "Pricing question", "from": "a@example.com", "body": "What does it cost?"},
            {"id": "2", "subject": "Other", "from": "b@example.com", "body": "unrelated"},
        ])
        result = self.mod.search_messages({"query": "pricing", "limit": 10})
        self.assertEqual(result["schema"], "cpt.mail-message-list/1")
        self.assertEqual([message["id"] for message in result["messages"]], ["1"])
        message = self.mod.get_message({"message_id": "1"})
        self.assertEqual(message["schema"], "cpt.mail-message/1")
        self.assertEqual(message["message"]["subject"], "Pricing question")

    def test_fixture_create_draft_writes_receipt_not_message(self):
        drafts = self.fixture([{"id": "1", "subject": "Hello", "from": "a@example.com", "body": "x"}])
        result = self.mod.create_draft({"to": ["a@example.com"], "subject": "Re: Hello", "text": "answer", "thread_id": "1"})
        self.assertEqual(result["schema"], "cpt.mail-draft/1")
        self.assertTrue(result["created"])
        lines = drafts.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), 1)
        receipt = json.loads(lines[0])
        self.assertEqual(receipt["schema"], "cpt.mail-draft/1")
        self.assertEqual(receipt["to"], ["a@example.com"])
        self.assertEqual(receipt["text"], "answer")
        self.assertNotIn("text", result)

    def test_mime_message_contains_subject_and_body(self):
        raw = self.mod.mime_message(["b@example.com"], "subject", "hello")
        self.assertIn(b"Subject: subject", raw)
        self.assertIn(b"hello", raw)

    def test_gmail_body_extracts_plain_text(self):
        payload = {
            "mimeType": "multipart/alternative",
            "parts": [
                {"mimeType": "text/plain", "body": {"data": base64.urlsafe_b64encode(b"hello").decode()}},
                {"mimeType": "text/html", "body": {"data": base64.urlsafe_b64encode(b"<b>hello</b>").decode()}},
            ],
        }
        self.assertEqual(self.mod.gmail_body(payload), "hello")


    def test_graph_body_text_is_normalized(self):
        raw = {
            "id": "g1",
            "conversationId": "c1",
            "receivedDateTime": "2025-12-17T09:00:00Z",
            "from": {"emailAddress": {"address": "a@example.com"}},
            "toRecipients": [{"emailAddress": {"address": "b@example.com"}}],
            "ccRecipients": [{"emailAddress": {"address": "c@example.com"}}],
            "subject": "Graph",
            "body": {"contentType": "text", "content": "plain body"},
        }
        message = self.mod.normalize_message(raw)
        self.assertEqual(message["body"], "plain body")
        self.assertEqual(message["from"], "a@example.com")
        self.assertEqual(message["to"], ["b@example.com"])
        self.assertEqual(message["cc"], ["c@example.com"])




    def test_single_line_fields_reject_newlines_but_body_keeps_them(self):
        with self.assertRaisesRegex(ValueError, "control characters"):
            self.mod.normalize_message({"id": "x", "subject": "bad\nsubject", "start_unix": 1})
        message = self.mod.normalize_message({"id": "x", "subject": "ok", "body": "first\nsecond"})
        self.assertEqual(message["body"], "first\nsecond")

    def test_draft_recipients_cannot_smuggle_a_second_address(self):
        with self.assertRaisesRegex(ValueError, "plain mail address"):
            self.mod.address("a@example.com, b@example.com")

    def test_graph_thread_id_is_rejected_rather_than_silently_ignored(self):
        old = self.mod.TRANSPORT
        self.mod.TRANSPORT = "graph"
        try:
            with self.assertRaisesRegex(ValueError, "thread_id"):
                self.mod.create_draft({"to": "a@example.com", "subject": "s", "text": "t", "thread_id": "th"})
        finally:
            self.mod.TRANSPORT = old

    def test_a_provider_is_one_class_in_the_table(self):
        drafts = []

        class Other:
            def search(self, query, limit):
                return [{"id": "1", "subject": query, "from": "a@example.com", "body": "x"}]

            def message(self, message_id):
                return {"id": message_id, "subject": "bad\nsubject"} if message_id == "bad" else None

            def draft(self, to, subject, text, thread_id):
                drafts.append((to, subject, text, thread_id))
                return "d1"
        self.mod.PROVIDERS["other"], self.mod.TRANSPORT = Other(), "other"
        found = self.mod.search_messages({"query": "q"})
        self.assertEqual((found["provider"], found["messages"][0]["subject"], found["messages"][0]["to"]), ("other", "q", []))
        with self.assertRaisesRegex(ValueError, "not found"):
            self.mod.get_message({"message_id": "2"})
        with self.assertRaisesRegex(ValueError, "control characters"):
            self.mod.get_message({"message_id": "bad"})
        with self.assertRaisesRegex(ValueError, "plain mail address"):
            self.mod.create_draft({"to": "a@example.com, b@example.com", "subject": "s", "text": "t"})
        self.assertEqual(self.mod.create_draft({"to": "a@example.com", "subject": "s", "text": "t"})["draft_id"], "d1")
        self.assertEqual(drafts, [(["a@example.com"], "s", "t", None)])
        self.mod.TRANSPORT = "nobody"
        with self.assertRaisesRegex(ValueError, "fixture, gmail, graph, other"):
            self.mod.search_messages({})

    def test_gmail_and_graph_are_asked_for_a_draft_only(self):
        for transport, host, path in (("gmail", "gmail.googleapis.com", "/gmail/v1/users/me/drafts"), ("graph", "graph.microsoft.com", "/v1.0/me/messages")):
            asked = []
            self.mod.TRANSPORT, self.mod.ask = transport, lambda *a: asked.append(a) or {"id": "d"}
            self.assertEqual(self.mod.create_draft({"to": "a@example.com", "subject": "s", "text": "t"})["draft_id"], "d")
            self.assertEqual([a[:2] for a in asked], [(host, path)])

    def test_mcp_stdio_echoes_protocol_and_calls_fixture(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        fixture = root / "mail.json"
        fixture.write_text(json.dumps({"messages": [{"id": "1", "subject": "Hello", "from": "a@example.com", "body": "x"}]}), encoding="utf-8")
        env = dict(**{k: v for k, v in __import__("os").environ.items()}, MAIL_TRANSPORT="fixture", MAIL_FIXTURE=str(fixture), MAIL_DRAFTS=str(root / "drafts.jsonl"))
        proc = subprocess.Popen(
            [sys.executable, str(Path(__file__).parents[1] / "bin" / "cpt-mail-mcp.py")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
        )
        requests = chr(10).join([
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json.dumps({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
            json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "get_message", "arguments": {"message_id": "1"}}}),
        ]) + chr(10)
        out, err = proc.communicate(requests.encode(), timeout=10)
        self.assertEqual(proc.returncode, 0, err.decode())
        rows = [json.loads(line) for line in out.decode().splitlines()]
        self.assertEqual(rows[0]["result"]["protocolVersion"], "2025-06-18")
        self.assertEqual(rows[1]["result"], {})
        self.assertEqual(rows[2]["result"]["structuredContent"]["message"]["id"], "1")

    def test_advertised_tools_have_no_send_delete_or_move(self):
        names = [tool["name"] for tool in self.mod.TOOLS]
        self.assertEqual(names, ["search_messages", "get_message", "create_draft"])
        forbidden = ("send", "delete", "move", "trash", "label", "modify")
        self.assertFalse([name for name in names for verb in forbidden if verb in name])


if __name__ == "__main__":
    unittest.main()
