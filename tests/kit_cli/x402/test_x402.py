"""cpt-payment, cpt act and cpt-x402 together, with a seller on this machine. No chain and no money.

The wallet's key is a public test key and the network is a test network's name. The seller and
the tree are those of trial.py, so the trial on the test network is tested too.
"""
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(Path(__file__).parent))
import trial  # noqa: E402

CPT = Path(os.environ.get("CPT_TEST_BIN", ROOT / "target/debug" / ("cpt.exe" if os.name == "nt" else "cpt")))
KEY = "46" * 32
PAYER = "0x9d8A62f656a8d1615C1294fd71e9CFb3E4855A4F"
ACCOUNT = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C"


class Fake:
    """A facilitator and a chain in one: it makes a transfer that has not ended, once."""

    def __init__(self):
        self.made, self.units = set(), 1_000_000

    def settle(self, payload, terms):
        a = payload["payload"]["authorization"]
        if time.time() >= int(a["validBefore"]) or a["nonce"] in self.made:
            return dict(success=False, errorReason="invalid_transaction_state", transaction="", network=trial.NETWORK)
        assert (a["to"], a["value"]) == (terms["payTo"], terms["amount"])
        self.made.add(a["nonce"])
        self.units -= int(a["value"])
        return dict(success=True, transaction="0x" + "ab" * 32, network=trial.NETWORK, payer=a["from"])

    def balance(self, _):
        return self.units

    def used(self, _, nonce):
        return nonce in self.made


class Purchase(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.chain = Fake()
        self.seller = trial.Seller(ACCOUNT, self.chain.settle, price=1_500_000)
        self.addCleanup(self.seller.end)
        self.tree = trial.Tree(Path(folder.name).resolve(), CPT, self.seller, KEY)

    def test_a_purchase_within_the_limit_is_made_once_and_kept(self):
        quote = self.tree.quote()
        self.assertEqual(quote, dict(payee=f"x402:{trial.NETWORK}:{ACCOUNT}", currency="USD", amount=150))
        self.assertEqual((self.seller.paid, self.tree.address()), ([], PAYER))

        done = self.tree.buy(quote["amount"])
        self.assertEqual((done["state"], len(self.seller.paid)), ("reported", 1), done)
        sent = self.seller.paid[0]["payload"]
        self.assertEqual((sent["authorization"]["to"], sent["authorization"]["value"]), (ACCOUNT, "1500000"))
        record = self.tree.record(done["attempt"]["id"])
        self.assertEqual((record["state"], record["nonce"]), ("reported", sent["authorization"]["nonce"]), record)
        self.assertEqual((self.tree.scope / "work/pay-x402" / record["content"]["file"]).read_bytes(), b"the data")
        # What cpt keeps of the call holds neither the key nor the signature.
        act = self.tree.run(CPT, "act", "show", done["call"]["act"])
        for hidden in (KEY, sent["signature"]):
            self.assertNotIn(hidden, act + json.dumps(record))

    def test_another_price_or_too_large_a_one_sends_nothing(self):
        other = self.tree.buy(149)
        self.assertEqual((other["state"], other["call"]["reason"]), ("planned", "price_is_not_the_approved_amount"), other)
        self.seller.price = 2_010_000
        self.assertEqual(self.tree.buy(201)["call"]["status"], "pending", "past the rule's limit a person decides")
        self.assertEqual(self.seller.paid, [])

    def test_a_lost_answer_is_not_asked_again(self):
        self.seller.case = "lost"
        lost = self.tree.buy(150)
        self.assertEqual((lost["state"], lost["submitted"], len(self.seller.paid)), ("running", None, 1), lost)
        self.assertEqual(self.tree.pay("check", id=lost["id"], version=lost["version"])["submitted"], None)
        self.assertEqual(len(self.seller.paid), 1)
        record = self.tree.record(lost["attempt"]["id"])
        self.assertEqual((record["state"], record["reason"]), ("unknown", "answer_was_lost"), record)
        self.assertLessEqual(record["valid_before"], lost["attempt"]["until"])

    def test_the_trial_tells_a_transfer_that_was_made_from_one_that_was_not(self):
        said, fake = [], Fake()
        wait, trial.settled_state = trial.settled_state, lambda chain, record: wait(chain, record, patience=0)
        self.addCleanup(setattr, trial, "settled_state", wait)
        wrong = trial.trial(CPT, KEY, ACCOUNT, list(trial.CASES), fake, fake, said.append, seconds=12)
        self.assertEqual(wrong, 0, said)
        self.assertEqual([json.loads(s)["made"] for s in said[1:-1]], [True, True, False, False], said)
        self.assertEqual(json.loads(said[-1])["spent"], 2 * trial.CENT)
        fake.units = 1
        self.assertEqual(trial.trial(CPT, KEY, ACCOUNT, ["ok"], fake, fake, said.append), 1, "an empty wallet is said at once")


if __name__ == "__main__":
    unittest.main()
