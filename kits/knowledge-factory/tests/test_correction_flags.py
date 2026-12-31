import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

PROGRAM = Path(__file__).resolve().parents[1] / "bin" / "correction-flags.py"
sys.path.insert(0, str(PROGRAM.parent))
SPEC = importlib.util.spec_from_file_location("correction_flags", PROGRAM)
FLAGS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(FLAGS)

# A cpt that keeps its store and its inbox in state.json beside it, as much of cpt as the
# program uses: caller, which, settings, ext call, store kv.get / kv.cas, intake put (never replaces a file;
# refuses when held or when told to fail).
FAKE_CPT = r'''#!/usr/bin/env python3
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
path = os.path.join(here, "state.json")
s = json.load(open(path))
args = sys.argv[1:]
def done(v):
    json.dump(s, open(path, "w"))
    print(json.dumps(v))
    sys.exit(0)
def refuse(msg):
    sys.stderr.write(json.dumps({"schema": "cpt.error/1", "kind": "refused", "error": msg}) + "\n")
    sys.exit(1)
if args == ["caller"]:
    done({"schema": "cpt.caller/1", "session": False})
if args == ["which", "."]:
    done({"schema": "cpt.which/1", "compartment": os.path.basename(os.getcwd())})
if args == ["settings", "knowledge-factory"]:
    done({"schema": "cpt.settings/1", "ext": "knowledge-factory", "settings": {}, "uses": s.get("uses", [])})
if args[:4] == ["ext", "call", "knowledge-factory", "corrections"]:
    c, after = args[5], json.load(sys.stdin)["after"]
    assert args[4] == "--compartment" and args[6:8] == ["--contract", "cpt.work-corrections-read/1"], args
    v = {"schema": "cpt.ext-call/1", "ext": args[2], "use": args[3], "compartment": c, "state": s["state"]}
    if s["state"] != "ready":
        v.update(message="'corrections' is " + s["state"], quiet=s["state"] == "absent")
        print(json.dumps(v))
        sys.exit(1)
    items = [x for x in json.load(open(os.path.join(here, "corrections.json"))).get(c, []) if x["audit_line"] > after]
    v["answer"] = {"schema": args[7], "compartment": c, "after": after, "corrections": items, "truncated": False}
    done(v)
if args == ["store"]:
    r = json.load(sys.stdin)
    assert r["ext"] == "knowledge-factory" and r["key"] == "corrections.after_line", r
    kv = s["store"].setdefault(r["scope"], {})
    if r["op"] == "kv.get":
        if "v" not in kv:
            done({"schema": "cpt.store/1", "key": r["key"], "found": False, "version": 0})
        done({"schema": "cpt.store/1", "key": r["key"], "found": True, "value": kv["v"], "version": kv["n"]})
    if r["op"] == "kv.cas":
        if kv.get("n", 0) != r["version"]:
            done({"schema": "cpt.store/1", "key": r["key"], "committed": False, "version": None})
        kv["v"], kv["n"] = r["value"], kv.get("n", 0) + 1
        done({"schema": "cpt.store/1", "key": r["key"], "committed": True, "version": kv["n"]})
if args[:2] == ["intake", "put"]:
    c, source, name, text = args[2], args[3], args[args.index("--name") + 1], args[args.index("--text") + 1]
    if c in s["held"]:
        refuse(f"compartment '{c}' is held (all): nothing is put in its inbox until a person unholds it")
    if name in s["fail"]:
        refuse("disk full")
    box = s["inbox"].setdefault(c, {}).setdefault(source, {})
    if name in box:
        refuse(f"{source}/{name} is already there: an item is never replaced (choose another name)")
    box[name] = text
    done({"schema": "cpt.intake-put/1", "compartment": c, "source": source, "path": name, "sha256": "a" * 64})
sys.exit(f"unexpected {args}")
'''

# cpt-work-coverage --corrections, answering from corrections.json beside it for the
# compartment asked (it refuses to answer for a folder that is not that compartment's).
FAKE_COVERAGE = r'''#!/usr/bin/env python3
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
assert args[0] == "--corrections" and args[2] == "--after", args
c, after = args[1], int(args[3])
if os.path.basename(os.getcwd()) != c:
    sys.stderr.write("run inside the requested compartment\n")
    sys.exit(1)
every = json.load(open(os.path.join(here, "corrections.json"))).get(c, [])
items = [x for x in every if x["audit_line"] > after]
print(json.dumps({"schema": "cpt.work-corrections/1", "compartment": c, "after": after, "corrections": items[:2], "truncated": len(items) > 2}))
'''


def correction(work, line, event="rework", rounds=()):
    return {"work": work, "event": event, "audit_line": line, "by": "person:alice", "recipe": "report", "recipe_sha256": "c" * 64,
            "review_rounds": list(rounds), "note_sha256": "d" * 64}


class CorrectionFlagsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name).resolve()
        self.bin = base / "bin"
        self.bin.mkdir()
        for name, text in (("cpt", FAKE_CPT), ("cpt-work-coverage", FAKE_COVERAGE)):
            (self.bin / name).write_text(text)
            os.chmod(self.bin / name, 0o755)
        self.a = base / "company-a"
        self.b = base / "company-b"
        self.a.mkdir()
        self.b.mkdir()
        self.save_state({"store": {}, "inbox": {}, "held": [], "fail": []})
        self.corrections({
            "company-a": [correction("w1", 10, rounds=["report--w1--review-001.json"]), correction("w2", 12, "reject"), correction("w1", 15, "acceptance_withdrawn")],
            "company-b": [correction("w7", 11)],
        })

    def tearDown(self):
        self.tmp.cleanup()

    def save_state(self, s):
        (self.bin / "state.json").write_text(json.dumps(s))

    def state(self):
        return json.loads((self.bin / "state.json").read_text())

    def corrections(self, by_compartment):
        (self.bin / "corrections.json").write_text(json.dumps(by_compartment))

    def run_flags(self, folder, *more):
        """The program's exit code (2: the error run() writes), its answer, its error."""
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out):
                code = FLAGS.main([str(self.bin / "cpt"), str(folder), *more])
        except FLAGS.CptError as e:
            return 2, None, e.message
        return code, json.loads(out.getvalue()), ""

    def test_each_correction_becomes_one_pointer_flag_and_a_second_run_adds_none(self):
        code, out, err = self.run_flags(self.a)
        self.assertEqual(code, 0, err)
        self.assertEqual(out["put"], ["corr-w1-10.md", "corr-w2-12.md"])
        self.assertTrue(out["truncated"])
        code, out, err = self.run_flags(self.a)
        self.assertEqual((code, out["put"], out["after"]), (0, ["corr-w1-15.md"], 12), err)
        code, out, err = self.run_flags(self.a)
        self.assertEqual((code, out["put"], out["cursor"]), (0, [], 15), err)
        flags = self.state()["inbox"]["company-a"]["flags"]
        self.assertEqual(sorted(flags), ["corr-w1-10.md", "corr-w1-15.md", "corr-w2-12.md"])
        text = flags["corr-w1-10.md"]
        self.assertTrue(text.startswith("---\ntarget: missing\nkind: wrong\nsource: correction\nwork: w1\nevent: rework\naudit_line: 10\n"), text)
        self.assertIn("rounds: [report--w1--review-001.json]", text)
        # A pointer only: not who decided, nor anything they wrote.
        for said in ("alice", "d" * 64, "report\n", "c" * 64):
            self.assertNotIn(said, text)

    def test_a_correction_never_crosses_compartments(self):
        self.assertEqual(self.run_flags(self.b)[0], 0)
        self.assertEqual(self.run_flags(self.a)[0], 0)
        inbox = self.state()["inbox"]
        self.assertEqual(list(inbox["company-b"]["flags"]), ["corr-w7-11.md"])
        self.assertNotIn("corr-w7-11.md", inbox["company-a"]["flags"])
        self.assertEqual(set(self.state()["store"]), {"company-a", "company-b"}, "one cursor per compartment")
        # An answer about another compartment is refused before anything is put.
        (self.bin / "cpt-work-coverage").write_text(FAKE_COVERAGE.replace('"compartment": c,', '"compartment": "company-b",'))
        before = self.state()
        code, _, err = self.run_flags(self.a)
        self.assertEqual(code, 2)
        self.assertIn("another compartment", err)
        self.assertEqual(self.state(), before)

    def test_a_declared_use_is_asked_and_the_program_beside_cpt_never_stands_in(self):
        coverage = self.bin / "cpt-work-coverage"
        coverage.write_text("#!/bin/sh\necho 'the program beside cpt ran' >&2\nexit 3\n")
        for state in ("absent", "changed"):
            self.save_state({**self.state(), "uses": ["corrections"], "state": state})
            code, _, err = self.run_flags(self.a)
            self.assertEqual(code, 2)
            self.assertIn(state, err)
            self.assertEqual((self.state()["inbox"], self.state()["store"]), ({}, {"company-a": {}}), "no flag and no cursor")
        self.save_state({**self.state(), "state": "ready"})
        code, _, err = self.run_flags(self.a, "--coverage", str(coverage))
        self.assertEqual(code, 2)
        self.assertIn("leave --coverage out", err)
        code, out, err = self.run_flags(self.a)
        self.assertEqual((code, len(out["put"]), out["cursor"]), (0, 3, 15), err)

    def test_a_failed_put_keeps_the_cursor_before_it_and_a_put_already_there_counts_as_done(self):
        s = self.state()
        s["fail"] = ["corr-w2-12.md"]
        self.save_state(s)
        code, _, err = self.run_flags(self.a)
        self.assertEqual(code, 2, err)
        self.assertIn("disk full", err)
        self.assertEqual(self.state()["store"]["company-a"]["v"], 10, "the cursor stops before the flag that failed")
        # The cursor lost (a crash after the put): the flag already there is not put twice.
        s = self.state()
        s["fail"], s["store"] = [], {}
        self.save_state(s)
        code, out, err = self.run_flags(self.a)
        self.assertEqual(code, 0, err)
        self.assertEqual((out["already_there"], out["put"]), (["corr-w1-10.md"], ["corr-w2-12.md"]))

    def test_a_held_compartment_refuses_and_nothing_is_marked_done(self):
        s = self.state()
        s["held"] = ["company-a"]
        self.save_state(s)
        code, _, err = self.run_flags(self.a)
        self.assertEqual(code, 2)
        self.assertIn("held", err)
        self.assertNotIn("v", self.state()["store"]["company-a"], "no cursor written")
        self.assertEqual(self.state()["inbox"], {})

    def test_a_correction_that_is_not_one_is_refused(self):
        for bad in (correction("../w1", 10), dict(correction("w1", 10), audit_line=True), correction("w1", 10, "accept"), correction("w1", 10, rounds=["../secret.json"])):
            self.corrections({"company-a": [bad]})
            code, _, err = self.run_flags(self.a)
            self.assertEqual(code, 2, bad)
            self.assertIn("not one", err)
        self.assertEqual(self.state()["inbox"], {})


if __name__ == "__main__":
    unittest.main()
