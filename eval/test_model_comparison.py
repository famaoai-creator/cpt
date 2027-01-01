import json
import sqlite3
import unittest
from unittest.mock import patch

import model_comparison as bench


class ComparisonTest(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        names = ["Read", "Write", "Edit", "Grep", "List"] + [f"extra{i}" for i in range(8)]
        self.payload = dict(messages=[{"content": "never stored"}],
                            tools=[{"function": {"name": name}} for name in names])
        self.ids = {name: "a"*64 for name in bench.MODELS}

    @patch("builtins.print")
    @patch("model_comparison.run")
    @patch("model_comparison.inventory")
    def test_days_and_model_updates_stay_separate(self, inventory, run, output):
        inventory.return_value = self.ids
        run.return_value = dict(outcome="exact", tokens=456, ms=100)
        with patch("model_comparison.time.time_ns", side_effect=[0, 0, 86400*10**9]):
            bench.compare(self.payload, self.db)
            self.ids[bench.MODELS[0]] = "b"*64
            bench.compare(self.payload, self.db)
            bench.compare(self.payload, self.db)
        output.reset_mock()
        bench.daily(self.db)
        rows = [json.loads(c.args[0]) for c in output.call_args_list]
        self.assertEqual(len(rows), 10)
        self.assertEqual(sum(r["trials"] for r in rows), 12)
        self.assertEqual(len({r["utc_day"] for r in rows}), 2)
        self.assertNotIn("never stored", str(self.db.execute("SELECT * FROM observations").fetchall()))

    @patch("builtins.print")
    @patch("model_comparison.run")
    @patch("model_comparison.inventory")
    def test_failed_measurement_does_not_stop_other_trials(self, inventory, run, output):
        inventory.return_value = self.ids
        run.side_effect = [TimeoutError()] + [dict(outcome="no_call", tokens=123, ms=500)]*3
        self.assertEqual(bench.compare(self.payload, self.db), 1)
        self.assertEqual(run.call_count, 4)
        self.assertEqual(self.db.execute("SELECT count(*), count(ms) FROM observations").fetchone(), (4, 3))


if __name__ == "__main__":
    unittest.main()
