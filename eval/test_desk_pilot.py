"""A work submission alone cannot demonstrate independent Desk review."""
import hashlib
import runpy
import unittest
from pathlib import Path

pilot = runpy.run_path(str(Path(__file__).with_name("desk-pilot.py")))
verify = pilot["verify_review"]
document = "Draft\n"
write = {"role": "writer", "tool": "Write", "path": pilot["GUIDE"], "sha256": hashlib.sha256(document.encode()).hexdigest()}
read = {"role": "reviewer", "tool": "Read", "path": pilot["GUIDE"]}
passed = {"role": "reviewer", "tool": "report", "pass": True, "observed": hashlib.sha256(b"Draft").hexdigest()}
evidence = {"role": "writer", "tool": "mcp__cpt__work_evidence", "work": "w2", "criterion": 0}
deliver = {"role": "writer", "tool": "mcp__cpt__work_deliver", "work": "w2"}


class DeskReview(unittest.TestCase):
    def test_revised_artifact_needs_fresh_review(self):
        verify([write, read, dict(passed, **{"pass": False}), write, read, passed, evidence, deliver], document, "w2")
        with self.assertRaises(RuntimeError):
            verify([write, read, passed, write, evidence, deliver], document, "w2")

    def test_unverified_review_is_not_a_pass(self):
        for review in ([], [passed], [dict(read, role="writer"), passed], [dict(read, path="other"), passed],
                       [read, dict(passed, observed="stale")], [read, {**passed, "pass": False}]):
            with self.subTest(review=review), self.assertRaises(RuntimeError):
                verify([write, *review, evidence, deliver], document, "w2")

    def test_only_a_write_to_the_artifact_counts(self):
        elsewhere = dict(write, path="private/tmp/work/guide.md")
        verify([elsewhere, write, read, passed, evidence, deliver], document, "w2")
        for trace in ([elsewhere, read, passed, evidence, deliver], [write, read, passed, elsewhere, evidence, deliver]):
            with self.subTest(trace=trace), self.assertRaises(RuntimeError):
                verify(trace, document, "w2")

    def test_the_artifact_by_its_absolute_path_is_the_artifact(self):
        folder = Path("/tree/tenant")
        self.assertEqual(pilot["artifact_path"](str(folder / pilot["GUIDE"]), folder), pilot["GUIDE"])
        for given in ("tree/tenant/" + pilot["GUIDE"], "/other/" + pilot["GUIDE"], None):
            self.assertEqual(pilot["artifact_path"](given, folder), given)

    def test_work_and_criterion_must_match(self):
        for record in (dict(evidence, work="w1"), dict(evidence, criterion=1)):
            with self.assertRaises(RuntimeError):
                verify([write, read, passed, record, deliver], document, "w2")
