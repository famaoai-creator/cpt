"""cpt_client for Python: one way for programs built on cpt to call it. Standard library only.

The same contract as the Rust crate `cpt_client` (crates/cpt-client/src/lib.rs):

  * cpt is reached as a program, never imported: the binary the operator names, by an
    absolute path, run with a small environment (KEPT; `kept_env()` for a program started
    for cpt's sake);
  * `Cpt.call(args, schema)` / `Cpt.send(args, request, schema)` read one JSON answer
    (bounded: at most `max_bytes` on stdout, 64 KiB of diagnostics), check that its
    `schema` is the one asked for, and return an `Answer` (`value`; `held`: exit 0, or
    False for an exit 1 that answered and said no error, e.g. a read that did not go through);
  * an error is `CptError` with cpt's `kind` (`usage`, `refused`, `people_only`,
    `not_found`, ...) and message, taken from the `cpt.error/1` line on stderr; `spawn` and
    `protocol` are this side's (cpt could not be run; its answer was not the one asked for).

And the conventions of a program that runs beside cpt (a kit's `bin/`): exit 0 done, 1 found
something (findings, warnings), 2 an error; an error is one `cpt.error/1` line on stderr
(`fail`) and stdout carries only the answer; `run(main)` turns anything unexpected into such
an error, never a traceback.

The canonical file is crates/cpt-client/python/cpt_client.py. A kit carries a copy in its
bin/ (installed with its programs); tests/python_client.rs checks every copy is this file.
"""

import json
import os
import subprocess
import sys
import threading

__all__ = ["Cpt", "Answer", "CptError", "KEPT", "kept_env", "DONE", "FOUND", "ERROR", "KINDS", "fail", "run"]

# Exit codes of a program, as cpt's own.
DONE = 0
FOUND = 1
ERROR = 2

# The kinds a cpt.error/1 line may carry (schemas/cpt.error-1.schema.json).
KINDS = ("usage", "budget", "gate", "people_only", "audit_log", "not_found", "refused", "error")

# As the Rust client (cpt_client::env): the user's basics, cpt's own folders and secrets
# backend, and what `cpt run` sets for a session.
_BASICS = ("PATH", "HOME", "USERPROFILE", "USER", "USERNAME", "LANG", "LC_ALL", "LC_CTYPE", "LC_MESSAGES", "TZ", "TERM", "TMPDIR", "TEMP", "SystemRoot",
           "DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "PULSE_SERVER", "DBUS_SESSION_BUS_ADDRESS")
_FOLDERS = ("CPT_CONFIG_DIR", "CPT_STATE_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS")
_SESSION_VARS = ("CPT_SESSION", "CPT_RUN", "CPT_ROOT", "CPT_ROLE", "CPT_AGENT_HOME")

# The variables a cpt call keeps (the rest is cleared).
KEPT = _BASICS + _FOLDERS + _SESSION_VARS

# The most of an answer read by default, and of cpt's diagnostics.
MAX_ANSWER = 16 << 20
MAX_DIAGNOSTICS = 64 * 1024


class CptError(Exception):
    """What went wrong: `kind` is cpt's, or `spawn` / `protocol` for this side."""

    def __init__(self, kind, message):
        super().__init__(f"{message} ({kind})")
        self.kind = kind
        self.message = message


class Answer:
    """An answer, and whether cpt said it held (exit 0) or not (exit 1, no cpt.error/1)."""

    def __init__(self, value, held):
        self.value = value
        self.held = held

    def __repr__(self):
        return f"Answer(held={self.held}, value={self.value!r})"


def kept_env():
    """The variables a program started for cpt's sake keeps (cpt's own folders, the user's
    basics), as they are in this process."""
    return {k: os.environ[k] for k in _BASICS + _FOLDERS if k in os.environ}


class Cpt:
    """The cpt binary (an absolute path), the folder it runs in, and variables given over
    this process's (e.g. CPT_CONFIG_DIR)."""

    def __init__(self, exe, cwd=None, env=None):
        if not isinstance(exe, str) or not os.path.isabs(exe):
            raise CptError("usage", f"the cpt executable is an absolute path, not {exe!r}")
        self.exe = exe
        self.cwd = cwd
        self.vars = dict(env or {})

    def environment(self):
        """The environment of a cpt call: KEPT from this process, then this client's own."""
        e = {k: os.environ[k] for k in KEPT if k in os.environ}
        e.update(self.vars)
        return e

    def call(self, args, schema, max_bytes=MAX_ANSWER):
        """Run `cpt <args>` with no input; its answer must be `schema`."""
        return self._run(args, None, schema, max_bytes)

    def send(self, args, request, schema, max_bytes=MAX_ANSWER):
        """Run `cpt <args>` with `request` (JSON) on its standard input."""
        return self._run(args, json.dumps(request, ensure_ascii=False).encode("utf-8"), schema, max_bytes)

    def settings(self, ext):
        """Program `ext`'s settings, as the person wrote them in <config>/ext/<ext>.toml."""
        return self.call(["settings", ext], "cpt.settings/1").value

    def _run(self, args, stdin, schema, max_bytes):
        try:
            p = subprocess.Popen([self.exe] + [str(a) for a in args], cwd=self.cwd, env=self.environment(),
                                 stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        except OSError as e:
            raise CptError("spawn", f"{self.exe}: {e}") from None
        kept = []

        def diagnostics():
            kept.append(p.stderr.read(MAX_DIAGNOSTICS))
            while p.stderr.read(1 << 16):
                pass

        def request():
            try:
                p.stdin.write(stdin)
            except OSError:
                pass
            finally:
                try:
                    p.stdin.close()
                except OSError:
                    pass

        helpers = [threading.Thread(target=diagnostics, daemon=True)]
        if stdin is not None:
            helpers.append(threading.Thread(target=request, daemon=True))
        for t in helpers:
            t.start()
        out = p.stdout.read(max_bytes + 1)
        if len(out) > max_bytes:
            p.kill()
        p.stdout.close()
        code = p.wait()
        for t in helpers:
            t.join()
        p.stderr.close()
        if len(out) > max_bytes:
            raise CptError("protocol", f"cpt's answer is more than {max_bytes} bytes")
        return finish(code, out, b"".join(kept), schema)


def finish(code, stdout, stderr, schema):
    """cpt's exit code and output as an Answer, or a CptError."""
    if code != 0:
        # A refusal exits 1, an error 2; both say so in cpt.error/1. An exit 1 without it is
        # an answer that did not hold.
        text = stderr.decode("utf-8", "replace")
        for line in reversed(text.splitlines()):
            try:
                v = json.loads(line)
            except ValueError:
                continue
            if isinstance(v, dict) and v.get("schema") == "cpt.error/1":
                kind = v.get("kind") if isinstance(v.get("kind"), str) else "error"
                message = v.get("error") if isinstance(v.get("error"), str) else ""
                raise CptError(kind, message.strip())
        if code != 1 or not stdout:
            raise CptError("error", f"cpt exited {code}: {text.strip()}")
    try:
        value = json.loads(stdout)
    except ValueError as e:
        raise CptError("protocol", f"cpt's answer is not JSON: {e}") from None
    got = value.get("schema") if isinstance(value, dict) else None
    if got != schema:
        raise CptError("protocol", f"expected {schema}, cpt answered {json.dumps(got)}")
    return Answer(value, code == 0)


def fail(message, kind="error"):
    """An error: one cpt.error/1 line on stderr, exit 2. A kind cpt.error/1 does not know
    (this side's `spawn`, `protocol`) is written as `error`."""
    if kind not in KINDS:
        kind = "error"
    sys.stderr.write(json.dumps({"schema": "cpt.error/1", "kind": kind, "error": str(message)}, ensure_ascii=False) + "\n")
    sys.stderr.flush()
    sys.exit(ERROR)


def run(main, *args):
    """Run a program's `main`: what it returns is the exit code. A CptError it did not catch
    is an error with cpt's kind; anything else it did not expect is an error too (exit 2,
    cpt.error/1), never a finding and never a traceback."""
    try:
        code = main(*args)
    except (SystemExit, KeyboardInterrupt):
        raise
    except CptError as e:
        fail(f"cpt: {e.message}", e.kind)
    except Exception as e:  # noqa: BLE001 - the last guard: an error, not a traceback
        fail(f"unexpected {type(e).__name__}: {e}")
    sys.exit(code or DONE)
