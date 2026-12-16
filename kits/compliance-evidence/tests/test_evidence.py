import importlib.util
import json
import os
from pathlib import Path
import tempfile
import sys
import unittest


sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load(name):
    path = Path(__file__).parents[1] / "bin" / name
    spec = importlib.util.spec_from_file_location(name.replace(".py", "").replace("-", "_"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class EvidenceCollectTest(unittest.TestCase):
    def fake_cpt(self, root):
        exe = root / "fake-cpt"
        exe.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
out = None
if args == ['caller']:
    out = {'schema': 'cpt.caller/1', 'owner': 'you'}
elif args == ['which', '.']:
    out = {'schema': 'cpt.which/1', 'compartment': 'company-a'}
elif args == ['audit', 'verify']:
    out = {'schema': 'cpt.audit-verify/1', 'ok': True, 'lines': 3, 'head': 'a' * 64}
elif args[:2] == ['autonomy', 'digest']:
    out = {'schema': 'cpt.autonomy-digest/1', 'since': args[-1], 'decided': [
        {'compartment': 'company-b', 'sampled': True},
        {'compartment': 'company-a', 'sampled': True, 'agreed': False},
    ], 'rules': {}, 'holds': [], 'samples_waiting': 1, 'dropped': [{'why': 'company-b'}]}
elif args == ['queue', 'list']:
    out = {'schema': 'cpt.queue/1', 'items': [{'subject': 'unscoped'}]}
elif args == ['intake', 'status']:
    out = {'schema': 'cpt.intake-status/1', 'items': [
        {'compartment': 'company-a', 'source': 'briefs', 'armed': True},
        {'compartment': 'company-b', 'source': 'secret-source', 'armed': True, 'last_error': 'other compartment secret'},
    ]}
elif args == ['cost']:
    out = {'schema': 'cpt.cost/1', 'rows': [
        {'key': {'compartment': 'company-a', 'llm': 'claude', 'model': 'm'}, 'launches': 1, 'tokens': {}, 'cost': 1.0, 'priced_subtotal': 1.0, 'unpriced': []},
        {'key': {'compartment': 'company-b', 'llm': 'secret-llm', 'model': 'secret-model'}, 'launches': 9, 'tokens': {}, 'cost': 999.0, 'priced_subtotal': 999.0, 'unpriced': []},
    ], 'total': {'complete': True, 'cost': 1000}, 'currency': 'USD', 'budgets': [
        {'compartment': 'company-a', 'spent': 1.0},
        {'compartment': 'company-b', 'spent': 999.0},
    ]}
elif args[:2] == ['intake', 'put']:
    name = args[args.index('--name') + 1]
    file_name = args[args.index('--file') + 1]
    payload = json.loads(open(file_name, encoding='utf-8').read())
    assert payload['schema'] == 'cpt.compliance-evidence/1'
    assert payload['compartment'] == 'company-a'
    out = {'schema': 'cpt.intake-put/1', 'compartment': args[2], 'source': args[3], 'sha256': 'b' * 64, 'name': name}
else:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'error', 'message': 'unexpected'}), file=sys.stderr)
    raise SystemExit(2)
print(json.dumps(out))
""", encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_collects_stable_json_and_reports_no_findings(self):
        mod = load("evidence-collect.py")
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            exe = self.fake_cpt(root)
            out = mod.collect(str(exe), compartment, "7d")
            self.assertEqual(out["schema"], "cpt.compliance-evidence/1")
            self.assertEqual(out["compartment"], "company-a")
            self.assertTrue(out["audit"]["ok"])
            self.assertEqual(out["autonomy"]["since"], "7d")
            self.assertEqual(out["findings"], [])
            encoded = json.dumps(out)
            self.assertNotIn("company-b", encoded)
            self.assertNotIn("unscoped", encoded)
            self.assertEqual(out["autonomy"]["decided_count"], 1)
            self.assertEqual(out["autonomy"]["samples_waiting"], 0)
            self.assertNotIn("secret-source", encoded)
            self.assertEqual(out["intake"]["sources"], 1)
            self.assertEqual(out["cost"]["row_count"], 1)
            self.assertEqual(out["cost"]["priced_subtotal"], 1.0)
            self.assertEqual(len(out["cost"]["budgets"]), 1)



    def test_hold_scopes_are_limited_to_the_compartment_and_tree_wide_holds(self):
        mod = load("evidence-collect.py")
        self.assertTrue(mod.hold_relevant("all", "company-a"))
        self.assertTrue(mod.hold_relevant("compartment:company-a", "company-a"))
        self.assertTrue(mod.hold_relevant("recipe:company-a/reply", "company-a"))
        self.assertTrue(mod.hold_relevant("decision:send", "company-a"))
        self.assertFalse(mod.hold_relevant("compartment:company-b", "company-a"))
        self.assertFalse(mod.hold_relevant("source:company-b/mail", "company-a"))

    def test_publish_places_facts_through_intake_put(self):
        mod = load("evidence-collect.py")
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            exe = self.fake_cpt(root)
            out = mod.collect(str(exe), compartment, "7d", publish_facts=True)
            publication = out["publication"]
            self.assertEqual(publication["status"], "published")
            self.assertEqual(publication["source"], "evidence-requests")
            self.assertRegex(publication["name"], r"evidence-[0-9]+-[0-9a-f]{12}\.json\Z")

    def test_lint_requires_hash_and_audit_status(self):
        mod = load("evidence-lint.py")
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            artifact = root / "evidence.md"
            artifact.write_text("# Evidence\n\n## Scope\n", encoding="utf-8")
            result = mod.lint(str(artifact))
            self.assertFalse(result["ok"])
            rules = {finding["rule"] for finding in result["findings"]}
            self.assertIn("required-section", rules)
            self.assertIn("hash", rules)
            self.assertIn("audit-verify", rules)


if __name__ == "__main__":
    unittest.main()
