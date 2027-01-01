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
    `not_found`, ...) and message, taken from the `cpt.error/1` line on stderr; `spawn`,
    `protocol` and `timeout` are this side's (cpt could not be run; its answer was not the
    one asked for; it did not finish in the caller's time).

And the conventions of a program that runs beside cpt (a kit's `bin/`): exit 0 done, 1 found
something (findings, warnings), 2 an error; an error is one `cpt.error/1` line on stderr
(`fail`) and stdout carries only the answer; `run(main)` turns anything unexpected into such
an error, never a traceback. The files it is given are read by `read_text`, `load_record`
(a JSON record of a schema) and `load_def` (a definition, as `cpt def show` prints it).

The canonical file is crates/cpt-client/python/cpt_client.py. A kit carries a copy in its
bin/ (installed with its programs); tests/python_client.rs checks every copy is this file.
"""

import json
import math
import os
import select
import subprocess
import sys
import threading
import time

__all__ = ["Cpt", "Answer", "CptError", "KEPT", "kept_env", "DONE", "FOUND", "ERROR", "KINDS", "fail", "run", "read_text", "load_record", "load_def"]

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

# The most of a record a program reads from a file by default, and of a definition: cpt def
# show's JSON carries the definition's text (at most 256 KiB) and its content.
MAX_RECORD = 4 * 1024 * 1024
MAX_DEF = 1024 * 1024


class CptError(Exception):
    """What went wrong: `kind` is cpt's, or `spawn` / `protocol` / `timeout` for this side."""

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

    def call(self, args, schema, max_bytes=MAX_ANSWER, timeout=None):
        """Run `cpt <args>` with no input; its answer must be `schema`.

        `timeout` is a positive number of seconds for the whole exchange, or None (the
        default) to wait as long as cpt runs. A timeout kills the cpt process.
        """
        return self._run(args, None, schema, max_bytes, timeout)

    def send(self, args, request, schema, max_bytes=MAX_ANSWER, timeout=None):
        """Run `cpt <args>` with `request` (JSON) on its standard input, as `call`."""
        return self._run(args, json.dumps(request, ensure_ascii=False).encode("utf-8"), schema, max_bytes, timeout)

    def settings(self, ext):
        """Program `ext`'s settings, as the person wrote them in <config>/ext/<ext>.toml."""
        return self.call(["settings", ext], "cpt.settings/1").value

    def use(self, ext, name, compartment, contract, request, within, max_bytes=MAX_ANSWER):
        """Ask the program of another extension that the person let `ext` use as `name`
        ([cpt.uses.<name>] of <config>/ext/<ext>.toml) for `request`, by `contract`, in at
        most `within` seconds. cpt settles which program, and runs what the person pinned.

        The Answer's value is the program's, of that contract and compartment. Not `held`:
        nothing was run, and the value says why (`state`, `message`), and with `quiet` that
        it is only not there. A required use without a program is a CptError."""
        args = ["ext", "call", ext, name, "--compartment", compartment, "--contract", contract, "--within", within, "--max-answer", max_bytes]
        # cpt stops the program at `within`; the rest is its own work before and after.
        a = self.send(args, request, "cpt.ext-call/1", max_bytes + (1 << 16), within + 60)
        return Answer(a.value["answer"], True) if a.held else a

    def _run(self, args, stdin, schema, max_bytes, timeout=None):
        if timeout is not None and (isinstance(timeout, bool) or not isinstance(timeout, (int, float)) or not math.isfinite(timeout) or timeout <= 0):
            raise CptError("usage", "timeout must be a positive number of seconds")
        try:
            p = subprocess.Popen([self.exe] + [str(a) for a in args], cwd=self.cwd, env=self.environment(),
                                 stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        except OSError as e:
            raise CptError("spawn", f"{self.exe}: {e}") from None
        kept = bytearray()
        out, out_overflow = [], []
        deadline = None if timeout is None else time.monotonic() + timeout
        stop = threading.Event()

        def read_pipe(pipe, chunk):
            """Read `pipe` in a daemon thread; on Unix, poll so `stop` can end the read."""
            fd = pipe.fileno()
            polling = os.name == "posix"
            if polling:
                os.set_blocking(fd, False)
            try:
                while not stop.is_set():
                    if polling:
                        try:
                            ready = select.select([fd], [], [], 0.05)[0]
                        except (OSError, ValueError):
                            break
                        if not ready:
                            continue
                        try:
                            data = os.read(fd, 1 << 16)
                        except BlockingIOError:
                            continue
                        except (OSError, ValueError):
                            break
                    else:
                        try:
                            data = pipe.read1(1 << 16)
                        except (OSError, ValueError):
                            break
                    if not data or not chunk(data):
                        break
            finally:
                try:
                    pipe.close()
                except (OSError, ValueError):
                    pass

        def output():
            total = 0

            def chunk(data):
                nonlocal total
                room = max_bytes + 1 - total
                total += len(data)
                if room > 0:
                    out.append(data[:room])
                if total > max_bytes:
                    out_overflow.append(True)
                    try:
                        p.kill()
                    except OSError:
                        pass
                    return False
                return True

            read_pipe(p.stdout, chunk)

        def diagnostics():
            def chunk(data):
                room = MAX_DIAGNOSTICS - len(kept)
                if room > 0:
                    kept.extend(data[:room])
                return True

            read_pipe(p.stderr, chunk)

        def request():
            try:
                p.stdin.write(stdin)
            except (OSError, ValueError):
                pass
            finally:
                try:
                    p.stdin.close()
                except (OSError, ValueError):
                    pass

        helpers = [threading.Thread(target=output, daemon=True), threading.Thread(target=diagnostics, daemon=True)]
        if stdin is not None:
            helpers.append(threading.Thread(target=request, daemon=True))
        for t in helpers:
            t.start()
        timed_out = False
        try:
            code = p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            p.kill()
            stop.set()
            code = p.wait()
        for t in helpers:
            if timeout is None:
                t.join()
            else:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    timed_out = True
                    break
                t.join(remaining)
                if t.is_alive():
                    timed_out = True
        if timed_out:
            stop.set()
            raise CptError("timeout", f"cpt did not finish within {timeout} seconds")
        data = b"".join(out)
        if out_overflow or len(data) > max_bytes:
            raise CptError("protocol", f"cpt's answer is more than {max_bytes} bytes")
        return finish(code, data, bytes(kept), schema)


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
    (this side's `spawn`, `protocol`, `timeout`) is written as `error`."""
    if kind not in KINDS:
        kind = "error"
    sys.stderr.write(json.dumps({"schema": "cpt.error/1", "kind": kind, "error": str(message)}, ensure_ascii=False) + "\n")
    sys.stderr.flush()
    sys.exit(ERROR)


def read_text(path, limit, what):
    """The text of file `path` (UTF-8, at most `limit` bytes); else an error naming `what`."""
    try:
        with open(path, "rb") as f:
            raw = f.read(limit + 1)
    except OSError as e:
        fail(f"{path}: {e}")
    if len(raw) > limit:
        fail(f"{path}: {what} is at most {limit // 1024} KiB")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"{path}: {what} is not UTF-8 ({e.reason} at byte {e.start})")


def load_record(path, want, limit=MAX_RECORD, hint=""):
    """The JSON object in file `path` whose `schema` is `want`; else an error (`hint` says
    where such a record comes from)."""
    text = read_text(path, limit, f"a {want} record")
    try:
        doc = json.loads(text)
    except (ValueError, RecursionError) as e:
        fail(f"{path}: not JSON ({e}); expected a {want} record{hint}")
    if not isinstance(doc, dict) or doc.get("schema") != want:
        fail(f"{path}: expected a {want} record{hint}")
    return doc


def load_def(path, want, compartment=None):
    """The content of the definition of type `want` (e.g. cpt.minutes-format/1) in file
    `path`, which holds `cpt def show`'s answer (cpt.def-show/1), of `compartment` where
    given. The definition's TOML file is not read directly: a program uses what cpt checked."""
    how = f" (cpt def show <c> {want} <name> > file)"
    shown = load_record(path, "cpt.def-show/1", MAX_DEF, how)
    if compartment is not None and shown.get("compartment") != compartment:
        fail(f"{path}: the definition is compartment {shown.get('compartment')!r}'s, not {compartment!r}'s")
    content = shown.get("content")
    if not isinstance(content, dict) or content.get("schema") != want:
        fail(f"{path}: expected a {want} definition{how}")
    return content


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
