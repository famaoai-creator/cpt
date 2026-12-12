"""Regression tests for the core and shared service counts."""
import runpy
import unittest
from pathlib import Path
from unittest.mock import patch

churn = runpy.run_path(str(Path(__file__).with_name("core-churn.py")))


class CoreChurn(unittest.TestCase):
    @patch("subprocess.run")
    def test_shared_services_are_part_of_outside_and_a_move_counts_both_sides(self, git):
        git.return_value.stdout = (
            "@@abc\t2026-12-13\tmove\n"
            "0\t10\tsrc/agenda.rs\n"
            "10\t0\tcrates/cpt-services/src/agenda.rs\n"
            "1\t2\tcrates/cpt-work/src/lib.rs\n"
            "2\t0\tcrates/cpt-core/src/lib.rs\n"
            "4\t0\tcrates/cpt-adapter/src/driver/media/wav.rs\n"
            "3\t0\tdocs/core-model.md\n"
        )
        row, = churn["commits"](["HEAD"])
        self.assertIn("--no-renames", git.call_args.args[0])
        self.assertEqual((row["core"], row["outside"], row["services"], row["other"]), (12, 17, 13, 3))
        self.assertEqual(row["core_files"], ["src/agenda.rs", "crates/cpt-core/src/lib.rs"])


if __name__ == "__main__":
    unittest.main()
