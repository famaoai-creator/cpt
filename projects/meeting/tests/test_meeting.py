import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import time
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[3] / "crates" / "cpt-client" / "python").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "cpt-meeting.py"
    spec = importlib.util.spec_from_file_location("meeting_orchestrator", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MeetingOrchestratorTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def write_snapshot(self, root, events, generated=None):
        path = root / "calendar.json"
        path.write_text(json.dumps({
            "schema": "cpt.calendar-events/1",
            "provider": "fixture",
            "generated_at_unix": int(time.time()) if generated is None else generated,
            "events": events,
        }), encoding="utf-8")
        return path

    def fake_cpt(self, root, compartment, snapshot, scopes=None):
        exe = root / "fake-cpt"
        settings = repr({
            "folder": str(compartment),
            "calendar_snapshot": str(snapshot),
            "max_snapshot_age_seconds": 300,
            "source": "transcripts",
            "events": ["meet-1"],
        })
        scopes = repr(['company-a'] if scopes is None else scopes)
        exe.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1', 'owner': 'you'}))
elif args == ['settings', 'meeting']:
    print(json.dumps({'schema': 'cpt.settings/1', 'backend': 'files', 'settings': SETTINGS, 'scopes': SCOPES}))
elif args == ['which', '.']:
    print(json.dumps({'schema': 'cpt.which/1', 'compartment': 'company-a', 'label_dir': LABEL}))
else:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'error', 'message': 'unexpected'}), file=sys.stderr)
    raise SystemExit(2)
""".replace("SETTINGS", settings).replace("LABEL", repr(str(compartment / ".label.toml"))).replace("SCOPES", scopes), encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_normalized_snapshot_is_read(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            now = int(time.time())
            snapshot = self.write_snapshot(root, [{"id": "meet-1", "start_unix": now, "end_unix": now + 600, "confirmed": True, "title": "Sync"}])
            events = self.mod.read_calendar(snapshot, now, 300)
            self.assertEqual(events[0]["id"], "meet-1")
            self.assertEqual(events[0]["start"], now)
            self.assertTrue(events[0]["confirmed"])

    def test_legacy_snapshot_shape_is_read_when_normalized_fields_exist(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            now = int(time.time())
            path = root / "calendar.json"
            path.write_text(json.dumps({
                "schema": "cpt.meeting-calendar/1",
                "generated_at_unix": now,
                "events": [{"id": "meet-1", "start_unix": now, "end_unix": now + 600, "confirmed": True}],
            }), encoding="utf-8")
            events = self.mod.read_calendar(path, now, 300)
            self.assertEqual(events[0]["id"], "meet-1")

    def test_stale_snapshot_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            now = int(time.time())
            snapshot = self.write_snapshot(root, [], generated=now - 301)
            with self.assertRaisesRegex(ValueError, "stale"):
                self.mod.read_calendar(snapshot, now, 300)

    def test_dry_tick_uses_only_stable_reads(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            now = int(time.time())
            snapshot = self.write_snapshot(root, [{"id": "meet-1", "start_unix": now, "end_unix": now + 600, "confirmed": True}])
            exe = self.fake_cpt(root, compartment, snapshot)
            out = self.mod.tick(str(exe), live=False)
            self.assertEqual(out["schema"], "cpt.meeting-orchestration-tick/1")
            self.assertEqual(out["compartment"], "company-a")
            self.assertEqual(out["items"][0]["event"], "meet-1")
            self.assertEqual(out["items"][0]["status"], "capture-due")
            self.assertNotIn("transcript", out["items"][0])



    def test_tick_refuses_a_compartment_outside_the_accepted_scopes(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            now = int(time.time())
            snapshot = self.write_snapshot(root, [{"id": "meet-1", "start_unix": now, "end_unix": now + 600, "confirmed": True}])
            exe = self.fake_cpt(root, compartment, snapshot, scopes=["company-b"])
            with self.assertRaisesRegex(ValueError, "scopes"):
                self.mod.tick(str(exe), live=False)

    def test_transcribe_progress_does_not_wait_for_meeting_end(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            folder = root / "media"
            folder.mkdir()
            cpt = root / "fake-cpt"
            now = int(time.time())
            cpt.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args[:2] == ['capture-audio', 'evidence']:
    print(json.dumps({'schema': 'cpt.capture-audio/1', 'event': args[-1], 'start_unix': START, 'end_unix': END, 'compartment': 'company-a', 'folder': FOLDER}))
else:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'error', 'message': 'unexpected'}), file=sys.stderr)
    raise SystemExit(2)
""".replace('START', str(now - 10)).replace('END', str(now + 600)).replace('FOLDER', repr(str(folder))), encoding='utf-8')
            cpt.chmod(0o755)
            voice = root / "fake-voice"
            voice.write_text("""#!/usr/bin/env python3
import json, sys
print(json.dumps({'schema': 'cpt.meeting-transcript-progress/1', 'start_unix': int(sys.argv[-2]), 'event': 'meet-1', 'status': 'added', 'complete': False, 'files': {}}))
""", encoding='utf-8')
            voice.chmod(0o755)
            from cpt_client import Cpt
            client = Cpt(str(cpt), cwd=folder)
            out = self.mod.transcribe(client, str(cpt), {'command': voice, 'provider': 'local', 'publish': True}, {'id': 'meet-1', 'start': now, 'end': now + 600})
            self.assertEqual(out['status'], 'added')
            self.assertFalse(out['complete'])
            from unittest.mock import patch
            wrong = {"schema": "cpt.meeting-transcript-progress/1", "event": "meet-1", "start_unix": now - 100, "complete": True}
            with patch.object(self.mod, "voice_json", return_value=wrong), self.assertRaisesRegex(ValueError, "another occurrence"):
                self.mod.transcribe(client, str(cpt), {"command": voice, "provider": "local"}, {"id": "meet-1", "start": now, "end": now + 600})


    def test_manual_evidence_must_match_the_exact_window(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            folder = root / "media"
            folder.mkdir()
            cpt = root / "fake-cpt"
            now = int(time.time())
            cpt.write_text("""#!/usr/bin/env python3
import json
print(json.dumps({'schema': 'cpt.capture-audio/1', 'event': 'manual', 'start_unix': START - 10, 'end_unix': END, 'compartment': 'company-a', 'folder': FOLDER}))
""".replace('START', str(now)).replace('END', str(now + 600)).replace('FOLDER', repr(str(folder))), encoding='utf-8')
            cpt.chmod(0o755)
            from cpt_client import Cpt
            client = Cpt(str(cpt), cwd=folder)
            with self.assertRaisesRegex(ValueError, 'does not match'):
                self.mod.evidence_for(client, {'id': 'manual', 'start': now, 'end': now + 600}, manual=True)

    def test_publish_transcript_uses_intake_file_not_a_long_argument(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            folder = root / "media"
            folder.mkdir()
            (folder / "clean.md").write_text("transcript", encoding="utf-8")
            cpt = root / "fake-cpt"
            cpt.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
assert args[:4] == ['intake', 'put', 'company-a', 'transcripts']
assert '--file' in args and '--text' not in args
print(json.dumps({'schema': 'cpt.intake-put/1', 'compartment': 'company-a', 'source': 'transcripts', 'sha256': 'a' * 64}))
""", encoding='utf-8')
            cpt.chmod(0o755)
            from cpt_client import Cpt
            client = Cpt(str(cpt), cwd=folder)
            transcript = {'evidence_compartment': 'company-a', 'evidence_folder': str(folder), 'files': {'en': {'clean': 'clean.md', 'clean_sha256': hashlib.sha256(b'transcript').hexdigest()}}}
            out = self.mod.publish_transcript(client, 'transcripts', transcript, {'id': 'meet-1', 'start': 10})
            self.assertEqual(out['status'], 'published')
            self.assertEqual(out['name'], 'meet-1-10.md')


    def test_publish_transcript_refuses_bytes_that_do_not_match_voice_hash(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            folder = root / "media"
            folder.mkdir()
            (folder / "clean.md").write_text("changed", encoding="utf-8")
            from cpt_client import Cpt
            client = Cpt(str(root / "unused-cpt"), cwd=folder)
            transcript = {'evidence_compartment': 'company-a', 'evidence_folder': str(folder), 'files': {'en': {'clean': 'clean.md', 'clean_sha256': hashlib.sha256(b'original').hexdigest()}}}
            out = self.mod.publish_transcript(client, 'transcripts', transcript, {'id': 'meet-1', 'start': 10})
            self.assertEqual(out['status'], 'not-published')
            self.assertIn('SHA-256', out['reason'])

    def test_event_name_rule_blocks_paths(self):
        self.assertIsNone(self.mod.EVENT_NAME.fullmatch("bad/name"))
        self.assertIsNotNone(self.mod.EVENT_NAME.fullmatch("good-name_1"))


if __name__ == "__main__":
    unittest.main()
