"""Verify input handling without model assets, and optionally exercise a registered worker."""
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run(worker, *args, code=0, message=None, timeout=20):
    result = subprocess.run([worker, *args], capture_output=True, check=False, timeout=timeout)
    assert result.returncode == code, (result.stdout, result.stderr)
    if message is not None:
        assert message in result.stderr, result.stderr
    return result.stdout


def main(worker, registered=None):
    with tempfile.TemporaryDirectory(prefix="cpt image test ") as directory:
        folder = Path(directory)
        prompt = folder / "input prompt.txt"
        output = folder / "sample image.png"
        # A self-contained Windows App SDK process may be slow to start on a fresh runner.
        # Bound the first launch separately and retain the normal budget on a warm repeat.
        started = time.monotonic()
        run(worker, "--unknown", code=2, message=b"Usage:", timeout=90)
        print(f"First Windows image invocation took {time.monotonic() - started:.2f}s", flush=True)
        run(worker, "--unknown", code=2, message=b"Usage:")
        run(worker, "--probe", code=1, message=b"app execution alias")
        for content, error in [
            (b" \n", b"empty"),
            (b"x" * 4097, b"4096 bytes"),
            (b"\xff", b"save the prompt as UTF-8"),
        ]:
            prompt.write_bytes(content)
            run(worker, prompt, output, code=1, message=error)
            assert not output.exists()

        prompt.write_text("A small watercolor painting of a Japanese garden.", encoding="utf-8-sig")
        output.write_bytes(b"existing")
        run(worker, prompt, output, code=1, message=b"already exists")
        assert output.read_bytes() == b"existing"

        if registered is not None:
            state = json.loads(run(registered, "--probe"))
            assert state["readyState"] == "Ready", state
            output.unlink()
            run(registered, prompt, output, timeout=180)
            assert output.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
            restyled = folder / "restyled.png"
            prompt.write_text("Restyle this image as a colored pencil drawing.", encoding="utf-8")
            run(registered, "--restyle", output, prompt, restyled, timeout=180)
            assert restyled.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    print("Windows image worker checks passed.")


if __name__ == "__main__":
    main(*(Path(arg).absolute() for arg in sys.argv[1:]))
