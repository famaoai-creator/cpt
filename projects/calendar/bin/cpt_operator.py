"""The start of a program the operator runs beside cpt: cpt by an absolute path, in one
folder, and never from inside an agent's session. Standard library only.

  cpt = operator_client(exe, folder, "mail intake")

Whether the caller is a session is cpt's answer (`cpt caller`), not read from variables.

The canonical file is crates/cpt-client/python/cpt_operator.py. A program that uses it carries
a copy next to it, with cpt_client.py; tests/python_client.rs checks every copy is this file.
"""
from pathlib import Path

from cpt_client import Cpt

__all__ = ["operator_client"]


def operator_client(exe, folder, what):
    """The `Cpt` at `exe`, in `folder`; a ValueError where `exe` is not an absolute path or
    an agent's session asks. `what` names what is run, e.g. "mail intake"."""
    if not Path(exe).is_absolute():
        raise ValueError("the cpt executable must be an absolute path")
    cpt = Cpt(str(exe), cwd=Path(folder).resolve(strict=True))
    if cpt.call(["caller"], "cpt.caller/1", timeout=30).value.get("session"):
        raise ValueError(f"run {what} as an operator, outside CPT sessions")
    return cpt
