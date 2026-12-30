"""Run with the two built binaries. All operator files live in a temporary tree."""
import concurrent.futures
import datetime as dt
import json
import os
from pathlib import Path
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "target" / "debug"
CPT = BIN / ("cpt.exe" if os.name == "nt" else "cpt")
PAY = CPT.with_name("cpt-payment" + CPT.suffix)


class Payment(unittest.TestCase):
    def test_scheduled_review_and_racing_claims(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder).resolve()
            scope = base / "tree" / "demo"
            scope.mkdir(parents=True)
            (scope.parent / ".cpt-root.toml").write_text("")
            kit = ROOT / "kits" / "tax-payment"
            label = (kit / "kit.toml").read_text().split('"""')[1]
            (scope / ".label.toml").write_text('compartment = "demo"\n' + label)
            config = base / "config"
            (config / "ext").mkdir(parents=True)
            (config / "ext/payment.toml").write_text('[cpt]\nscopes = ["demo"]\n')
            env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
            env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
            bill = dict(agency="00000", number="00000000001", category="000")
            quote = dict(document_sha256="a"*64, tax_yen=12000, fee_yen=123, total_yen=12123)

            def call(*args, data=""):
                p = subprocess.run(args, cwd=scope, env=env, input=data, text=True, capture_output=True, timeout=30)
                if args[0] != PAY:
                    self.assertEqual(p.returncode, 0, p.stderr + p.stdout)
                else:
                    self.assertNotIn(bill["number"], p.stdout + p.stderr)
                    self.assertIn(p.returncode, (0, 2), p.stderr)
                return json.loads(p.stdout)

            def pay(**request):
                return call(PAY, data=json.dumps(dict(bill=bill, request=request)))

            self.assertEqual(pay(op="status", card="unexpected")["error"], "invalid_request")
            self.assertEqual(call(PAY, data="x"*8193)["error"], "input_limit")
            call(CPT, "kit", "check", kit)
            call(CPT, "kit", "install", kit)
            call(CPT, "kit", "install", ROOT / "kits/scheduled-intake")
            now = dt.datetime.now(dt.timezone.utc).replace(second=0, microsecond=0)
            plan = dict(op="plan", due=now.isoformat(), expires=(now+dt.timedelta(minutes=10)).isoformat(), quote=quote)
            result = pay(**plan)
            self.assertEqual(result.get("phase"), "planned", result)
            self.assertEqual(pay(**plan)["error"], "already_registered")
            second = dict(bill, number="00000000002")
            self.assertEqual(call(PAY, data=json.dumps(dict(bill=second, request=dict(op="status"))))["error"],
                             "not_registered")
            name = result["occurrence"].rsplit("-", 1)[0]
            defs = scope / "defs/cpt.cron-schedule/1"
            defs.mkdir(parents=True, exist_ok=True)
            (defs / (name+".toml")).write_text(result["definition"])
            tick = [sys.executable, "-B", config / "kits/scheduled-intake/bin/scheduled-intake.py",
                    CPT, scope, base / "db", name]
            # Prime the cursor so a minute rollover during the test exercises catchup.
            helper = runpy.run_path(str(ROOT / "tests/kit_cli/scheduled-intake/test_scheduled_intake.py"))
            content = call(CPT, "def", "show", "demo", "cpt.cron-schedule/1", name)["content"]
            sched = helper["SCHED"]
            with sqlite3.connect(base / "db") as db:
                sched.tick(db, scope, "demo", scope, sched.Schedule(content), int(now.timestamp())//60 - 1)
            db.close()
            self.assertEqual(call(*tick)["published"], [result["occurrence"]+".json"])
            self.assertEqual(call(CPT, "intake", "poll", "--no-run")["sources"][0]["works"], ["demo:w1"])
            # Prime the cursor so a minute rollover during the test exercises catchup.
            helper = runpy.run_path(str(ROOT / "tests/kit_cli/scheduled-intake/test_scheduled_intake.py"))
            content = call(CPT, "def", "show", "demo", "cpt.cron-schedule/1", name)["content"]
            sched = helper["SCHED"]
            with sqlite3.connect(base / "db") as db:
                sched.tick(db, scope, "demo", scope, sched.Schedule(content), int(now.timestamp())//60 - 1)
            db.close()
            self.assertEqual(call(*tick)["published"], [])
            claim = dict(op="handoff", version=result["version"], quote=quote, occurrence=result["occurrence"],
                         unpaid_confirmed=True, service_available=True)
            self.assertEqual(pay(**dict(claim, unpaid_confirmed=False))["error"], "review_required")
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                replies = list(pool.map(lambda _: pay(**claim), range(2)))
            self.assertEqual(sum("open_manually" in r for r in replies), 1, replies)
            self.assertTrue(all(r["submitted"] is False for r in replies))
            current = pay(op="status")
            self.assertEqual(current["phase"], "awaiting_confirmation")
            self.assertNotIn("open_manually", current)
            receipt = dict(op="reconcile", quote=quote, version=current["version"], receipt_sha256="b"*64)
            self.assertEqual(pay(**dict(receipt, receipt_sha256=quote["document_sha256"]))["error"], "check_receipt")
            self.assertIn("reported_paid", pay(**receipt)["phase"])
            self.assertIn("error", pay(**receipt))
            self.assertIn("error", pay(**claim))
