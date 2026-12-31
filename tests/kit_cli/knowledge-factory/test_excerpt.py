"""Real intake and knowledge CLI, with a disposable compartment and no agent."""
import concurrent.futures
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
import unittest

KIT = Path(__file__).resolve().parents[3] / "kits/knowledge-factory"
CPT = Path(os.environ.get("CPT_TEST_BIN", KIT.parents[1] / "target/debug/cpt")).resolve()
KNOWLEDGE = CPT.with_name("cpt-knowledge" + CPT.suffix)


class Excerpt(unittest.TestCase):
    def test_one_review_for_two_simultaneous_submissions(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            scope = base / "tree/demo"
            (scope / "knowledge").mkdir(parents=True)
            (base / "config/ext").mkdir(parents=True)
            (base / "config/ext/workflow.toml").write_text('cpt.scopes = ["demo"]\n')
            (scope.parent / ".cpt-root.toml").write_text("")
            label = tomllib.loads((KIT / "kit.toml").read_text())["request"]["label"]
            (scope / ".label.toml").write_text('compartment = "demo"\nallow = []\n' + label)
            env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
            env.update(CPT_CONFIG_DIR=str(base / "config"), CPT_STATE_DIR=str(base / "state"))
            original = b"unrelated\n\nmarket data\n"
            topic = ["metric", "report", "market"]

            def invoke(args, data=original, check=True):
                return subprocess.run(args, cwd=scope, env=env, capture_output=True, input=data, timeout=60, check=check)

            def propose():
                return invoke([KNOWLEDGE, CPT, scope, "propose", *topic], check=False)

            preview = invoke([KNOWLEDGE, "extract", *topic]).stdout
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                results = [job.result() for job in [pool.submit(propose), pool.submit(propose)]]
            receipts = [json.loads(r.stdout) for r in results if r.returncode == 0]
            self.assertEqual(len(receipts), 1, [r.stderr for r in results])
            flag = Path(receipts[0]["path"]).read_bytes()
            self.assertEqual(hashlib.sha256(flag).hexdigest(), receipts[0]["sha256"])
            self.assertEqual(flag.split(b"## Candidate\n\n", 1)[1], preview)
            self.assertNotIn(b"unrelated", flag)
            poll = invoke([CPT, "intake", "poll", "--no-run"])
            self.assertEqual(len(json.loads(poll.stdout)["sources"][0]["works"]), 1)
            select = [KNOWLEDGE, CPT, scope, "select", *topic]
            self.assertEqual(json.loads(invoke(select).stdout)["matches"], [])
            # Simulate adoption and a later edit, without launching a model.
            note = scope / "knowledge/market.md"
            note.write_bytes(preview)
            hit, = json.loads(invoke(select).stdout)["matches"]
            self.assertEqual(json.loads(invoke(select, original + b"changed").stdout)["matches"], [])
            resolve = [KNOWLEDGE, CPT, scope, "resolve", "demo", hit["note"], hit["sha256"], "w2"]
            self.assertEqual(json.loads(invoke(resolve).stdout)["text"].encode(), preview)
            policy = base / "policy.json"
            today = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
            policy.write_text(json.dumps({
                "concepts": [["market", "sector"], ["data", "statistics"]], "max_age_days": 7,
                "reviewed": [{"owner": "demo", "note": "market.md", "sha256": hit["sha256"], "as_of": today}],
            }))
            semantic = ["metric", "report", policy, "sector statistics"]
            raw = b"market alone\n\n" + original
            excerpt = invoke([KNOWLEDGE, "semantic-extract", *semantic], raw).stdout
            self.assertIn(b"cpt_first: 5", excerpt)
            self.assertNotIn(b"sector statistics", excerpt)
            receipt = json.loads(invoke([KNOWLEDGE, CPT, scope, "semantic-propose", *semantic], raw).stdout)
            self.assertTrue(Path(receipt["path"]).read_bytes().endswith(excerpt))
            recommend = [KNOWLEDGE, CPT, scope, "recommend", policy, "sector statistics"]
            chosen, = json.loads(invoke(recommend).stdout)["matches"]
            self.assertEqual((chosen["sha256"], chosen["score"]), (hit["sha256"], 2))
            cmd = [KNOWLEDGE, CPT, scope]
            query = b'{"task":"sector statistics"}\n'
            stream = invoke([*cmd, "recommend-stream", policy], query * 2)
            one, two = (json.loads(line) for line in stream.stdout.splitlines())
            self.assertEqual((one["graph"]["reused"], two["graph"]["reused"]), (0, 1))
            self.assertEqual(one["matches"], two["matches"])
            self.assertNotIn("graph", json.loads(invoke([*cmd, "recommend-input", policy], query).stdout))
            reviews = json.dumps(json.loads(policy.read_text())["reviewed"]).encode()
            self.assertEqual(json.loads(invoke([*cmd, "sync-reviews", policy], reviews).stdout), json.loads(policy.read_text()))
            duplicate = reviews.replace(b'"sha256":', b'"sha256":"private","sha256":')
            refused = invoke([*cmd, "sync-reviews", policy], duplicate, check=False)
            self.assertNotEqual(refused.returncode, 0)
            self.assertEqual(refused.stdout, b"")
            self.assertNotIn(b"private", refused.stderr)
            self.assertFalse(json.loads(invoke([*cmd, "refresh", policy]).stdout)["queued"])
            # The test tree has no agent. Planning must resolve the selected note
            # and stop at the governed shell check, just like explicit selection.
            workflow = CPT.with_name("cpt-workflow" + CPT.suffix)
            work = json.loads(invoke([CPT, "work", "open", "--goal", "sector statistics", "--artifact", "work/result.md"]).stdout)["work"]
            plan = [workflow, CPT, scope, "plan", work, "writer", "--auto-knowledge", policy]
            failed = invoke(plan, check=False)
            self.assertIn(b"launch plan", failed.stderr, failed.stderr)
            other = scope / "knowledge/other.md"
            other.write_text("Second source\n- [link](market.md)\n")
            compare = json.loads(invoke([*cmd, "compare-notes", policy, "market.md", "other.md"]).stdout)
            flag = Path(compare["path"]).read_bytes()
            self.assertIn(b"knowledge-compare/1", flag)
            reversed_pair = invoke([*cmd, "compare-notes", policy, "other.md", "market.md"], check=False)
            self.assertNotEqual(reversed_pair.returncode, 0)
            self.assertEqual(Path(compare["path"]).read_bytes(), flag)
            self.assertNotIn(b"Second source", flag)
            page = invoke([*cmd, "graph-html", policy]).stdout
            self.assertIn(b'"links":[{', page)
            self.assertNotIn(b"Second source", page)
            self.assertNotIn(b"GRAPH_JSON", page)
            note.write_bytes(preview + b"changed")
            self.assertIn(b"cpt-knowledge refresh", invoke(plan, check=False).stderr)
            self.assertNotEqual(invoke([*cmd, "sync-reviews", policy], reviews, check=False).returncode, 0)
            refresh = json.loads(invoke([*cmd, "refresh", policy]).stdout)
            self.assertIn(b"knowledge-refresh/1", Path(refresh["path"]).read_bytes())
            after = json.loads(invoke(recommend).stdout)
            self.assertEqual(after["matches"], [])
            self.assertEqual(after["selection"]["relevant_by_status"], {"changed": 1})
            graph = json.loads(invoke([KNOWLEDGE, CPT, scope, "graph", policy]).stdout)["graph"]
            self.assertEqual(graph["nodes"][0]["status"], "changed")
            self.assertNotEqual(invoke(resolve, check=False).returncode, 0)
