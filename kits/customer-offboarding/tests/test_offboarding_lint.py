import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "offboarding-lint.py"
    spec = importlib.util.spec_from_file_location("offboarding_lint", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


POLICY = {
    "schema": "cpt.offboarding-policy/1",
    "name": "default",
    "required_sections": ["Inventory", "Handover plan", "Handover pack", "Verification", "Close decision"],
    "inventory_categories": ["deliverables", "knowledge", "open work", "unsent items"],
    "required_evidence": ["sha256"],
    "close_requires": ["open work resolved"],
}


class OffboardingLintTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def lint_text(self, text, policy=POLICY):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        artifact = root / "pack.md"
        artifact.write_text(text, encoding="utf-8")
        policy_path = root / "policy.toml"
        policy_path.write_text(json.dumps({"schema": "cpt.def-show/1", "content": policy}), encoding="utf-8")
        return self.mod.lint(str(artifact), str(policy_path))

    def test_requires_policy_categories_and_human_close(self):
        result = self.lint_text("# Offboarding\n\n## Inventory\n")
        self.assertFalse(result["ok"])
        rules = {finding["rule"] for finding in result["findings"]}
        self.assertIn("required-section", rules)
        self.assertIn("inventory-category", rules)
        self.assertIn("human-decision", rules)

    def test_accepts_complete_shape(self):
        result = self.lint_text("""# Offboarding

## Inventory
- deliverables: listed
- knowledge: listed
- open work: listed
- unsent items: listed
## Handover plan
## Handover pack
sha256: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
## Verification
verified by comparison; open work resolved
## Close decision
Human decision: required. Nothing is closed or deleted by this pack.
""")
        self.assertTrue(result["ok"], result)


if __name__ == "__main__":
    unittest.main()
