"""Run the handoff checks without starting an agent or using account state."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import test_excerpt


class Handoff(unittest.TestCase):
    def test_only_the_recorded_exact_revision_can_reach_the_consumer(self):
        case = test_excerpt.Excerpt()
        case.producer = "codex"
        case.agent = "agy"
        preview = b"synthetic excerpt\n"
        with tempfile.TemporaryDirectory() as directory:
            scope = Path(directory).resolve()
            note = scope / "knowledge/market.md"
            note.parent.mkdir()
            flag = scope / "inbox/flags/source.md"
            for written, body, allowed in [
                ([], preview, False),
                ([{"path": "knowledge/other.md"}], preview, False),
                ([{"path": str(note)}, {"path": "knowledge/extra.md"}], preview, False),
                ([{"path": str(note)}], preview.rstrip(), False),
                ([{"path": str(note)}], preview + b"extra", False),
                ([{"path": "knowledge/market.md"}], preview, True),
            ]:
                with self.subTest(allowed=allowed, length=len(body)):
                    def ask(args, **options):
                        self.assertEqual(args[1:6], ["ask", "--llm", "codex", "--role", "curator"])
                        note.write_bytes(body)
                        options["stdout"].write(json.dumps({"facts": {"written": written}}).encode())
                        return subprocess.CompletedProcess(args, 0)

                    with patch("test_excerpt.subprocess.run", side_effect=ask) as run:
                        if allowed:
                            case.produce(scope, {}, flag, note, preview)
                        else:
                            with self.assertRaises(AssertionError):
                                case.produce(scope, {}, flag, note, preview)
                        run.assert_called_once()

    def test_exact_quote_marker_and_regular_file_are_required(self):
        case = test_excerpt.Excerpt()
        digest = "a" * 64
        valid = f">     market data\n[cpt-note:{digest}]"
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory).resolve() / "quote.md"
            for body in (valid, valid.replace("\n", "\r\n")):
                report.write_bytes(body.encode())
                case.verify_report(report, digest)
            link = report.with_suffix(".link")
            link.symlink_to(report)
            with self.assertRaises(AssertionError):
                case.verify_report(link, digest)
            for body in ("prefix " + valid, valid + " extra", valid.replace("\n", "\r"),
                         valid.replace(digest, "b" * 64), valid + "\n" + "a" * 8192):
                report.write_bytes(body.encode())
                with self.assertRaises(AssertionError):
                    case.verify_report(report, digest)
