"""Paying through cpt-payment (projects/payment), for office.py when ext/office.toml names it.

The books say what is owed and whether the bank paid it. cpt-payment has the attempts, and
is what refuses to pay one bill twice, by whichever method. The books keep only its id."""
import datetime as dt
import json
import os
import time

from cpt_client import Cpt, CptError
from officelib import Bad, locked, sha256
from transfer import items

RESULT = "cpt.payment-result/1"
WINDOW = 600  # from the person's yes to the file: it is made at once, or not


class Payments:
    def __init__(self, exe, method, office):
        if not os.path.isabs(exe) or not os.path.isfile(exe):
            raise Bad(f"ext/office.toml の payment は cpt-payment の絶対パスです: {exe}")
        self.program, self.method, self.office = Cpt(exe, cwd=office.folder), method, office

    def do(self, op, **more):
        # Longer than cpt-payment waits for its method.
        return self.program.send([], {"do": {"op": op, **more}}, RESULT, timeout=300).value

    def request(self, ledger, b, start, end):
        at = lambda t: dt.datetime.fromtimestamp(t, dt.timezone.utc).isoformat()  # noqa: E731
        return {"schema": "cpt.payment-request/1", "compartment": self.office.compartment, "items": items(ledger, b), "currency": "JPY", "fee": 0,
                "total": b["total"], "not_before": at(start), "expires": at(end)}

    def keep(self, ref, **data):
        with locked(self.office.books):
            self.office.ledger().append([{"kind": "pay-payment", "date": str(self.office.today), "data": {"batch": ref, **data}}])

    def free(self, ident, ledger, b, why):
        """End a payment whose run makes no file any more, so that its bills can be paid by another.
        None when it is over, or why it is not."""
        s = self.do("status", id=ident)
        if s["state"] in ("running", "unknown"):
            s = self.do("check", id=ident, version=s["version"])
        if s["state"] == "unknown":
            s = self.do("not_paid", id=ident, version=s["version"], payment=self.request(ledger, b, s["not_before_unix"], s["expires_unix"]), unpaid_confirmed=True, reason=why)
        if s["state"] in ("planned", "prepared"):
            s = self.do("cancel", id=ident, version=s["version"])
        return {"cancelled": None, "running": "前の依頼が、まだ動ける時間です。2分ほど待ってからやり直してください"}.get(
            s["state"], f"支払いの台帳では {s['state']} です。銀行の履歴を確かめ、cpt-payment の README の手順で直してください")

    def plan(self, ref):
        """The payment of this run, planned: a new one, or the one a lost answer left."""
        ledger = self.office.ledger()
        b = ledger.batches[ref]
        for _ in range(len(b["bills"]) + 1):
            start = int(time.time()) // 60 * 60
            try:
                p = self.do("plan", payment=self.request(ledger, b, start, start + WINDOW))
            except CptError as e:
                held = e.message.partition("already_registered: ")[2].strip()
                if not held:
                    raise
                other = next((x for x in ledger.batches.values() if x.get("payment") == held), None)
                if other is None:
                    # Planned, and we died before the books had its id: nothing was asked yet.
                    s = self.do("status", id=held)
                    if s["state"] != "planned":
                        raise Bad(f"同じ請求書が、別の支払い {held}（{s['state']}）にあります") from None
                    self.do("cancel", id=held, version=s["version"])
                elif other["state"] != "cancelled":
                    raise Bad(f"同じ請求書が、支払い {other['id']} にあります") from None
                else:
                    left = self.free(held, ledger, other, f"{other['id']} を取り消した")
                    if left:
                        raise Bad(f"取り消した支払い {other['id']} がまだ終わっていません。{left}") from None
                continue
            self.keep(ref, payment=p["id"])
            return p
        raise Bad("支払いを登録できませんでした。もう一度やり直してください")

    def pay(self, ref):
        """Ask once for the file of an approved run. None when it was made, or why it was not."""
        ledger = self.office.ledger()
        b, p = ledger.batches[ref], None
        if b.get("payment"):
            p = self.do("status", id=b["payment"])
            if p["state"] != "planned" or p["expires_unix"] <= time.time() + 5:
                # The books have no file of it (that is under their lock), so it was not made.
                left = self.free(b["payment"], ledger, b, f"{ref} の振込データは作られていない") if p["state"] != "cancelled" else None
                if left:
                    return left
                p = None
        p = p or self.plan(ref)
        done = self.do("execute", id=p["id"], version=p["version"], method=self.method, reference=ref, occurrence=p["occurrence"],
                       payment=self.request(ledger, b, p["not_before_unix"], p["expires_unix"]), unpaid_confirmed=True, service_available=True)
        call = done.get("call") or {}
        if call.get("status") == "pending":
            return f"cpt queue に {call['act']} の判断が待っています。2分以内に答えると作られます（README の規則を入れると尋ねません）。答えたら、もう一度 pay file {ref}"
        return f"振込データを作れませんでした（{call.get('reason') or call.get('status') or done['state']}、{call.get('act') or 'act なし'}）"

    def settle(self):
        """Tell cpt-payment of the runs the bank shows paid. What could not be told waits for the next time."""
        ledger, notes = self.office.ledger(), []
        for b in [b for b in ledger.batches.values() if b.get("payment") and b["state"] == "done" and not b.get("settled")]:
            rows = sorted(r["row"] for r in ledger.rows.values() if set(r["settles"]) & {x["bill"] for x in b["bills"]})
            try:
                s = self.do("status", id=b["payment"])
                if s["state"] in ("planned", "prepared"):  # paid some other way, before a file was made
                    self.do("cancel", id=b["payment"], version=s["version"])
                elif s["state"] not in ("settled", "cancelled"):
                    self.do("settle", id=b["payment"], version=s["version"], payment=self.request(ledger, b, s["not_before_unix"], s["expires_unix"]),
                            evidence="statement", receipt_sha256=sha256(json.dumps(rows).encode()))
                self.keep(b["id"], settled=True)
            except CptError as e:
                notes.append(f"{b['id']} を支払いの台帳で照合済みにできませんでした（{e.message}）。次に bank か match を動かすと、もう一度試します")
        return notes
