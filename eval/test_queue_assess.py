"""Real Console and one-shot reviewer, local synthetic CLI responses only."""
import json
from itertools import product
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_queue_compare import CONSOLE, KEY, STUB, experiment
from queue_compare import compare

ASSESS = CONSOLE.parent / "examples" / "queue_assess"
ASK = """elif cmd == "ask":
    (base / 'asked').touch()
    assert sys.argv[2:5] == ['--role', 'read-only:test:judge', '--ref']
    task = sys.argv[6]
    assert 'private-text-3' in task and 'private-text-0' not in task
    facts = dict(written=[], denied=[], read_from_others=[], derived_from=[])
    print(json.dumps(dict(schema='cpt.ask/1',run='judge1',ref=sys.argv[5],facts=facts,
                          turns=[dict(task=task,answer='correct')])))
"""


@unittest.skipUnless(ASSESS.is_file() and CONSOLE.is_file() and os.name == "posix", "build console bins and examples")
class Assessment(unittest.TestCase):
    def put(self, name, data):
        (self.base / name).write_text(json.dumps(data))

    def panel(self):
        data = subprocess.check_output([CONSOLE, "panel", "answer_metrics", "--cpt", self.exe, "--json"], cwd=self.base)
        self.assertNotIn(b"private-", data)
        return json.loads(data)["view"]["rows"][0]["detail"]

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.exe = self.base / "stub"
        self.before = experiment(self.base, "old", KEY, 0.02)
        self.put("queue-grades.json", [])
        self.put("label", dict(schema="cpt.labels/1", items=[dict(compartment="test", folder=str(self.base))]))
        self.stub = STUB.replace("elif cmd in", ASK + "elif cmd in")
        self.exe.write_text(self.stub)
        self.q = json.loads((self.base / "queue").read_text())
        for q in self.q["items"]:
            q.update(carries=False, person_only=False)
            if "answer" in q:
                q["answer"]["via"] = "rule:reader"
        self.put("queue", self.q)
        self.samples = self.panel()["samples"]
        tests = [{"exact": [KEY[0]]}, {"exact": ["other"]}, "defer", {"review": "Check completeness"}]
        self.checks = [dict(question_key=s["assessment"]["question_key"], case=f"case-{i}", rubric="v1",
                            evidence=f"record-{i}", since=10, until=16, test=tests[i], sample_percent=100 if i == 0 else 0)
                       for i, s in enumerate(self.samples)]
        self.put("queue-checks.json", self.checks)

    def ask(self, role="judge"):
        return subprocess.run([ASSESS, "--send-for-review", self.exe, "test", "q3", self.samples[3]["sample"], role],
                              cwd=self.base, capture_output=True)

    def test_grade_and_priority_matrix(self):
        # Vary automatic result, operator review, critical flag and sampling
        # independently, using the real Console for both reads and grading.
        routes = [
            ({"exact": ["yes"]}, "yes", "correct"),
            ({"exact": ["yes"]}, "no", "incorrect"),
            ("defer", "yes", "incorrect"),
            ("defer", None, "appropriate"),
            ({"exact": ["yes"]}, None, None),
            ({"review": "Check completeness"}, "yes", None),
        ]
        cases = list(product(routes, [None, "pass", "fail", "uncertain", "stale"],
                             [False, True], [0, 100]))
        items = []
        for i, ((_, answer, _), _, _, _) in enumerate(cases):
            item = dict(self.q["items"][2 if answer is None else 0], id=f"q{i}", title=f"private-{i}")
            if answer is not None:
                item["answer"] = dict(item["answer"], note=answer)
            items.append(item)
        self.put("queue", dict(self.q, items=items))
        self.put("queue-checks.json", [])
        checks, grades, expected = [], [], {}
        for sample in self.panel()["samples"]:
            key = sample["id"]
            (test, answer, automatic), manual, critical, percent = cases[int(key[1:])]
            ids = dict(case=key, rubric="v1", evidence="ref")
            checks.append(dict(ids, question_key=sample["assessment"]["question_key"], test=test,
                               since=10, until=16, critical=critical, sample_percent=percent))
            success, error = ("appropriate", "unnecessary") if answer is None else ("correct", "incorrect")
            if manual:
                grade = {"stale": success, "uncertain": "uncertain", "pass": success, "fail": error}[manual]
                grades.append(dict(ids, sample=sample["sample"], reviewer="op", grade=grade))
                if manual == "stale":
                    grades[-1]["evidence"] = "old"
                expected[key] = (None if manual == "stale" else grade, manual in ("stale", "uncertain"))
            else:
                urgent = critical or percent == 100 or automatic == "incorrect" or (answer is None and not automatic)
                expected[key] = (automatic, urgent)
        self.assertEqual(len(expected), len(cases))
        self.put("queue-checks.json", checks)
        self.put("queue-grades.json", grades)
        result = self.panel()
        self.assertEqual({s["id"]: (s["grade"], s["assessment"]["priority"])
                          for s in result["samples"]}, expected)
        self.assertEqual(result["priority"], sum(priority for _, priority in expected.values()))
        self.assertFalse((self.base / "asked").exists())

    def test_program_and_override(self):
        d = self.panel()
        self.assertEqual((d["automatic"], d["priority"], d["correct"], d["incorrect"], d["appropriate"]), (3, 2, 1, 1, 1))
        self.assertEqual([s["assessment"]["review"] for s in d["samples"]], ["sample", "verify", None, "ungraded"])
        self.assertFalse((self.base / "asked").exists())
        self.put("queue-grades.json", [dict(sample=self.samples[i]["sample"], case=f"case-{i}", rubric="v1",
                                            reviewer="reviewer", evidence=f"record-{i}", grade="correct") for i in (0, 1)])
        d = self.panel()
        self.assertEqual(d["review_agreement"]["program"], dict(compared=2, agreed=1, false_pass=0))
        self.assertEqual((d["priority"], d["automatic"], d["correct"]), (0, 1, 2))
        self.checks[0]["critical"] = True
        self.checks[0]["sample_percent"] = 0
        self.put("queue-grades.json", [])
        self.put("queue-checks.json", self.checks)
        self.assertEqual(self.panel()["samples"][0]["assessment"]["review"], "critical")

    def test_stale_manual_does_not_silence_sampling_or_fall_back(self):
        grade = dict(sample=self.samples[0]["sample"], case="case-0", rubric="v1",
                     evidence="record-0", reviewer="person", grade="correct")
        for key in ("case", "rubric", "evidence"):
            with self.subTest(field=key):
                self.put("queue-grades.json", [{**grade, key: "old"}])
                d = self.panel()
                sample = d["samples"][0]
                self.assertIsNone(sample["grade"])
                self.assertEqual(sample["assessment"]["review"], "stale")
                self.assertTrue(sample["assessment"]["priority"])
                self.assertEqual((d["correct"], d["automatic"]), (0, 2))
                self.assertEqual(d["review_agreement"], {})

    def test_unrelated_audit_skips_cost(self):
        audit = self.base / "audit"
        audit.write_text(audit.read_text().replace('"question_created": 10', '"question_created": 9'))
        self.exe.write_text(self.stub.replace("cmd = sys.argv[1]", "cmd = sys.argv[1]\nif cmd == 'cost': (base / 'priced').touch()"))
        self.assertEqual(self.panel()["priced_questions"], 0)
        self.assertFalse((self.base / "priced").exists())

    def test_missing_second_run_blocks_review_and_pricing(self):
        audit = self.base / "audit"
        audit.write_text(audit.read_text().replace('"turns": 1', '"turns": 2'))
        self.assertNotEqual(self.ask().returncode, 0)
        self.assertFalse((self.base / "asked").exists())
        self.assertEqual(self.panel()["priced_questions"], 0)

    def test_provisional_and_stale(self):
        self.assertNotEqual(self.ask("reader").returncode, 0)
        self.assertFalse((self.base / "asked").exists())
        result = self.ask()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(b"private-", result.stdout)
        advice = json.loads(result.stdout)
        self.put("queue-advice.json", [advice])
        self.assertNotEqual(self.ask().returncode, 0)
        s = self.panel()["samples"][3]
        self.assertIsNone(s["grade"])
        self.assertEqual(s["assessment"]["proposed"], "correct")
        self.assertIsNone(s["combined_cost"])
        costs = json.loads((self.base / "cost").read_text())
        costs["rows"].append(dict(key=dict(compartment="other", run="judge1", model="test"), cost=50))
        self.put("cost", costs)
        self.assertIsNone(self.panel()["samples"][3]["review_cost"])
        costs["rows"].append(dict(key=dict(compartment="test", run="judge1", model="test"), cost=0.03))
        self.put("cost", costs)
        d = self.panel()
        self.assertAlmostEqual(d["samples"][3]["combined_cost"], 0.05)
        self.assertAlmostEqual(d["mean_combined_cost"], 0.0275)
        self.assertEqual(d["known_review_cost"], 0.03)
        self.put("queue-grades.json", [dict(sample=s["sample"], case="case-3", rubric="v1",
                                            reviewer="reviewer", evidence="record-3", grade="incorrect")])
        self.assertEqual(self.panel()["review_agreement"]["agent"], dict(compared=1, agreed=0, false_pass=1))
        self.checks[3]["rubric"] = "v2"
        self.put("queue-checks.json", self.checks)
        self.assertIsNone(self.panel()["samples"][3]["assessment"]["proposed"])

    def test_reject_unsafe_or_unverified(self):
        for change in ("written=['x']", "denied=['x']"):
            self.exe.write_text(self.stub.replace(change.split('=')[0] + '=[]', change))
            self.assertNotEqual(self.ask().returncode, 0)
        self.exe.write_text(self.stub.replace("answer='correct'", "answer='correct extra'"))
        self.assertNotEqual(self.ask().returncode, 0)
        self.exe.write_text(self.stub)
        audit = self.base / "audit"
        audit.write_text(audit.read_text().replace('"attempt_index": 0', '"attempt_index": 1'))
        self.assertNotEqual(self.ask().returncode, 0)
        self.checks[0]["until"] = 15
        self.put("queue-checks.json", self.checks)
        self.q["items"][1]["person_only"] = True
        self.q["items"][2]["decides"] = {"issue": "test"}
        self.q["items"][3]["carries"] = True
        self.put("queue", self.q)
        self.assertEqual(self.panel()["automatic"], 0)
        self.assertNotEqual(self.ask().returncode, 0)

    def test_comparison_waits_for_spot_check(self):
        with tempfile.TemporaryDirectory() as tmp:
            after = experiment(Path(tmp), "new", KEY, 0.01)
        first = after["view"]["rows"][0]["detail"]["samples"][0]
        first.update(review_linked=True, review_cost=0.19, combined_cost=0.20)
        result = compare(self.before, after)
        self.assertGreater(result["mean_combined_cost_change"], 0)
        self.assertNotIn("validate_lower_cost_route_on_holdout", result["review"])
        first["assessment"]["priority"] = True
        self.assertEqual(compare(self.before, after)["review"], ["review_priority_samples"])
        sample = after["view"]["rows"][0]["detail"]["samples"][0]
        sample["grade"] = None
        result = compare(self.before, after)
        self.assertEqual((result["priority_before"], result["priority_after"]), (0, 1))
        self.assertIn("review_priority_samples", result["review"])
        self.assertIn("check_incomplete_comparison", result["review"])
        sample["assessment"] = None
        with self.assertRaises(ValueError):
            compare(self.before, after)


if __name__ == "__main__":
    unittest.main()
