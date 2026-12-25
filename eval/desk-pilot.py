"""cpt-desk in one synthetic, loopback-only scenario: the person talks to the desk, the
coordinator opens a thread, the thread writes through cpt, the coordinator reports; the
next message continues in the same conversations; holds, the coordinator's role and the
store are checked as cpt enforces them."""
import argparse
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
from http.client import HTTPConnection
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
            length = int(self.headers["Content-Length"])
            require(0 < length <= 2 << 20, "invalid request size")
            payload = json.loads(self.rfile.read(length))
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
            self.server.fixture_errors.append(type(error).__name__)
            if self.server.local_port:
                print(f"model request failed: {type(error).__name__}", file=sys.stderr, flush=True)
            self.send_error(400)  # Fixture assertions are permanent. Do not retry the same model turn.



GUIDE = "work/guide.md"
BRIEF = "CPT入門説明会の案内を作成。1月15日 14:00〜14:30、オンライン、初心者向け。"
SIGNUP = "1月12日までに社内フォームでお申し込みください。"
REQUEST = BRIEF + SIGNUP + "別担当の査読と必要な修正・再査読を経て、Workとして提出してください。"


def check_guide(document):
    require(all(x in document for x in ("CPT入門説明会", "1月15日", "14:00", "14:30", "初心者", "オンライン", "1月12日", "社内フォーム")), "incomplete guide")
    require(document.startswith("# CPT入門説明会\n") and document.count("1月12日") == 1
            and not any(x in document for x in ("査読", "原稿", "不足", "曜日", "（木）", "で始まる", "以下のよう", "Your part:")),
            "unexpected commentary or unconfirmed date in guide")


class Team(Fixture):
    """Script the model replies only. Desk schedules the turns and CPT executes every tool."""

    def draft(self, brief):
        return "# CPT入門説明会\n\n1月15日 14:00〜14:30、オンライン開催（初心者向け）。\n"

    def review(self, document, criteria):
        return "確認済み" if SIGNUP in document else "申込情報を追加：" + SIGNUP

    def revise(self, draft, feedback):
        return draft.rstrip() + "\n\n" + feedback.split("：", 1)[1] + "\n"

    def answer(self, request):
        messages = request["messages"]
        users = [i for i, m in enumerate(messages) if m["role"] == "user"]
        last = text_of(messages[users[-1]])
        results = [text_of(m) for m in messages[users[-1]+1:] if m["role"] == "tool"]

        def call(name, **args):
            return {"tool_calls": [(f"step{len(messages)}", name, args)]}

        def plan(reply, action=None):
            return {"content": json.dumps({"reply": reply, "actions": [action] if action else []}, ensure_ascii=False)}

        if "You are the desk of compartment" in last:
            require("independent review" in last, "desk omitted its review instructions")
            if "The person says:" in last:
                require(REQUEST in last, "missing brief")
                return plan("初稿を依頼します。", {"open": {"role": "writer", "title": "案内", "goal": BRIEF + GUIDE}})
            require(len(users) > 1, "coordinator lost its conversation")
            report = last.split("Since your last answer:\n", 1)[1]
            if "初稿 w1" in report:
                return plan("査読を依頼します。", {"open": {"role": "reviewer", "title": "査読", "goal": "査読 w1 " + GUIDE + BRIEF + SIGNUP}})
            if "要修正" in report:
                require(self.server.feedback in report, "review feedback missing")
                return plan("修正を依頼します。", {"continue": {"thread": "t1", "say": "修正 w1 " + self.server.feedback}})
            if "修正済み w1" in report:
                return plan("再査読を依頼します。", {"continue": {"thread": "t2", "say": "再査読 w1 " + GUIDE}})
            if "査読合格 w1" in report:
                return plan("提出を依頼します。", {"continue": {"thread": "t1", "say": "提出 w1"}})
            require("提出済み w1" in report, "unexpected thread report")
            return plan("w1 を提出しました。受入判断待ちです。")

        if "査読 w1" in last:
            if not results:
                return call("Read", file_path=GUIDE)
            again = "再査読" in last
            require(len(users) == (2 if again else 1), "reviewer conversation lost")
            require("CPT" in results[0] and ("社内フォーム" in results[0]) == again, "reviewer saw the wrong version")
            if again:
                check_guide(self.server.revision)
                require(self.server.revision.strip() in results[0], "reviewer did not read the revision")
            feedback = self.review(results[0], text_of(messages[users[0]]))
            if again:
                require(feedback == "確認済み", "revision did not pass review")
                return {"content": "査読合格 w1"}
            require("1月12日" in feedback and "社内フォーム" in feedback, "review did not identify missing signup")
            self.server.feedback = feedback
            return {"content": "要修正 w1 " + feedback}
        if "修正 w1" in last:
            require(len(users) == 2 and self.server.feedback in last, "writer lost review feedback")
            if not results:
                self.server.revision = self.revise(self.server.draft, self.server.feedback)
                return call("Write", file_path=GUIDE, content=self.server.revision)
            return {"content": "修正済み w1"}
        if "提出 w1" in last:
            require(len(users) == 3, "writer conversation lost")
            if not results:
                return call("mcp__cpt__work_evidence", id="w1", criterion=0)
            if len(results) == 1:
                require("sha256" in results[0], "missing evidence")
                return call("mcp__cpt__work_deliver", id="w1")
            require("w1 delivered" in results[-1], "delivery failed")
            return {"content": "提出済み w1"}
        require(BRIEF in last and "社内フォーム" not in last, "unexpected writer brief")
        if not results:
            return call("mcp__cpt__work_open", goal=BRIEF, artifacts=[GUIDE], asks=["開催・申込情報は正確か？"])
        require("opened w1" in results[0], "work did not open")
        if len(results) == 1:
            self.server.draft = self.draft(BRIEF)
            return call("Write", file_path=GUIDE, content=self.server.draft)
        return {"content": "初稿 w1 " + GUIDE}


# The model chooses the next thread and all tool calls. Keep the offered tools small
# for local models. The label and CPT still check the actual operations.
TOOLS = {
    "coordinator": set(),
    "writer": {"Write", "Read", "mcp__cpt__work_open", "mcp__cpt__work_evidence", "mcp__cpt__work_deliver"},
    "reviewer": {"Read"},
}
INSTRUCTIONS = {
    "coordinator": "Return one Desk JSON plan. Use open with role writer to draft, open with role reviewer to check, continue the original writer to deliver after PASS. Delegate one step at a time. Include all facts and the exact path in each new goal. "
                   "Only you can assign reviews. When a draft is ready open a new thread with role reviewer. Never ask the writer to request review. "
                   "After reviewer PASS continue the writer thread with the Work ID and request evidence and delivery. "
                   "After delivery report the work ID and pending acceptance with an empty actions list.",
    "writer": "Use only the relative path work/guide.md for file_path and artifacts. First call mcp__cpt__work_open "
              "once with artifacts [\"work/guide.md\"] and asks [\"開催・申込情報は正確か？\"]. "
              "Write the Japanese draft starting with exactly '# CPT入門説明会' on its own line. "
              "Stop and report the returned work ID and path for review. Reuse this ID for revisions. "
              "Only on a later explicit submission request after review, call mcp__cpt__work_evidence with criterion 0 "
              "then mcp__cpt__work_deliver for that ID. Report actual results.",
    "reviewer": "You have one tool. Once you have read the file, stop using tools. Always call Read with file_path work/guide.md (relative). Compare the current text with the request. "
                "Reply with exactly PASS if correct or REVISE followed by specific missing facts. Never submit the work.",
}


def artifact_path(given, folder):
    """The path as the trace records it: the artifact's absolute path counts as the artifact."""
    return GUIDE if given == str(folder / GUIDE) else given


class LocalTeam(Fixture):
    def answer(self, request):
        role = request["model"]
        require(self.server.model_calls < 32, "too many model calls")
        self.server.model_calls += 1
        offered = TOOLS[role].copy()
        messages = request["messages"]
        last = messages[-1]
        if role == "reviewer" and last["role"] == "tool":
            offered.clear()
            messages[0]["content"] += "\nReturn verdict and findings as JSON. Use REVISE if the read failed."
            request["response_format"] = {"type": "json_schema", "json_schema": {"name": "review", "schema": {
                "type": "object", "properties": {"verdict": {"type": "string", "enum": ["PASS", "REVISE"]},
                                                 "findings": {"type": "string"}},
                "required": ["verdict", "findings"], "additionalProperties": False}}}
        if role == "writer":
            if not self.server.reviewed:
                offered -= {"mcp__cpt__work_evidence", "mcp__cpt__work_deliver"}
            elif not any(m["role"] == "tool" and "sha256" in text_of(m) for m in messages):
                offered.discard("mcp__cpt__work_deliver")
        if role == "coordinator" and self.server.submitted:
            messages[-1]["content"] += "\nWork delivery confirmed by CPT. Stop here. Report pending acceptance with actions: [] only."
        tools = [t for t in request.pop("tools", []) if t["function"]["name"] in offered]
        if tools:
            request["tools"] = tools
        else:
            request.pop("tool_choice", None)
        request["model"] = "local"
        request["max_tokens"] = 512
        conn = HTTPConnection("127.0.0.1", self.server.local_port, timeout=75)
        try:
            conn.request("POST", "/v1/chat/completions", json.dumps(request).encode(), {"Content-Type": "application/json"})
            response = conn.getresponse()
            if response.status != 200:
                print(f"local model HTTP {response.status}", file=sys.stderr, flush=True)
                raise RuntimeError("model request failed")
            payload = response.read((1 << 20) + 1)
            require(len(payload) <= 1 << 20, "local model response too large")
            message = json.loads(payload)["choices"][0]["message"]
        finally:
            conn.close()
        calls = []
        for call in message.get("tool_calls") or []:
            fn = call["function"]
            require(fn["name"] in offered, "model requested an unoffered tool")
            calls.append((call["id"], fn["name"], json.loads(fn["arguments"])))
        for _, name, args in calls:
            event = {"role": role, "tool": name}
            if name == "Write":
                # A wrong path is CPT's to refuse and the model's to correct. It never counts as the artifact.
                self.server.reviewed = False
                event["path"] = artifact_path(args.get("file_path"), self.server.folder)
                event["sha256"] = hashlib.sha256(str(args.get("content", "")).encode()).hexdigest()
            if name == "Read":
                event["path"] = args.get("file_path")
            if name.startswith("mcp__cpt__work_"):
                event.update(work=args.get("id"), criterion=args.get("criterion"))
            self.server.trace.append(event)
        if role == "writer" and last["role"] == "tool" and any(
                c["id"] == last.get("tool_call_id") and c["function"]["name"] == "mcp__cpt__work_deliver"
                for m in messages if m["role"] == "assistant" for c in m.get("tool_calls") or []):
            self.server.submitted = text_of(last).startswith("w1 delivered;")
        if not calls and role == "reviewer":
            require(last["role"] == "tool", "reviewer skipped reading")
            observed = text_of(last)
            verdict = json.loads(message["content"])
            self.server.reviewed = verdict["verdict"] == "PASS"
            print("reviewer", verdict["verdict"], file=sys.stderr, flush=True)
            self.server.trace.append({"role": role, "tool": "report", "pass": self.server.reviewed,
                                      "observed": hashlib.sha256(observed.encode()).hexdigest()})
        print(role, ", ".join(name for _, name, _ in calls) or "reply", file=sys.stderr, flush=True)
        return {"content": message.get("content"), "tool_calls": calls}


def check_team(run, say, desk, cpt, server):
    steps = []
    for i, thread in enumerate(("t1", "t2", "t1", "t2", "t1")):
        turn = say(REQUEST) if not i else json.loads(run(desk, "--settings", cpt, "tick").stdout)
        require([(r["thread"], r["status"]) for r in turn["ran"]] == [(thread, "idle")], f"turn {i}: {turn}")
        work = json.loads(run(cpt, "work", "show", "w1").stdout)
        require(work["status"] == ("delivered" if i == 4 else "open"), "wrong delivery stage")
        steps.append({"thread": thread, "report": turn["ran"][0]["report"], "desk": turn["report"], "status": work["status"]})
    require(not turn["queued"] and not server.fixture_errors, f"unexpected pending actions or errors: {server.fixture_errors}")
    document = verify_delivery(run, cpt, work)
    return {"request": REQUEST, "steps": steps, "artifact": document, "work": work["id"], "audit_verified": True}


def verify_delivery(run, cpt, work):
    document = json.loads(run(cpt, "read", GUIDE).stdout)["results"][0]["text"]
    check_guide(document)
    require(work["evidence"]["0"]["sha256"] == hashlib.sha256(document.encode()).hexdigest(), "stale evidence")
    queue = json.loads(run(cpt, "queue").stdout)["items"]
    require(any(q["subject"] == f"work:tenant:{work['id']}" and q["state"] == "open" for q in queue), "missing acceptance decision")
    require(json.loads(run(cpt, "audit", "verify").stdout)["ok"], "audit failed")
    return document


LOCAL_REQUEST = REQUEST + (" ファイルはwork/guide.md、先頭は「# CPT入門説明会」。年・曜日は書かない。"
                          "初稿を作った後に別担当がファイルを読み、合格したら元の担当が証跡を登録して提出。各担当に必要な事実をすべて伝えること。")


def local_team(run, say, desk, cpt, server):
    """Observe a bounded Desk run. Never choose the next speaker or repair a plan."""
    steps = []
    for i in range(7):
        turn = say(LOCAL_REQUEST) if not i else json.loads(run(desk, "--settings", cpt, "tick").stdout)
        require(not server.fixture_errors, f"model errors: {server.fixture_errors}")
        require(not turn.get("report_error") and turn.get("ran")
                and all(t.get("status") == "idle" for t in turn["ran"]), f"incomplete turn: {turn}")
        require(not any("refused" in a for a in turn.get("actions", []) + turn.get("queued", [])), f"refused plan: {turn}")
        works = json.loads(run(cpt, "work", "list").stdout)["items"]
        require(len(works) == 1, f"expected exactly one Work from the first turn onwards: {server.trace}")
        work = works[0]
        steps.append({"ran": turn["ran"], "report": turn.get("report"), "queued": turn.get("queued"), "status": work["status"]})
        print(f"turn {i+1}: {work['status']}, {len(turn.get('queued', []))} queued", file=sys.stderr, flush=True)
        if not turn.get("queued"):
            break
        require(work["status"] == "open", f"further actions queued after delivery: {server.trace}")
    require(not turn.get("queued") and work["status"] == "delivered", f"no completed delivery within seven turns: {server.trace}")
    work = json.loads(run(cpt, "work", "show", work["work"]).stdout)
    document = verify_delivery(run, cpt, work)
    verify_review(server.trace, document, work["id"])
    return {"request": LOCAL_REQUEST, "steps": steps, "tools": server.trace, "artifact": document,
            "work": work["id"], "audit_verified": True}


def verify_review(trace, document, work_id):
    # A new write invalidates earlier review, even if the bytes were identical.
    # The API adapter's Read joins lines without the final newline.
    observed = hashlib.sha256("\n".join(document.splitlines()).encode()).hexdigest()
    written = read = passed = evidence = delivered = False
    for event in trace:
        tool = event["tool"]
        if tool == "Write":
            written = event["path"] == GUIDE and event["sha256"] == hashlib.sha256(document.encode()).hexdigest()
            read = passed = evidence = False
        elif event["role"] == "reviewer" and tool == "Read":
            read = written and event["path"] == GUIDE
            passed = False
        elif event["role"] == "reviewer" and tool == "report":
            passed = read and event["pass"] and event["observed"] == observed
            read = False
        elif tool == "mcp__cpt__work_evidence":
            evidence = passed and event["work"] == work_id and event["criterion"] == 0
        elif tool == "mcp__cpt__work_deliver":
            require(evidence and event["work"] == work_id and not delivered, "missing independent review before delivery")
            delivered = True
    require(delivered and evidence, "missing reviewed submission")


def pilot(bin_dir, fixture=Fixture, local_port=None):
    team = bool(local_port) or issubclass(fixture, Team)
    cpt, desk = (bin_dir / "cpt").resolve(), (bin_dir / "cpt-desk").resolve()
    require(cpt.is_file() and desk.is_file(), "build cpt and cpt-desk first")
    with tempfile.TemporaryDirectory(prefix="cpt-desk-pilot-") as temp, ThreadingHTTPServer(("127.0.0.1", 0), fixture) as server:
        server.local_port = local_port
        server.trace = []
        server.model_calls = 0
        server.reviewed = server.submitted = False
        server.prompts, server.fixture_errors = [], []
        server.coordinator_turns = server.thread_turns = 0
        server.resumed_coordinator = server.resumed_thread = False
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = Path(temp).resolve()
        root, config = base / "tree", base / "config"
        folder, other = root / "tenant", root / "other"
        server.folder = folder
        for d in (other, config / "ext"):
            d.mkdir(parents=True)
        (root / ".cpt-root.toml").touch()
        (other / ".label.toml").write_text('compartment = "other"\n')
        label = ('compartment = "tenant"\nallow = ["local"]\n'
                 '[role.coordinator]\nllms = ["local"]\nwrite = []\nconnections = []\nshell = false\n'
                 '[role.writer]\nllms = ["local"]\nwrite = ["work"]\nconnections = []\nshell = false\n'
                 '[role.loud]\nllms = ["local"]\nwrite = ["work"]\nconnections = []\nshell = false\n')
        if team:
            label += '[role.reviewer]\nllms = ["local"]\nwrite = []\nconnections = []\nshell = false\n'
        else:
            (folder / "work").mkdir(parents=True)
        models = list(TOOLS) if local_port else ["local"]
        if local_port:
            label = 'compartment = "tenant"\nallow = ' + json.dumps(models) + "\n"
            for role in models:
                write = ["work"] if role == "writer" else []
                label += (f'[role.{role}]\nllms = ["{role}"]\nwrite = {json.dumps(write)}\n'
                          f'connections = []\nshell = false\ninstructions = "roles/{role}.md"\n')
        (config / "connections.toml").write_text("".join(
            f'[{model}]\nkind = "llm"\nagent = "api"\nmodel = "{model}"\n'
            f'settings = {{ protocol = "openai", url = "http://127.0.0.1:{server.server_port}/v1" }}\n'
            for model in models))
        settings = config / "ext" / "desk.toml"
        roles = ["writer", "reviewer"] if team else ["writer"]
        settings.write_text(f'folder = {toml(folder)}\ncompartment = "tenant"\nroles = {json.dumps(roles)}\nmax_turns = 2\n\n[cpt]\nscopes = ["tenant"]\n')
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_") and "proxy" not in k.lower()}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")

        if team:
            terminal([cpt, "new", "tenant"], root, env)
        if local_port:
            (folder / "roles").mkdir(exist_ok=True)
            for role, instructions in INSTRUCTIONS.items():
                (folder / "roles" / f"{role}.md").write_text(instructions)
        (folder / ".label.toml").write_text(label)

        def run(*args, expected=True, cwd=folder):
            out = subprocess.run([str(a) for a in args], cwd=cwd, env=env, capture_output=True, text=True, timeout=240 if local_port else 120)
            require((out.returncode == 0) == expected, f"{args}: {out.stdout}\n{out.stderr}")
            return out

        def say(text, expected=True):
            out = run(desk, "--settings", cpt, "say", text, expected=expected)
            return json.loads(out.stdout) if expected else out.stderr

        if local_port:
            return local_team(run, say, desk, cpt, server)
        if team:
            return check_team(run, say, desk, cpt, server)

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
        speakers = [e["who"] for e in log if not e["who"].startswith("live:")]
        require(speakers[:5] == ["person", "to:t1", "desk", "thread:t1", "desk"], f"log: {log}")
        require(any(e["who"] == "live:t1" and "Write" in e["text"] for e in log), "missing live tool history")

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
    parser.add_argument("--team", action="store_true", help="one request through drafting, review, revision and delivery")
    parser.add_argument("--local-port", type=int, help="with --team, use an OpenAI-compatible server on 127.0.0.1")
    args = parser.parse_args()
    if args.local_port is not None and (not args.team or not 1 <= args.local_port <= 65535):
        parser.error("--local-port requires --team and a port in 1..65535")
    fixture = LocalTeam if args.local_port else Team if args.team else Fixture
    print(json.dumps(pilot(args.bin, fixture, args.local_port), indent=1, ensure_ascii=False))
