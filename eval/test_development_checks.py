"""Selection must include both sides of moves and all consumers of one change."""
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import development_checks

from development_checks import changed, select


def groups(*paths):
    return [name for name, _ in select(paths)]


class DevelopmentChecks(unittest.TestCase):
    def test_local_ai_consumers(self):
        for path in ("crates/cpt-client/src/raster.rs", "eval/local_ai_fixture.py", "eval/local-ai-contract.py",
                     "projects/local-ai/src/main.rs", "adapters/apple-intelligence/Notes.swift", "projects/voice/adapters/macos/transcribe.swift"):
            self.assertIn("local-ai", groups(path))

    def test_corpus_inputs(self):
        for path in ("README.md", "docs/reference/autonomy.md", "kits/one/README.md",
                     "src/main.rs", "src/cli/setup.rs", "schemas/cpt.memory-1.schema.json"):
            self.assertIn("search", groups(path), path)

    def test_combines_consumers_once(self):
        result = groups("src/cli/setup.rs", "src/memory.rs", "src/life.rs", "src/remember.rs", "src/audit.rs")
        self.assertEqual(set(result), {"onboarding", "memory", "contracts", "formal", "search", "delegation", "audit"})
        self.assertEqual(len(result), len(set(result)))

    def test_extensions_and_fallback(self):
        self.assertEqual(groups("projects/browser/extension/background.js"), ["browser", "browser-host"])
        self.assertIn("console", groups("projects/console/src/panels/day.rs"))
        self.assertEqual(groups("unmapped"), [])

    def test_preview_is_read_only_and_run_stops_on_failure(self):
        with patch.object(development_checks, "changed", return_value={"docs/guide.md"}), \
                patch("subprocess.run") as run, patch("builtins.print"):
            with patch("sys.argv", ["checks"]):
                development_checks.main()
            run.assert_not_called()
            run.side_effect = subprocess.CalledProcessError(1, ["cargo"])
            with patch("sys.argv", ["checks", "--run"]), self.assertRaises(subprocess.CalledProcessError):
                development_checks.main()
            self.assertEqual(run.call_count, 1)
            self.assertEqual(run.call_args.args[0][:2], ["cargo", "build"])

    def test_branch_staged_unstaged_and_untracked(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)

            def git(*args):
                subprocess.run(["git", "-c", "user.name=test", "-c", "user.email=test@example.org", *args],
                               cwd=root, check=True, capture_output=True)

            git("init", "-b", "main")
            for path in ("old name", "modified"):
                (root / path).write_text("before")
            git("add", ".")
            git("commit", "-m", "base")
            git("checkout", "-b", "topic")
            git("mv", "old name", "moved")
            git("commit", "-m", "move")
            (root / "modified").write_text("after")
            (root / "staged").touch()
            git("add", "staged")
            (root / "new name").touch()
            self.assertEqual(changed("main", root), {"old name", "modified", "moved", "staged", "new name"})


if __name__ == "__main__":
    unittest.main()
