"""cpt-payment, cpt act and cpt-x402 together, with a seller on this machine. No chain and no money.

The wallet's key is a public test key and the network is a test network's name.
"""
import base64
import datetime as dt
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[3]
CPT = Path(os.environ.get("CPT_TEST_BIN", ROOT / "target/debug" / ("cpt.exe" if os.name == "nt" else "cpt")))
PAY, X402 = (CPT.with_name(n + CPT.suffix) for n in ("cpt-payment", "cpt-x402"))
KEY = "46" * 32
ACCOUNT = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C"
PAYEE = "x402:eip155:84532:" + ACCOUNT
TOKEN = "0x036CbD53842c5426634e7929541eC2318f3dCF7e"


def b64(value):
    return base64.b64encode(json.dumps(value).encode()).decode()


class Seller(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        at = self.server
        paid = self.headers.get("PAYMENT-SIGNATURE")
        if paid is None:
            terms = dict(scheme="exact", network="eip155:84532", amount=str(at.price), asset=TOKEN, payTo=ACCOUNT,
                         maxTimeoutSeconds=60, extra=dict(name="USDC", version="2"))
            head = ("PAYMENT-REQUIRED", b64(dict(x402Version=2, resource=dict(url=at.url), accepts=[terms])))
            return self.answer(402, b"{}", head)
        at.paid.append(json.loads(base64.b64decode(paid)))
        if at.lose:
            return self.connection.close()
        settled = dict(success=True, transaction="0x" + "ab" * 32, network="eip155:84532")
        self.answer(200, b"the data", ("PAYMENT-RESPONSE", b64(settled)))

    def answer(self, status, body, header):
        self.send_response(status)
        self.send_header(*header)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Purchase(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = Path(folder.name).resolve()
        self.seller = HTTPServer(("127.0.0.1", 0), Seller)
        self.seller.price, self.seller.paid, self.seller.lose = 1_500_000, [], False
        self.seller.url = f"http://127.0.0.1:{self.seller.server_port}/data"
        threading.Thread(target=self.seller.serve_forever, daemon=True).start()
        self.addCleanup(self.seller.server_close)
        self.addCleanup(self.seller.shutdown)

        self.scope, self.config = base / "tree/demo", base / "config"
        self.scope.mkdir(parents=True)
        (self.config / "ext").mkdir(parents=True)
        (self.scope.parent / ".cpt-root.toml").write_text("")
        (self.scope / ".label.toml").write_text('compartment = "demo"\n')
        self.offers = self.config / "x402.toml"
        self.offers.write_text(f'''
[tokens.usdc]
network = "eip155:84532"
asset = "{TOKEN}"
name = "USDC"
version = "2"
decimals = 6
[offers.data]
url = "{self.seller.url}"
token = "usdc"
pay_to = "{ACCOUNT}"
''')
        (self.config / "ext/payment.toml").write_text('''
[cpt]
scopes = ["demo"]
[methods.x402]
connection = "pay-x402"
schemes = ["x402"]
currencies = ["USD"]
''')
        (self.config / "connections.toml").write_text(f'''
[pay-x402]
kind = "connector"
command = {json.dumps(str(X402))}
args = ["serve", "--offers", {json.dumps(str(self.offers))}, "--out", "{{work}}"]
env = {{ CPT_X402_KEY = "{{secret:x402}}" }}
effects = {{ execute = "irreversible" }}
spend = {{ execute = {{ amount = "total", currency = "currency", to = "items.payee" }} }}
asked_by = {{ execute = "payment" }}
''')
        (self.config / "autonomy.toml").write_text(f'''
owner = "fixture"
[[rule]]
decision = "act"
compartment = "demo"
mode = "live"
irreversible = true
spend = {{ currency = "USD", each = 200, month = 1000, payees = ["{PAYEE}"] }}
[[rule]]
decision = "secret-set"
compartment = "demo"
what = ["x402"]
mode = "live"
''')
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        self.env.update(CPT_CONFIG_DIR=str(self.config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
        self.run_ok(CPT, "secret", "set", "demo", "x402", data=KEY + "\n")
        self.run_ok(CPT, "intake", "poll", "--no-run")  # the first use takes the operator's files
        self.bills = 0

    def run_ok(self, *args, data=""):
        p = subprocess.run(args, cwd=self.scope, env=self.env, input=data, text=True, capture_output=True, timeout=90)
        self.assertEqual(p.returncode, 0, p.stderr + p.stdout)
        self.assertNotIn(KEY, p.stdout + p.stderr)
        return p.stdout

    def pay(self, op, **more):
        p = subprocess.run([PAY], cwd=self.scope, env=self.env, input=json.dumps({"do": dict(op=op, **more)}), text=True,
                           capture_output=True, timeout=90)
        self.assertIn(p.returncode, (0, 2), p.stderr)
        self.assertNotIn(KEY, p.stdout + p.stderr)
        return json.loads(p.stdout)

    def buy(self, cents):
        now = dt.datetime.now(dt.timezone.utc).replace(second=0, microsecond=0)
        self.bills += 1
        item = dict(payee=PAYEE, bill=str(self.bills) * 64, amount=cents, document_sha256="a" * 64)
        payment = dict(schema="cpt.payment-request/1", compartment="demo", items=[item], currency="USD", fee=0, total=cents,
                       not_before=now.isoformat(), expires=(now + dt.timedelta(minutes=10)).isoformat())
        planned = self.pay("plan", payment=payment)
        self.assertEqual(planned["methods"], ["x402"], planned)
        return self.pay("execute", id=planned["id"], version=planned["version"], method="x402", reference="data",
                        occurrence=planned["occurrence"], payment=payment, unpaid_confirmed=True, service_available=True)

    def records(self):
        found = [json.loads(p.read_text()) for p in (self.scope / "work/pay-x402").glob("*.json")]
        return {r["attempt"]: r for r in found}

    def test_a_purchase_within_the_limit_is_made_once_and_kept(self):
        quote = json.loads(self.run_ok(X402, "quote", "--offers", self.offers, "data"))
        self.assertEqual(quote, dict(payee=PAYEE, currency="USD", amount=150))
        self.assertEqual(self.seller.paid, [])

        done = self.buy(quote["amount"])
        self.assertEqual((done["state"], len(self.seller.paid)), ("reported", 1), done)
        attempt = done["attempt"]["id"]
        sent = self.seller.paid[0]["payload"]
        self.assertEqual((sent["authorization"]["to"], sent["authorization"]["value"]), (ACCOUNT, "1500000"))
        record = self.records()[attempt]
        self.assertEqual((record["state"], record["nonce"]), ("reported", sent["authorization"]["nonce"]), record)
        self.assertEqual((self.scope / "work/pay-x402" / record["content"]["file"]).read_bytes(), b"the data")
        # What cpt keeps of the call holds neither the key nor the signature.
        act = self.run_ok(CPT, "act", "show", done["call"]["act"])
        for hidden in (KEY, sent["signature"]):
            self.assertNotIn(hidden, act + json.dumps(record))

    def test_another_price_or_too_large_a_one_sends_nothing(self):
        other = self.buy(149)
        self.assertEqual((other["state"], other["call"]["reason"]), ("planned", "price_is_not_the_approved_amount"), other)
        self.seller.price = 2_010_000
        self.assertEqual(self.buy(201)["call"]["status"], "pending", "past the rule's limit a person decides")
        self.assertEqual(self.seller.paid, [])

    def test_a_lost_answer_is_not_asked_again(self):
        self.seller.lose = True
        lost = self.buy(150)
        self.assertEqual((lost["state"], lost["submitted"], len(self.seller.paid)), ("running", None, 1), lost)
        self.assertEqual(self.pay("check", id=lost["id"], version=lost["version"])["submitted"], None)
        self.assertEqual(len(self.seller.paid), 1)
        record = self.records()[lost["attempt"]["id"]]
        self.assertEqual((record["state"], record["reason"]), ("unknown", "answer_was_lost"), record)
        self.assertLessEqual(record["valid_before"], lost["attempt"]["until"])


if __name__ == "__main__":
    unittest.main()
