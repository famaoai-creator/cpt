import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "deliverable-lint.py"
    spec = importlib.util.spec_from_file_location("deliverable_lint", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


POLICY = {
    "schema": "cpt.deliverable-format/1",
    "name": "proposal",
    "deliverable": "proposal",
    "required_sections": ["Brief", "Outline", "Draft", "Evidence", "Review"],
    "citation_required": True,
}


class DeliverableLintTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def lint_text(self, text, policy=POLICY):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        artifact = root / "deliverable.md"
        artifact.write_text(text, encoding="utf-8")
        policy_path = root / "format.json"
        policy_path.write_text(json.dumps({"schema": "cpt.def-show/1", "content": policy}), encoding="utf-8")
        return self.mod.lint(str(artifact), str(policy_path))

    def test_missing_section_and_placeholder_are_findings(self):
        result = self.lint_text("# Pack\n\n## Brief\n\n## Draft\nTODO write this\n")
        self.assertFalse(result["ok"])
        rules = {finding["rule"] for finding in result["findings"]}
        self.assertIn("required-section", rules)
        self.assertIn("placeholder", rules)

    def test_accepts_cited_draft_and_stops_at_evidence(self):
        result = self.lint_text("""# Pack

## Brief
## Outline
## Draft
The customer asked for renewal terms. (`inbox/deliverable-briefs/brief.md`)
## Evidence
This evidence section itself does not need a citation.
## Review
Human review: required.
""")
        self.assertTrue(result["ok"], result)


if __name__ == "__main__":
    unittest.main()
