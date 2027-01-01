"""Real terminal commands with a temporary HOME and a simulated extension. No real profile."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
CPT = Path(os.getenv("CPT_TEST_BIN", ROOT / "target/debug/cpt")).resolve()
BROWSER = CPT.with_name("cpt-browser")


@unittest.skipUnless(sys.platform in ("darwin", "linux"), "terminal fixture needs Unix")
class BrowserSetup(unittest.TestCase):
    def test_resume_with_another_shell_profile_and_review_once(self):
        terminal = runpy.run_path(str(ROOT / "eval/project-pilot.py"))["terminal"]
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        home = Path(temp.name).resolve()
        tree = home / "tree"
        tree.mkdir()
        (tree / ".cpt-root.toml").touch()
        chrome = home / ("Library/Application Support/Google/Chrome" if sys.platform == "darwin" else ".config/google-chrome")
        chrome.mkdir(parents=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(HOME=str(home), CPT_SECRET_BACKEND="file")
        config = home / ".config/cpt"
        mailbox = config / "secrets/self/browser-bridge"

        def status():
            return json.loads(subprocess.check_output([CPT, "ext", "status"], cwd=tree, env=env))["accepted"]

        self.assertTrue(status())
        terminal([CPT, "new", "self", "--personal"], tree, env)
        # A separate process avoids forking a multithreaded Python process on macOS.
        reply = subprocess.Popen([sys.executable, "-c", """
import pathlib,sys,time
directory = pathlib.Path(sys.argv[1])
while True:
    try:
        token = (directory / "setup.challenge").read_bytes()
        if len(token) == 32:
            (directory / "setup.reply").write_bytes(token)
    except FileNotFoundError:
        pass
    time.sleep(.02)
""", str(mailbox)], cwd=tree, env=env)
        try:
            terminal([BROWSER, "setup"], tree, env)
            self.assertFalse(status())
            manifest = chrome / "NativeMessagingHosts/com.cpt.browser_bridge.json"
            before = manifest.stat().st_mtime_ns
            other = dict(env, CPT_CONFIG_DIR=str(home / "other"), CPT_STATE_DIR=str(home / "other-state"))
            cmd = [BROWSER, "onboard"]
            pipe = subprocess.run(cmd, input=b"yes\nyes\n", cwd=tree, env=other, capture_output=True)
            self.assertNotEqual(pipe.returncode, 0)
            terminal(cmd, tree, other, [(b"Use home folders", "y"), (b"Accept all changes", "n")], expected=False)
            self.assertFalse(status())
            terminal([*cmd, "--home"], tree, other, [(b"Accept all changes", "y")])
            self.assertTrue(status())
            terminal([*cmd, "--home"], tree, other)
            self.assertEqual(before, manifest.stat().st_mtime_ns)
            self.assertFalse((home / "other/connections.toml").exists())
        finally:
            reply.terminate()
            reply.wait(timeout=5)
