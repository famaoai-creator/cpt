import base64
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import shutil
import unittest
from xml.etree import ElementTree as ET
from zipfile import ZipFile


KIT = Path(__file__).resolve().parents[3] / "kits" / "meeting-minutes"
EXAMPLES = KIT / "examples"
DESIGN = EXAMPLES / "branded-design.toml"
ASSETS = EXAMPLES / "assets"
MINUTES = EXAMPLES / "minutes.md"
NS = {
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
}


@unittest.skipUnless(os.getenv("CPT_TEST_BIN"), "set CPT_TEST_BIN to test the real CLI")
class BrandCliTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.definitions = {}
        root = Path(directory.name)
        (root / ".cpt-root.toml").touch()
        scope = root / "team"
        definitions = scope / "defs/cpt.design/1"
        definitions.mkdir(parents=True)
        (scope / ".label.toml").write_text('compartment = "team"\n')
        for path, name in ((DESIGN, "aoba-brand"), (EXAMPLES / "design.toml", "plain-blue")):
            shutil.copyfile(path, definitions / (name + ".toml"))
            answer = subprocess.run([os.environ["CPT_TEST_BIN"], "def", "show", "team", "cpt.design/1", name],
                                    cwd=scope, capture_output=True, check=True)
            record = root / (path.stem + ".json")
            record.write_bytes(answer.stdout)
            self.definitions[path] = record
            if path == DESIGN:
                self.design = json.loads(answer.stdout)["content"]

    def call(self, program, *args, success=True):
        command = [sys.executable, "-B", KIT / "bin" / program, *(self.definitions.get(arg, arg) for arg in args)]
        result = subprocess.run(command, capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0 if success else 2, result.stderr)
        return json.loads(result.stdout if success else result.stderr)

    def test_design_note_and_html_share_pinned_design(self):
        with tempfile.TemporaryDirectory() as raw:
            output = Path(raw)
            note, html = output / "DESIGN.md", output / "minutes.html"
            note_report = self.call("render-design-note.py", DESIGN, note, "--assets", ASSETS)
            html_report = self.call("render-minutes.py", MINUTES, html, "--design", DESIGN, "--assets", ASSETS)
            front = json.loads(note.read_text(encoding="utf-8").split("---", 2)[1])
            expected = self.design["tokens"]
            self.assertEqual(front["colors"]["accent"], expected["color_accent"])
            self.assertEqual(front["typography"]["heading"]["fontFamily"], expected["font_heading"])
            self.assertEqual(front["typography"]["body"]["fontSize"], expected["size_base"])
            markup = html.read_text(encoding="utf-8")
            for token in ("color_text", "color_background", "color_accent", "font_heading", "font_body"):
                self.assertIn(expected[token], markup)
            encoded = re.search(r'src="data:image/png;base64,([^"]+)"', markup)[1]
            logo = base64.b64decode(encoded)
            self.assertEqual(logo, (ASSETS / self.design["logo"]["path"]).read_bytes())
            self.assertEqual(note_report["logo_sha256"], sha256(logo).hexdigest())
            self.assertEqual(html_report["logo_sha256"], note_report["logo_sha256"])
            self.assertIn("img-src data:", markup)
            self.assertIn(self.design["guidance"]["tone"], note.read_text(encoding="utf-8"))
            for ref in self.design["examples"]:
                self.assertIn(ref["sha256"], note.read_text(encoding="utf-8"))
                self.assertEqual(ref["sha256"], sha256((EXAMPLES / ref["note"]).read_bytes()).hexdigest())

    def test_failed_logo_validation_does_not_write_output(self):
        with tempfile.TemporaryDirectory() as raw:
            output = Path(raw)
            note = output / "DESIGN.md"
            report = self.call("render-design-note.py", DESIGN, note, success=False)
            self.assertIn("--assets", report["error"])
            self.assertFalse(note.exists())
            (output / self.design["logo"]["path"]).write_bytes(b"changed")
            report = self.call("render-minutes.py", MINUTES, note, "--design", DESIGN, "--assets", output, success=False)
            self.assertIn("SHA-256", report["error"])
            self.assertFalse(note.exists())

    def test_legacy_design_and_ignored_fields(self):
        with tempfile.TemporaryDirectory() as raw:
            output = Path(raw)
            html = output / "minutes.html"
            legacy = self.call("render-minutes.py", MINUTES, html, "--design", EXAMPLES / "design.toml")
            self.assertEqual(legacy["design"], "plain-blue")
            self.assertNotIn("logo_sha256", legacy)
            self.assertNotIn("img-src data:", html.read_text(encoding="utf-8"))
            content = {"schema": "cpt.design/1", "name": "bad", "unknown": 1,
                       "tokens": {"color_accent": "#not-hex", "unused": True}}
            invalid = output / "invalid.json"
            invalid.write_text(json.dumps({"schema": "cpt.def-show/1", "content": content}))
            note = output / "DESIGN.md"
            for report in (self.call("render-design-note.py", invalid, note),
                           self.call("render-minutes.py", MINUTES, html, "--design", invalid)):
                self.assertEqual(report["ignored_tokens"], ["color_accent", "unused"])
                self.assertEqual(report["ignored_fields"], ["unknown"])
            self.assertNotIn("#not-hex", html.read_text(encoding="utf-8"))

    @unittest.skipUnless(os.getenv("CPT_TEST_BIN"), "set CPT_TEST_BIN to run the real CPT cover renderer")
    def test_cpt_powerpoint_cover_has_one_slide_matching_the_brand(self):
        cpt = Path(os.environ["CPT_TEST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as raw:
            path = Path(raw) / "cover.pptx"
            title = "業務改善のご提案"
            report = self.call("render-cover.py", cpt, DESIGN, path, "--assets", ASSETS,
                               "--title", title, "--subtitle", "プロジェクト青葉")
            details = subprocess.run([cpt, "document", "check", path], capture_output=True, text=True, check=False)
            self.assertEqual(details.returncode, 0, details.stderr)
            check = json.loads(details.stdout)
            findings = check["findings"]
            self.assertFalse(check["truncated"])
            self.assertEqual(check["counts"], {"error": 0, "warning": 0, "info": len(findings)})
            # The three single-line boxes deliberately disable wrapping. Hiragino
            # Sans may be absent or bundled with an app on the checking host.
            fit = [item for item in findings if item["rule"] == "fit-unknown"]
            self.assertEqual(len(fit), 1, findings)
            self.assertEqual(fit[0]["part"], "ppt/slides/slide1.xml")
            self.assertIn('no wrapping (wrap="none") (3)', fit[0]["message"])
            for item in findings:
                self.assertEqual(item["severity"], "info", item)
                if item["rule"] != "fit-unknown":
                    self.assertIn(item["rule"], {"font-missing", "font-app-only"}, item)
                    self.assertIn("Hiragino Sans", item["message"])
            self.assertEqual(report["slides"], 1)
            with ZipFile(path) as zip_file:
                self.assertEqual(zip_file.testzip(), None)
                self.assertEqual(zip_file.read("ppt/media/brand-logo.png"),
                                 (ASSETS / self.design["logo"]["path"]).read_bytes())
                types = zip_file.read("[Content_Types].xml")
                self.assertIn(b'<Types xmlns="', types)
                self.assertIn(b'ContentType="image/png"', types)
                rels = zip_file.read("ppt/slides/_rels/slide1.xml.rels")
                self.assertIn(b'<Relationships xmlns="', rels)
                self.assertNotIn(b'TargetMode="External"', rels)
                pres = ET.fromstring(zip_file.read("ppt/presentation.xml"))
                self.assertEqual(len(pres.findall(".//p:sldId", NS)), 1)
                slide = ET.fromstring(zip_file.read("ppt/slides/slide1.xml"))
                colors = {node.attrib["val"] for node in slide.findall(".//a:srgbClr", NS)}
                self.assertEqual(colors, {value[1:].upper() for key, value in self.design["tokens"].items()
                                          if key.startswith("color_")})
                font = slide.find(".//p:sp/p:txBody/a:p/a:r/a:rPr/a:ea", NS)
                self.assertEqual(font.attrib["typeface"], self.design["tokens"]["font_heading"].split(",")[0].strip("'"))
                self.assertEqual(slide.find(".//a:t", NS).text, title)
                intervals = []
                for position in slide.findall(".//p:spPr/a:xfrm", NS):
                    top = int(position.find("a:off", NS).attrib["y"])
                    intervals.append((top, top + int(position.find("a:ext", NS).attrib["cy"])))
                self.assertTrue(all(end <= following for (_, end), (following, _) in
                                    zip(sorted(intervals), sorted(intervals)[1:])))


if __name__ == "__main__":
    unittest.main()
