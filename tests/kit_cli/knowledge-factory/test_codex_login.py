"""No real account or browser is used in these tests."""
from pathlib import Path
import json
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from codex_scenario import check_programs, ensure_login, managed_login, interactive_login


class Login(unittest.TestCase):
    def setUp(self):
        # Avoid prompting anyone running the offline test suite to actually sign in.
        self.enterContext(patch("codex_scenario.print"))

    def test_scoped_login_and_recheck(self):
        with tempfile.TemporaryDirectory() as directory, patch("codex_scenario.subprocess.run") as run:
            home = Path(directory).resolve()
            run.side_effect = [subprocess.CompletedProcess([], n) for n in (1, 0, 0)]
            ensure_login(home, True)
            self.assertEqual([call.args[0] for call in run.call_args_list],
                             [["codex", "login", "status"], ["codex", "login"], ["codex", "login", "status"]])
            for call in run.call_args_list:
                self.assertEqual(call.kwargs["env"]["CODEX_HOME"], str(home))
                self.assertEqual(call.kwargs["cwd"], home)

    def test_never_continue_on_unconfirmed_login(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory).resolve()
            for enabled, codes in [(False, [1]), (True, [2]), (True, [1, 1]), (True, [1, 0, 1])]:
                with patch("codex_scenario.subprocess.run") as run:
                    run.side_effect = [subprocess.CompletedProcess([], n) for n in codes]
                    with self.assertRaises(ValueError):
                        ensure_login(home, enabled)
                    self.assertEqual(run.call_count, len(codes))

    def test_signed_in_skips_browser(self):
        with tempfile.TemporaryDirectory() as directory, patch("codex_scenario.subprocess.run") as run:
            run.return_value.returncode = 0
            ensure_login(Path(directory).resolve(), True)
            run.assert_called_once()

    def test_agent_specific_sign_in_uses_scoped_plan(self):
        with tempfile.TemporaryDirectory() as directory, patch("codex_scenario.ensure_login") as login:
            state = Path(directory).resolve()
            for agent, command in [("claude", ()), ("agy", ()), ("grok", ()),
                                   ("devin", ("--", "auth", "login")), ("cursor", ("--", "login"))]:
                env = {"CPT_SESSION": "demo", "CPT_AGENT_HOME": str(state / "agents/demo")}
                if agent == "agy":
                    env.update(HOME=env["CPT_AGENT_HOME"], AGY_CLI_FORCE_FILE_TOKEN_STORAGE="true")
                plan = {"agent": agent, "env": env}
                self.assertIsNone(managed_login(state, agent, plan, False))
                self.assertEqual(managed_login(state, agent, plan, True), command)
            env["CODEX_HOME"] = str(state / "outside")
            with self.assertRaises(ValueError):
                managed_login(state, "codex", {"agent": "codex", "env": env}, True)
            login.assert_not_called()
            env["CODEX_HOME"] = env["CPT_AGENT_HOME"]
            managed_login(state, "codex", {"agent": "codex", "env": env}, True)
            login.assert_called_once_with(state / "agents/demo", True)

    def test_missing_consumer_stops_before_paid_work(self):
        with patch("codex_scenario.shutil.which", return_value=None) as which:
            with self.assertRaisesRegex(ValueError, "cursor-agent"):
                check_programs("codex", "cursor")
            which.assert_called_once_with("cursor-agent")

    def test_antigravity_refuses_pipes_before_launch(self):
        with patch("sys.stdin.isatty", return_value=False), patch("codex_scenario.subprocess.run") as run:
            with self.assertRaisesRegex(ValueError, "local interactive terminal"):
                interactive_login("agy", Path("/tmp"), "cpt")
            run.assert_not_called()

    def test_antigravity_requires_scoped_file_auth_and_inherits_terminal(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory).resolve()
            home = str(state / "agents/demo.agy")
            env = {"CPT_SESSION": "demo", "HOME": home, "CPT_AGENT_HOME": home}
            plan = {"agent": "agy", "env": env}
            with self.assertRaisesRegex(ValueError, "file token"):
                managed_login(state, "agy", plan, True)
            env["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"] = "true"
            with (patch("sys.stdin.isatty", return_value=True),
                  patch("sys.stdout.isatty", return_value=True),
                  patch("sys.stderr.isatty", return_value=True),
                  patch("codex_scenario.subprocess.run") as run):
                run.return_value.stdout = json.dumps(plan)
                interactive_login("agy", state, "cpt")
                self.assertEqual(run.call_count, 2)
                self.assertEqual(run.call_args.args[0], ["cpt", "run", "--llm", "agy", "--role", "signin"])
                self.assertFalse({"stdin", "stdout", "stderr", "input", "capture_output"} & run.call_args.kwargs.keys())
                self.assertEqual(run.call_args.kwargs["env"]["CPT_STATE_DIR"], str(state))
