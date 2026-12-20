import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import tomllib
import unittest


KIT = Path(__file__).parents[1]
EXAMPLES = KIT / "examples"
sys.path.insert(0, str((KIT / "bin").resolve()))


def load():
    path = KIT / "bin" / "decision-conform.py"
    spec = importlib.util.spec_from_file_location("decision_conform", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


MOD = load()
EXAMPLE = tomllib.loads((EXAMPLES / "decision-probes.toml").read_text(encoding="utf-8"))


def decided(issue, value, title="t"):
    return {"issue": issue, "title": title, "state": "decided", "value": value, "event": "E-" + issue[2:]}


# The example case as a person decided it: every example file says what was decided.
LEDGER = [
    decided("I-0001", 30, "セッションの有効時間（分）"),
    decided("I-0002", "#1A73E8", "主色"),
    decided("I-0003", 400, "ログを残す日数"),
    decided("I-0004", "UTF-8", "出力の文字コード"),
    decided("I-0005", True, "利用規約に免責の条を入れる"),
]


class DecisionConformTest(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.base = Path(d.name).resolve()
        self.folder = self.base / "example-co"
        shutil.copytree(EXAMPLES / "example-co", self.folder)

    def fake_cpt(self, content=EXAMPLE, items=LEDGER, session=False):
        """A cpt that answers the calls decision-conform.py makes, and records intake puts."""
        exe = self.base / "fake-cpt"
        answers = {
            "caller": {"schema": "cpt.caller/1", "owner": "you", **({"session": "s1"} if session else {})},
            "which": {"schema": "cpt.which/1", "path": str(self.folder), "root": str(self.base), "compartment": "example-co", "label_dir": str(self.folder)},
            "def": {"schema": "cpt.def-show/1", "compartment": "example-co", "type": "cpt.decision-probes/1", "name": "portal", "sha256": "a" * 64,
                    "bytes": 1, "path": "defs/x", "text": "", "content": content},
            "decisions": {"schema": "cpt.decisions/1", "items": items},
        }
        puts = self.base / "puts"
        exe.write_text(f"""#!{sys.executable}
import json, os, sys
answers = json.loads({json.dumps(json.dumps(answers))})
args = sys.argv[1:]
if args[:2] == ['intake', 'put']:
    name = args[args.index('--name') + 1]
    os.makedirs({str(puts)!r}, exist_ok=True)
    target = os.path.join({str(puts)!r}, name)
    if os.path.exists(target):
        print(json.dumps({{'schema': 'cpt.error/1', 'kind': 'refused', 'error': 'conformance/' + name + ' is already there: an item is never replaced'}}), file=sys.stderr)
        raise SystemExit(1)
    open(target, 'w').write(open(args[args.index('--file') + 1]).read())
    print(json.dumps({{'schema': 'cpt.intake-put/1', 'compartment': args[2], 'source': args[3], 'sha256': 'b' * 64}}))
elif args[:2] == ['decisions', 'list'] and args[2] != 'req-portal':
    print(json.dumps({{'schema': 'cpt.decisions/1', 'items': []}}))
else:
    print(json.dumps(answers[args[0]]))
""", encoding="utf-8")
        exe.chmod(0o755)
        return str(exe)

    def run_with(self, content=EXAMPLE, items=LEDGER, publish=False):
        out, _ = MOD.conform(self.fake_cpt(content, items), self.folder, "portal", publish)
        return out

    def verdicts(self, out):
        return {c["issue"]: c["verdict"] for c in out["checks"]}

    def test_the_examples_match_code_design_config_and_a_document(self):
        out = self.run_with()
        self.assertEqual(out["schema"], "cpt.decision-conformance/1")
        self.assertEqual(out["tally"], {"match": 5, "conflict": 0, "stale": 0, "unprobed": 0, "open": 0})
        notes = {c["note"] for c in out["checks"]}
        self.assertEqual(notes, {"コード", "デザイン定義", "設定", "文書"})
        session = next(c for c in out["checks"] if c["issue"] == "I-0001")
        self.assertEqual((session["observed"], session["line"]), (30, 4))

    def test_each_verdict_is_reported_and_unprobed_is_counted(self):
        (self.folder / "config/service.toml").write_text("[logging]\nretention_days = 90\n\n[export]\nencoding = \"utf8\"\n", encoding="utf-8")
        (self.folder / "app/session.py").write_text("# 要件定義書 v1 による\nSESSION_TIMEOUT_MINUTES = 30\n", encoding="utf-8")
        (self.folder / "docs/terms.md").unlink()
        items = [
            decided("I-0001", 30), {"issue": "I-0002", "title": "主色", "state": "proposed", "value": None},
            decided("I-0003", 400), decided("I-0004", "UTF-8"), decided("I-0005", True), decided("I-0006", "monthly", "請求の締め"),
        ]
        out = self.run_with(items=items)
        self.assertEqual(self.verdicts(out), {"I-0001": "stale", "I-0002": "open", "I-0003": "conflict", "I-0004": "match", "I-0005": "conflict", "I-0006": "unprobed"})
        self.assertEqual(out["tally"], {"match": 1, "conflict": 2, "stale": 1, "unprobed": 1, "open": 1})
        conflict = next(c for c in out["checks"] if c["issue"] == "I-0003")
        self.assertEqual((conflict["decided"], conflict["observed"]), (400, 90))
        # A missing file is an observation for exists (false), and unprobed for a value.
        self.assertEqual(next(c for c in out["checks"] if c["issue"] == "I-0005")["observed"], False)
        (self.folder / "app/session.py").unlink()
        self.assertEqual(self.verdicts(self.run_with(items=items))["I-0001"], "unprobed")

    def test_values_compare_as_json_and_the_comparator_joins_spellings(self):
        content = json.loads(json.dumps(EXAMPLE))
        del content["comparator"]
        self.assertEqual(self.verdicts(self.run_with(content))["I-0002"], "conflict")
        self.assertEqual(self.verdicts(self.run_with(content))["I-0004"], "conflict")
        # 30.0 decided is 30 observed; "30" decided (text) is not the number 30.
        self.assertEqual(self.verdicts(self.run_with(items=[decided("I-0001", 30.0)] + LEDGER[1:]))["I-0001"], "match")
        self.assertEqual(self.verdicts(self.run_with(items=[decided("I-0001", "30")] + LEDGER[1:]))["I-0001"], "conflict")

    def test_extractors_read_json_pointer_toml_key_regex_and_literal(self):
        probe = lambda **p: MOD.probes_of({"case": "c", "probe": [{"issue": "I-0001", "file": "f", **p}]})[1][0]  # noqa: E731
        doc = '{"a": {"b/c": [1, {"d": true}]}, "e~f": 2}'
        self.assertEqual(MOD.observe(probe(json_pointer="/a/b~1c/1/d", capture="boolean"), doc), (True, None))
        self.assertEqual(MOD.observe(probe(json_pointer="/e~0f"), doc), (2, None))
        self.assertEqual(MOD.observe(probe(json_pointer="/a/b~1c", capture="count"), doc), (2, None))
        self.assertEqual(MOD.observe(probe(json_pointer="/nope", capture="exists"), doc), (False, None))
        with self.assertRaises(MOD.Unseen):
            MOD.observe(probe(json_pointer="/a/b~1c/0", capture="string"), doc)
        toml = 'x = 1\n[t]\nwhen = 2026-12-01\nlist = ["a", "b"]\n'
        self.assertEqual(MOD.observe(probe(toml_key="t.when", capture="string"), toml), ("2026-12-01", None))
        self.assertEqual(MOD.observe(probe(toml_key="t.list.1"), toml), ("b", None))
        text = "COLORS = ['red', 'blue']\nlimit: 1_000\nlimit: 2\nflag = TRUE\n"
        self.assertEqual(MOD.observe(probe(regex=r"limit: ([\d_]+)", capture="number"), text), (1000, 2))
        self.assertEqual(MOD.observe(probe(regex=r"limit: (\d+)", capture="list"), text), (["1", "2"], 2))
        self.assertEqual(MOD.observe(probe(regex=r"limit:", capture="count"), text), (2, 2))
        self.assertEqual(MOD.observe(probe(regex=r"flag = (\w+)", capture="boolean"), text), (True, 4))
        self.assertEqual(MOD.observe(probe(regex=r"COLORS = (\[.*\])", capture="json"), text.replace("'", '"')), (["red", "blue"], 1))
        self.assertEqual(MOD.observe(probe(literal="limit", capture="count"), text), (2, 2))

    def test_a_probe_outside_the_compartment_or_too_big_is_refused(self):
        for bad in ("../other-co/secret.txt", "/etc/passwd", "app/../../x", ".env", "app/.git/config", "a\\b", "C:/x"):
            with self.subTest(file=bad), self.assertRaises(ValueError):
                MOD.probes_of({"case": "c", "probe": [{"issue": "I-0001", "file": bad, "literal": "x"}]})
        outside = self.base / "other-co"
        outside.mkdir()
        (outside / "secret.toml").write_text("[logging]\nretention_days = 400\n", encoding="utf-8")
        (self.folder / "config/service.toml").unlink()
        (self.folder / "config/service.toml").symlink_to(outside / "secret.toml")
        with self.assertRaisesRegex(ValueError, "is a link"):
            self.run_with()
        (self.folder / "config/service.toml").unlink()
        os.rmdir(self.folder / "config")
        (self.folder / "config").symlink_to(outside)
        with self.assertRaisesRegex(ValueError, "is a link"):
            self.run_with()
        (self.folder / "config").unlink()
        (self.folder / "config").mkdir()
        (self.folder / "config/service.toml").write_text("#" * (MOD.MAX_FILE + 1), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "at most 1024 KiB"):
            self.run_with()

    def test_the_definition_s_limits_are_checked_before_any_file_is_read(self):
        one = {"issue": "I-0001", "file": "f", "literal": "x"}
        with self.assertRaisesRegex(ValueError, "at most 200 probes"):
            MOD.probes_of({"case": "c", "probe": [one] * 201})
        with self.assertRaisesRegex(ValueError, "at most 512"):
            MOD.probes_of({"case": "c", "probe": [{"issue": "I-0001", "file": "f", "regex": "(a)" + "a" * 512}]})
        for bad in ({"regex": "a+"}, {"regex": "(a)(b)"}, {"literal": "x", "capture": "string"}, {"regex": "(a)", "literal": "a"}, {"regex": "(", "capture": "string"},
                    {"regex": "(a)", "flags": "x"}, {"json_pointer": "a/b"}):
            with self.subTest(probe=bad), self.assertRaises(ValueError):
                MOD.probes_of({"case": "c", "probe": [{"issue": "I-0001", "file": "f", **bad}]})
        for bad in ({"case": "../x"}, {"case": "c", "probe": [{"issue": "1", "file": "f", "literal": "x"}]}, {"case": "c", "comparator": {"I-0001": {"same": [["a"]]}}}):
            with self.subTest(content=bad), self.assertRaises(ValueError):
                MOD.probes_of(bad)
        # A probe naming an issue the case does not list is refused, not skipped.
        with self.assertRaisesRegex(ValueError, "I-0005"):
            self.run_with(items=LEDGER[:4])

    def test_it_refuses_to_run_inside_a_session(self):
        with self.assertRaisesRegex(ValueError, "outside cpt sessions"):
            MOD.conform(self.fake_cpt(session=True), self.folder, "portal")

    def test_markdown_lock_and_one_publication_per_set_of_conflicts(self):
        clean = self.run_with(publish=True)
        self.assertEqual(clean["publication"]["status"], "nothing-to-publish")
        items = [decided("I-0001", 45)] + LEDGER[1:]
        out = self.run_with(items=items, publish=True)
        self.assertEqual(out["publication"]["status"], "published")
        placed = json.loads((self.base / "puts" / out["publication"]["name"]).read_text())
        self.assertEqual([c["issue"] for c in placed["checks"]], ["I-0001"])
        self.assertEqual(placed["schema"], "cpt.decision-conformance/1")
        # The next run finds the same conflict: already there, no second Work.
        self.assertEqual(self.run_with(items=items, publish=True)["publication"]["status"], "already-present")
        table = MOD.markdown(out)
        self.assertIn("| I-0001 | t | conflict | 45 | 30 | app/session.py:4 |", table)
        self.assertIn("食い違い 1", table)
        lock = MOD.lock(out, items)
        self.assertEqual(lock["schema"], "cpt.decision-lock/1")
        self.assertEqual([d["event"] for d in lock["decisions"]], ["E-0001", "E-0002", "E-0003", "E-0004", "E-0005"])
        self.assertEqual(lock["decisions"][0]["value_sha256"], MOD.hashlib.sha256(b"45").hexdigest())


if __name__ == "__main__":
    unittest.main()
