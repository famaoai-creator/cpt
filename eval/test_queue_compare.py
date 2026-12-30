"""Scripted experiment with real cpt-console and synthetic Queue, cost and audit responses."""
from copy import deepcopy
from itertools import product
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from queue_compare import compare, load

CONSOLE = Path(os.environ.get("CPT_CONSOLE_BIN", "target/debug/cpt-console")).resolve()
STUB = """#!/usr/bin/env python3
import json, sys
from pathlib import Path
base = Path(__file__).parent
cmd = sys.argv[1]
if cmd == 'ext':
    print(json.dumps(dict(schema='cpt.ext-files/1',config=str(base))))
elif cmd in ('queue','audit','cost','label','settings'):
    print((base / cmd).read_text())
else:
    sys.exit(1)
"""


# Versioned answer key for the fixture only. The last two require opposite actions.
KEY = ("notes/current.md", "2027-04-01", None, "unchanged")


def experiment(base, model, replies, unit_price):
    # The same four cases under two answering procedures. No live model.
    exe = base / "stub"
    exe.write_text(STUB)
    exe.chmod(0o700)
    (base / ".cpt-root.toml").touch()
    (base / "label").write_text('{"schema":"cpt.labels/1","items":[]}')
    (base / "settings").write_text('{"schema":"cpt.settings/1","settings":{}}')
    questions, events, prices = [], [], []
    grades = []
    assert len(KEY) == len(replies)
    for i, (expected, reply) in enumerate(zip(KEY, replies)):
        qid, run = f"q{i}", f"{model}-{i}"
        q = dict(id=qid, kind="answer", created=10, title=f"private-text-{i}",
                 compartment="test", tree="demo", **{"from": f"run:{run}"})
        direct = reply is not None
        if direct:
            grades.append("correct" if reply == expected else "incorrect")
        else:
            grades.append("appropriate" if expected is None else "unnecessary")
        if direct:
            q.update(answer_source="agent", answer=dict(note=reply, at=15))
        else:
            q.update(answer_attempt="escalate")
        questions.append(q)
        event = dict(event="key", decision="answer", subject=qid, compartment="test",
                     question_created=10, attempt_index=0, turns=1, run=run, role="reader",
                     word="answer" if direct else "escalate")
        events.append(json.dumps(dict(schema="cpt.audit-show/1", event=event, line=i+1)))
        prices.append(dict(key=dict(compartment="test", run=run, model=model), cost=unit_price))
    (base / "queue").write_text(json.dumps(dict(schema="cpt.queue/1", items=questions)))
    (base / "audit").write_text("\n".join(events))
    (base / "cost").write_text(json.dumps(dict(schema="cpt.cost/1", rows=prices, currency="USD")))

    def panel():
        data = subprocess.check_output([CONSOLE, "panel", "answer_metrics", "--cpt", exe, "--json"], cwd=base)
        if b"private-" in data:
            raise AssertionError("private text in panel")
        return json.loads(data)

    initial = panel()["view"]["rows"][0]
    assert initial["cells"]["accuracy"] is None
    reviews = [dict(sample=s["sample"], case=f"case-{i}", reviewer="reviewer",
                    rubric="v1", evidence=f"record-{i}", grade=grades[i])
               for i, s in enumerate(initial["detail"]["samples"])]
    (base / "queue-grades.json").write_text(json.dumps(reviews))
    result = base / f"{model}.json"
    result.write_text(json.dumps(panel()))
    return load(result)


class CostOrdering(unittest.TestCase):
    def test_same_total_never_suggests_a_lower_cost_route(self):
        def panel(start, costs):
            samples = [dict(sample=f"{start+i:064x}", case=f"c{i}", rubric="v1", basis=f"{i:064x}",
                            grade="correct", outcome="answer", cost=x/100, combined_cost=x/100,
                            review_linked=False, review_cost=None) for i, x in enumerate(costs)]
            row = dict(compartment="co", detail=dict(currency="USD", samples=samples))
            return dict(schema="cpt.panel/1", view=dict(type="table", rows=[row]))

        # The oracle counts cents. The panel stores fractional currency units.
        for a, b, c, d in product(range(6), repeat=4):
            result = compare(panel(1, [a, b]), panel(3, [c, d]))
            expected = (c + d - a - b) / 200
            self.assertEqual("validate_lower_cost_route_on_holdout" in result["review"],
                             expected < 0, (a, b, c, d))
            for field in ("mean_cost_change", "mean_combined_cost_change"):
                if expected == 0:
                    self.assertEqual(result[field], 0, (a, b, c, d))
                else:
                    self.assertAlmostEqual(result[field], expected, places=14)


@unittest.skipUnless(CONSOLE.is_file() and os.name == "posix", "build cpt-console on a POSIX host")
class QueueComparison(unittest.TestCase):
    def test_empty_queue_skips_usage_and_audit(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            exe = base / "stub"
            exe.write_text(STUB.replace('cmd = sys.argv[1]', 'cmd = sys.argv[1]\nif cmd in ("audit", "cost"): (base / "expensive").touch()'))
            exe.chmod(0o700)
            (base / ".cpt-root.toml").touch()
            (base / "label").write_text('{"schema":"cpt.labels/1","items":[]}')
            (base / "settings").write_text('{"schema":"cpt.settings/1","settings":{}}')
            (base / "queue").write_text('{"schema":"cpt.queue/1","items":[]}')
            data = subprocess.check_output([CONSOLE, "panel", "answer_metrics", "--cpt", exe, "--json"], cwd=base)
            self.assertEqual(json.loads(data)["view"]["rows"], [])
            self.assertFalse((base / "expensive").exists())


    def test_tradeoff(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = experiment(Path(tmp), "baseline", ["notes/current.md", "2026-04-01", None, None], 0.04)
            b = experiment(Path(tmp), "candidate", ["notes/current.md", "2027-04-01", "approve", "unchanged"], 0.02)
            result = compare(a, b)
            self.assertEqual(result["paired"], 4)
            self.assertEqual(result["before"]["accuracy"], 0.5)
            self.assertEqual(result["after"]["accuracy"], 0.75)
            self.assertEqual(result["regressions"], 1)
            self.assertEqual(result["regressed_cases"][0]["case"], "case-2")
            self.assertEqual(result["both_answered"], 2)
            self.assertEqual(result["after"]["appropriate"], 0)
            self.assertEqual(result["after"]["escalation_rate"], 0)
            self.assertEqual(result["before"]["escalation_rate"], 0.5)
            self.assertAlmostEqual(result["mean_cost_change"], -0.02)
            self.assertIn("review_incorrect_or_regressed_cases", result["review"])
            c = experiment(Path(tmp), "revised", list(KEY), 0.025)
            safer = compare(a, c)
            self.assertEqual(safer["regressions"], 0)
            self.assertEqual(safer["after"]["accuracy"], 1)
            self.assertEqual(safer["after"]["appropriate"], 1)
            self.assertAlmostEqual(safer["mean_cost_change"], -0.015)
            self.assertIn("validate_lower_cost_route_on_holdout", safer["review"])
            for outcome, grade, excluded in [("answer", None, "ungraded"), ("answer", "uncertain", "uncertain"),
                                               ("failed", None, "failed"), ("answer", "correct", None)]:
                partial = deepcopy(c)
                sample = partial["view"]["rows"][0]["detail"]["samples"][0]
                sample.update(outcome=outcome, grade=grade, rubric="other")
                check = compare(a, partial)
                self.assertEqual(check["paired"], 3)
                self.assertIn("check_incomplete_comparison", check["review"])
                self.assertNotIn("validate_lower_cost_route_on_holdout", check["review"])
                if excluded:
                    self.assertEqual(check["excluded_after"][excluded], 1)
            for token in (None, "f"*64):
                changed = deepcopy(c)
                changed["view"]["rows"][0]["detail"]["samples"][0]["basis"] = token
                check = compare(a, changed)
                self.assertEqual(check["paired"], 3)
                self.assertEqual(check["basis_mismatch"], 1)
                self.assertIn("check_grading_basis", check["review"])
            for patch in (dict(review_linked=True, review_cost=None),
                          dict(review_linked=True, review_cost=0.10),
                          dict(combined_cost=0.1), dict(review_linked=None)):
                invalid = deepcopy(c)
                invalid["view"]["rows"][0]["detail"]["samples"][0].update(patch)
                check = compare(a, invalid)
                self.assertEqual(check["combined_priced_pairs"], 3)
                self.assertIn("complete_usage_records", check["review"])
                self.assertNotIn("validate_lower_cost_route_on_holdout", check["review"])
            reused = deepcopy(c)
            reused["view"]["rows"][0]["detail"]["samples"][0].update(
                sample=a["view"]["rows"][0]["detail"]["samples"][1]["sample"])
            with self.assertRaises(ValueError):
                compare(a, reused)
            with self.assertRaises(ValueError):
                compare(a, a)
            samples = b["view"]["rows"][0]["detail"]["samples"]
            samples[0]["rubric"] = "v2"
            samples[1]["cost"] = None
            self.assertEqual(compare(a, b)["priced_pairs"], 2)
            samples.append(samples[-1])
            with self.assertRaises(ValueError):
                compare(a, b)


if __name__ == "__main__":
    unittest.main()
