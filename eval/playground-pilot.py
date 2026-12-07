"""Exercise the Playground with real CPT binaries and isolated local fixtures."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import select
import signal
import time
import tempfile


def pilot(bin_dir):
    cpt = bin_dir / "cpt"
    playground = bin_dir / "cpt-playground"
    with tempfile.TemporaryDirectory(prefix="cpt-playground-pilot-") as tmp:
        base = Path(tmp).resolve()
        config = base / "config"
        ext = config / "ext"
        ext.mkdir(parents=True)
        profiles = ext / "playground.toml"
        env = {key: value for key, value in os.environ.items() if not key.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))

        def setup(name):
            root = base / name
            folder = root / "compartment"
            foreign = root / "other"
            (folder / "work").mkdir(parents=True)
            foreign.mkdir()
            (root / ".cpt-root.toml").touch()
            (folder / ".label.toml").write_text('compartment = "compartment"\n')
            (foreign / ".label.toml").write_text('compartment = "other"\n')
            (folder / "work" / "input.md").write_text("A synthetic input.\n")
            (foreign / "secret.md").write_text("FOREIGN-COMPARTMENT-CANARY\n")
            (folder / "linked.md").symlink_to(foreign / "secret.md")
            return folder

        def use(folder):
            profiles.write_text(f'folder = {json.dumps(str(folder))}\n[cpt]\nscopes = ["compartment"]\n')

        def call(*args, ok=True, cwd=base):
            result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, timeout=20)
            assert (result.returncode == 0) == ok, (args, result.stderr, result.stdout)
            return json.loads(result.stdout) if ok else result

        def run(*args, ok=True):
            return call(playground, "--settings", cpt, *args, ok=ok)

        first = setup("first")
        assert len(run("list", "extract")["items"]) == 1
        assert run("check", "read-local", "work/missing.md")["executed"] is False
        run("check", "read-local", "../other/secret.md", ok=False)
        run("describe", "arbitrary-command", ok=False)
        assert not (base / "state").exists()

        use(first)
        run("dry-run", "read-local", "work/missing.md", ok=False)
        denied = run("dry-run", "read-local", "linked.md", ok=False)
        assert "FOREIGN-COMPARTMENT-CANARY" not in denied.stdout + denied.stderr
        trial = run("dry-run", "read-local", "work/input.md")
        assert trial["result"]["results"][0]["text"] == "A synthetic input.\n"
        assert run("sessions")["items"] == []

        run("record", "trial", "read-local", "work/input.md")
        run("stage", "trial", "engines")
        draft = run("emit", "trial")
        assert "A synthetic input." not in json.dumps(draft)
        assert draft["draft"]["steps"][1]["result_sha256"] is None
        results = run("replay", "trial", draft["sha256"])["results"]
        assert results[0]["matches_recording"] is True, results
        assert results[1]["matches_recording"] is None
        (first / "work" / "input.md").write_text("Changed input.\n")
        assert run("replay", "trial", draft["sha256"])["results"][0]["matches_recording"] is False

        before = call(cpt, "work", "inventory", cwd=first)["items"]
        run("handoff", "trial", "0" * 64, "work/observations.md", ok=False)
        assert call(cpt, "work", "inventory", cwd=first)["items"] == before
        opening = run("handoff", "trial", draft["sha256"], "work/observations.md")
        repeated = run("handoff", "trial", draft["sha256"], "work/observations.md")
        assert repeated == opening
        work = opening["work"]["work"]
        assert call(cpt, "work", "show", work, cwd=first)["status"] == "open"
        assert len(call(cpt, "work", "inventory", cwd=first)["items"]) == len(before) + 1

        run("stage", "trial", "show-work", work)
        run("replay", "trial", draft["sha256"], ok=False)
        second = setup("second")
        use(second)
        # Keep the same state directory and accept the changed folder at a terminal.
        terminal_accept(found_cpt=cpt, folder=second, env=env)
        assert run("sessions")["items"] == []
        run("emit", "trial", ok=False)
        assert call(cpt, "audit", "verify", cwd=first)["ok"]
        return {"work": work, "recorded_replay": "matched", "changed_input": "detected",
                "second_tree": "isolated", "handoff_registrations": 1}


def terminal_accept(found_cpt, folder, env):
    import errno
    import pty
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(folder)
        os.execve(found_cpt, [str(found_cpt), "ext", "accept"], env)
    finished = False
    deadline = time.monotonic() + 20
    try:
        while True:
            remaining = deadline - time.monotonic()
            assert remaining > 0 and select.select([fd], [], [], remaining)[0], "ext accept timed out"
            try:
                if not os.read(fd, 8192):
                    break
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                break
        while time.monotonic() < deadline:
            reaped, status = os.waitpid(pid, os.WNOHANG)
            if reaped:
                finished = True
                assert status == 0
                return
            time.sleep(0.02)
        raise RuntimeError("ext accept did not exit")
    finally:
        os.close(fd)
        if not finished:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    print(json.dumps(pilot(parser.parse_args().bin_dir.resolve()), indent=2))
