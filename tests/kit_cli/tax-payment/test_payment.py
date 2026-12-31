"""Run with the two built binaries. All operator files live in a temporary tree."""
import concurrent.futures
import datetime as dt
import json
import os
from pathlib import Path
import re
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "target" / "debug"
CPT = BIN / ("cpt.exe" if os.name == "nt" else "cpt")
BROWSER = CPT.with_name("cpt-browser" + CPT.suffix)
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
            mailbox = base / "mailbox"
            (config / "connections.toml").write_text(
                '[browser-bridge]\nkind = "connector"\ncommand = ' + json.dumps(str(BROWSER)) + '\n'
                'args = ["bridge", "--mailbox", ' + json.dumps(str(mailbox)) + ']\neffects = { "bridge_step" = "reversible" }\n')
            with (config / "connections.toml").open("a") as f:
                f.write('[tax-payment]\nkind = "connector"\ncommand = ' + json.dumps(str(BROWSER)) + '\n'
                        'args = ["bridge", "--tax-payment", "--mailbox", ' + json.dumps(str(mailbox)) + ']\n'
                        'effects = { "bridge_tax_payment" = "irreversible" }\n')
            env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
            # Even a credential-free connector opens the secret store. Use only
            # the temporary tree on every platform, including headless Linux.
            env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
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
            env["CPT_SHELF"] = str(ROOT)
            for question in ("固定資産税の納付", "Prepare a property tax payment"):
                preview = call(CPT, "do", "--what", question, "--json")
                self.assertEqual(preview["stage"], "setup")
                self.assertEqual(preview["task"]["task"], "tax-payment")
                self.assertFalse(preview["task"]["starts_here"])
            choices = call(CPT, "do", "--what", "固定資産税の支払い", "--json")
            self.assertIn("tax-payment", {item["task"] for item in choices["tasks"]})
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

            # A second bill with a 12-digit number uses an isolated test connector.
            bill["number"] = "000000000012"
            registered = pay(**plan)
            self.assertIn("version", registered, registered)
            action = dict(claim, version=registered["version"], occurrence=registered["occurrence"])
            self.assertEqual(pay(**action, bridge_session="bogus")["error"], "invalid_bridge_session")
            session = "bcs-11111111-1111-4111-8111-111111111111"
            reply = pay(**action, bridge_session=session)
            self.assertNotIn("open_manually", reply)
            self.assertEqual(reply["browser"]["status"], "pending", reply)
            act = call(CPT, "act", "show", reply["browser"]["act"])
            self.assertNotIn(bill["number"], json.dumps(act))
            self.assertNotIn(quote["document_sha256"], json.dumps(act))
            self.assertIn("error", pay(**action, bridge_session=session))

            # Exercise real cpt-browser up to its Native Messaging host. No Chrome or network.
            msg = dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name="bridge_open",
                       arguments=dict(origin="https://www.payment.eltax.lta.go.jp", purpose="synthetic test")))
            opened = call(BROWSER, "bridge", "--mailbox", mailbox, data=json.dumps(msg)+"\n")
            sid = re.search(r"bcs-[a-f0-9-]{36}", opened["result"]["content"][0]["text"]).group()
            (config / "autonomy.toml").write_text(
                'owner = "fixture"\n[[rule]]\ndecision = "act"\ncompartment = "demo"\nmode = "live"\n')
            bill["number"] = "000000000013"
            registered = pay(**plan)
            action = dict(claim, version=registered["version"], occurrence=registered["occurrence"], bridge_session=sid)
            reply = pay(**action)
            self.assertEqual(reply["browser"]["status"], "check_tab", reply)
            self.assertIn("error", pay(**action))
            poll = json.dumps({"type": "poll_requests"}).encode()
            def poll_host():
                host = subprocess.run([BROWSER, "host", "--mailbox", mailbox, "--inbox", base,
                                   "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"],
                                  input=len(poll).to_bytes(4, "little")+poll, cwd=scope, env=env,
                                  capture_output=True, timeout=10, check=True)
                return json.loads(host.stdout[4:])["requests"]
            requests = poll_host()
            steps = [r["payload"]["step"] for r in requests if r["request_kind"] == "control_step"]
            self.assertEqual(len(steps), 1)
            self.assertRegex(steps[0].pop("step_id"), r"^s-[0-9a-f]+$")
            self.assertEqual(steps, [{"op": "open_tab", "url": "https://www.payment.eltax.lta.go.jp/"}])

            # Direct checkout requires an independent irreversible decision. There is
            # no real browser, card, tax slip, or network in this test.
            msg["params"]["arguments"]["origin"] = "https://eltax.f-regi.com"
            opened = call(BROWSER, "bridge", "--mailbox", mailbox, data=json.dumps(msg)+"\n")
            direct = re.search(r"bcs-[a-f0-9-]{36}", opened["result"]["content"][0]["text"]).group()

            def review(number):
                bill["number"] = number
                entry = pay(**plan)
                opened = pay(**dict(claim, direct=True, version=entry["version"],
                                    occurrence=entry["occurrence"], bridge_session=direct))
                self.assertEqual(opened["browser"]["status"], "check_tab")
                return dict(op="submit_card", quote=quote, version=opened["version"],
                            bridge_session=direct, unpaid_confirmed=True)

            submit = review("000000000014")
            pending = pay(**submit)
            self.assertEqual(pending["browser"]["status"], "pending", pending)
            self.assertIsNone(pending["submitted"])
            self.assertIn("error", pay(**submit))
            self.assertFalse(any(r["payload"].get("step", {}).get("op") == "tax_payment" for r in poll_host()))

            (config / "autonomy.toml").write_text(
                'owner = "fixture"\n[[rule]]\ndecision = "act"\ncompartment = "demo"\nmode = "live"\nirreversible = true\n')
            submit = review("000000000015")
            for changed in [dict(bridge_session=sid), dict(unpaid_confirmed=False),
                            dict(quote=dict(quote, fee_yen=124, total_yen=12124))]:
                self.assertIn("error", pay(**dict(submit, **changed)))
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                replies = list(pool.map(lambda _: pay(**submit), range(2)))
            self.assertEqual([r["browser"]["status"] for r in replies if "browser" in r],
                             ["check_payment_history"], replies)
            self.assertEqual(pay(op="status")["phase"], "submission_unknown")
            self.assertIn("error", pay(**submit))
            steps = [r["payload"]["step"] for r in poll_host() if r["request_kind"] == "control_step"]
            self.assertCountEqual([s["op"] for s in steps], ["open_tab", "tax_payment"])
            for step in steps:
                if step["op"] == "open_tab":
                    self.assertEqual(step["url"], "https://eltax.f-regi.com/fc/direct/")
                else:
                    self.assertEqual(step["payment"]["total_yen"], quote["total_yen"])
                    self.assertNotIn(bill["number"], json.dumps(step))
                    self.assertNotIn(quote["document_sha256"], json.dumps(step))
            self.assertFalse(any(r["request_kind"] == "control_step" for r in poll_host()))
