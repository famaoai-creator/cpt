"""Bounded stdio MCP transport for an explicitly configured external CPT grant.

The caller chooses a trusted absolute CPT binary and a private grant-file reference.
The transport never reads or returns the token and uses only the read profile.
CPT checks the grant and caller itself; this client is not an authority.
"""

from contextlib import contextmanager
import json
import os
import queue
import subprocess
import threading
import time

from cpt_client import Cpt, CptError
from cpt_connector import MAX_LINE, PROTOCOL


class Unavailable(Exception):
    """The connection or response was unavailable, with no raw diagnostics."""


def require(condition):
    if not condition:
        raise Unavailable()


class ExternalMcp:
    """One pinned-scope MCP process, one deadline, bounded lines; never reads grant bytes."""
    def __init__(self, executable, grant_file, timeout=12):
        require(os.path.isabs(grant_file))
        self.timeout = timeout
        # The client's kept variables hold the session's, so CPT itself refuses a session;
        # any other grant of this process is not among them.
        env = Cpt(executable, env={"CPT_EXTERNAL_GRANT_FILE": grant_file}).environment()
        self.process = subprocess.Popen([executable, "mcp", "--external", "--profile", "read"],
                                        env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.deadline = time.monotonic() + self.timeout
        self.inbox = queue.Queue(maxsize=1)
        self.seq = 0
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def _read(self):
        # Only this thread reads stdout, so it also closes it: never under a pending read.
        with self.process.stdout as stdout:
            while True:
                try:
                    data = stdout.readline(MAX_LINE + 1)
                    if not data or len(data) > MAX_LINE:
                        data = None
                except OSError:
                    data = None
                try:
                    self.inbox.put(data, timeout=self.timeout)
                except queue.Full:
                    return
                if data is None:
                    return

    def close(self):
        try:
            self.process.stdin.close()
        except OSError:
            pass
        try:
            self.process.wait(timeout=0.5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=2)

    def send(self, message):
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **message}).encode() + b"\n")
        self.process.stdin.flush()

    def rpc(self, method, params):
        self.seq += 1
        self.send({"id": self.seq, "method": method, "params": params})
        # These read-only CPT calls do not stream results. Bound unexpected notifications too.
        for _ in range(32):
            remaining = self.deadline - time.monotonic()
            require(remaining > 0)
            raw = self.inbox.get(timeout=remaining)
            require(raw is not None)
            msg = json.loads(raw)
            require(isinstance(msg, dict))
            if msg.get("id") is None:
                continue
            require(msg["id"] == self.seq and "result" in msg and "error" not in msg)
            return msg["result"]
        raise Unavailable()

    def call(self, name, params):
        result = self.rpc("tools/call", {"name": name, "arguments": params})
        require(result.get("isError") is False)
        content = result["content"]
        require(isinstance(content, list) and len(content) == 1 and content[0]["type"] == "text")
        data = json.loads(content[0]["text"])
        require(isinstance(data, dict))
        return data

    def start(self):
        self.rpc("initialize", {"protocolVersion": PROTOCOL, "capabilities": {},
                                "clientInfo": {"name": "cpt-external-read-client", "version": "0.1"}})
        self.send({"method": "notifications/initialized"})


@contextmanager
def connected(executable, grant_file, timeout=12):
    try:
        client = ExternalMcp(executable, grant_file, timeout)
        try:
            client.start()
            yield client
        finally:
            client.close()
    except (CptError, OSError, ValueError, KeyError, TypeError, AttributeError, queue.Empty,
            subprocess.SubprocessError, RecursionError):
        raise Unavailable() from None
