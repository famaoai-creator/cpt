import unittest
from unittest.mock import patch

import context_window as probe


class ContextWindowTest(unittest.TestCase):
    def setUp(self):
        names = ["Read", "Write", "List", "Edit", "Grep"] + [f"extra{i}" for i in range(7)]
        self.tools = [{"function": {"name": n, "description": "d"*100}} for n in names]

    def test_control_preserves_write_and_full_inventory(self):
        cases = probe.variants(self.tools)
        self.assertEqual([len(v) for v in cases.values()], [1, 5, 10, 12, 12])
        self.assertEqual(cases["compact"][1], self.tools[1])
        self.assertEqual(len(cases["compact"][0]["function"]["description"]), 48)
        self.assertEqual(len(self.tools[0]["function"]["description"]), 100)
        with self.assertRaises(ValueError):
            probe.variants(self.tools[2:])

    def test_requires_one_exact_write(self):
        write = {"function": {"name": "Write", "arguments": probe.EXPECTED}}
        self.assertEqual(probe.score({"tool_calls": [write]}), "exact")
        self.assertEqual(probe.score({"content": "Done"}), "no_call")
        self.assertEqual(probe.score({"tool_calls": [write, write]}), "other_call")
        bad = {"function": {"name": "Write", "arguments": dict(probe.EXPECTED, file_path="elsewhere")}}
        self.assertEqual(probe.score({"tool_calls": [bad]}), "wrong_args")

    @patch("builtins.print")
    @patch("context_window.run")
    def test_control_uses_measured_counts_and_flags_mismatch(self, run, output):
        run.side_effect = [{"tokens": n} for n in [10, 20, 30, 35, 40, 30, 41]*2]
        probe.pilot({"messages": [], "tools": self.tools})
        self.assertEqual(run.call_count, 14)
        for offset, window in [(0, 4096), (7, 16384)]:
            for index, padding in [(5, 9), (6, 19)]:
                _, tools, ctx, pad = run.call_args_list[offset + index][0]
                self.assertEqual((len(tools), ctx, pad), (5, window, padding))
        self.assertEqual(sum("unmatched" in call[0][0] for call in output.call_args_list), 2)

    @patch("builtins.print")
    @patch("context_window.run")
    def test_recommendation_requires_verified_savings_or_recovery_and_output_space(self, run, _):
        for full, files, expected in [
            (("no_call", 2000), ("exact", 3968), "files"),
            (("exact", 2000), ("exact", 600), "files"),
            (("exact", 600), ("exact", 600), "abstain"),
            (("exact", 500), ("exact", 600), "abstain"),
            (("no_call", 2000), ("exact", 3969), "abstain"),
            (("no_call", 2000), ("wrong_args", 600), "abstain"),
            (("exact", 2000), ("length", 600), "abstain"),
        ]:
            with self.subTest(full=full, files=files):
                run.side_effect = [dict(outcome=o, tokens=n) for o, n in (full, files)]
                self.assertEqual(probe.recommend({"messages": [], "tools": self.tools}), expected)

    @patch("context_window.http.client.HTTPConnection")
    def test_oversize_response_is_refused(self, http):
        response = http.return_value.getresponse.return_value
        response.status = 200
        response.read.return_value = b"x"*65537
        with self.assertRaises(RuntimeError):
            probe.run([{"content": "test"}], self.tools, 4096)
        http.return_value.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
