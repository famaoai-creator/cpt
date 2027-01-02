import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
from contextlib import contextmanager

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import attention as a

BIN = os.environ.get("CPT_BIN")


def work(ident, state="open", waits=None):
    return {"id": ident, "compartment": "alpha", "stands": state, "goal": "same goal",
            "waits": waits, "daily_wait_known": True}


def scope():
    return {"source": "s1", "compartment": "alpha", "binding": "binding", "held": False, "read_only_role": False}


class Projection(unittest.TestCase):
    def test_review_deduplicated_and_prioritized(self):
        cards = a.project(scope(), [work("w1", "delivered"), work("w2", "stuck"), work("w3"),
                                    work("w4", "due", {"daily": 1})],
                          [{"id": "q1", "decision": "accept", "since": 5, "details": {"tool": "resume", "arguments": {"id": "w1"}}},
                           {"id": "q2", "decision": "answer", "since": 1, "text_withheld": "secret explanation"},
                           {"id": "q3", "decision": "inform", "since": 0}],
                          [{"name": "loop1", "reason": "failures", "last_success_or_install": 2}])
        cards.sort(key=a.sort_key)
        self.assertEqual([c["category"] for c in cards], ["decision", "decision", "stalled", "stalled", "inspect", "blocked"])
        self.assertEqual(cards[1]["question"]["id"], "q1")
        self.assertTrue(cards[0]["text_withheld"])
        self.assertNotIn("secret explanation", json.dumps(cards))
        self.assertEqual(sum(c["ref"]["id"] == "w1" for c in cards), 1)

    def test_held_never_suggests_inspect_as_available(self):
        cards = a.project({**scope(), "held": True}, [work("w1")], [], [])
        self.assertEqual(cards[0]["category"], "blocked")

    def test_mismatched_compartment_fails_closed(self):
        with self.assertRaises(a.Unavailable):
            a.project(scope(), [{**work("w1"), "compartment": "hidden"}], [], [])

    def test_invalid_page_refused(self):
        class Bad:
            def call(self, *_):
                return {"active": [work("w1")], "next_offset": 30}
        with self.assertRaises(a.Unavailable):
            a.paged(Bad(), "briefing", "active", {}, lambda _: None)

    def pages(self, *lists):
        """A server whose list is the next of `lists` at each read (then the last one)."""
        reads = list(lists)

        class Server:
            def call(self, _, args):
                rows = reads.pop(0) if len(reads) > 1 else reads[0]
                end = min(args["offset"] + args["limit"], len(rows))
                return {"active": [work(i) for i in rows[args["offset"]:end]], "next_offset": end if end < len(rows) else None}
        rows, _, missing = a.paged(Server(), "briefing", "active", {}, lambda _: None)
        return [r["id"] for r in rows], missing

    def test_pages_join_without_repeats_up_to_the_cap(self):
        ids = [f"w{i}" for i in range(91)]
        for n, missing in ((0, False), (30, False), (31, False), (60, False), (90, False), (91, True)):
            self.assertEqual(self.pages(ids[:n]), (ids[:min(n, 90)], missing), n)

    def test_a_list_that_shifts_between_pages_is_never_called_complete(self):
        ids = [f"w{i}" for i in range(40)]
        for later in (ids[1:], ["new", *ids], [*ids[1:], "new"], ids[:5]):
            rows, missing = self.pages(ids, later)
            self.assertTrue(missing, later)
            self.assertEqual(rows, ids[:30])
        # A row that only moved behind the boundary is kept once; the source is not refused.
        rows, missing = self.pages(ids, [ids[35], *ids[1:35], ids[0], *ids[36:]])
        self.assertTrue(missing)
        self.assertEqual(len(rows), len(set(rows)))
        # New rows after all that was read skip nothing.
        self.assertEqual(self.pages(ids, [*ids, "new"]), ([*ids, "new"], False))

    def test_failure_distinct_from_empty_and_truncated(self):
        cfg = {"sources": {"s1": {"compartment": "alpha"}, "s2": {"compartment": "beta"}, "s3": {"compartment": "unavailable"}}}
        with patch.object(a, "read_source", side_effect=lambda _, source: {"s1": ([], False), "s2": ([], True), "s3": None}[source]):
            result = a.attention(cfg)
        self.assertEqual(result["coverage"], "partial")
        self.assertEqual(result["unavailable_sources"], ["s3"])
        self.assertEqual(result["truncated_sources"], ["s2"])
        self.assertEqual(result["cards"], [])
        self.assertEqual(result["checked_sources"][0]["cards_found"], 0)

    def test_equal_priority_interleaves_sources(self):
        one = a.project(scope(), [work("w1"), work("w2"), work("w3")], [], [])
        two = a.project({**scope(), "source": "s2"}, [work("w4")], [], [])
        self.assertEqual([x["ref"]["id"] for x in a.rank_cards(one + two)], ["w1", "w4", "w2", "w3"])

    def test_refusal_after_read_discards_the_whole_source(self):
        cfg = {"destination": "same-client", "sources": {"s1": {"compartment": "alpha"}}}
        status = {"compartment": "alpha", "destination": "same-client", "profile": "read",
                  "direct_egress_allowed": True, "phase": "open", "mode": "tools", "grant": "g1",
                  "read_only_role": False, "held": None}

        class Revoked:
            def __init__(self):
                self.calls = []

            def call(self, name, _):
                self.calls.append(name)
                if name == "scope_status":
                    if len(self.calls) > 1:
                        raise a.Unavailable()
                    return status
                if name == "briefing":
                    return {"scope": status, "active": [work("w1")], "next_offset": None}
                return {"compartment": "alpha", "questions": [], "stalled_loops": [], "next_offset": None}

        client = Revoked()

        @contextmanager
        def connected(*_):
            yield client

        with patch.object(a, "connected", connected):
            res = a.attention(cfg)
        self.assertEqual(client.calls, ["scope_status", "briefing", "waiting", "scope_status"])
        self.assertEqual((res["coverage"], res["cards"]), ("unavailable", []))
        self.assertEqual(res["checked_sources"], [])

    def test_same_destination_and_live_binding_required(self):
        cfg = {"destination": "same-client", "sources": {"s1": {"compartment": "alpha"}}}
        status = {"compartment": "alpha", "destination": "same-client", "profile": "read",
                  "direct_egress_allowed": True, "phase": "open", "mode": "tools",
                  "grant": "g1", "read_only_role": True}
        valid = a.scope_binding(status, cfg, "s1")
        self.assertNotEqual(valid, a.scope_binding({**status, "grant": "g2"}, cfg, "s1"))
        for wrong in ({"destination": "another-client"}, {"direct_egress_allowed": False},
                      {"compartment": "hidden"}, {"phase": "grace"}, {"profile": "full"}):
            with self.assertRaises(a.Unavailable):
                a.scope_binding({**status, **wrong}, cfg, "s1")


class CommandLine(unittest.TestCase):
    def test_a_bad_configuration_is_one_cpt_error_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = Path(tmp) / "attention.toml"
            good = '[sources.s1]\ncompartment = "alpha"\ngrant_file = "/abs/grant"\n'
            for body, args in (("not toml", []), ('cpt = "relative"\ndestination = "d"\n' + good, []),
                               ('cpt = "/abs/cpt"\ndestination = "d"\n' + good, ["--limit", "0"])):
                config.write_text(body)
                done = subprocess.run([sys.executable, "-B", a.__file__, "--config", str(config), *args],
                                      capture_output=True, text=True, timeout=30)
                self.assertEqual((done.returncode, done.stdout), (2, ""))
                error = json.loads(done.stderr)
                self.assertEqual((error["schema"], error["kind"]), ("cpt.error/1", "usage"))


@unittest.skipUnless(os.name == "posix", "the stand-in for cpt is a script")
class Transport(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.exe = Path(tmp.name) / "cpt"

    def serve(self, body):
        self.exe.write_text(f"#!{sys.executable}\nimport json, os, sys\n{body}\n")
        self.exe.chmod(0o755)

    def test_the_configured_grant_and_session_reach_cpt_and_no_other_grant_does(self):
        self.serve("""for line in sys.stdin:
    m = json.loads(line)
    if "id" in m:
        said = json.dumps({k: v for k, v in os.environ.items() if k.startswith("CPT_")})
        print(json.dumps({"id": m["id"], "result": {"isError": False, "content": [{"type": "text", "text": said}]}}), flush=True)""")
        others = {"CPT_EXTERNAL_GRANT": "another", "CPT_EXTERNAL_GRANT_KEYRING": "another", "CPT_SESSION": "s1"}
        with patch.dict(os.environ, others), a.connect_external(str(self.exe), "/abs/grant", 10) as client:
            seen = client.call("scope_status", {})
        self.assertEqual(seen["CPT_EXTERNAL_GRANT_FILE"], "/abs/grant")
        self.assertEqual(seen["CPT_SESSION"], "s1")  # so cpt can refuse it
        self.assertFalse({"CPT_EXTERNAL_GRANT", "CPT_EXTERNAL_GRANT_KEYRING"} & set(seen))

    def test_silence_noise_and_an_early_end_are_unavailable_in_time(self):
        for body in ("sys.stdin.read()", "while True: print('{}', flush=True)", "sys.exit(1)",
                     "print('x' * (2 << 20), flush=True)"):
            self.serve(body)
            start = time.monotonic()
            with self.assertRaises(a.Unavailable), a.connect_external(str(self.exe), "/abs/grant", 1):
                pass
            self.assertLess(time.monotonic() - start, 5, body)


@unittest.skipUnless(BIN and os.name == "posix", "built CPT and POSIX terminal are needed for synthetic grant issuance")
class ActualCpt(unittest.TestCase):
    def setUp(self):
        import pty
        self.pty = pty
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.root = self.base / "tree"
        self.config = self.base / "config"
        self.state = self.base / "state"
        home = self.base / "home"
        for d in (self.root, self.config / "ext", self.state, home):
            d.mkdir(parents=True)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        self.env.update(CPT_CONFIG_DIR=str(self.config), CPT_STATE_DIR=str(self.state), HOME=str(home), CPT_OUTPUT="json")
        (self.root / ".cpt-root.toml").write_text("")
        for comp, allowed in (("alpha", "same-client"), ("beta", "same-client"), ("hidden", "another-client"), ("denied", "another-client"), ("unlisted", "same-client"), ("empty", "same-client")):
            folder = self.root / comp
            (folder / "work").mkdir(parents=True)
            (folder / ".label.toml").write_text(f'compartment = "{comp}"\nallow = ["{allowed}"]\n')
        (self.config / "connections.toml").write_text('[same-client]\nkind = "external"\n[another-client]\nkind = "external"\n')
        (self.config / "ext" / "notes.toml").write_text('[cpt]\nscopes = ["alpha", "beta", "hidden"]\n')
        false = Path("/bin/false").resolve()
        digest = hashlib.sha256(false.read_bytes()).hexdigest()
        (self.config / "loops.toml").write_text(f'[loop.failed]\ncompartment = "beta"\nprogram = "{false}"\nsha256 = "{digest}"\nevery = "1m"\n')
        self.op("ext", "accept")
        self.grants = {}
        self.addCleanup(self.revoke_all)

    def op(self, *args, comp=None, input_doc=None, ok=True):
        cmd = [BIN, *args]
        cwd = self.root / comp if comp else self.root
        if input_doc is None:
            master, slave = self.pty.openpty()
            try:
                proc = subprocess.run(cmd, cwd=cwd, env=self.env, stdin=slave, capture_output=True, text=True, timeout=30)
            finally:
                os.close(master)
                os.close(slave)
        else:
            proc = subprocess.run(cmd, cwd=cwd, env=self.env, input=json.dumps(input_doc), capture_output=True, text=True, timeout=30)
        self.assertEqual(proc.returncode == 0, ok, proc.stderr[-1500:])
        return json.loads(proc.stdout) if proc.stdout else None

    def grant(self, comp, dest="same-client"):
        g = self.op("mcp", "grant", comp, "--destination", dest, "--mode", "tools", "--hours", "1")
        path = self.base / ("grant-" + comp)
        fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        with os.fdopen(fd, "w") as f:
            f.write(g["token"])
        self.grants[comp] = g["grant"]
        return str(path)

    def revoke_all(self):
        for ident in self.grants.values():
            self.op("mcp", "revoke", ident)

    def question(self, comp, prompt, carries=False):
        return self.op("dialog", comp=comp, input_doc={"schema": "cpt.dialog/1", "op": "ask", "ext": "notes",
            "scope": comp, "kind": "text", "prompt": prompt, "person_only": True, "carries": carries})

    def test_cold_attention_and_revoke(self):
        # Older review; many newer works in the other company and equal local Work IDs.
        wid = self.op("work", "open", "--goal", "A社 年次報告の受理確認", "--ask", "金額が正しいか", comp="alpha")["work"]
        self.op("work", "deliver", wid, comp="alpha")
        first_beta = self.op("work", "open", "--goal", "B社 今週の経費", "--artifact", "work/beta.md", comp="beta")["work"]
        self.assertEqual(wid, first_beta)
        for i in range(7):
            self.op("work", "open", "--goal", f"B社 新しい仕事 {i}", "--artifact", f"work/task{i}.md", comp="beta")
        self.op("work", "open", "--goal", "HIDDEN-COMPANY-WORK", "--artifact", "work/hidden.md", comp="hidden")
        self.question("hidden", "HIDDEN-QUESTION")
        self.op("work", "open", "--goal", "DENIED-WORK", "--artifact", "work/denied.md", comp="denied")
        self.op("work", "open", "--goal", "UNLISTED-WORK", "--artifact", "work/unlisted.md", comp="unlisted")
        self.question("alpha", "A社 確定額を教えて")
        self.question("alpha", "WITHHELD-QUESTION", carries=True)
        # Use CPT's actual loop executor, no state-file fabrication.
        for _ in range(2):
            self.op("loop", "run", "failed", ok=False)
        grant_a = self.grant("alpha")
        grant_b = self.grant("beta")
        grant_empty = self.grant("empty")
        grant_hidden = self.grant("hidden", "another-client")
        grant_denied = self.grant("denied")
        config = self.base / "attention.toml"
        config.write_text(f'cpt = {json.dumps(BIN)}\ndestination = "same-client"\n'
                          f'[sources.s1]\ncompartment = "alpha"\ngrant_file = {json.dumps(grant_a)}\n'
                          f'[sources.s2]\ncompartment = "beta"\ngrant_file = {json.dumps(grant_b)}\n'
                          f'[sources.s3]\ncompartment = "empty"\ngrant_file = {json.dumps(grant_empty)}\n'
                          f'[sources.s4]\ncompartment = "hidden"\ngrant_file = {json.dumps(grant_hidden)}\n'
                          f'[sources.s5]\ncompartment = "denied"\ngrant_file = {json.dumps(grant_denied)}\n')
        cmd = [sys.executable, "-B", str(Path(a.__file__)), "--config", str(config), "--mcp"]
        with subprocess.Popen(cmd, cwd=self.root, env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, bufsize=1) as proc:
            seq = 0
            def rpc(method, params):
                nonlocal seq
                seq += 1
                proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": seq, "method": method, "params": params}) + "\n")
                proc.stdin.flush()
                line = proc.stdout.readline()
                self.assertTrue(line, proc.stderr.read()[-1000:] if proc.poll() is not None else "closed")
                reply = json.loads(line)
                self.assertEqual(reply["id"], seq)
                return reply["result"]
            def tool(name, arguments):
                return rpc("tools/call", {"name": name, "arguments": arguments})
            try:
                rpc("initialize", {"protocolVersion": a.PROTOCOL})
                catalog = rpc("tools/list", {})["tools"]
                self.assertEqual({t["name"] for t in catalog}, {"attention", "attention_resume"})
                start = time.monotonic()
                first = tool("attention", {"limit": 15})["structuredContent"]
                elapsed = time.monotonic() - start
                self.assertEqual(first["coverage"], "partial", first)
                self.assertEqual(first["unavailable_sources"], ["s4", "s5"], first)
                self.assertEqual(next(c for c in first["checked_sources"] if c["source"] == "s3")["cards_found"], 0)
                raw = json.dumps(first, ensure_ascii=False)
                for forbidden in ["hidden", "HIDDEN-COMPANY-WORK", "HIDDEN-QUESTION", "WITHHELD-QUESTION", "denied", "DENIED-WORK", "UNLISTED-WORK", grant_hidden, grant_denied]:
                    self.assertNotIn(forbidden, raw)
                cards = first["cards"]
                categories = [x["category"] for x in cards]
                self.assertIn("stalled", categories)
                self.assertEqual(categories[0], "decision")
                self.assertLess(categories.index("stalled"), categories.index("inspect"))
                self.assertEqual(categories, sorted(categories, key={"decision": 0, "stalled": 1, "inspect": 2, "blocked": 3}.get))
                refs = [c["ref"] for c in cards if c["ref"]["kind"] == "work" and c["ref"]["id"] == wid]
                self.assertEqual({r["compartment"] for r in refs}, {"alpha", "beta"})
                review = next(c for c in cards if c["ref"]["kind"] == "work" and c["ref"]["compartment"] == "alpha")
                self.assertEqual(review["reason"], "review_pending")
                self.assertEqual(review["question"]["kind"], "question")
                selected = next(r for r in refs if r["compartment"] == "beta")
                fresh = tool("attention_resume", {"ref": selected})["structuredContent"]
                self.assertEqual(fresh["goal"], "B社 今週の経費")
                self.assertIs(fresh["executable"], False)
                self.assertTrue(tool("attention_resume", {"ref": {**selected, "source": "s1"}})["isError"])
                # A simulated person answers and new work appears while the same MCP endpoint lives.
                asked = next(c for c in cards if c.get("title") == "A社 確定額を教えて")
                self.op("queue", "answer", asked["ref"]["id"], "400円", comp="alpha")
                new = self.op("work", "open", "--goal", "A社 次の仕事（新規）", "--artifact", "work/new.md", comp="alpha")["work"]
                self.op("mcp", "revoke", self.grants.pop("beta"))
                second = tool("attention", {})["structuredContent"]
                self.assertEqual(second["unavailable_sources"], ["s2", "s4", "s5"])
                self.assertNotIn("beta", json.dumps(second))
                self.assertTrue(tool("attention_resume", {"ref": selected})["isError"])
                self.assertTrue(any(c["ref"]["compartment"] == "alpha" for c in second["cards"]))
                self.assertFalse(any(c.get("title") == "A社 確定額を教えて" for c in second["cards"]))
                self.assertTrue(any(c["ref"]["id"] == new and c["ref"]["kind"] == "work" and c["title"] == "A社 次の仕事（新規）"
                                    for c in second["cards"]))
                self.assertEqual(self.op("work", "show", wid, comp="alpha")["status"], "delivered")
                self.assertEqual(self.op("work", "show", first_beta, comp="beta")["status"], "open")
                audit = self.op("audit", "verify")
                result = {"seconds": round(elapsed, 3), "first": first, "after_revoke": second,
                          "resume": fresh, "audit": audit}
                if os.environ.get("ATTENTION_TEST_RESULT"):
                    Path(os.environ["ATTENTION_TEST_RESULT"]).write_text(json.dumps(result, ensure_ascii=False, indent=2))
            finally:
                proc.stdin.close()
                proc.wait(timeout=10)
                proc.stdout.close()
                proc.stderr.close()
