#!/usr/bin/env python3
"""The bank transfer file (総合振込) of an approved payment run, and the payment method that makes it.

As a program it is a connector for cpt-payment (cpt.payment-method/1), named in connections.toml:

    transfer.py /abs/office-books

`execute` makes the file only for a run the person said yes to, as the books say it, and only
when the request is that very run: bills, accounts and total. Whoever calls it, and with
whatever, no other file is made, and none twice. Standard library only."""
import json
import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from officelib import Bad, Ledger, day, locked, save, sha256, zengin  # noqa: E402

METHOD = "cpt.payment-method/1"
MAX_LINE = 1024 * 1024
KINDS = {"普通": "1", "当座": "2"}
MINE = {"bank_code": 4, "branch_code": 3, "number": 7, "client_code": 10}


def sender(bank):
    """The owner's account as the file's first record needs it."""
    for k, n in MINE.items():
        if not re.match(rf"\d{{{n}}}\Z", str(bank.get(k, ""))):
            raise Bad(f"定義の bank.{k} は数字{n}桁です（総合振込のデータに要ります）")
    return {k: bank.get(k) for k in (*MINE, "holder_kana", "bank_name", "branch_name", "type")}


def records(me, b):
    """The Zengin record format: 120-byte records, JIS (half-width kana as one byte)."""
    text = lambda v, n: zengin(v)[:n].ljust(n)  # noqa: E731
    kana = lambda v, n: " " * n if not v or re.search(r"[^\u3000-\u30ffｦ-ﾟ\x20-\x7e]", v) else text(v, n)  # noqa: E731  (names in kanji are optional: blank)
    on = day(b["on"])
    out = ["1" + "21" + "0" + me["client_code"] + text(me["holder_kana"], 40) + f"{on:%m%d}" + me["bank_code"] + kana(me.get("bank_name"), 15)
           + me["branch_code"] + kana(me.get("branch_name"), 15) + KINDS[me.get("type") or "普通"] + me["number"] + " " * 17]
    for r in b["bills"]:
        a = r["account"]
        out.append("2" + a["bank_code"] + kana(a["bank_name"], 15) + a["branch_code"] + kana(a["branch_name"], 15) + " " * 4 + KINDS[a["type"]] + a["number"]
                   + text(a["holder_kana"], 30) + f"{r['amount']:010d}" + " " + " " * 20 + "7" + " " + " " * 7)
    out.append("8" + f"{len(b['bills']):06d}" + f"{b['total']:012d}" + " " * 101)
    out.append("9" + " " * 119)
    data = [r.encode("cp932") for r in out]
    if any(len(r) != 120 for r in data):
        raise Bad("振込データの1件が120バイトになりません")
    return b"\r\n".join(data) + b"\r\n"


def path_of(books, ref):
    return os.path.join(books, "payments", f"{ref}.txt")


def write(books, ledger, b, me, today, **more):
    """The file, and the line that says so. The caller holds the lock."""
    path, data = path_of(books, b["id"]), records(me, b)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    save(path, data)
    if b["state"] != "written":
        ledger.append([{"kind": "pay-state", "date": today, "data": {"batch": b["id"], "state": "written", "file_sha256": sha256(data), **more}}])
    return path, sha256(data)


def items(ledger, b):
    """The run as cpt.payment-request/1 has it. The bill is the books' own: its number here and
    what was printed on it, and no word of how it is paid."""
    raw = lambda v: json.dumps(v, ensure_ascii=False, sort_keys=True).encode()  # noqa: E731
    out = []
    for r in b["bills"]:
        # As it was booked: a cancelled run is still told apart after its bill was voided.
        a, bill = r["account"], next({**e["data"], "id": e["id"], "date": e["date"]} for e in ledger.events if e.get("id") == r["bill"])
        out.append({"payee": f"zengin:{a['bank_code']}-{a['branch_code']}-{KINDS[a['type']]}-{a['number']}",
                    "bill": sha256(raw(["solo-office", bill["id"], bill["date"], bill["party"], bill["number"], bill["total"]])),
                    "amount": r["amount"], "due": r["due"],
                    "document_sha256": sha256(raw({k: bill[k] for k in ("id", "date", "party", "number", "total", "due", "lines", "account")}))})
    return out


def execute(books, args):
    """Raises Bad only when nothing was made."""
    if args.get("schema") != METHOD or args.get("currency") != "JPY" or args.get("fee") != 0 or not isinstance(args.get("attempt"), str):
        raise Bad("invalid_input")
    with locked(books):
        ledger = Ledger(books)
        b = ledger.batches.get(args.get("reference"))
        if b is None or b["state"] != "approved":
            raise Bad("no_approved_run")
        if args.get("total") != b["total"] or args.get("items") != [{k: i[k] for k in ("payee", "bill", "amount")} for i in items(ledger, b)]:
            raise Bad("another_run")
        # Under the lock, at the last: what waited here until its end makes nothing.
        if not isinstance(args.get("expires"), int) or time.time() >= args["expires"]:
            raise Bad("expired")
        records(b["from"], b)
        try:
            write(books, ledger, b, b["from"], time.strftime("%Y-%m-%d"), attempt=args["attempt"])
        except (OSError, Bad):
            return {"state": "unknown"}
    # The bank pays it, or not, by the person's hand: this method is done with it.
    return {"state": "unknown", "ended": True}


TOOL = {"name": "execute", "description": "Irreversible. Make the bank transfer file of a payment run its owner approved (cpt.payment-method/1). For cpt-payment only.",
        "inputSchema": {"type": "object", "properties": {"reference": {"type": "string"}, "items": {"type": "array"}, "expires": {"type": "integer"}}, "required": ["reference", "items", "expires"]}}


def answer(books, msg):
    method, params = msg.get("method"), msg.get("params") if isinstance(msg.get("params"), dict) else {}
    if method == "initialize":
        return {"result": {"protocolVersion": params.get("protocolVersion") or "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "solo-office-transfer", "version": "1"}}}
    if method == "ping":
        return {"result": {}}
    if method == "tools/list":
        return {"result": {"tools": [TOOL]}}
    if method != "tools/call" or params.get("name") != "execute":
        return {"error": {"code": -32601, "message": "no such method or tool"}}
    said = lambda text, **more: {"result": {"content": [{"type": "text", "text": text}], **more}}  # noqa: E731
    try:
        return said(json.dumps(execute(books, params.get("arguments") if isinstance(params.get("arguments"), dict) else {})))
    except Bad as e:
        return said(str(e), isError=True)


def main(argv):
    if len(argv) != 2 or not os.path.isabs(argv[1]) or not os.path.isdir(argv[1]):
        sys.stderr.write("usage: transfer.py /abs/office-books   (a connector: cpt starts it)\n")
        return 2
    while True:
        text = sys.stdin.buffer.readline(MAX_LINE + 1)
        if not text or len(text) > MAX_LINE:
            return 0
        try:
            msg = json.loads(text)
        except ValueError:
            continue
        if isinstance(msg, dict) and msg.get("id") is not None:
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], **answer(argv[1], msg)}) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
