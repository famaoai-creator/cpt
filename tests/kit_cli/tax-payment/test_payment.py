"""Run with the built binaries. All operator files live in a temporary tree."""
import concurrent.futures
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "target" / "debug"
if "CPT_TEST_BIN" in os.environ:
    BIN = Path(os.environ["CPT_TEST_BIN"]).parent
CPT = BIN / ("cpt.exe" if os.name == "nt" else "cpt")
BROWSER = CPT.with_name("cpt-browser" + CPT.suffix)
PAY = CPT.with_name("cpt-payment" + CPT.suffix)
SLIP = CPT.with_name("cpt-tax-slip" + CPT.suffix)
ORIGIN = "https://eltax.f-regi.com"
GUIDE = "https://www.payment.eltax.lta.go.jp"
RULE = 'owner = "fixture"\n[[rule]]\ndecision = "act"\ncompartment = "demo"\nmode = "live"\n'


class Payment(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = base = Path(folder.name).resolve()
        self.scope = base / "tree" / "demo"
        self.scope.mkdir(parents=True)
        (self.scope.parent / ".cpt-root.toml").write_text("")
        self.kit = ROOT / "kits" / "tax-payment"
        label = (self.kit / "kit.toml").read_text().split('"""')[1]
        (self.scope / ".label.toml").write_text('compartment = "demo"\n' + label)
        self.config = base / "config"
        (self.config / "ext").mkdir(parents=True)
        self.mailbox, self.log, self.said = base / "mailbox", base / "log", base / "said"
        self.log.write_text("")
        (self.config / "ext/payment.toml").write_text(f'''
[cpt]
scopes = ["demo"]
[cpt.uses.document]
contract = "cpt.payment-document/1"
need = "optional"
[methods.site]
guide = "{GUIDE}/"
schemes = ["jp-tax"]
currencies = ["JPY"]
[methods.tab]
connection = "pay-guide"
guide = "{GUIDE}/"
schemes = ["jp-tax"]
currencies = ["JPY"]
[methods.fregi]
connection = "pay-fregi"
schemes = ["jp-tax"]
currencies = ["JPY"]
prepare = true
[methods.fake]
connection = "pay-fake"
schemes = ["power", "rent"]
currencies = ["USD"]
max_items = 3
''')
        pin = hashlib.sha256(SLIP.read_bytes()).hexdigest()
        (self.config / "ext/tax-slip.toml").write_text(
            '[cpt]\nscopes = ["demo"]\n[cpt.provides."cpt.payment-document/1"]\n'
            f'command = [{json.dumps(str(SLIP))}]\nsha256 = "{pin}"\n')

        def connector(name, command, args, effects):
            return (f'[{name}]\nkind = "connector"\ncommand = {json.dumps(str(command))}\n'
                    f'args = {json.dumps([str(a) for a in args])}\neffects = {effects}\n')
        # Where cpt-payment's own request says what is paid, and to whom.
        spend = 'spend = { execute = { amount = "total", currency = "currency", to = "items.payee" } }\n'
        bridge = ["bridge", "--mailbox", self.mailbox]
        (self.config / "connections.toml").write_text(
            connector("pay-guide", BROWSER, [*bridge, "--procedure", "eltax-guide"], '{ prepare = "reversible" }')
            + 'asked_by = { prepare = "payment" }\n'
            + connector("pay-fregi", BROWSER, [*bridge, "--procedure", "fregi-card"],
                        '{ prepare = "reversible", execute = "irreversible" }') + spend
            + 'asked_by = { prepare = "payment", execute = "payment" }\n'
            + connector("pay-fake", sys.executable, ["-B", Path(__file__).with_name("fake_method.py"), self.log, self.said],
                        '{ execute = "irreversible" }')
            + spend + 'asked_by = { execute = "payment" }\n')
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        # Even a credential-free connector opens the secret store. Use only the temporary
        # tree on every platform, including headless Linux.
        self.env.update(CPT_CONFIG_DIR=str(self.config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
        self.call(CPT, "kit", "check", self.kit)
        for kit in (self.kit, ROOT / "kits/scheduled-intake"):
            self.call(CPT, "kit", "install", kit)
        # The first use of a new installation takes the operator's files as they are.
        self.call(CPT, "intake", "poll", "--no-run")
        self.now = dt.datetime.now(dt.timezone.utc).replace(second=0, microsecond=0)
        self.secrets = []

    def rules(self, irreversible, spend=None):
        rules = RULE + ("irreversible = true\n" if irreversible else "")
        if spend:  # one with a limit, behind the wide one
            rules += RULE.split("\n", 1)[1] + f"irreversible = true\nspend = {{ {spend} }}\n"
        (self.config / "autonomy.toml").write_text(rules)
        # The person accepts what was written by hand: cpt knows a person by the terminal.
        terminal = "import pty, subprocess, sys; m, s = pty.openpty(); sys.exit(subprocess.call(sys.argv[1:], stdin=s))"
        self.call(sys.executable, "-c", terminal, CPT, "autonomy", "accept")

    def call(self, *args, data=""):
        p = subprocess.run(args, cwd=self.scope, env=self.env, input=data, text=True, capture_output=True, timeout=90)
        if args[0] != PAY:
            self.assertEqual(p.returncode, 0, p.stderr + p.stdout)
        else:
            self.assertIn(p.returncode, (0, 2), p.stderr)
            for secret in self.secrets:
                self.assertNotIn(secret, p.stdout + p.stderr)
        return json.loads(p.stdout)

    def pay(self, op, document=None, **more):
        request = {"do": dict(op=op, **more)}
        if document is not None:
            request["document"] = document
        return self.call(PAY, data=json.dumps(request))

    def slip(self, number, digest="a", yen=12000):
        self.secrets.append(number)
        return {"typed": {"slip": dict(agency="00000", number=number, category="000", tax_yen=yen),
                          "document_sha256": digest * 64}}

    def request(self, items, currency="JPY", fee=123, minutes=10):
        return dict(schema="cpt.payment-request/1", compartment="demo", items=items, currency=currency, fee=fee,
                    total=sum(i["amount"] for i in items) + fee, not_before=self.now.isoformat(),
                    expires=(self.now + dt.timedelta(minutes=minutes)).isoformat())

    def tax(self, number):
        """A tax bill read from its slip and planned."""
        document = self.slip(number)
        read = self.pay("read", document)
        self.assertIn("read", read, read)
        payment = self.request(read["read"]["items"])
        return document, payment, self.pay("plan", document, payment=payment)

    def go(self, planned, payment, method, reference=None, **more):
        return dict(dict(id=planned["id"], version=planned["version"], method=method, reference=reference,
                         occurrence=planned["occurrence"], payment=payment,
                         unpaid_confirmed=True, service_available=True), **more)

    def session(self, origin):
        msg = dict(jsonrpc="2.0", id=1, method="tools/call",
                   params=dict(name="bridge_open", arguments=dict(origin=origin, purpose="synthetic test")))
        opened = self.call(BROWSER, "bridge", "--mailbox", self.mailbox, data=json.dumps(msg) + "\n")
        return re.search(r"bcs-[a-f0-9-]{36}", opened["result"]["content"][0]["text"]).group()

    def host(self, message):
        """One message to the real Native Messaging host. No Chrome and no network."""
        data = json.dumps(message).encode()
        p = subprocess.run([BROWSER, "host", "--mailbox", self.mailbox, "--inbox", self.base,
                            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"],
                           input=len(data).to_bytes(4, "little") + data, cwd=self.scope, env=self.env,
                           capture_output=True, timeout=10, check=True)
        return json.loads(p.stdout[4:])

    def steps(self):
        polled = self.host({"type": "poll_requests"})["requests"]
        return [r for r in polled if r["request_kind"] == "control_step"]

    def browser(self, outcome, action):
        """What `action` returns while a browser answers each procedure with `outcome`."""
        seen, stop = [], threading.Event()

        def serve():
            while not stop.wait(0.05):
                for r in self.steps():
                    seen.append(r["payload"]["step"])
                    self.host({"type": "respond_request", "request_id": r["request_id"], "status": "completed",
                               "result": {"outcome": outcome}})
        thread = threading.Thread(target=serve)
        thread.start()
        try:
            return action(), seen
        finally:
            stop.set()
            thread.join()

    def test_scheduled_review_opens_the_guide_once(self):
        call, pay = self.call, self.pay
        self.assertEqual(pay("status", id="x", card="unexpected")["error"], "invalid_request")
        self.assertEqual(call(PAY, data="x" * 65537)["error"], "input_limit")
        self.env["CPT_SHELF"] = str(ROOT)
        for question in ("ブラウザ連携を設定する", "Set up the browser bridge"):
            preview = call(CPT, "do", "--what", question, "--json")
            self.assertEqual(preview["stage"], "setup")
            self.assertEqual(preview["program"]["args"], ["onboard"])
            self.assertEqual(Path(preview["program"]["found"]).resolve(), BROWSER.resolve())
        for question in ("固定資産税の納付", "固定資産税の支払い", "Prepare a property tax payment"):
            preview = call(CPT, "do", "--what", question, "--json")
            self.assertEqual(preview["stage"], "setup")
            self.assertEqual(preview["task"]["task"], "tax-payment")
            self.assertFalse(preview["task"]["starts_here"])
            self.assertIn("cpt-browser doctor", json.dumps(preview))
            self.assertIn("cpt-browser onboard", json.dumps(preview))

        document, payment, planned = self.tax("00000000001")
        self.assertEqual(planned.get("state"), "planned", planned)
        self.assertEqual(sorted(planned["methods"]), ["fregi", "site", "tab"])
        # A lost answer is found again: the refusal names the payment that has the bill.
        held = pay("plan", payment=payment)
        self.assertEqual((held["error"], held["detail"]), ("already_registered", planned["id"]))
        self.assertEqual(pay("status", id="p-" + "0" * 32)["error"], "not_registered")
        # The person's reading of the slip has to be the request, whichever part differs.
        for other in (self.slip("00000000002"), self.slip("00000000001", "c"), self.slip("00000000001", yen=12001)):
            self.assertEqual(pay("plan", other, payment=payment)["error"], "document_mismatch")

        name = planned["occurrence"].rsplit("-", 1)[0]
        defs = self.scope / "defs/cpt.cron-schedule/1"
        defs.mkdir(parents=True, exist_ok=True)
        (defs / (name + ".toml")).write_text(planned["definition"])
        tick = [sys.executable, "-B", self.config / "kits/scheduled-intake/bin/scheduled-intake.py",
                CPT, self.scope, self.base / "db", name]
        # Prime the cursor so a minute rollover during the test exercises catchup.
        sched = runpy.run_path(str(ROOT / "tests/kit_cli/scheduled-intake/test_scheduled_intake.py"))["SCHED"]
        content = call(CPT, "def", "show", "demo", "cpt.cron-schedule/1", name)["content"]
        with sqlite3.connect(self.base / "db") as db:
            sched.tick(db, self.scope, "demo", self.scope, sched.Schedule(content), int(self.now.timestamp()) // 60 - 1)
        db.close()
        self.assertEqual(call(*tick)["published"], [planned["occurrence"] + ".json"])
        self.assertEqual(call(CPT, "intake", "poll", "--no-run")["sources"][0]["works"], ["demo:w1"])
        self.assertEqual(call(*tick)["published"], [])

        go = self.go(planned, payment, "site")
        self.assertEqual(pay("execute", **dict(go, unpaid_confirmed=False))["error"], "review_required")
        self.assertEqual(pay("execute", **dict(go, method="fake"))["error"], "method_does_not_take_this")
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            replies = list(pool.map(lambda _: pay("execute", document, **go), range(2)))
        self.assertEqual([r["open_manually"] for r in replies if "open_manually" in r], [GUIDE + "/"], replies)
        current = pay("status", id=planned["id"])
        self.assertEqual((current["state"], current["submitted"]), ("unknown", None))
        self.assertNotIn("open_manually", current)
        # The same bill by another method is the same bill.
        self.assertIn("error", pay("execute", **dict(go, version=current["version"], method="tab", reference="x")))
        self.assertEqual(pay("check", id=planned["id"], version=current["version"])["state"], "unknown")
        receipt = dict(id=planned["id"], payment=payment, version=current["version"], evidence="receipt",
                       receipt_sha256="b" * 64)
        self.assertEqual(pay("settle", **dict(receipt, receipt_sha256="a" * 64))["error"], "check_receipt")
        self.assertEqual(pay("settle", self.slip("00000000001", "c"), **receipt)["error"], "document_mismatch")
        self.assertEqual(pay("settle", document, **receipt)["state"], "settled")
        self.assertIn("error", pay("settle", **receipt))
        self.assertIn("error", pay("execute", **go))

        _, payment, planned = self.tax("00000000003")
        self.assertEqual(pay("cancel", id=planned["id"], version=1)["state"], "cancelled")
        self.assertIn("error", pay("execute", **self.go(planned, payment, "site")))
        # Cancelled, the bill is free: for a new payment, never for the old one.
        again = pay("plan", payment=payment)
        self.assertEqual(again["state"], "planned", again)
        self.assertNotEqual(again["id"], planned["id"])
        self.assertIn("error", pay("execute", **self.go(planned, payment, "site")))
        # Shown where to pay, the person did not: said with a reason, it may be tried again.
        shown = pay("execute", **self.go(again, payment, "site"))
        looked = dict(id=again["id"], version=shown["version"], payment=payment, unpaid_confirmed=True, reason="the history shows nothing")
        self.assertEqual(pay("not_paid", **dict(looked, unpaid_confirmed=False))["error"], "review_required")
        self.assertIn("error", pay("cancel", id=again["id"], version=shown["version"]))
        back = pay("not_paid", **looked)
        self.assertEqual((back["state"], back["submitted"], back["not_paid"]["attempt"]), ("planned", False, shown["attempt"]["id"]), back)
        self.assertIn("open_manually", pay("execute", **dict(self.go(again, payment, "site"), version=back["version"])))

    def test_opening_the_site_waits_for_a_decision(self):
        _, payment, planned = self.tax("000000000012")
        session = self.session(GUIDE)
        go = self.go(planned, payment, "tab", session)
        asked = self.pay("execute", **go)
        self.assertEqual((asked["state"], asked["call"]["status"]), ("running", "pending"), asked)
        act = self.call(CPT, "act", "show", asked["call"]["act"])
        for hidden in ("000000000012", "a" * 64):
            self.assertNotIn(hidden, json.dumps(act))
        now = dict(id=planned["id"], version=asked["version"])
        self.assertEqual(self.pay("check", **now)["call"]["status"], "pending")
        self.assertEqual(self.pay("settle", payment=payment, evidence="receipt", receipt_sha256="b" * 64, **now)["error"],
                         "submission_still_possible_check_history")
        self.assertEqual(self.steps(), [])
        subprocess.run([CPT, "act", "withdraw", asked["call"]["act"]], cwd=self.scope, env=self.env, check=True, capture_output=True)
        back = self.pay("check", **now)
        self.assertEqual((back["state"], back["submitted"]), ("planned", False), back)

        self.rules(False)
        asked = self.pay("execute", **dict(go, version=back["version"]))
        self.assertEqual(asked["call"]["status"], "asked", asked)
        steps = [r["payload"]["step"] for r in self.steps()]
        self.assertEqual([(s["op"], s["url"]) for s in steps], [("open_tab", GUIDE + "/")])
        self.assertIn("error", self.pay("execute", **dict(go, version=asked["version"])))

    def test_the_last_click_needs_its_own_decision_and_is_asked_once(self):
        self.rules(False)
        session, other = self.session(ORIGIN), self.session(ORIGIN)

        def ready(number):
            _, payment, planned = self.tax(number)
            go = self.go(planned, payment, "fregi", session)
            self.assertEqual(self.pay("execute", **go)["error"], "prepare_first")
            opened = self.pay("prepare", **go)
            self.assertEqual((opened["state"], opened["call"]["status"]), ("prepared", "asked"), opened)
            self.assertEqual([r["payload"]["step"]["url"] for r in self.steps()], [ORIGIN + "/fc/direct/"])
            return dict(go, version=opened["version"])

        go = ready("000000000014")
        pending = self.pay("execute", **go)
        self.assertEqual((pending["call"]["status"], pending["submitted"]), ("pending", None), pending)
        self.assertIn("error", self.pay("execute", **go))
        self.assertEqual(self.steps(), [])

        self.rules(True, 'currency = "JPY", each = 12123, month = 100000, payees = ["jp-tax:00000"]')
        go = ready("000000000015")
        changed = dict(go["payment"], fee=124, total=12124)
        for bad in (dict(reference=other), dict(unpaid_confirmed=False), dict(payment=changed), dict(method="fake")):
            self.assertIn("error", self.pay("execute", **dict(go, **bad)))
        # The page was not the one asked for: nothing was pressed, so it may be asked again.
        reply, steps = self.browser({"state": "not_started", "reason": "page_mismatch"}, lambda: self.pay("execute", **go))
        self.assertEqual((reply["state"], reply["call"]["status"], reply["call"]["reason"]),
                         ("prepared", "not_started", "page_mismatch"), reply)
        self.assertEqual(len(steps), 1)
        go["version"] = reply["version"]

        def race():
            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                return list(pool.map(lambda _: self.pay("execute", **go), range(2)))
        replies, steps = self.browser({"state": "dispatched"}, race)
        self.assertEqual([r["call"]["status"] for r in replies if "call" in r], ["asked"], replies)
        self.assertEqual([s["op"] for s in steps], ["run_procedure"])
        # What the page compares, and nothing it does not need.
        self.assertEqual((steps[0]["procedure"], steps[0]["input"]["total"]), ("fregi-card", 12123))
        for hidden in ("000000000015", "a" * 64):
            self.assertNotIn(hidden, json.dumps(steps))
        current = self.pay("status", id=go["id"])
        self.assertIsNone(current["submitted"])
        self.assertIn("act", current["attempt"])
        checked = self.pay("check", id=go["id"], version=current["version"])
        self.assertEqual((checked["version"], checked["submitted"]), (current["version"], None), "a click is no payment")
        self.assertIn("error", self.pay("execute", **dict(go, version=current["version"])))
        # The page was pressed a moment ago: it is too early to say that nothing was paid.
        self.assertEqual(self.pay("not_paid", id=go["id"], version=current["version"], payment=go["payment"], unpaid_confirmed=True,
                                  reason="too early")["error"], "submission_still_possible_check_history")
        self.assertEqual(self.steps(), [])

    def test_another_kind_of_method_pays_other_bills(self):
        """No browser, no tax, no yen: several bills in one payment through a plain connector."""
        self.rules(True, 'currency = "USD", each = 90500, month = 1000000, payees = ["power:0001", "rent:room-2"]')
        items = [dict(payee=p, bill=b * 64, amount=n, document_sha256="a" * 64)
                 for p, b, n in (("power:0001", "1", 500), ("rent:room-2", "2", 90000))]
        payment = self.request(items, "USD", 0)
        planned = self.pay("plan", payment=payment)
        self.assertEqual(planned["methods"], ["fake"], planned)
        # One of its bills with another: refused whole, and the other bill stays free.
        third = dict(items[1], bill="3" * 64)
        self.assertEqual(self.pay("plan", payment=self.request([items[0], third], "USD", 0))["error"], "already_registered")
        alone = self.pay("plan", payment=self.request([third], "USD", 0))
        self.assertEqual(alone["state"], "planned", alone)

        self.said.write_text("declined")
        go = self.go(planned, payment, "fake")
        declined = self.pay("execute", **go)
        self.assertEqual((declined["state"], declined["call"]["reason"]), ("planned", "declined"), declined)
        self.said.write_text('{"state": "reported"}')
        paid = self.pay("execute", **dict(go, version=declined["version"]))
        self.assertEqual((paid["state"], paid["submitted"]), ("reported", None), paid)
        first, second = [json.loads(line)["arguments"] for line in self.log.read_text().splitlines()]
        self.assertNotEqual(first["attempt"], second["attempt"])
        self.assertEqual(second["items"], [{k: i[k] for k in ("payee", "bill", "amount")} for i in items])
        self.assertIn("error", self.pay("execute", **dict(go, version=paid["version"])))
        done = self.pay("settle", id=planned["id"], version=paid["version"], payment=payment, evidence="statement",
                        receipt_sha256="b" * 64)
        self.assertEqual((done["state"], done["evidence"]), ("settled", "statement"), done)

        # An unclear answer is not a failure: nothing is asked again until someone looked.
        payment = self.request([third], "USD", 0)
        self.said.write_text('{"state": "processing"}')
        lost = self.pay("execute", **self.go(alone, payment, "fake"))
        self.assertEqual((lost["state"], lost["submitted"]), ("running", None), lost)
        self.assertEqual(self.pay("check", id=alone["id"], version=lost["version"])["version"], lost["version"])
        self.assertEqual(len(self.log.read_text().splitlines()), 3)

        # The program dies after it asked: what it asked is found again by its attempt.
        payment = self.request([dict(third, bill="4" * 64)], "USD", 0)
        planned = self.pay("plan", payment=payment)
        self.said.write_text('{"state": "slow"}')
        go = self.go(planned, payment, "fake")
        died = subprocess.Popen([PAY], cwd=self.scope, env=self.env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True)
        died.stdin.write(json.dumps({"do": dict(op="execute", **go)}))
        died.stdin.close()
        end = time.monotonic() + 30
        while len(self.log.read_text().splitlines()) < 4 and time.monotonic() < end:
            time.sleep(0.02)
        died.kill()
        died.wait()
        current = self.pay("status", id=planned["id"])
        self.assertEqual((current["state"], "act" in current["attempt"]), ("running", False), current)
        found = self.pay("check", id=planned["id"], version=current["version"])
        self.assertRegex(found["call"]["act"] or "", r"^demo/a-", found)
        self.assertIsNone(found["submitted"])
        self.assertIn("error", self.pay("execute", **dict(go, version=current["version"])))
        self.assertEqual(len(self.log.read_text().splitlines()), 4)

    def test_a_future_version_cannot_claim_another_workers_payment(self):
        self.rules(True, 'currency = "USD", each = 500, month = 5000, payees = ["power:0001"]')
        self.said.write_text('{"state":"reported"}')
        payment = self.request([dict(payee="power:0001", bill="1" * 64, amount=500, document_sha256="a" * 64)], "USD", 0)
        planned = self.pay("plan", payment=payment)
        go = self.go(planned, payment, "fake")
        future = dict(go, version=go["version"] + 1)
        # Even before a race, the older body must not be used to evaluate a future transition.
        wrong = self.pay("execute", **dict(future, unpaid_confirmed=False))
        self.assertEqual(wrong["error"], "conflict_check_status")
        barrier = threading.Barrier(2, timeout=10)

        def execute(args):
            barrier.wait()
            return self.pay("execute", **args)

        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            first, second = pool.map(execute, [go, future])
        self.assertEqual(first.get("state"), "reported", first)
        self.assertIn("error", second)
        self.assertEqual(len(self.log.read_text().splitlines()), 1)
        for op in ("cancel", "check"):
            stale = self.pay(op, id=planned["id"], version=planned["version"])
            self.assertEqual(stale["error"], "conflict_check_status")
        self.assertEqual(self.pay("status", id=planned["id"])["state"], "reported")

    def test_a_rule_pays_only_within_its_limit(self):
        """An attempt that failed stays counted: what was asked may have been paid."""
        self.said.write_text('{"state": "reported"}')

        def execute(n, amount, payee="power:0001"):
            payment = self.request([dict(payee=payee, bill=str(n) * 64, amount=amount, document_sha256="a" * 64)], "USD", 0)
            return self.pay("execute", **self.go(self.pay("plan", payment=payment), payment, "fake"))
        self.rules(True)
        self.assertEqual(execute(1, 1)["call"]["status"], "pending", "a rule without a limit pays nothing")
        self.rules(True, 'currency = "USD", each = 500, month = 800, payees = ["power:0001"]')
        self.assertEqual(execute(2, 501)["call"]["status"], "pending")
        self.assertEqual(execute(3, 1, "rent:2")["call"]["status"], "pending")
        self.assertEqual(execute(4, 500)["state"], "reported")
        self.said.write_text("declined")
        self.assertEqual(execute(5, 300)["state"], "planned")
        self.assertEqual(execute(6, 1)["call"]["status"], "pending")
        self.assertEqual(len(self.log.read_text().splitlines()), 2)
        # The same call past the ledger: within the limit, and still not made.
        self.rules(True, 'currency = "USD", each = 500, month = 5000, payees = ["power:0001"]')
        args = json.loads(self.log.read_text().splitlines()[0])["arguments"]
        direct = subprocess.run([CPT, "act", "request", "demo", "--tool", "pay-fake:execute", "--args", json.dumps(args)],
                                cwd=self.scope, env=self.env, text=True, capture_output=True, timeout=30)
        self.assertNotEqual(direct.returncode, 0, direct.stdout)
        self.assertIn("only the extension 'payment'", direct.stderr)
        self.assertEqual(len(self.log.read_text().splitlines()), 2)


if __name__ == "__main__":
    unittest.main()
