import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "reply-lint.py"
    spec = importlib.util.spec_from_file_location("reply_lint", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


POLICY = {
    "schema": "cpt.reply-policy/1",
    "name": "default",
    "required_sections": ["Triage", "Proposed reply", "Facts used", "Open questions", "Human review"],
    "forbidden_phrases": ["guaranteed"],
}


class ReplyLintTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def artifact(self, text, policy=POLICY):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        artifact = root / "reply.md"
        artifact.write_text(text, encoding="utf-8")
        policy_path = root / "policy.toml"
        policy_path.write_text(json.dumps({"schema": "cpt.def-show/1", "content": policy}), encoding="utf-8")
        return artifact, policy_path

    def test_accepts_bounded_reply_pack(self):
        artifact, policy = self.artifact("""# Reply pack

## Triage
The customer asked about renewal.
## Proposed reply
Hello, renewal is monthly.
## Facts used
- `knowledge/pricing.md`
## Open questions
No discount promise.
## Human review
Human review: required before any send.
""")
        result = self.mod.lint(str(artifact), str(policy))
        self.assertTrue(result["ok"], result)

    def test_rejects_forbidden_phrase_missing_section_and_send_claim(self):
        artifact, policy = self.artifact("""# Reply pack

## Triage
x
## Proposed reply
This is guaranteed; I sent it already.
## Facts used
## Open questions
## Human review
Human review: required before any send.
""")
        result = self.mod.lint(str(artifact), str(policy))
        self.assertFalse(result["ok"])
        rules = {finding["rule"] for finding in result["findings"]}
        self.assertIn("forbidden-phrase", rules)
        self.assertIn("not-sent", rules)


if __name__ == "__main__":
    unittest.main()
