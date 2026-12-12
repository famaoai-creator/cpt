import json
from pathlib import Path
import subprocess
import sys
import unittest


ROOT = Path(__file__).resolve().parents[1]
ADAPTER = [sys.executable, str(ROOT / "adapters/machine/cpt-machine.py")]


@unittest.skipUnless(sys.platform == "win32", "requires Windows")
class MachineAdapterWindows(unittest.TestCase):
    def test_probe(self):
        for args in ([], ["--path", str(ROOT)]):
            with self.subTest(args=args):
                result = json.loads(subprocess.check_output([*ADAPTER, "probe", *args], timeout=10))
                self.assertEqual(result["schema"], "cpt.machine/1")
                self.assertEqual(result["os"], "win32")
                for key in ("cores", "memory_available_bytes", "disk_free_bytes"):
                    self.assertGreater(result[key], 0)

    def test_run_low_and_awake_preserves_child_exit_code(self):
        check_priority = (
            "import ctypes, sys; k = ctypes.windll.kernel32; "
            "k.GetCurrentProcess.restype = ctypes.c_void_p; "
            "k.GetPriorityClass.argtypes = [ctypes.c_void_p]; "
            "sys.exit(7 if k.GetPriorityClass(k.GetCurrentProcess()) == 0x4000 else 1)"
        )
        result = subprocess.run(
            [*ADAPTER, "run", "--low", "5", "--awake", "--", sys.executable, "-c", check_priority],
            timeout=10,
        )
        self.assertEqual(result.returncode, 7)

    def test_invalid_arguments_return_usage_errors(self):
        for args in (["probe", "--path"], ["run", "--low", "--", sys.executable], ["run", "--typo", "--", sys.executable],
                     ["awake", "--pid", "4294967296"]):
            with self.subTest(args=args):
                result = subprocess.run([*ADAPTER, *args], capture_output=True, timeout=10)
                self.assertEqual(result.returncode, 2)
                self.assertTrue(result.stderr.startswith(b"cpt-machine:"), result.stderr)

    def test_awake_waits_for_a_live_target_and_handles_an_exited_target(self):
        with subprocess.Popen([sys.executable, "-c", "import sys; sys.stdin.read()"], stdin=subprocess.PIPE) as target:
            args = [*ADAPTER, "awake", "--pid", str(target.pid)]
            with subprocess.Popen(args) as awake:
                try:
                    with self.assertRaises(subprocess.TimeoutExpired):
                        awake.wait(timeout=0.5)
                    target.stdin.close()
                    target.wait(timeout=10)
                    self.assertEqual(awake.wait(timeout=10), 0)
                finally:
                    awake.kill()
                    if target.stdin and not target.stdin.closed:
                        target.stdin.close()
        self.assertEqual(subprocess.run(args, timeout=10).returncode, 0)
        self.assertEqual(subprocess.run([*ADAPTER, "awake", "--pid", "0"], timeout=10).returncode, 2)


if __name__ == "__main__":
    unittest.main()
