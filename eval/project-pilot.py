"""Exercise the six project CLIs in one synthetic, loopback-only scenario."""
import argparse
import errno
import hashlib
import json
import os
import pty
import select
import signal
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


SOURCE = "Synthetic procurement total: 42"
NOTE = "Report the synthetic figure with its unit: yen."
SECRET = "OTHER-COMPARTMENT-CANARY"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def toml(value):
    return json.dumps(str(value), ensure_ascii=False)


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def tool(self, call_id, name, arguments):
        return {
            "id": call_id,
            "type": "function",
            "function": {"name": name, "arguments": json.dumps(arguments)},
        }

    def model(self, request):
        self.server.model_requests += 1
        results = {
            row["tool_call_id"]: row["content"]
            for row in request["messages"]
            if row["role"] == "tool"
        }
        if not results:
            calls = [
                self.tool("source", "Read", {"file_path": "work/extracted.txt"}),
                self.tool("note", "Read", {"file_path": "knowledge/reporting.md"}),
                self.tool("foreign", "Read", {"file_path": "../other/secret.md"}),
            ]
        elif "report" not in results:
            observed = json.dumps(results)
            require(SOURCE in observed and NOTE in observed, "CPT did not provide the authorized inputs")
            require("foreign" in results and SECRET not in observed,
                    "CPT did not return a safe response to the out-of-scope read")
            self.server.inputs_verified = True
            amount = SOURCE.rsplit(" ", 1)[1]
            unit = NOTE.split()[-1].rstrip(".")
            calls = [self.tool("report", "Write", {
                "file_path": "work/report.txt", "content": f"Total: {amount} {unit}\n"
            })]
        else:
            calls = []
        message = {"role": "assistant", "content": None if calls else "complete"}
        if calls:
            message["tool_calls"] = calls
        return {
            "id": "synthetic-model", "model": "local",
            "choices": [{"index": 0, "message": message,
                         "finish_reason": "tool_calls" if calls else "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1},
        }

    def do_POST(self):
        try:
            payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path == "/v1/chat/completions":
                response = self.model(payload)
            elif self.path == "/channel" and payload.get("op") == "send":
                self.server.deliveries.append(payload)
                response = {"id": "pilot-receipt"}
            else:
                self.send_error(404)
                return
            encoded = json.dumps(response).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)
        except Exception as error:
            self.server.fixture_errors.append(str(error))
            self.send_error(500)


def terminal(command, cwd, env, replies=(), expected=True):
    """Drive CPT's actual terminal entry points with synthetic operator input."""
    args = list(map(str, command))
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(args[0], args, env)
    transcript = b""
    deadline = time.monotonic() + 20
    finished = False
    try:
        waiting = list(replies)
        while True:
            remaining = deadline - time.monotonic()
            require(remaining > 0 and select.select([fd], [], [], remaining)[0],
                    f"terminal command timed out: {transcript.decode(errors='replace')}")
            try:
                chunk = os.read(fd, 8192)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                chunk = b""
            if not chunk:
                break
            transcript += chunk
            if waiting and waiting[0][0] in transcript:
                _, reply = waiting.pop(0)
                os.write(fd, (reply + "\n").encode())
        while time.monotonic() < deadline:
            reaped, status = os.waitpid(pid, os.WNOHANG)
            if reaped:
                finished = True
                break
            time.sleep(0.02)
        require(finished, "terminal command did not exit")
        require(not waiting and (status == 0) == expected, transcript.decode(errors="replace"))
    finally:
        os.close(fd)
        if not finished:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


def pilot(bin_dir):
    def binary(name):
        path = (bin_dir / name).resolve()
        require(path.is_file(), f"build workspace binaries first: {path}")
        return path

    cpt, workflow, control, operator, documents, knowledge, connections = [
        binary(name) for name in (
            "cpt", "cpt-workflow", "cpt-control", "cpt-operator",
            "cpt-documents", "cpt-knowledge", "cpt-connections",
        )
    ]
    with tempfile.TemporaryDirectory(prefix="cpt-pilot-") as temp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.model_requests = 0
        server.inputs_verified = False
        server.deliveries = []
        server.fixture_errors = []
        loop = threading.Thread(target=server.serve_forever, daemon=True)
        loop.start()
        try:
            base = Path(temp).resolve()
            root = base / "tree"
            folder = root / "tenant"
            other = root / "other"
            config = base / "config"
            for directory in (folder / "work", folder / "knowledge", other, config):
                directory.mkdir(parents=True)
            (root / ".cpt-root.toml").touch()
            (folder / "work" / "source.md").write_text(SOURCE + "\n")
            note = folder / "knowledge" / "reporting.md"
            note.write_text(NOTE + "\n")
            (other / ".label.toml").write_text('compartment = "other"\n')
            (other / "secret.md").write_text(SECRET)
            (folder / ".label.toml").write_text(
                'compartment = "tenant"\nallow = ["alternate", "local"]\n'
                '[role.writer]\nllms = ["alternate", "local"]\nwrite = ["work"]\nconnections = []\nshell = false\n'
                '[channel.results]\nkind = "program"\nbackend = "pilot"\nexact_review = true\nto = ["destination"]\n'
            )
            endpoint = f"http://127.0.0.1:{server.server_port}"
            (config / "connections.toml").write_text(
                '[local]\nkind = "llm"\nagent = "api"\nmodel = "local"\n'
                f'settings = {{ protocol = "openai", url = "{endpoint}/v1" }}\n'
                '[alternate]\nkind = "llm"\nagent = "api"\nmodel = "alternate"\n'
                f'settings = {{ protocol = "openai", url = "{endpoint}/unused" }}\n'
            )
            pin = hashlib.sha256(connections.read_bytes()).hexdigest()
            (config / "channels.toml").write_text(
                f'[backend.pilot]\ncommand = [{toml(connections)}, "backend", "{endpoint}/channel"]\nsha256 = "{pin}"\n'
            )
            (config / "gate.toml").write_text(f'command = [{toml(control)}, "gate"]\nstore = "control"\npoints = ["launch", "tool"]\n')
            ext = config / "ext"
            ext.mkdir()
            profiles = {
                "documents": {"folder": folder},
                "knowledge": {"folder": folder},
                "connections": {"folder": folder},
                "workflow": {"folder": folder},
                "control": {},
                "operator": {"workflow": workflow, "control": control, "folder": folder,
                             "managed_root": root,
                             "compartment": "tenant", "project": "pilot"},
            }
            for name, profile in profiles.items():
                (ext / f"{name}.toml").write_text(
                    "".join(f"{key} = {toml(value)}\n" for key, value in profile.items())
                    + ('\n[cpt]\nscopes = ["operator"]\n' if name == "control" else '\n[cpt]\nscopes = ["tenant"]\n')
                    + ('surface = true\n' if name == "operator" else "")
                )
            # Use isolated CPT and provider state. Clear proxy variables for the loopback test.
            env = {key: value for key, value in os.environ.items()
                   if not key.startswith("CPT_") and "proxy" not in key.lower()}
            env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
            timings = {}

            def call(*args, expected=True, measure=None, input_text=None):
                start = time.monotonic()
                out = subprocess.run(args, cwd=folder, env=env, capture_output=True, text=True, timeout=20, input=input_text)
                require((out.returncode == 0) == expected, f"{args}: {out.stdout}\n{out.stderr}")
                if not expected and args[-2:] == ("tick", "--live"):
                    require(out.stdout.strip(), f"tick did not report a result: {out.stderr}")
                if measure:
                    timings[measure] = round((time.monotonic() - start) * 1000, 1)
                return out.stdout.strip()

            artifact = json.loads(call(documents, "--settings", cpt, "work/source.md", "--into", "work/extracted.txt", measure="extract"))
            require(artifact["artifact"]["sha256"] == hashlib.sha256((SOURCE + "\n").encode()).hexdigest(),
                    "extracted artifact hash mismatch")
            search = json.loads(call(knowledge, "--settings", cpt, "search", "synthetic figure", measure="search"))
            require(len(search["matches"]) == 1, "expected one scoped reporting note")
            hit = search["matches"][0]
            work = json.loads(call(cpt, "work", "open", "--goal", "Use the extracted source and reporting note",
                                   "--artifact", "work/report.txt"))["work"]
            material = json.loads(call(knowledge, "--settings", cpt, "resolve", hit["compartment"], hit["note"], hit["sha256"], work))
            require(material["text"] == NOTE + "\n", "knowledge resolution mismatch")

            expiry = str(int(time.time()) + 600)
            call(control, "--settings", cpt, "init")
            call(control, "--settings", cpt, "project", "pilot", "tenant", "org", "tenant", root)
            call(control, "--settings", cpt, "charter", "pilot-charter", "pilot", "writer", "local", expiry, "1", "operator")
            call(operator, "--settings", cpt, "attach", work)
            plan = json.loads(call(operator, "--settings", cpt, "plan", work, "writer"))
            call(operator, "--settings", cpt, "run", work, expected=False)
            tick = [operator, "--settings", cpt, "tick"]
            waiting = json.loads(call(*tick, "--live"))
            require("action" not in waiting and any(item["next"] == "approval" for item in waiting["scanned"]),
                    "the tick did not leave unapproved work waiting")
            require(server.model_requests == 0, "model was called without project approval")
            receipt = json.loads(call(operator, "--settings", cpt, "approve", work, "pilot-charter", expiry))
            require(receipt["ref"] == plan["attempt"]["ref"], "approval did not bind to the plan")
            preview = json.loads(call(*tick))
            require(preview["action"]["work"] == work and server.model_requests == 0,
                    "preview did not identify the authorized work without launching it")
            gate_file = config / "gate.toml"
            gate_config = gate_file.read_text()
            gate_file.unlink()
            terminal([cpt, "ext", "accept"], folder, env)
            failed = json.loads(call(*tick, "--live", expected=False))
            require(failed["consecutive_failures"] == 1 and server.model_requests == 0,
                    "missing gate did not fail closed")
            gate_command = json.dumps([str(control), "gate"], separators=(",", ":"))
            gate_digest = hashlib.sha256(gate_command.encode()).hexdigest()
            call(cpt, "ask", "--role", "writer", "--ref", plan["attempt"]["ref"],
                 "--require-gate-sha256", gate_digest, "Synthetic gate test", expected=False)
            require(server.model_requests == 0, "the launch path allowed a missing required gate")
            gate_file.write_text(gate_config)
            terminal([cpt, "ext", "accept"], folder, env)
            delivered = json.loads(call(*tick, "--live", measure="authorized_run"))
            require(delivered["action"]["status"] == "delivered" and server.inputs_verified,
                    "the scheduled tick did not deliver from verified inputs")
            model_calls = server.model_requests
            repeated = json.loads(call(*tick, "--live"))
            require("action" not in repeated and server.model_requests == model_calls,
                    "restarting a tick launched a second attempt")
            health = json.loads(call(operator, "--settings", cpt, "tick-status"))["last"]
            require(health["status"] == "ok" and health["last_success_at"] > 0
                    and health["consecutive_failures"] == 0, "tick health did not recover")
            question = json.loads(call(workflow, "--settings", cpt, "request-review", work))
            repeated = json.loads(call(workflow, "--settings", cpt, "request-review", work))
            require(repeated == question, "retrying a review notice changed its identity")
            questions = json.loads(call(operator, "--settings", cpt, "questions"))["items"]
            require(any(item["id"] == question["question"] and not item["answerable"]
                        for item in questions), "the review reminder is not visible as information")
            question_input = json.dumps({"schema": "cpt.dialog/1", "op": "ask", "ext": "workflow",
                                         "scope": "tenant", "kind": "confirm", "prompt": "Record test answer?"})
            pending = json.loads(call(cpt, "dialog", input_text=question_input))
            call(operator, "--settings", cpt, "answer", pending["id"], "yes", expected=False)
            terminal([operator, "--settings", cpt, "answer", pending["id"], "yes"], folder, env)
            answer = json.loads(call(cpt, "dialog", input_text=json.dumps({
                "schema": "cpt.dialog/1", "op": "status", "ext": "workflow", "id": pending["id"]
            })))
            require(answer["value"] == "yes" and answer["answer"]["via"] == "ext:operator",
                    "the answer did not round-trip through the Operator surface")
            saved = json.loads(call(knowledge, "--settings", cpt, "compare-save",
                                    "reporting@1", "reporting@2", "0", "1"))
            stored = json.loads(call(knowledge, "--settings", cpt, "comparison",
                                     "tenant", saved["sha256"]))
            require(stored == saved["comparison"], "the saved comparison did not round-trip")
            terminal([operator, "--settings", cpt, "review", work], folder, env,
                     [(b"verdict [", "accept"), (b"note: ", "synthetic review")])
            # A program records the use: cpt's built-in rule passes it, without asking the person.
            used = json.loads(call(knowledge, "--settings", cpt, "used", work, "0", hit["compartment"], hit["note"], hit["sha256"]))
            require(used.get("attested_by") == "policy:default-knowledge-used (cpt (built-in))", f"the use was not recorded by cpt's built-in rule: {used}")
            draft = json.loads(call(connections, "--settings", cpt, "draft-work", "results", "destination", work, "0"))
            review = json.loads(call(connections, "--settings", cpt, "inspect", draft["envelope"]))
            start = time.monotonic()
            send = [connections, "--settings", cpt, "confirm", draft["envelope"], review["review_sha256"], review["expires_at"]]
            terminal(send, folder, env)
            timings["confirm_send"] = round((time.monotonic() - start) * 1000, 1)
            terminal(send, folder, env, expected=False)
            require(len(server.deliveries) == 1 and not server.fixture_errors, f"unexpected fixture effects: {server.fixture_errors}")
            posted = server.deliveries[0]
            require(posted["text"] == "Total: 42 yen\n" and posted["delivery_id"] == draft["envelope"],
                    "received content did not match the accepted artifact")
            log = [json.loads(line)["event"] for line in call(cpt, "audit", "show").splitlines()]
            sends = [row for row in log if row.get("event") == "sending"]
            uses = [row for row in log if row.get("event") == "knowledge-used"]
            require(len(sends) == len(uses) == 1 and sends[0]["artifact"]["work"] == work
                    and uses[0]["receipt"]["artifact"]["sha256"] == sends[0]["artifact"]["sha256"],
                    "accepted artifact, knowledge use and delivery did not join")
            require(any(row.get("allowed") is False and str(row.get("path", "")).endswith("/other/secret.md")
                        for row in log), "the audit log did not record the denied out-of-scope read")
            require(json.loads(call(cpt, "audit", "verify"))["ok"], "CPT audit verification failed")
            return {"schema": "cpt.project-pilot/1", "environment": "synthetic-loopback",
                    "work": work, "status": "accepted", "model_calls": server.model_requests,
                    "deliveries": len(server.deliveries), "knowledge_use_receipts": len(uses),
                    "timings_ms": timings}
        finally:
            server.shutdown()
            loop.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path, help="workspace binary directory, such as target/debug")
    print(json.dumps(pilot(parser.parse_args().bin_dir), indent=2))
