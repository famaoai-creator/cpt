"""CPT command transport. Load the client shipped beside this kit, never from the indexed tree."""
import subprocess
import sys
from pathlib import Path

from cpt_ai import PACKAGE_ROOT

sys.path.insert(0, str(PACKAGE_ROOT.parents[1] / "crates/cpt-client/python"))
try:
    from cpt_client import Cpt, CptError
finally:
    sys.path.pop(0)

DEVNULL = subprocess.DEVNULL
SubprocessError = subprocess.SubprocessError
TimeoutExpired = subprocess.TimeoutExpired


def check_name(binary: str, name: str) -> dict:
    answer = Cpt(binary).call(["check", "name", name], "cpt.name-check/1", timeout=5).value
    if not isinstance(answer.get("valid"), bool) or not isinstance(answer.get("rule"), str):
        raise CptError("protocol", "Incomplete name check")
    return answer


def snapshot(binary: str, cwd: Path) -> dict:
    client = Cpt(binary, cwd=str(cwd))
    status = client.call(["audit", "snapshot"], "cpt.audit-snapshot/1", timeout=5).value
    if status.get("caller", {}).get("session") is False:
        try:
            status["guide"] = client.call(["guide"], "cpt.guide/1", timeout=5).value
        except CptError as exc:
            status["guide_error"] = str(exc)
    return status


def run(argv: list[str], **kwargs) -> subprocess.CompletedProcess:
    """Raw help, previews and user-selected commands may return non-JSON output."""
    client = Cpt(argv[0])
    return subprocess.run(argv, env=client.environment(), **kwargs)
