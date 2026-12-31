#!/usr/bin/env python3
"""Try cpt-x402 on Base Sepolia, a test network whose USDC is worth nothing.

    trial.py --key-file <file> --pay-to <address> [--bin target/debug] [--case ok ...]

It sells to itself: a seller on this machine, whose transfers a public facilitator submits.
cpt, cpt-payment and cpt-x402 are the real ones, in a temporary tree with settings, rules and
secrets of their own, so nothing of the person's own installation is read or changed. Each case
ends with what the token contract says of the transfer's nonce, not with what the seller said.
"""
import argparse
import base64
import datetime as dt
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

# Written here and not an option: this program has no way to a network where money is real.
NETWORK = "eip155:84532"
TOKEN = "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
FACILITATOR = "https://x402.org/facilitator"
RPC = "https://sepolia.base.org"
CENT = 10_000
# What the seller does with a signed transfer -> (what cpt-payment then says, was it made).
CASES = {
    "ok": ("reported", True),  # settles it and says so
    "lost": ("running", True),  # settles it and hangs up
    "dropped": ("running", False),  # hangs up and never settles it
    "expired": ("running", False),  # settles it only once it has ended
}


def b64(value):
    return base64.b64encode(json.dumps(value).encode()).decode()


def ask(url, body):
    """POST JSON, also where the facilitator has moved to (urllib follows no such redirect)."""
    for _ in range(4):
        request = urllib.request.Request(url, json.dumps(body).encode(), {"Content-Type": "application/json", "User-Agent": "cpt-x402-trial"})
        try:
            with urllib.request.urlopen(request, timeout=60) as r:
                return json.loads(r.read(1 << 20))
        except urllib.error.HTTPError as e:
            to = e.headers.get("Location", "")
            if e.code not in (307, 308) or not to.startswith("https://"):
                raise RuntimeError(f"{url} answered {e.code}: {e.read(500)!r}") from None
            url = to
    raise RuntimeError("too many redirects")


class Facilitator:
    """The public one, for a seller; it pays the gas."""

    def __init__(self, url=FACILITATOR):
        self.url = url

    def settle(self, payload, terms):
        return ask(self.url + "/settle", dict(x402Version=2, paymentPayload=payload, paymentRequirements=terms))


class Chain:
    def __init__(self, url=RPC):
        self.url = url

    def call(self, data):
        said = ask(self.url, dict(jsonrpc="2.0", id=1, method="eth_call", params=[dict(to=TOKEN, data=data), "latest"]))
        if "result" not in said:
            raise RuntimeError(f"the node said {said.get('error')}")
        return int(said["result"], 16)

    def balance(self, address):
        return self.call("0x70a08231" + address[2:].rjust(64, "0"))

    def used(self, address, nonce):
        """EIP-3009's authorizationState: whether this transfer was made."""
        return self.call("0xe94a0102" + address[2:].rjust(64, "0") + nonce[2:]) == 1


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        at = self.server
        signed = self.headers.get("PAYMENT-SIGNATURE")
        if signed is None:
            required = dict(x402Version=2, resource=dict(url=at.url), accepts=[at.terms()])
            return self.answer(402, b"{}", ("PAYMENT-REQUIRED", b64(required)))
        payload = json.loads(base64.b64decode(signed))
        at.paid.append(payload)
        if at.case == "dropped":
            return self.connection.close()
        if at.case == "expired":
            ends = int(payload["payload"]["authorization"]["validBefore"])
            time.sleep(max(0, ends + 2 - time.time()))
        try:
            settled = at.settle(payload, at.terms())
        except Exception as e:  # noqa: BLE001 - whatever it is, the seller did not settle
            print(f"  the facilitator refused: {e}", file=sys.stderr)
            settled = dict(success=False, errorReason="unexpected_settle_error", transaction="", network=NETWORK)
        at.settled.append(settled)
        if at.case != "ok":
            return self.connection.close()
        self.answer(200 if settled.get("success") else 402, b"the data", ("PAYMENT-RESPONSE", b64(settled)))

    def answer(self, status, body, header):
        self.send_response(status)
        self.send_header(*header)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Seller(ThreadingHTTPServer):
    """A seller on this machine's loopback address, that misbehaves as `case` says."""
    daemon_threads = True

    def __init__(self, pay_to, settle, price=CENT, seconds=60):
        super().__init__(("127.0.0.1", 0), Handler)
        self.pay_to, self.settle, self.price, self.seconds = pay_to, settle, price, seconds
        self.case, self.paid, self.settled = "ok", [], []
        self.url = f"http://127.0.0.1:{self.server_port}/data"
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def terms(self):
        return dict(scheme="exact", network=NETWORK, amount=str(self.price), asset=TOKEN, payTo=self.pay_to,
                    maxTimeoutSeconds=self.seconds, extra=dict(name="USDC", version="2"))

    def end(self):
        self.shutdown()
        self.server_close()


class Tree:
    """cpt with cpt-payment and cpt-x402 set up in `base`, for one compartment `demo`."""

    def __init__(self, base, cpt, seller, key, each=200):
        self.cpt, self.key = Path(cpt), key
        self.payment, self.x402 = (self.cpt.with_name(n + self.cpt.suffix) for n in ("cpt-payment", "cpt-x402"))
        self.payee = f"x402:{NETWORK}:{seller.pay_to}"
        self.scope, config = base / "tree/demo", base / "config"
        self.scope.mkdir(parents=True)
        (config / "ext").mkdir(parents=True)
        (self.scope.parent / ".cpt-root.toml").write_text("")
        (self.scope / ".label.toml").write_text('compartment = "demo"\n')
        self.offers = config / "x402.toml"
        self.offers.write_text(f'''
[tokens.usdc]
network = "{NETWORK}"
asset = "{TOKEN}"
name = "USDC"
version = "2"
decimals = 6
[offers.data]
url = "{seller.url}"
token = "usdc"
pay_to = "{seller.pay_to}"
''')
        (config / "ext/payment.toml").write_text('''
[cpt]
scopes = ["demo"]
[methods.x402]
connection = "pay-x402"
schemes = ["x402"]
currencies = ["USD"]
''')
        (config / "connections.toml").write_text(f'''
[pay-x402]
kind = "connector"
command = {json.dumps(str(self.x402))}
args = ["serve", "--offers", {json.dumps(str(self.offers))}, "--out", "{{work}}"]
env = {{ CPT_X402_KEY = "{{secret:x402}}" }}
effects = {{ execute = "irreversible" }}
spend = {{ execute = {{ amount = "total", currency = "currency", to = "items.payee" }} }}
asked_by = {{ execute = "payment" }}
''')
        (config / "autonomy.toml").write_text(f'''
owner = "trial"
[[rule]]
decision = "act"
compartment = "demo"
mode = "live"
irreversible = true
spend = {{ currency = "USD", each = {each}, month = 1000, payees = ["{self.payee}"] }}
[[rule]]
decision = "secret-set"
compartment = "demo"
what = ["x402"]
mode = "live"
''')
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        self.env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
        self.run(self.cpt, "secret", "set", "demo", "x402", data=key + "\n")
        self.run(self.cpt, "intake", "poll", "--no-run")  # the first use takes the operator's files
        self.bills = 0

    def run(self, *args, data="", codes=(0,), **env):
        p = subprocess.run(args, cwd=self.scope, env=dict(self.env, **env), input=data, text=True, capture_output=True, timeout=240)
        if self.key in p.stdout + p.stderr:
            raise RuntimeError("the key was printed")
        if p.returncode not in codes:
            raise RuntimeError(p.stderr + p.stdout)
        return p.stdout

    def address(self):
        return self.run(self.x402, "address", CPT_X402_KEY=self.key).strip()

    def quote(self):
        return json.loads(self.run(self.x402, "quote", "--offers", self.offers, "data"))

    def pay(self, op, **more):
        return json.loads(self.run(self.payment, data=json.dumps({"do": dict(op=op, **more)}), codes=(0, 2)))

    def buy(self, cents):
        now = dt.datetime.now(dt.timezone.utc).replace(second=0, microsecond=0)
        self.bills += 1
        item = dict(payee=self.payee, bill=str(self.bills) * 64, amount=cents, document_sha256="a" * 64)
        payment = dict(schema="cpt.payment-request/1", compartment="demo", items=[item], currency="USD", fee=0, total=cents,
                       not_before=now.isoformat(), expires=(now + dt.timedelta(minutes=10)).isoformat())
        planned = self.pay("plan", payment=payment)
        if planned.get("methods") != ["x402"]:
            raise RuntimeError(planned)
        return self.pay("execute", id=planned["id"], version=planned["version"], method="x402", reference="data",
                        occurrence=planned["occurrence"], payment=payment, unpaid_confirmed=True, service_available=True)

    def record(self, attempt):
        return json.loads((self.scope / "work/pay-x402" / (attempt + ".json")).read_text())


def settled_state(chain, record, patience=20):
    """Whether the transfer was made, asked once it no longer can be (or as soon as it was)."""
    while True:
        used = chain.used(record["from"], record["nonce"])
        if used or time.time() > record["valid_before"] + patience:
            return used
        time.sleep(3)


def trial(cpt, key, pay_to, cases, facilitator, chain, out=print, **more):
    """Runs `cases`; how many did not end as they should."""
    wrong = 0
    with tempfile.TemporaryDirectory() as folder:
        seller = Seller(pay_to, facilitator.settle, **more)
        try:
            tree = Tree(Path(folder).resolve(), cpt, seller, key, each=1)
            payer = tree.address()
            before = chain.balance(payer)
            out(json.dumps(dict(payer=payer, units=before)))
            if before < CENT * len(cases):
                out(f"the wallet holds {before} units and the trial needs {CENT * len(cases)}: get test USDC for it first (projects/x402/README.md)")
                return len(cases)
            for case in cases:
                seller.case = case
                done = tree.buy(tree.quote()["amount"])
                if "attempt" not in done:
                    out(json.dumps(dict(case=case, passed=False, said=done)))
                    wrong += 1
                    continue
                record = tree.record(done["attempt"]["id"])
                made = settled_state(chain, record) if "nonce" in record else False
                passed = (done["state"], made) == CASES[case]
                wrong += not passed
                out(json.dumps(dict(case=case, passed=passed, state=done["state"], reason=record.get("reason"), made=made,
                                    nonce=record.get("nonce"), transaction=(seller.settled or [{}])[-1].get("transaction"))))
                seller.settled.clear()
            out(json.dumps(dict(payer=payer, units=chain.balance(payer), spent=before - chain.balance(payer))))
        finally:
            seller.end()
    return wrong


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--key-file", type=Path, required=True, help="the private key of a wallet used for nothing else")
    p.add_argument("--pay-to", required=True, help="another address of yours, which receives the test USDC")
    p.add_argument("--bin", type=Path, default=Path("target/debug"))
    p.add_argument("--case", nargs="+", choices=CASES, default=list(CASES))
    a = p.parse_args()
    cpt = (a.bin / ("cpt.exe" if os.name == "nt" else "cpt")).resolve()
    return 1 if trial(cpt, a.key_file.read_text().strip(), a.pay_to, a.case, Facilitator(), Chain()) else 0


if __name__ == "__main__":
    sys.exit(main())
