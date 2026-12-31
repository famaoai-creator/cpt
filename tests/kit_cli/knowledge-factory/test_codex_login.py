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
            for agent, command in [("claude", ("--", "auth", "login")), ("agy", ()), ("grok", ("--", "login")),
                                   ("devin", ("--", "auth", "login")), ("cursor", ("--", "login"))]:
                env = {"CPT_SESSION": "demo", "CPT_AGENT_HOME": str(state / "agents/demo")}
                if agent == "agy":
                    env.update(HOME=env["CPT_AGENT_HOME"], AGY_CLI_FORCE_FILE_TOKEN_STORAGE="true")
                if agent == "claude":
                    with self.assertRaisesRegex(ValueError, "directories differ"):
                        managed_login(state, agent, {"agent": agent, "env": env}, True)
                    env["CLAUDE_CONFIG_DIR"] = env["CPT_AGENT_HOME"]
                if agent == "grok":
                    with self.assertRaisesRegex(ValueError, "directories differ"):
                        managed_login(state, agent, {"agent": agent, "env": env}, True)
                    env["HOME"] = env["CPT_AGENT_HOME"]
                    with self.assertRaisesRegex(ValueError, "directories differ"):
                        managed_login(state, agent, {"agent": agent, "env": env}, True)
                    env["GROK_HOME"] = str(Path(env["CPT_AGENT_HOME"]) / ".grok")
                    env["HOME"] = str(Path(env["CPT_AGENT_HOME"]) / "other")
                    with self.assertRaisesRegex(ValueError, "directories differ"):
                        managed_login(state, agent, {"agent": agent, "env": env}, True)
                    env["HOME"] = env["CPT_AGENT_HOME"]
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

    def claude(self, answers, interactive=True, terminal=True):
        """Run the Claude sign-in with these (exit code, output) answers after the launch plan."""
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory).resolve()
            home = str(state / "agents/demo")
            plan = {"agent": "claude", "env": {"CPT_SESSION": "demo", "CPT_AGENT_HOME": home, "CLAUDE_CONFIG_DIR": home}}
            with (patch("sys.stdin.isatty", return_value=terminal),
                  patch("sys.stdout.isatty", return_value=terminal),
                  patch("sys.stderr.isatty", return_value=terminal),
                  patch("codex_scenario.subprocess.run") as run):
                run.side_effect = [subprocess.CompletedProcess([], code, stdout=out)
                                   for code, out in [(0, json.dumps(plan)), *answers]]
                try:
                    interactive_login("claude", state, "cpt", interactive)
                finally:
                    self.assertEqual(run.call_count, len(answers) + 1)
                    self.calls = run.call_args_list[1:]
                    for call in self.calls:
                        self.assertEqual(call.args[0][:6], ["cpt", "run", "--llm", "claude", "--role", "signin"])
                        self.assertEqual(call.kwargs["env"]["CPT_STATE_DIR"], str(state))

    def test_claude_signs_in_through_cpt_and_is_checked_again(self):
        self.claude([(1, '{"loggedIn": false}'), (0, None), (0, '{"loggedIn": true}')])
        self.assertEqual([call.args[0][6:] for call in self.calls],
                         [["--", "auth", "status"], ["--", "auth", "login"], ["--", "auth", "status"]])
        # The sign-in reads the person's terminal. Its codes are neither captured nor passed on.
        self.assertFalse({"stdin", "stdout", "stderr", "input", "capture_output"} & self.calls[1].kwargs.keys())

    def test_the_account_status_decides_not_how_the_sign_in_exited(self):
        self.claude([(1, '{"loggedIn": false}'), (1, None), (0, '{"loggedIn": true}')])

    def test_signed_in_claude_needs_no_browser_or_terminal(self):
        for interactive in (True, False):
            self.claude([(0, '{"loggedIn": true}')], interactive, terminal=False)

    def test_claude_never_continues_on_an_unconfirmed_sign_in(self):
        out, signed_in = (1, '{"loggedIn": false}'), (0, '{"loggedIn": true}')
        for why, answers, interactive, terminal in [
            ("Add --login", [out], False, True),
            ("local interactive terminal", [out], True, False),
            ("not confirmed", [out, (0, None), out], True, True),
            ("not confirmed", [out, (1, None), out], True, True),
            # A refusal by CPT, and answers that contradict their exit code.
            ("status failed", [(1, "")], True, True),
            ("status failed", [(1, signed_in[1])], True, True),
            ("status failed", [(0, out[1])], True, True),
            ("status failed", [(0, '{"loggedIn": "yes"}')], True, True),
            ("status failed", [(0, "[]")], True, True),
        ]:
            with self.subTest(why=why, answers=answers), self.assertRaisesRegex(ValueError, why):
                self.claude(answers, interactive, terminal)

    def grok(self, answers, interactive=True, terminal=True):
        """Run the Grok sign-in with these (exit code, output) answers after the launch plan."""
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory).resolve()
            home = str(state / "agents/demo")
            plan = {"agent": "grok", "env": {
                "CPT_SESSION": "demo", "CPT_AGENT_HOME": home, "HOME": home, "GROK_HOME": str(Path(home) / ".grok"),
            }}
            with (patch("sys.stdin.isatty", return_value=terminal),
                  patch("sys.stdout.isatty", return_value=terminal),
                  patch("sys.stderr.isatty", return_value=terminal),
                  patch("codex_scenario.subprocess.run") as run):
                run.side_effect = [subprocess.CompletedProcess([], code, stdout=out)
                                   for code, out in [(0, json.dumps(plan)), *answers]]
                try:
                    interactive_login("grok", state, "cpt", interactive)
                finally:
                    self.assertEqual(run.call_count, len(answers) + 1)
                    self.calls = run.call_args_list[1:]
                    for call in self.calls:
                        self.assertEqual(call.args[0][:6], ["cpt", "run", "--llm", "grok", "--role", "signin"])
                        self.assertEqual(call.kwargs["env"]["CPT_STATE_DIR"], str(state))

    def test_grok_signs_in_through_cpt_and_is_checked_again(self):
        signed_out = '{"status": "unauthenticated", "isAuthenticated": false}'
        signed_in = '{"status": "authenticated", "isAuthenticated": true}'
        self.grok([(0, signed_out), (0, None), (0, signed_in)])
        self.assertEqual([call.args[0][6:] for call in self.calls],
                         [["--", "whoami", "--format", "json"], ["--", "login"], ["--", "whoami", "--format", "json"]])
        self.assertFalse({"stdin", "stdout", "stderr", "input", "capture_output"} & self.calls[1].kwargs.keys())

    def test_the_grok_account_status_decides_not_how_the_sign_in_exited(self):
        signed_out = '{"status": "unauthenticated", "isAuthenticated": false}'
        signed_in = '{"status": "authenticated", "isAuthenticated": true}'
        self.grok([(0, signed_out), (1, None), (0, signed_in)])

    def test_signed_in_grok_needs_no_browser_or_terminal(self):
        signed_in = '{"status": "authenticated", "isAuthenticated": true}'
        pretty = '{\n  "status": "authenticated",\n  "isAuthenticated": true\n}\n'
        for interactive in (True, False):
            self.grok([(0, signed_in)], interactive, terminal=False)
        self.grok([(0, pretty)], interactive=False, terminal=False)

    def test_grok_never_continues_on_an_unconfirmed_sign_in(self):
        out = (0, '{"status": "unauthenticated", "isAuthenticated": false}')
        signed_in = (0, '{"status": "authenticated", "isAuthenticated": true}')
        for why, answers, interactive, terminal in [
            ("Add --login", [out], False, True),
            ("local interactive terminal", [out], True, False),
            ("not confirmed", [out, (0, None), out], True, True),
            ("not confirmed", [out, (1, None), out], True, True),
            ("status failed", [(1, "")], True, True),
            ("status failed", [(0, '{"status": "unauthenticated", "isAuthenticated": true}')], True, True),
            ("status failed", [(0, '{"isAuthenticated": true}')], True, True),
            ("status failed", [(0, "[]")], True, True),
            ("status failed", [(0, '{"status": "authenticated", "isAuthenticated": 1}')], True, True),
            ("status failed", [(0, '{"status": "unauthenticated", "isAuthenticated": 0}')], True, True),
        ]:
            with self.subTest(why=why, answers=answers), self.assertRaisesRegex(ValueError, why):
                self.grok(answers, interactive, terminal)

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
