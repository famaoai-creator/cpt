import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "render-deliverable.py"
    spec = importlib.util.spec_from_file_location("render_deliverable", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class RenderDeliverableTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def fake_cpt(self, root):
        exe = root / "fake-cpt"
        exe.write_text('''#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ["caller"]:
    print(json.dumps({"schema": "cpt.caller/1", "session": False}))
elif args[:2] == ["document", "render"] and "--to" in args and "--out" in args:
    target = args[args.index("--to") + 1]
    output = args[args.index("--out") + 1]
    with open(output, "wb") as f:
        f.write(b"rendered")
    print(json.dumps({"schema": "cpt.document-op/1", "result": {"op": "render", "detail": {"target": target}}}))
else:
    print(json.dumps({"schema": "cpt.error/1", "kind": "error", "message": "unexpected"}), file=sys.stderr)
    raise SystemExit(2)
''', encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_render_calls_document_render_and_reports_schema(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            source = root / "in.md"
            source.write_text("# hello\n", encoding="utf-8")
            output = root / "out.pptx"
            exe = self.fake_cpt(root)
            argv = sys.argv
            sys.argv = ["render-deliverable.py", str(exe), str(source), str(output), "--to", "pptx"]
            try:
                from io import StringIO
                stdout = sys.stdout
                sys.stdout = StringIO()
                try:
                    self.mod.main()
                    printed = sys.stdout.getvalue()
                finally:
                    sys.stdout = stdout
            finally:
                sys.argv = argv
            answer = json.loads(printed)
            self.assertEqual(answer["schema"], "cpt.deliverable-render/1")
            self.assertTrue(answer["ok"])
            self.assertEqual(output.read_bytes(), b"rendered")

    def test_refuses_to_overwrite_output(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            source = root / "in.md"
            output = root / "out.pptx"
            source.write_text("# hello\n", encoding="utf-8")
            output.write_bytes(b"kept")
            exe = self.fake_cpt(root)
            argv = sys.argv
            sys.argv = ["render-deliverable.py", str(exe), str(source), str(output), "--to", "pptx"]
            try:
                with self.assertRaisesRegex(ValueError, "already exists"):
                    self.mod.main()
            finally:
                sys.argv = argv
            self.assertEqual(output.read_bytes(), b"kept")


if __name__ == "__main__":
    unittest.main()
