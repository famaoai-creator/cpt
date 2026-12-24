"""Regression tests for the decision on a cargo audit report."""
import runpy
import unittest
from pathlib import Path

decide = runpy.run_path(str(Path(__file__).with_name("dependency-advisories.py")))["decide"]


def vulnerability(patched):
    return {
        "advisory": {"id": "RUSTSEC-0000-0000", "title": "a flaw"},
        "package": {"name": "dep", "version": "1.0.0"},
        "versions": {"patched": patched, "unaffected": []},
    }


class DependencyAdvisories(unittest.TestCase):
    def test_a_clean_report_passes(self):
        lines, code = decide({"vulnerabilities": {"found": False, "count": 0, "list": []}, "warnings": {}})
        self.assertEqual((lines, code), (["0 vulnerabilities (0 with a fixed version), 0 warnings"], 0))

    def test_a_vulnerability_with_a_fixed_version_fails(self):
        lines, code = decide({"vulnerabilities": {"list": [vulnerability([">=1.0.1"])]}, "warnings": {"unmaintained": [{}]}})
        self.assertEqual(code, 1)
        self.assertIn("RUSTSEC-0000-0000 dep 1.0.0: a flaw (fixed in >=1.0.1)", lines)
        self.assertEqual(lines[-1], "1 vulnerabilities (1 with a fixed version), 1 warnings")

    def test_a_vulnerability_nobody_fixed_is_shown_and_passes(self):
        lines, code = decide({"vulnerabilities": {"list": [vulnerability([])]}})
        self.assertEqual(code, 0)
        self.assertIn("no fixed version yet", lines[0])

    def test_what_is_not_a_report_is_an_error(self):
        with self.assertRaises(KeyError):
            decide({"error": "no lock file"})


if __name__ == "__main__":
    unittest.main()
