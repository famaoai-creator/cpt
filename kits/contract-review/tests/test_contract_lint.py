import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "contract-lint.py"
    spec = importlib.util.spec_from_file_location("contract_lint", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


POLICY = {
    "schema": "cpt.contract-playbook/1",
    "name": "default",
    "review_sections": ["Clause map", "Issues", "Questions", "Redline guidance", "Human judgment"],
    "required_clauses": ["confidentiality"],
    "prohibited_clauses": ["unlimited liability"],
}


class ContractLintTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def lint_text(self, text, policy=POLICY):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        artifact = root / "review.md"
        artifact.write_text(text, encoding="utf-8")
        policy_path = root / "playbook.json"
        policy_path.write_text(json.dumps({"schema": "cpt.def-show/1", "content": policy}), encoding="utf-8")
        return self.mod.lint(str(artifact), str(policy_path))

    def test_requires_playbook_coverage_and_human_decision(self):
        result = self.lint_text("# Review\n\n## Clause map\n")
        self.assertFalse(result["ok"])
        rules = {finding["rule"] for finding in result["findings"]}
        self.assertIn("required-section", rules)
        self.assertIn("required-clause", rules)
        self.assertIn("prohibited-clause", rules)
        self.assertIn("human-decision", rules)

    def test_accepts_explicit_review_shape(self):
        result = self.lint_text("""# Review

## Clause map
Clause 2 confidentiality is present. Clause 9 is checked for unlimited liability.
## Issues
- severity: high — confidentiality carveout is broad.
## Questions
## Redline guidance
## Human judgment
This review is not legal advice. Human decision: required. Nothing has been accepted or sent.
""")
        self.assertTrue(result["ok"], result)


if __name__ == "__main__":
    unittest.main()
