"""A payment run of the solo-office books through cpt-payment, with the built binaries. No bank:
the statement is a file. The World (folders, the person's terminal) is the kit's pilot's."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
BIN = Path(os.environ["CPT_TEST_BIN"]).parent if "CPT_TEST_BIN" in os.environ else ROOT / "target" / "debug"
KIT = ROOT / "kits/solo-office"
PILOT = runpy.run_path(str(ROOT / "eval/solo-business-pilot.py"))
sys.path.insert(0, str(KIT / "bin"))
import officelib as lib  # noqa: E402
import transfer  # noqa: E402

TODAY = "2026-12-20"
RULE = ('owner = "fixture"\n[[rule]]\ndecision = "act"\ncompartment = "studio"\nto = ["pay-transfer"]\ntools = ["execute"]\n'
        'mode = "live"\nirreversible = true\n')
HANA = {"bank_code": "8888", "branch_code": "012", "type": "普通", "number": "7654321", "holder_kana": "サクラ ハナコ"}
UMI = {**HANA, "number": "1112223", "holder_kana": "ウミ シヨウテン"}


class Transfer(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="cpt-transfer-")
        self.addCleanup(folder.cleanup)
        base = Path(folder.name).resolve()
        self.w = w = PILOT["World"](base, BIN, "http://127.0.0.1:1")
        w.person("kit", "install", str(KIT))
        w.person("kit", "adopt", "solo-office", "--compartment", "studio")
        for d in ("solo-profile.toml", "jp-tax.toml"):
            w.person("def", "add", "studio", str(KIT / "examples" / d))
        label = w.folder / ".label.toml"
        label.write_text(label.read_text().replace('"calendar"]', '"calendar", "pay-transfer"]'))
        with open(w.config / "connections.toml", "a") as f:
            f.write(f'[pay-transfer]\nkind = "connector"\ncommand = {json.dumps(sys.executable)}\n'
                    f'args = ["-B", {json.dumps(str(w.config / "kits/solo-office/bin/transfer.py"))}, {json.dumps(str(w.books))}]\n'
                    'effects = { execute = "irreversible" }\nasked_by = { execute = "payment" }\n')
        (w.config / "ext/payment.toml").write_text(
            '[cpt]\nscopes = ["studio"]\n[methods.transfer]\nconnection = "pay-transfer"\nschemes = ["zengin"]\ncurrencies = ["JPY"]\nmax_items = 100\n')
        office = w.config / "ext/office.toml"
        office.write_text(f'payment = {json.dumps(str(BIN / "cpt-payment"))}\n' + office.read_text())
        self.rule(True)

    def rule(self, live):
        (self.w.config / "autonomy.toml").write_text(RULE if live else 'owner = "fixture"\n')
        self.w.person("ext", "accept")
        self.w.person("autonomy", "accept")

    def bills(self, *slips):
        ledger = lib.Ledger(str(self.w.books))
        about, tax = (tomllib.loads((KIT / "examples" / n).read_text(encoding="utf-8")) for n in ("solo-profile.toml", "jp-tax.toml"))
        taker = lib.Taker(ledger, lib.Profile(about), lib.Tax(tax), None, lib.day(TODAY))
        taker.take({"schema": lib.SLIP, "source": "x", "questions": [], "slips": [s for name, number, total, account in slips for s in (
            {"kind": "party", "name": name},
            {"kind": "bill", "party": name, "number": number, "date": "2026-11-20", "due": "2026-12-25", "total": total, "account": account,
             "lines": [{"account": "外注工賃", "amount": total, "rate": 10, "memo": "x"}]})]})
        ledger.append(taker.events)

    def plan(self, yes=True):
        run = self.w.office(TODAY, "pay", "plan", "--on", "2026-12-25")
        if yes:
            self.w.person("queue", "answer", run["question"], "yes")
        return run["batch"]

    def file(self, ref, ok=(0,)):
        return self.w.office(TODAY, "pay", "file", ref, ok=ok)

    def pay(self, op, **more):
        p = subprocess.run([str(BIN / "cpt-payment")], cwd=self.w.folder, env=self.w.env, input=json.dumps({"do": {"op": op, **more}}), text=True, capture_output=True, timeout=60)
        return json.loads(p.stdout)

    def run_of(self, ref):
        return lib.Ledger(str(self.w.books)).batches[ref]

    def test_a_rules_yes_is_no_approval_of_a_transfer(self):
        self.bills(("さくらイラスト", "7", 55000, HANA))
        ref = self.plan()
        path = Path(self.w.env["CPT_STATE_DIR"]) / "queue/queue.json"
        queue = json.loads(path.read_text())
        asked = next(q for q in queue["questions"] if q["id"] == self.run_of(ref)["question"])
        self.assertTrue(asked["person_only"])
        asked["answer"].update(by="policy:r-1 (owner fixture)", via="rule:reader")
        path.write_text(json.dumps(queue))
        refused = self.w.program([sys.executable, "-B", self.w.config / "kits/solo-office/bin/office.py", self.w.cpt, "--today", TODAY, "pay", "file", ref], ok=(2,))
        self.assertIn("規則の AI が承認", str(refused))
        self.assertEqual(self.run_of(ref)["state"], "asked")
        self.assertFalse((self.w.books / "payments").exists())
        self.w.office(TODAY, "pay", "cancel", ref)
        self.assertIsNotNone(self.file(self.plan())["file"], "asked again, the person's own yes makes it")

    def test_a_run_is_paid_once_through_the_common_ledger(self):
        self.bills(("さくらイラスト", "7", 55000, HANA), ("うみ商店", "3", 1200, UMI))
        ref = self.plan(yes=False)
        self.assertIsNone(self.file(ref, ok=(1,))["file"], "no file before the person's yes")
        self.assertFalse((self.w.books / "payments").exists())
        self.w.person("queue", "answer", self.run_of(ref)["question"], "yes")

        made = self.file(ref)
        records = Path(made["file"]).read_bytes().split(b"\r\n")
        self.assertEqual([len(r) for r in records], [120] * 5 + [0])
        self.assertEqual(records[3][:19], b"8000002000000056200")
        state = self.pay("status", id=self.run_of(ref)["payment"])
        self.assertEqual((state["state"], state["submitted"], state["total"]), ("unknown", None, 56200), "a file is not a payment")
        self.assertEqual(self.file(ref)["sha256"], made["sha256"], "asked again, the same file")
        self.assertEqual(self.pay("status", id=state["id"])["version"], state["version"], "and nothing asked of the method")

        # Cancelled, the same bills go into a new run at once, and the old file is gone.
        cancelled = self.w.office(TODAY, "pay", "cancel", ref)
        self.assertNotIn("台帳", cancelled["warning"])
        self.assertFalse(Path(made["file"]).exists())
        old = self.pay("status", id=state["id"])
        self.assertEqual((old["state"], old["not_paid"]["reason"]), ("cancelled", f"{ref} を取り消した"))
        again = self.plan()
        made = self.file(again)
        self.assertNotEqual(self.run_of(again)["payment"], state["id"])

        # The bank shows both: the common ledger is settled by the statement.
        rows = [("2026/12/25", "55000", "", "サクラ ハナコ", 100000), ("2026/12/25", "1200", "", "ウミ シヨウテン", 98800)]
        bank = self.w.office("2026-12-28", "bank", str(PILOT["statement"](self.w.base / "dec.csv", rows)), ok=(0, 1))
        for r in bank["rows"]:
            if r["suspense"]:
                self.w.office("2026-12-28", "match", r["row"], "B-2026-001" if r["out"] == 55000 else "B-2026-002")
        run = self.run_of(again)
        self.assertEqual((run["state"], run.get("settled")), ("done", True), bank)
        paid = self.pay("status", id=run["payment"])
        self.assertEqual((paid["state"], paid["evidence"]), ("settled", "statement"))

    def test_the_connector_makes_only_the_file_that_was_approved(self):
        """Whoever calls it: here past the ledger, in its name, with a rule that lets every call through."""
        self.bills(("さくらイラスト", "7", 55000, HANA))
        ref = self.plan(yes=False)
        ledger = lib.Ledger(str(self.w.books))
        args = {"schema": "cpt.payment-method/1", "attempt": "t-1", "reference": ref, "currency": "JPY", "fee": 0, "total": 55000, "expires": int(time.time()) + 60,
                "items": [{k: i[k] for k in ("payee", "bill", "amount")} for i in transfer.items(ledger, ledger.batches[ref])]}

        def ask(**more):
            a = self.w.json("act", "request", "studio", "--tool", "pay-transfer:execute", "--args", json.dumps({**args, **more}), "--ext", "payment", ok=(0, 1))
            return a["outcome"], a["answer"]["result"]["content"][0]["text"]
        self.assertEqual(ask(), ("error", "no_approved_run"), "not answered yet")
        books = str(self.w.books)
        ledger.append([{"kind": "pay-state", "date": TODAY, "data": {"batch": ref, "state": "approved", "from": transfer.sender(
            {"bank_code": "9999", "branch_code": "001", "number": "1234567", "client_code": "0000000000", "holder_kana": "ミホン"})}}])
        other = [{**args["items"][0], "payee": "zengin:8888-012-1-0000000"}]
        for more, why in ((dict(items=other), "another_run"), (dict(total=1), "another_run"), (dict(items=[]), "another_run"),
                          (dict(expires=int(time.time()) - 1), "expired"), (dict(currency="USD"), "invalid_input"), (dict(reference="P-1"), "no_approved_run")):
            self.assertEqual(ask(**more), ("error", why))
        self.assertFalse(os.path.exists(transfer.path_of(books, ref)))
        # Two at once: one makes it.
        said = []
        callers = [threading.Thread(target=lambda n=n: said.append(ask(attempt=f"t-{n}"))) for n in (2, 3)]
        [t.start() for t in callers]
        [t.join() for t in callers]
        self.assertEqual(sorted(s[0] for s in said), ["error", "ok"], said)
        self.assertEqual(self.run_of(ref)["state"], "written")

    def test_a_failure_nobody_foresaw_is_never_answered_as_not_made(self):
        """cpt-payment reads an error as "not started" and may pay again: only Bad is one."""
        with mock.patch.object(transfer, "execute", side_effect=transfer.Bad("expired")):
            self.assertIs(transfer.call("/books", "execute", {})["isError"], True)
        with mock.patch.object(transfer, "execute", side_effect=OSError("disk full")), self.assertRaises(OSError):
            transfer.call("/books", "execute", {})

    def test_without_a_rule_the_act_waits_and_a_cancelled_run_is_not_made_by_a_late_yes(self):
        self.bills(("さくらイラスト", "7", 55000, HANA))
        self.rule(False)
        ref = self.plan()
        waits = self.file(ref, ok=(1,))
        self.assertIn("cpt queue", waits["why"], waits)
        act = next(a for a in self.w.json("act", "list")["items"] if a["status"] == "pending")["act"]
        cancelled = self.w.office(TODAY, "pay", "cancel", ref)
        self.assertIn("支払いの台帳にはまだ残っています", cancelled["warning"])
        # The bill is still the first payment's: nothing new while that may be made.
        again = self.plan()
        self.w.program([sys.executable, "-B", self.w.config / "kits/solo-office/bin/office.py", self.w.cpt, "--today", TODAY, "pay", "file", again], ok=(2,))
        self.w.json("act", "withdraw", act)
        self.rule(True)
        self.assertTrue(Path(self.file(again)["file"]).exists(), "withdrawn, it can no longer be made: the bill is free")
        self.assertFalse((self.w.books / f"payments/{ref}.txt").exists())

    def test_a_bill_paid_before_its_file_was_made_leaves_nothing_open(self):
        self.bills(("さくらイラスト", "7", 55000, HANA))
        self.rule(False)
        ref = self.plan()
        self.file(ref, ok=(1,))
        act = next(a for a in self.w.json("act", "list")["items"] if a["status"] == "pending")["act"]
        self.w.json("act", "withdraw", act)
        s = self.pay("status", id=self.run_of(ref)["payment"])
        self.assertEqual(self.pay("check", id=s["id"], version=s["version"])["state"], "planned")
        rows = [("2026/12/22", "55000", "", "サクラ ハナコ", 100000)]
        bank = self.w.office("2026-12-28", "bank", str(PILOT["statement"](self.w.base / "dec.csv", rows)), ok=(0, 1))
        for r in bank["rows"]:
            if r["suspense"]:
                bank = self.w.office("2026-12-28", "match", r["row"], "B-2026-001")
        self.assertNotIn("payments", bank)
        self.assertEqual((self.run_of(ref)["settled"], self.pay("status", id=s["id"])["state"]), (True, "cancelled"))


if __name__ == "__main__":
    unittest.main()
