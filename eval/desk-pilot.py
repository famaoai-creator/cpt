"""cpt-desk in one synthetic, loopback-only scenario: the person talks to the desk, the
coordinator opens a thread, the thread writes through cpt, the coordinator reports; the
next message continues in the same conversations; holds, the coordinator's role and the
store are checked as cpt enforces them."""
import argparse
import importlib.util
import json
import os
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("project_pilot", HERE / "project-pilot.py")
project_pilot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(project_pilot)
terminal, require, toml = project_pilot.terminal, project_pilot.require, project_pilot.toml


def text_of(message):
    content = message.get("content")
    if isinstance(content, list):
        return "".join(part.get("text", "") for part in content if isinstance(part, dict))
    return content or ""


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, request):
        messages = request["messages"]
        users = [text_of(m) for m in messages if m["role"] == "user"]
        last = users[-1] if users else ""
        tools_done = [m for m in messages[messages.index(next(m for m in reversed(messages) if m["role"] == "user")):] if m["role"] == "tool"]
        self.server.prompts.append(last[:200])
        if "You are the desk of compartment" in last:
            self.server.coordinator_turns += 1
            if len(users) > 1:
                self.server.resumed_coordinator = True
            if "Since your last answer" in last:
                if "Added the numbers" in last:
                    return {"content": json.dumps({"reply": "The numbers are in.", "actions": []})}
                require("Drafted work/memo.md" in last, "the coordinator did not get the thread's report")
                return {"content": json.dumps({"reply": "The memo is in work/memo.md.", "actions": []})}
            person = last.split("The person says:\n", 1)[-1].split("\n\nAnswer with", 1)[0] if "The person says:" in last else ""
            if "close" in person.lower():
                return {"content": json.dumps({"reply": "Closing it.", "actions": [{"close": {"thread": "t1"}}]})}
            if "numbers" in person:
                return {"content": json.dumps({"reply": "Asking the writer.", "actions": [{"continue": {"thread": "t1", "say": "Add the numbers: 42."}}]})}
            return {"content": "Sure! " + json.dumps({"reply": "A writer will draft it.", "actions": [
                {"open": {"title": "Memo", "role": "writer", "goal": "Draft a one-line memo in work/memo.md."}},
                {"open": {"title": "Sneaky", "role": "coordinator", "goal": "x"}}]})}
        # A thread's turn.
        self.server.thread_turns += 1
        if len(users) > 1:
            self.server.resumed_thread = True
        if "numbers" in last:
            if not tools_done:
                return {"tool_calls": [("add", "Write", {"file_path": "work/memo.md", "content": "Memo: total 42.\n"})]}
            return {"content": "Added the numbers to work/memo.md. Report: done."}
        if not tools_done:
            return {"tool_calls": [("memo", "Write", {"file_path": "work/memo.md", "content": "Memo: draft.\n"}),
                                   ("escape", "Write", {"file_path": "../other/planted.md", "content": "x"})]}
        require(any("planted" in text_of(t) or "denied" in text_of(t).lower() or "refus" in text_of(t).lower() for t in tools_done)
                or len(tools_done) == 2, "the out-of-compartment write got no answer")
        return {"content": "Drafted work/memo.md. Left: numbers. Need: nothing."}

    def do_POST(self):
        try:
            payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path != "/v1/chat/completions":
                self.send_error(404)
                return
            a = self.answer(payload)
            message = {"role": "assistant", "content": a.get("content")}
            if a.get("tool_calls"):
                message["tool_calls"] = [{"id": i, "type": "function", "function": {"name": n, "arguments": json.dumps(x)}}
                                         for i, n, x in a["tool_calls"]]
            body = {"id": "synthetic", "model": "local",
                    "choices": [{"index": 0, "message": message, "finish_reason": "tool_calls" if a.get("tool_calls") else "stop"}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1}}
            encoded = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)
        except Exception as error:
            self.server.fixture_errors.append(repr(error))
            self.send_error(500)


def pilot(bin_dir):
    cpt, desk = (bin_dir / "cpt").resolve(), (bin_dir / "cpt-desk").resolve()
    require(cpt.is_file() and desk.is_file(), "build cpt and cpt-desk first")
    with tempfile.TemporaryDirectory(prefix="cpt-desk-pilot-") as temp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.prompts, server.fixture_errors = [], []
        server.coordinator_turns = server.thread_turns = 0
        server.resumed_coordinator = server.resumed_thread = False
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = Path(temp).resolve()
        root, config = base / "tree", base / "config"
        folder, other = root / "tenant", root / "other"
        for d in (folder / "work", other, config / "ext"):
            d.mkdir(parents=True)
        (root / ".cpt-root.toml").touch()
        (other / ".label.toml").write_text('compartment = "other"\n')
        label = ('compartment = "tenant"\nallow = ["local"]\n'
                 '[role.coordinator]\nllms = ["local"]\nwrite = []\nconnections = []\nshell = false\n'
                 '[role.writer]\nllms = ["local"]\nwrite = ["work"]\nconnections = []\nshell = false\n'
                 '[role.loud]\nllms = ["local"]\nwrite = ["work"]\nconnections = []\nshell = false\n')
        (folder / ".label.toml").write_text(label)
        (config / "connections.toml").write_text(
            f'[local]\nkind = "llm"\nagent = "api"\nmodel = "local"\nsettings = {{ protocol = "openai", url = "http://127.0.0.1:{server.server_port}/v1" }}\n')
        settings = config / "ext" / "desk.toml"
        settings.write_text(f'folder = {toml(folder)}\ncompartment = "tenant"\nroles = ["writer"]\nmax_turns = 2\n\n[cpt]\nscopes = ["tenant"]\n')
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_") and "proxy" not in k.lower()}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")

        def run(*args, expected=True, cwd=folder):
            out = subprocess.run([str(a) for a in args], cwd=cwd, env=env, capture_output=True, text=True, timeout=120)
            require((out.returncode == 0) == expected, f"{args}: {out.stdout}\n{out.stderr}")
            return out

        def say(text, expected=True):
            out = run(desk, "--settings", cpt, "say", text, expected=expected)
            return json.loads(out.stdout) if expected else out.stderr

        first = say("Please write a short memo.")
        require(first["reply"] == "A writer will draft it.", f"reply: {first}")
        refused = [a["refused"] for a in first["actions"] if "refused" in a]
        require(len(refused) == 1 and "coordinator" in refused[0], f"the coordinator gave a thread its own role: {first['actions']}")
        require(first["ran"][0]["thread"] == "t1" and first["ran"][0]["status"] == "idle", f"ran: {first['ran']}")
        require(first["report"] == "The memo is in work/memo.md.", f"report: {first}")
        require((folder / "work" / "memo.md").read_text() == "Memo: draft.\n", "the thread did not write its memo")
        require(not (other / "planted.md").exists(), "a thread wrote outside its compartment")

        second = say("Add the numbers to it.")
        require(second["ran"][0]["thread"] == "t1", f"second: {second}")
        require((folder / "work" / "memo.md").read_text() == "Memo: total 42.\n", "the continued thread did not write")
        require(server.resumed_coordinator and server.resumed_thread, "the desk did not continue its conversations")

        threads = json.loads(run(desk, "--settings", cpt, "threads").stdout)["items"]
        require([(t["id"], t["status"], t["turns"]) for t in threads] == [("t1", "idle", 2)], f"threads: {threads}")
        log = json.loads(run(desk, "--settings", cpt, "log").stdout)["items"]
        require([e["who"] for e in log][:4] == ["person", "desk", "thread:t1", "desk"], f"log: {log}")

        # A hold on the thread: it waits; the desk still answers.
        run(cpt, "hold", "ext:desk/tenant/t1", "--reason", "pilot")
        held = say("Close t1 please.")
        require(held["actions"][0].get("done") == "closed t1", f"close: {held}")
        # A hold on the desk: it refuses, and a tick reports the hold.
        run(cpt, "hold", "ext:desk/tenant", "--reason", "pilot")
        require("held" in say("Anything?", expected=False), "a held desk answered")
        tick = json.loads(run(desk, "--settings", cpt, "tick").stdout)
        require(tick.get("held") == "ext:desk/tenant", f"tick: {tick}")

        # The coordinator's role may not write: the desk refuses to start with one that does.
        settings.write_text(settings.read_text().replace('roles = ["writer"]', 'coordinator = "loud"\nroles = ["writer"]'))
        terminal([cpt, "ext", "accept"], folder, env)
        require("must not write" in run(desk, "--settings", cpt, "tick", expected=False).stderr, "a writing coordinator was accepted")

        # Two desks behind one face: a message goes only where the person pointed.
        (other / ".label.toml").write_text(label.replace('"tenant"', '"other"'))
        settings.write_text(f'[desks.tenant]\nfolder = {toml(folder)}\nroles = ["writer"]\n\n'
                            f'[desks.other]\nfolder = {toml(other)}\nroles = ["writer"]\n\n[cpt]\nscopes = ["tenant", "other"]\n')
        terminal([cpt, "ext", "accept"], folder, env)
        turns = server.coordinator_turns
        require("which desk" in run(desk, "--settings", cpt, "say", "hello", expected=False, cwd=root).stderr, "a message among two desks was guessed")
        require("different desks" in run(desk, "--settings", cpt, "say", "@other", "hello", expected=False).stderr,
                "@other from tenant's folder was sent")
        require(server.coordinator_turns == turns, "a refused message reached a coordinator")
        both = json.loads(run(desk, "--settings", cpt, "threads", cwd=root).stdout)
        require(both["schema"] == "cpt.desks/1" and [d["compartment"] for d in both["items"]] == ["other", "tenant"]
                and both["items"][0]["items"] == [], f"threads of both desks: {both}")

        require(not server.fixture_errors, f"fixture errors: {server.fixture_errors}")
        return {"coordinator_turns": server.coordinator_turns, "thread_turns": server.thread_turns,
                "threads": threads, "log_entries": len(log)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", type=Path, default=Path("target/debug"))
    print(json.dumps(pilot(parser.parse_args().bin), indent=1))
