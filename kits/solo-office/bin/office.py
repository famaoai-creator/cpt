#!/usr/bin/env python3
"""office: 一人事業の事務。受理された伝票から、書類・帳簿・支払い・申告の見込みまで。

使い方: office <命令>    （office は python3 office.py /abs/cpt の別名。README の「用意」）
毎日
  brief                                 今日すること（遅れ、答え待ち、期限、口座の見込み）
  take                                  受理した伝票を台帳に入れ、見積書・請求書を作る
  bank <明細.csv>                       銀行の明細を入れ、請求と支払いを消し込む
  match <行> <INV-|B-|E-番号|科目[=金額]>...   分からなかった行が何かを答える
        INV-…=金額 は一部だけの入金、--fee は振込手数料が引かれた入金、--withheld は源泉徴収が引かれた入金、
        --rate <n> は科目で答えるときの消費税率（売上高では必ず要る）
  undo <行> --reason <理由>             消し込みや match の間違いを戻し、行を「分からない」に戻す
  answered <w番号> [--memo <答え>]      事務からの質問に答え終えたことにする
取引
  draft <Q-|INV-番号>                   送付（期限を過ぎていれば確認）メールの下書き
  close <L-|Q-番号> lost|done           引き合いや見積を終わりにする
  void <番号> --reason <理由>           請求・支払い・経費・見積・記帳を取り消す
  check <伝票.json>                     伝票を台帳に照らすだけ（書かない）
支払い
  pay plan --on <日> [--until <日>]     期限の来る支払いを集め、cpt queue であなたに一度尋ねる
  pay file <P-番号>                     承認のあと、銀行に渡す振込データ（全銀）を作る
  pay cancel <P-番号>
打ち合わせ
  slots <相手> [--days <n>] [--minutes <n>]                        空き時間を3つ書いた下書き
  book <相手> --at <YYYY-MM-DDTHH:MM> [--minutes <n>] [--memo <題>]  予定とオンライン会議
  invite <相手> --at <YYYY-MM-DDTHH:MM>                            日時と参加リンクの下書き
年と申告
  dates [--apply]                       期限の一覧。--apply で cpt agenda に入れる
  year|tax|journal <年>                 損益と貸借 / 税の見込み / 仕訳帳（CSV）
  plan-check <年> <forecast.json>       事業計画との差
  entry --on <日> --debit <科目> --credit <科目> --amount <n> --memo <摘要> [--rate <n>]
  close-year <年>                       申告を出したら締める（その年に記帳できなくなる）
  reopen-year <年> --reason <理由>

どの命令にも --today <日>（試すとき）と --json が付けられます。答えは、端末では読む形、それ以外では
JSON です。終了コードは 0 済み、1 人の対応が要る、2 エラー。設定は <config>/ext/office.toml です。"""
# An AI only writes slips (cpt.office-slip/1); it computes no total, gives no number, moves no
# money. This program takes a slip in only after its Work was accepted in cpt and its bytes are
# the ones that were. Standard library only; run outside sessions.
import csv
import datetime as dt
import difflib
import html
import io
import json
import os
import re
import sys
import unicodedata

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import Cpt, CptError, FOUND, fail, run  # noqa: E402
from officelib import (BANK, CAPITAL, FEES, MAX_SLIP, MAX_SOURCE, OWNER_OUT, PROFILE, RECEIVABLE, SALES, STATE,  # noqa: E402
                       SUSPENSE_IN, SUSPENSE_OUT, TAX, UNPAID, Bad, Ledger, Profile, Taker, Tax, add_months, day, entry, line,
                       locked, names, payer, plain, read_capped, save, sha256, whole, withholding, yen)
from payments import Payments  # noqa: E402
import transfer  # noqa: E402
from view import view  # noqa: E402

SOURCE = "documents"
MAX_CSV = 8 * 1024 * 1024
MAX_ROWS = 5000
TIMEOUT = 120
TOKYO = dt.timezone(dt.timedelta(hours=9))
MAX_FEE = 1100  # the most a transfer fee takes off a payment
DEBIT_DAYS = 10  # between a receipt "drawn from the business account" and the bank's row
LIVE = ("asked", "approved", "written")  # a payment run that still has its bills
WEEK = "月火水木金土日"


class Office:
    def __init__(self, exe, today):
        self.cpt = Cpt(exe)
        s = self.cpt.settings("office")["settings"]
        self.folder = self.absolute(s, "folder")
        self.books = self.absolute(s, "books")
        self.compartment = line(s.get("compartment"), "compartment", 63)
        self.recipe = line(s.get("recipe", "office"), "recipe", 63)
        self.mail = line(s.get("mail"), "mail", 63, True)
        self.calendar = line(s.get("calendar"), "calendar", 63, True)
        if not os.path.isdir(self.books):
            raise Bad(f"books のフォルダーがありません: {self.books}（管理ツリーの外に作ってください）")
        if os.path.commonpath([os.path.realpath(self.books), os.path.realpath(self.folder)]) == os.path.realpath(self.folder):
            raise Bad("books はコンパートメントの外に置きます（AI が台帳を書き換えられないように）")
        self.cpt = Cpt(exe, cwd=self.folder)
        program = line(s.get("payment"), "payment", 1024, True)
        self.payments = Payments(program, line(s.get("payment_method", "transfer"), "payment_method", 63), self) if program else None
        if self.cpt.call(["caller"], "cpt.caller/1", timeout=TIMEOUT).value.get("session"):
            raise Bad("cpt のセッションの外で動かしてください")
        self.today = today
        self.profile, self.tax = Profile(self.define(PROFILE)), Tax(self.define(TAX))

    @staticmethod
    def absolute(s, key):
        v = s.get(key)
        if not isinstance(v, str) or not os.path.isabs(v):
            raise Bad(f"ext/office.toml の {key} は絶対パスです")
        return v

    def define(self, kind):
        try:
            return self.cpt.call(["def", "show", self.compartment, kind, "default"], "cpt.def-show/1", timeout=TIMEOUT).value["content"]
        except CptError as e:
            raise Bad(f"定義 {kind} default を読めません: {e.message}") from None

    def ledger(self):
        return Ledger(self.books)

    # ---------------------------------------------------------------- slips

    def read_slip(self, path, raw=None):
        raw = raw if raw is not None else read_capped(path, MAX_SLIP, "伝票")
        try:
            doc = json.loads(raw.decode("utf-8"))
        except ValueError as e:
            raise Bad(f"伝票が JSON ではありません: {e}") from None
        if not isinstance(doc, dict):
            raise Bad("伝票ファイルは1つの JSON オブジェクトです")
        return doc

    def source_text(self, doc):
        """The item the slip was made from: plain text in the office inbox, or None (nothing to compare by)."""
        rel = line(doc.get("source"), "source", 300)
        inbox = os.path.realpath(os.path.join(self.folder, "inbox", self.recipe))
        path = os.path.realpath(os.path.join(self.folder, rel))
        if os.path.commonpath([inbox, path]) != inbox or path == inbox:
            raise Bad(f"source は inbox/{self.recipe}/ の中のファイルです（{rel}）")
        try:
            return read_capped(path, MAX_SOURCE, "元の書類").decode("utf-8")
        except UnicodeDecodeError:
            return None

    def taker(self, ledger, doc):
        text = self.source_text(doc)
        t = Taker(ledger, self.profile, self.tax, text, self.today)
        questions = t.take(doc)
        if text is None:
            t.notes.append("元の書類が文字のファイルではないので、金額と日付を照合していません。自分の目で確かめてください")
        return t, questions

    def check(self, path):
        doc = self.read_slip(path)
        t, questions = self.taker(self.ledger(), doc)
        return {"schema": "cpt.office-check/1", "ok": not questions, "would": [self.shown(e) for e in t.events], "notes": t.notes, "questions": questions}

    @staticmethod
    def shown(e):
        d = e["data"]
        return {"kind": e["kind"], "id": e.get("id"), "date": e["date"], "total": d.get("total"),
                "for": d.get("party") or d.get("payee") or d.get("name") or d.get("quote")}

    def mine(self, works):
        """The accepted works of the office recipe, of any version (`office@1`)."""
        return [w for w in works if w["status"] == "accepted" and (w.get("recipe") or "").split("@")[0] == self.recipe]

    def take(self):
        works = self.cpt.call(["work", "list", "--compartment", self.compartment], "cpt.work-list/2", timeout=TIMEOUT).value["items"]
        taken, refused, documents = [], [], []
        with locked(self.books):
            ledger = self.ledger()
            for w in sorted((w for w in self.mine(works) if w["work"] not in ledger.works), key=lambda w: int(w["work"][1:])):
                try:
                    raw, sha = self.accepted(w["work"])
                    t, questions = self.taker(ledger, self.read_slip(None, raw))
                    for e in t.events:
                        e["source"] = {"work": w["work"], "sha256": sha}
                    work = {"kind": "work", "date": str(self.today), "data": {"work": w["work"], "sha256": sha, "notes": t.notes, "questions": questions}}
                    done = ledger.append(t.events + [work])
                except (Bad, CptError) as e:
                    refused.append({"work": w["work"], "why": str(e.message if isinstance(e, CptError) else e),
                                    "next": f"cpt work retract {w['work']} --reason <直すこと> のあと、差し戻して直させます"})
                    continue
                taken.append({"work": w["work"], "booked": [self.shown(e) for e in done[:-1]], "notes": t.notes, "questions": questions})
            documents = self.publish(ledger)
        return {"schema": "cpt.office-take/1", "taken": taken, "refused": refused, "documents": documents}, FOUND if refused or any(d.get("refused") for d in documents) else 0

    def accepted(self, work):
        """The bytes of the accepted slip, the ones cpt's proof names."""
        item = self.cpt.call(["work", "accepted-artifacts", f"{work}:0"], "cpt.accepted-artifacts/1", timeout=TIMEOUT).value["items"][0]["artifact"]
        if not item:
            raise Bad("受理された伝票が、受理のときから変わっているか、ありません")
        raw = read_capped(os.path.join(self.folder, "out", item["path"]), MAX_SLIP, "伝票")
        if sha256(raw) != item["sha256"]:
            raise Bad("受理された伝票が、受理のときから変わっています")
        return raw, item["sha256"]

    # ---------------------------------------------------------------- documents

    def publish(self, ledger):
        """Each quote and invoice as a page to print (books/documents) and as text in the
        compartment's inbox/documents, so that the clerk knows what went out. Whatever a
        crash left undone is made by the next take."""
        out = []
        folder = os.path.join(self.books, "documents")
        os.makedirs(folder, exist_ok=True)
        for d in list(ledger.quotes.values()) + list(ledger.invoices.values()):
            page = os.path.join(folder, f"{d['id']}.html")
            if os.path.exists(page):
                continue
            text = self.document(ledger, d)
            try:
                self.cpt.call(["intake", "put", self.compartment, SOURCE, "--name", f"{d['id']}.md", "--text", text], "cpt.intake-put/1", timeout=TIMEOUT)
            except CptError as e:
                out.append({"id": d["id"], "refused": e.message})
                continue
            save(page, self.page(ledger, d).encode("utf-8"))
            out.append({"id": d["id"], "page": page})
        return out

    def facts(self, ledger, d):
        p = ledger.parties[d["party"]]
        invoice = d["id"].startswith("INV")
        head = [("請求番号" if invoice else "見積番号", d["id"]), ("発行日", d["issued_on"] if invoice else d["date"])]
        if invoice:
            head += [("取引日（納品日）", d["delivered_on"]), ("お支払期限", d["due"])]
        else:
            head += [("有効期限", d["valid_until"])] + ([("納期", d["delivery"])] if d["delivery"] else [])
        sender = [self.profile.trade_name, self.profile.owner, self.profile.address, self.profile.contact]
        if invoice and d["qualified"]:
            sender.append(f"登録番号 {self.profile.registration}")
        sums = [("小計（税抜）", d["subtotal"])]
        for r in d["rates"]:
            sums.append((f"{r['rate']}% 対象 {r['net']:,}円 の消費税" if r["rate"] else "対象外・非課税", r["tax"] if r["rate"] else r["net"]))
        sums.append(("合計（税込）", d["total"]))
        if d.get("withheld"):
            sums += [("源泉徴収税額", -d["withheld"]), ("差引お支払額", d["receivable"])]
        notes = [d["terms"]] if d.get("terms") else []
        if invoice and self.profile.account():
            notes += [f"お振込先: {self.profile.account()}", "恐れ入りますが、振込手数料はご負担ください。"]
        if any(i["rate"] in (1, 8) for i in d["items"]):
            notes.append("※ は軽減税率の対象です。")
        return {"title": "請求書" if invoice else "見積書", "to": f"{p['name']} {p.get('honorific', '御中')}", "subject": d["title"], "head": head, "sender": sender,
                "items": d["items"], "sums": sums, "notes": notes, "amount": d.get("receivable", d["total"]), "label": "ご請求金額" if invoice else "お見積金額"}

    def document(self, ledger, d):
        f = self.facts(ledger, d)
        cell = lambda t: str(t).replace("|", "｜")  # noqa: E731
        rows = [f"| {cell(i['name'])}{'※' if i['rate'] in (1, 8) else ''} | {i['qty']:,}{cell(i['unit'])} | {i['unit_price']:,} | {i['rate']}% | {i['amount']:,} |" for i in f["items"]]
        return "\n".join([f"# {f['title']}", "", f["to"], "", f"件名: {f['subject']}", ""] + [f"- {k}: {v}" for k, v in f["head"]]
                         + ["", f"**{f['label']}: {f['amount']:,}円**", "", "| 品目 | 数量 | 単価 | 税率 | 金額（税抜） |", "|---|---:|---:|---:|---:|"] + rows + [""]
                         + [f"- {k}: {v:,}円" for k, v in f["sums"]] + [""] + f["notes"] + [""] + f["sender"]) + "\n"

    def letter(self, ledger, d):
        """The same facts as plain text, for a mail."""
        f = self.facts(ledger, d)
        rule = "-" * 32
        rows = [f"・{i['name']}{'※' if i['rate'] in (1, 8) else ''}\n　{i['unit_price']:,}円 × {i['qty']:,}{i['unit']} ＝ {i['amount']:,}円（税抜、税率 {i['rate']}%）" for i in f["items"]]
        return "\n".join([rule, f["title"], rule, f"件名: {f['subject']}"] + [f"{k}: {v}" for k, v in f["head"]] + ["", f"{f['label']}: {f['amount']:,}円", ""] + rows + [""]
                         + [f"{k}: {v:,}円" for k, v in f["sums"]] + ([""] + f["notes"] if f["notes"] else []) + [rule] + f["sender"]) + "\n"

    def page(self, ledger, d):
        f = self.facts(ledger, d)
        e = html.escape
        rows = "".join(f"<tr><td>{e(i['name'])}{'※' if i['rate'] in (1, 8) else ''}</td><td class=n>{i['qty']:,}{e(i['unit'])}</td><td class=n>{i['unit_price']:,}</td><td class=n>{i['rate']}%</td><td class=n>{i['amount']:,}</td></tr>" for i in f["items"])
        sums = "".join(f"<tr><th>{e(k)}</th><td class=n>{v:,}円</td></tr>" for k, v in f["sums"])
        head = "".join(f"<tr><th>{e(k)}</th><td>{e(v)}</td></tr>" for k, v in f["head"])
        return ("<!DOCTYPE html>\n<html lang=ja><head><meta charset=utf-8><meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'\">"
                f"<title>{e(d['id'])} {e(f['title'])}</title><style>"
                "@page{size:A4;margin:18mm}body{font:14px/1.7 'Hiragino Sans','Yu Gothic','Noto Sans JP',sans-serif;color:#1c2430;max-width:174mm;margin:12mm auto;padding:0 6mm}"
                "h1{font-size:26px;letter-spacing:.4em;text-align:center;margin:0 0 10mm;font-weight:600}.top{display:flex;justify-content:space-between;gap:10mm;align-items:flex-start}"
                ".to{font-size:18px;border-bottom:1px solid #1c2430;padding-bottom:2mm;margin-bottom:5mm}.from{white-space:pre-line;font-size:13px;margin-top:4mm}"
                ".amount{font-size:22px;font-weight:600;border-bottom:3px double #1c2430;display:inline-block;padding:0 2mm 1mm 0;margin:4mm 0 7mm}.amount small{font-size:13px;font-weight:400;margin-right:6mm}"
                "table{border-collapse:collapse}.head th{font-weight:400;color:#5b6675;text-align:left;padding-right:5mm}.items{width:100%;margin-top:9mm}.items th{background:#eef1f5;text-align:left;font-weight:600}"
                ".items th,.items td{border-bottom:1px solid #cfd6df;padding:2mm}.n{text-align:right!important;font-variant-numeric:tabular-nums;white-space:nowrap}"
                ".sums{margin:5mm 0 0 auto}.sums th{font-weight:400;text-align:left;padding:1mm 8mm 1mm 0}.sums td{padding:1mm 2mm}.notes{margin-top:9mm;border-top:1px solid #cfd6df;padding-top:4mm}"
                "@media print{body{margin:0;padding:0}tr{break-inside:avoid}}</style></head><body>"
                f"<h1>{e(f['title'])}</h1><div class=top><div><div class=to>{e(f['to'])}</div>件名: {e(f['subject'])}<br><div class=amount><small>{e(f['label'])}</small>{f['amount']:,}円</div></div>"
                f"<div><table class=head>{head}</table><div class=from>{e(chr(10).join(f['sender']))}</div></div></div>"
                f"<table class=items><thead><tr><th>品目</th><th class=n>数量</th><th class=n>単価</th><th class=n>税率</th><th class=n>金額（税抜）</th></tr></thead><tbody>{rows}</tbody></table>"
                f"<table class=sums>{sums}</table>" + (f"<div class=notes>{'<br>'.join(map(e, f['notes']))}</div>" if f["notes"] else "") + "</body></html>\n")

    def draft(self, ref):
        """A mail draft through the compartment's own connection: cpt decides, nothing is sent."""
        ledger = self.ledger()
        d = ledger.invoices.get(ref) or ledger.quotes.get(ref)
        if d is None:
            raise Bad(f"{ref} は台帳にありません")
        p = ledger.parties[d["party"]]
        late = ref.startswith("INV") and d["open"] and str(self.today) > d["due"]
        if ref.startswith("INV") and not d["open"]:
            raise Bad(f"{ref} はもう入金済みです")
        if late:
            subject = f"【ご確認のお願い】お支払いについて（{ref}）"
            body = f"{d['due']} をお支払期限としておりました下記のご請求について、{self.today} 時点でご入金を確認できておりません。\n行き違いでお手続き済みでしたら、ご容赦ください。お手数ですが、お支払いの予定日をお知らせいただけますと幸いです。"
        elif ref.startswith("INV"):
            subject, body = f"ご請求書の送付（{ref}）", "下記のとおりご請求申し上げます。ご確認のほど、よろしくお願いいたします。"
        else:
            subject, body = f"お見積書の送付（{ref}）", "お見積りをお送りします。ご不明な点がありましたら、お知らせください。"
        return {"schema": "cpt.office-draft/1", "id": ref, "late": bool(late), **self.write(p, subject, f"{body}\n\n{self.letter(ledger, d)}", "、documents の書類を PDF で付けて")}

    def write(self, party, subject, body, before_sending=""):
        """A draft to a party through the compartment's own connection."""
        if not self.mail:
            raise Bad("ext/office.toml に mail（下書きを作る接続の名前）がありません")
        if not party.get("email"):
            raise Bad(f"{party['name']} のメールアドレスが台帳にありません")
        text = f"{party['name']} {party.get('honorific', '御中')}\n\nお世話になっております。{self.profile.trade_name}の{self.profile.owner}です。\n\n{body}"
        a = self.ask(self.mail, "create_draft", {"to": [party["email"]], "subject": subject, "text": text})
        return {"to": party["email"], "act": a["act"], "made": a["done"], "next": f"メールの下書きを開き{before_sending}送ります" if a["done"] else f"cpt act deliver {a['act']} で下書きを作ります（まだ作っていません）"}

    def ask(self, connection, tool, args):
        """A write cpt decides on: made now where a rule allows it, else it waits for the person."""
        return self.cpt.call(["act", "request", self.compartment, "--tool", f"{connection}:{tool}", "--args", json.dumps(args, ensure_ascii=False)], "cpt.act-request/1", timeout=TIMEOUT).value

    # ---------------------------------------------------------------- meetings

    def look(self, tool, args, schema):
        if not self.calendar:
            raise Bad("ext/office.toml に calendar（projects/calendar の接続の名前）がありません")
        a = self.cpt.call(["act", "read", self.compartment, "--tool", f"{self.calendar}:{tool}", "--args", json.dumps(args), "--ext", "office"], "cpt.act-read/1", timeout=TIMEOUT).value
        if a["outcome"] != "ok" or not isinstance(a["values"], dict) or a["values"].get("schema") != schema:
            raise Bad(f"予定表を読めませんでした（{a.get('error') or a['outcome']}）")
        return a["values"]

    def someone(self, name):
        p = self.ledger().party(name)
        if p is None:
            raise Bad(f"取引先 {name} は台帳にありません（名前とメールを書いたメモを office に渡してください）")
        return p

    def slots(self, who, days, minutes):
        p = self.someone(who)
        start = dt.datetime.combine(self.today + dt.timedelta(days=1), dt.time(), TOKYO)
        dates = [self.today + dt.timedelta(days=n) for n in range(1, days + 1)]
        found = self.look("find_free", {"time_min": int(start.timestamp()), "time_max": int((start + dt.timedelta(days=days)).timestamp()), "time_zone": "Asia/Tokyo", "minutes": minutes, "limit": 3,
                                        "skip_dates": [str(d) for d in dates if self.tax.closed(d)][:100]}, "cpt.calendar-free/1")["slots"]
        if not found:
            raise Bad(f"{days} 日のうちに空きがありません（--days で広げてください）")
        said = [said_time(x["start_unix"], x["end_unix"]) for x in found]
        body = "お打ち合わせの日程について、下記のいずれかでご都合はいかがでしょうか。オンラインで行います。\n\n" + "\n".join(f"・{t}" for t in said) + "\n\n難しい場合は、ご都合のよい日時をいくつかお知らせください。"
        return {"schema": "cpt.office-meeting/1", "with": p["name"], "slots": [{"at": dt.datetime.fromtimestamp(x["start_unix"], TOKYO).strftime("%Y-%m-%dT%H:%M"), "said": t} for x, t in zip(found, said)],
                **self.write(p, "お打ち合わせの日程のご相談", body)}

    def book(self, who, at, minutes, title):
        p = self.someone(who)
        start = int(at.timestamp())
        if at.date() < self.today:
            raise Bad(f"{at:%Y-%m-%d} はもう過ぎています")
        if not self.calendar:
            raise Bad("ext/office.toml に calendar（projects/calendar の接続の名前）がありません")
        a = self.ask(self.calendar, "create_event", {"title": title or f"打ち合わせ {p['name']}", "start_unix": start, "end_unix": start + minutes * 60, "time_zone": "Asia/Tokyo", "online": True})
        if a["done"] and a.get("outcome") != "ok":
            raise Bad(f"予定を作れませんでした（{a.get('error') or a.get('outcome')}）")
        return {"schema": "cpt.office-meeting/1", "with": p["name"], "slots": [{"at": at.strftime("%Y-%m-%dT%H:%M"), "said": said_time(start, start + minutes * 60)}], "act": a["act"], "made": a["done"],
                "next": f"office invite {p['name']} --at {at:%Y-%m-%dT%H:%M} で、参加リンクを相手に知らせる下書きを作ります" if a["done"] else f"cpt act deliver {a['act']} で予定に入れます（まだ入れていません）"}

    def invite(self, who, at):
        p = self.someone(who)
        start = int(at.timestamp())
        events = self.look("list_events", {"time_min": start, "time_max": start + 60, "limit": 100}, "cpt.calendar-events/1")["events"]
        links = [e for e in events if e["start_unix"] == start and e.get("join_url") and plain(p["name"]) in plain(e.get("title", ""))]
        if len(links) != 1:
            raise Bad(f"{at:%Y-%m-%dT%H:%M} に、題に {p['name']} とあり参加リンクのある予定が {len(links)} 件です。1件だけのときに知らせます")
        said = said_time(start, links[0]["end_unix"])
        body = f"お打ち合わせの日時が決まりましたので、ご案内します。お時間になりましたら、下記からご参加ください。\n\n日時: {said}\n参加リンク: {links[0]['join_url']}\n\nどうぞよろしくお願いいたします。"
        return {"schema": "cpt.office-meeting/1", "with": p["name"], "slots": [{"at": at.strftime("%Y-%m-%dT%H:%M"), "said": said}], **self.write(p, f"お打ち合わせのご案内（{said}）", body)}

    # ---------------------------------------------------------------- the bank

    def bank(self, path):
        c = self.profile.bank.get("csv")
        if not isinstance(c, dict):
            raise Bad("定義の [bank.csv] に列の名前がありません")
        raw = read_capped(path, MAX_CSV, "明細")
        try:
            rows = list(csv.DictReader(io.StringIO(raw.decode(c.get("encoding", "cp932"))), strict=True))
        except (UnicodeDecodeError, LookupError, csv.Error) as e:
            raise Bad(f"明細を読めません（bank.csv.encoding を確かめてください）: {e}") from None
        if len(rows) > MAX_ROWS:
            raise Bad(f"明細は {MAX_ROWS} 行までです。期間を分けてください")
        if rows and any(c.get(k) not in rows[0] for k in ("date", "in", "out", "text", "balance")):
            raise Bad(f"明細の列が定義と違います: {', '.join(map(str, rows[0]))}")

        def amount(v):
            v = unicodedata.normalize("NFKC", v or "").replace(",", "").replace("円", "").strip()
            if v in ("", "-"):
                return 0
            if not re.match(r"-?\d+\Z", v):
                raise Bad(f"明細の金額を読めません: {v!r}")
            return int(v)

        read, seen = [], {}
        for n, r in enumerate(rows, 2):
            m = re.match(r"(\d{4})\D(\d{1,2})\D(\d{1,2})", unicodedata.normalize("NFKC", r[c["date"]] or ""))
            if not m:
                raise Bad(f"明細の {n} 行目の日付を読めません: {r[c['date']]!r}")
            on = day(f"{m[1]}-{int(m[2]):02d}-{int(m[3]):02d}")
            i, o, balance = amount(r[c["in"]]), amount(r[c["out"]]), amount(r[c["balance"]])
            if (i > 0) == (o > 0) or i < 0 or o < 0:
                raise Bad(f"明細の {n} 行目は、入金か出金のどちらか一方です")
            text = " ".join((r[c["text"]] or "").split())[:200]
            key = f"{on}|{i}|{o}|{plain(text)}|{balance}"
            seen[key] = seen.get(key, 0) + 1
            read.append({"row": sha256(f"{key}|{seen[key]}".encode())[:12], "on": on, "in": i, "out": o, "text": text, "balance": balance})
        # Oldest first, whichever way round the bank writes it; the running balance has to hold.
        chain = lambda x: all(a["balance"] + b["in"] - b["out"] == b["balance"] for a, b in zip(x, x[1:]))  # noqa: E731
        if not chain(read):
            read.reverse()
            if not chain(read):
                raise Bad("明細の残高がつながりません（行が抜けているか、並びが変わっています）")
        out = []
        with locked(self.books):
            ledger = self.ledger()
            # What the account did before the opening day is not the business's.
            before = sum(1 for r in read if r["on"] < self.profile.opening)
            new = [r for r in read[before:] if r["row"] not in ledger.rows]
            first, start = not ledger.rows, None
            with ledger.together():
                for r in new:
                    out.append(self.bank_row(ledger, r))
                book = ledger.balance(BANK)
                stated = read[-1]["balance"] if read else book
                if new and first and book != stated:
                    # The first statement: what was in the account before it is the owner's money put in.
                    start = stated - book
                    account = entry(BANK, debit=start) if start > 0 else entry(BANK, credit=-start)
                    other = entry(CAPITAL, credit=start) if start > 0 else entry(CAPITAL, debit=-start)
                    ledger.append([{"kind": "entry", "id": ledger.next_id("J", new[0]["on"]), "date": str(new[0]["on"]), "data": {"memo": "事業用口座の最初の残高"}, "entries": [account, other]}])
                    book = ledger.balance(BANK)
        waiting = [r for r in out if r["suspense"]]
        return {"schema": "cpt.office-bank/1", "new": len(new), "already": len(read) - len(new) - before, "before_opening": before, "rows": out, "opening_balance": start,
                "book_balance": book, "statement_balance": stated, "balanced": book == stated,
                "why": None if book == stated else "帳簿と明細の残高が違います。前に入れた明細との間に、入れていない期間がないか確かめてください"}, FOUND if waiting or book != stated else 0

    def bank_row(self, ledger, r):
        text, amount = r["text"], r["in"] or r["out"]
        settles, legs, hint = [], [], None
        same = lambda found: f"金額は {'・'.join(x['id'] for x in found)} と同じですが、名前が違います"  # noqa: E731
        if r["in"]:
            open_ = [i for i in ledger.invoices.values() if i["open"]]
            who = lambda i: ledger.parties[i["party"]]  # noqa: E731
            theirs = sorted((i for i in open_ if names(text, who(i).get("kana"), who(i)["name"])), key=lambda i: i["due"])
            exact = [i for i in theirs if i["open"] == amount]
            whose = {i["party"] for i in theirs}
            held = [i for i in theirs or open_ if not i["withheld"] and not i["got"] and i["total"] - withholding(i["subtotal"]) == amount]
            short = [i for i in open_ if 0 < i["open"] - amount <= MAX_FEE]
            if exact and len(whose) == 1:
                settles = [exact[0]]  # the oldest of that amount
            elif len(whose) == 1 and sum(i["open"] for i in theirs) == amount:
                settles = theirs
            elif held:
                hint = f"{'・'.join(i['id'] for i in held)} から源泉徴収が引かれた額と同じです（そうなら match に --withheld）"
            elif theirs and not any(i in theirs for i in short):
                hint = f"{'・'.join(i['id'] for i in theirs)} の残り {sum(i['open'] for i in theirs):,}円 と合いません（一部の入金なら match {r['row']} {theirs[0]['id']}={amount}）"
            elif any(i["open"] == amount for i in open_):
                hint = same([i for i in open_ if i["open"] == amount])
            elif short:
                hint = "、".join(f"{i['id']} より {i['open'] - amount:,}円 少ない" for i in short) + "（振込手数料が引かれたなら match に --fee）"
            for i in settles:
                legs += self.receive(i)
        else:
            alike = [b for b in ledger.bills.values() if b["open"] == amount]
            mine = [b for b in alike if names(text, ledger.parties[b["party"]].get("kana"), ledger.parties[b["party"]]["name"], (b.get("account") or {}).get("holder_kana"))]
            waiting = [b for b in mine if b["batch"] and ledger.batches[b["batch"]]["state"] == "written"]
            drawn = [x for x in ledger.expenses.values() if x["open"] == amount and abs((day(x["date"]) - r["on"]).days) <= DEBIT_DAYS]
            here = [x for x in drawn if names(text, x["payee"])]
            if waiting or len(mine) == 1:
                b = sorted(waiting or mine, key=lambda b: b["due"])[0]
                settles, legs = [b], [entry(b["credit"], debit=amount)]
            elif len(here) == 1:
                settles, legs = here, [entry(UNPAID, debit=amount)]
            elif alike:
                hint = same(alike)
            elif drawn:
                hint = f"口座から払った経費 {'・'.join(x['id'] + ' ' + x['payee'] for x in drawn)} と同じ額です"
        if not settles:
            rule = next((x for x in self.profile.bank_rules if x["contains"] in plain(text) and x["direction"] == ("in" if r["in"] else "out")), None)
            if rule and not hint:
                legs = [entry(rule["account"], **{"credit" if r["in"] else "debit": amount}, rate=rule["rate"], memo=text, qualified=False)]
        suspense = not legs
        if suspense:
            legs = [entry(SUSPENSE_IN, credit=amount) if r["in"] else entry(SUSPENSE_OUT, debit=amount)]
        bank = entry(BANK, debit=amount) if r["in"] else entry(BANK, credit=amount)
        data = {"row": r["row"], "text": r["text"], "in": r["in"], "out": r["out"], "balance": r["balance"], "settles": [x["id"] for x in settles], "suspense": suspense, "hint": hint}
        ledger.append([{"kind": "bank", "id": ledger.next_id("K", r["on"]), "date": str(r["on"]), "data": data, "entries": [bank] + legs}])
        return {**data, "date": str(r["on"])}

    @staticmethod
    def receive(i, held=0):
        """What is left of an invoice, paid: the tax the customer held back is the owner's, prepaid."""
        if i.get("held_by"):  # booked already, and an earlier part was taken back since
            return [entry(RECEIVABLE, credit=i["open"])]
        held = held or i["withheld"]
        legs = [entry(RECEIVABLE, credit=i["total"] - sum(i["got"].values()))]
        if held:
            legs.append(entry(OWNER_OUT, debit=held, memo=f"{i['id']} 源泉徴収", withheld=True))
        return legs

    def taxed(self, account, rate, on):
        """The consumption tax rate of a row booked by hand. A sale without one would be left out of the tax."""
        if rate is None:
            if account == SALES:
                raise Bad(f"{SALES} には --rate（消費税率。10・8・0 など）が要ります。無いと消費税の計算から漏れます")
            return 0
        if not self.tax.rate_ok(rate, on):
            raise Bad(f"税率 {rate}% は {on} の取引では使えません")
        return rate

    def match(self, row, targets, fee, withheld=False, rate=None):
        with locked(self.books):
            ledger = self.ledger()
            r = ledger.rows.get(row)
            if r is None or not r["suspense"]:
                raise Bad(f"銀行の行 {row} は{'もう片付いています' if r else '台帳にありません'}")
            amount, incoming = r["in"] or r["out"], bool(r["in"])
            legs, settles, parts, held, left = [], [], {}, None, amount
            if len({t.partition("=")[0] for t in targets}) != len(targets):
                raise Bad("同じ番号や科目が2回あります")
            if withheld and (len(targets) != 1 or not incoming or targets[0] not in ledger.invoices):
                raise Bad("--withheld は、請求 1件の入金に付けます")
            for t in targets:
                name, _, part = t.partition("=")
                n = int(part) if re.match(r"[0-9]{1,10}\Z", part) else None
                if part and not n:
                    raise Bad(f"{t} の金額が正しくありません")
                bill = ledger.bills.get(name) or ledger.expenses.get(name)
                if name in ledger.invoices and incoming and ledger.invoices[name]["open"]:
                    i = ledger.invoices[name]
                    if withheld:
                        held = withholding(i["subtotal"])
                        if i["withheld"] or i["got"]:
                            raise Bad(f"{name} は、源泉徴収がもう書かれているか、一部が入金済みです")
                    if n and n > i["open"]:
                        raise Bad(f"{name} の残りは {i['open']:,}円 です")
                    if n and n < i["open"]:
                        legs.append(entry(RECEIVABLE, credit=n))
                        parts[name] = n
                    else:
                        legs += self.receive(i, held)
                    left -= n or i["open"] - (held or 0)
                    settles.append(name)
                elif bill and not incoming and bill["open"] and not part:
                    legs.append(entry(bill.get("credit", UNPAID), debit=bill["open"]))
                    left -= bill["open"]
                    settles.append(name)
                elif name in self.profile.all_accounts() and name != BANK:
                    n = n or left
                    if n <= 0:
                        raise Bad(f"{t} に充てる残りがありません")
                    legs.append(entry(name, **{"credit" if incoming else "debit": n}, rate=self.taxed(name, rate, day(r["date"])), qualified=False, memo=r["text"]))
                    left -= n
                else:
                    near = difflib.get_close_matches(name, self.profile.all_accounts(), 3, 0.4)
                    raise Bad(f"{t} は、開いている請求・支払いでも、科目でもありません" + (f"（近い科目: {'・'.join(near)}）" if near else ""))
            if left and fee and incoming and settles and -MAX_FEE <= left < 0:
                legs.append(entry(FEES, debit=-left, rate=10, qualified=False, memo=f"振込手数料の差し引き（{'・'.join(settles)}）"))
                left = 0
            if left:
                ways = "" if left > 0 or not incoming else "（引かれたのが振込手数料なら --fee、源泉徴収なら --withheld、一部の入金なら 番号=金額）"
                raise Bad(f"{abs(left):,}円 {'余ります' if left > 0 else '足りません'}{ways}")
            legs.append(entry(SUSPENSE_IN, debit=amount) if incoming else entry(SUSPENSE_OUT, credit=amount))
            # Whose the row was is the person's word: the bank's spelling of a customer is kept for the next one.
            learned, who = None, {ledger.invoices[i]["party"] for i in settles if i in ledger.invoices}
            kana = payer(r["text"])[:100]
            if len(who) == 1 and kana and not ledger.parties[min(who)].get("kana"):
                learned = min(who)
            data = {"row": row, "settles": settles, "as": targets, "parts": parts, "withheld": held, "learned": learned}
            events = [{"kind": "match", "date": r["date"], "data": data, "entries": legs}]
            if learned:
                events.append(self.spelled(ledger, learned, kana, r["date"]))
            ledger.append(events)
        return {"schema": "cpt.office-match/1", "row": row, "settles": settles, "learned": kana if learned else None}

    @staticmethod
    def spelled(ledger, key, kana, date):
        return {"kind": "party", "date": date, "data": {"key": key, "name": ledger.parties[key]["name"], "kana": kana}}

    def undo(self, row, reason):
        """A bank row taken for the wrong thing is a question again. The bank's own line stays."""
        with locked(self.books):
            ledger = self.ledger()
            r = ledger.rows.get(row)
            if r is None or r["suspense"]:
                raise Bad(f"銀行の行 {row} は{'まだ何も答えていません' if r else '台帳にありません'}")
            back = [{**x, "debit": x["credit"], "credit": x["debit"]} for x in r["legs"]]
            off = sum(x["debit"] - x["credit"] for x in back)
            if off:  # booked on arrival: its other side becomes the suspense account
                back.append(entry(SUSPENSE_IN, credit=off) if off > 0 else entry(SUSPENSE_OUT, debit=-off))
            events = [{"kind": "undo", "date": r["date"], "data": {"row": row, "was": r["settles"], "reason": reason}, "entries": back}]
            if r.get("learned"):
                events.append(self.spelled(ledger, r["learned"], "", r["date"]))
            was = r["settles"]
            ledger.append(events)
        return {"schema": "cpt.office-undo/1", "row": row, "was": was, "next": f"office match {row} … で、正しいものを答えます"}

    # ---------------------------------------------------------------- paying

    def pay_plan(self, on, until):
        if on < self.today:
            raise Bad("振込日が今日より前です")
        if self.tax.closed(on):
            raise Bad(f"{on} は銀行の休みです。{self.tax.open_day(on)} か、その前の営業日にしてください")
        with locked(self.books):
            ledger = self.ledger()
            due = sorted((b for b in ledger.bills.values() if b["open"] and not b["batch"] and b["due"] <= str(until)), key=lambda b: (b["due"], b["id"]))
            if not due:
                return {"schema": "cpt.office-pay/1", "batch": None, "nothing": f"{until} までが期限の未払いはありません"}
            rows, skipped = [], []
            for b in due:
                p = ledger.parties[b["party"]]
                before = [x for x in ledger.bills.values() if x["party"] == b["party"] and x["paid"] and x.get("account")]
                account = b["account"] or (before[-1]["account"] if before else None)
                if not account:
                    skipped.append({"bill": b["id"], "why": "振込先の口座が分かりません（請求書に口座が書かれていません）"})
                    continue
                known_ = {(x["account"]["bank_code"], x["account"]["branch_code"], x["account"]["number"]) for x in before}
                here = (account["bank_code"], account["branch_code"], account["number"])
                warn = None if here in known_ else "初めて振り込む口座" if not known_ else "前回と口座が違います。請求書とは別の、前から知っている連絡先で確かめてください"
                rows.append({"bill": b["id"], "name": p["name"], "amount": b["open"], "due": b["due"], "account": account, "warn": warn})
            if not rows:
                return {"schema": "cpt.office-pay/1", "batch": None, "skipped": skipped}, FOUND
            total = sum(r["amount"] for r in rows)
            ident = ledger.next_id("P", on)
            core = {"bills": rows, "total": total, "on": str(on)}
            digest = sha256(json.dumps(core, ensure_ascii=False, sort_keys=True).encode())
            lines = [f"{r['bill']} {r['name']} {r['amount']:,}円（期限 {r['due']}）{r['account']['bank_name'] or r['account']['bank_code']} {r['account']['branch_name'] or r['account']['branch_code']} {r['account']['type']} {r['account']['number']}" + (f" ⚠ {r['warn']}" if r["warn"] else "") for r in rows]
            prompt = f"{ident}: {on} に {len(rows)} 件、合計 {total:,}円 を振り込むデータを作りますか？ / " + " / ".join(lines) + f" / 口座の残高（帳簿） {ledger.balance(BANK):,}円"
            if len(prompt) > 1900:
                raise Bad("1回の確認に載せられない件数です。--until を早くして分けてください")
            q = self.cpt.send(["dialog"], {"schema": "cpt.dialog/1", "op": "ask", "ext": "office", "scope": self.compartment, "kind": "confirm",
                                           "person_only": True, "prompt": prompt, "reference": f"{ident}:{digest[:32]}"}, "cpt.dialog/1", timeout=TIMEOUT).value
            ledger.append([{"kind": "pay", "id": ident, "date": str(self.today), "data": {**core, "sha256": digest, "question": q["id"]}}])
        return {"schema": "cpt.office-pay/1", "batch": ident, "total": total, "on": str(on), "bills": rows, "skipped": skipped, "question": q["id"],
                "next": f"cpt queue で {q['id']} に答えてから、pay file {ident}"}

    def pay_file(self, ref):
        with locked(self.books):
            ledger = self.ledger()
            b = ledger.batches.get(ref)
            if b is None or b["state"] not in LIVE:
                raise Bad(f"支払い {ref} は{'いま ' + STATE[b['state']] + ' です' if b else '台帳にありません'}")
            core = {k: b[k] for k in ("bills", "total", "on")}
            if sha256(json.dumps(core, ensure_ascii=False, sort_keys=True).encode()) != b["sha256"]:
                raise Bad(f"支払い {ref} の中身が、尋ねたときと違います")
            if any(x["bill"] not in ledger.bills or not ledger.bills[x["bill"]]["open"] for x in b["bills"]):
                raise Bad(f"支払い {ref} の中に、取り消したか、もう払った請求書があります。pay cancel {ref} のあと、作り直してください")
            a = self.cpt.send(["dialog"], {"schema": "cpt.dialog/1", "op": "status", "ext": "office", "id": b["question"]}, "cpt.dialog/1", timeout=TIMEOUT).value
            if a.get("value") != "yes":
                if a.get("value") == "no":
                    ledger.append([{"kind": "pay-state", "date": str(self.today), "data": {"batch": ref, "state": "cancelled"}}])
                    return {"schema": "cpt.office-pay-file/1", "batch": ref, "file": None, "why": "あなたの答えが no だったので取り消しました"}, FOUND
                return {"schema": "cpt.office-pay-file/1", "batch": ref, "file": None, "why": f"まだ答えがありません（cpt queue の {b['question']}）"}, FOUND
            # A rule may answer a reserved question; a transfer is the operator's own yes, as a
            # swapped account fools a key too. An older cpt never lets anyone else answer.
            if (a.get("answer") or {}).get("via") != "terminal":
                raise Bad(f"支払い {ref} は、規則の AI が承認しました。振込はあなたの承認だけで作ります。pay cancel {ref} のあと作り直し、autonomy.toml の answer の規則から ext:office を外してください")
            if b["on"] < str(self.today):
                raise Bad(f"振込日 {b['on']} が過ぎています。pay cancel {ref} のあと、作り直してください")
            if self.payments is None or (b["state"] == "written" and not b.get("payment")):
                path, digest = transfer.write(self.books, ledger, b, transfer.sender(self.profile.bank), str(self.today))
                return self.paid_file(b, path, digest)
            if b["state"] == "asked":
                ledger.append([{"kind": "pay-state", "date": str(self.today), "data": {"batch": ref, "state": "approved", "from": transfer.sender(self.profile.bank)}}])
        # Not under the lock: the connector takes it to make the file.
        why = None if b["state"] == "written" else self.payments.pay(ref)
        b = self.ledger().batches[ref]
        if b["state"] != "written":
            return {"schema": "cpt.office-pay-file/1", "batch": ref, "file": None, "why": why}, FOUND
        path = transfer.path_of(self.books, ref)
        return self.paid_file(b, path, sha256(read_capped(path, MAX_SOURCE, "振込データ")))

    @staticmethod
    def paid_file(b, path, digest):
        return {"schema": "cpt.office-pay-file/1", "batch": b["id"], "file": path, "sha256": digest, "total": b["total"], "count": len(b["bills"]),
                "next": "銀行の総合振込（ファイル伝送）に読ませ、銀行の画面で件数と合計を見てから承認します。払ったことは bank で明細を入れると付きます"}

    def settled(self, out):
        """After bank rows were taken in: the runs they finish are settled in cpt-payment too."""
        notes = self.payments.settle() if self.payments else []
        if notes:
            (out[0] if isinstance(out, tuple) else out)["payments"] = notes
        return out

    def pay_cancel(self, ref):
        with locked(self.books):
            ledger = self.ledger()
            b = ledger.batches.get(ref)
            if b is None or b["state"] not in LIVE:
                raise Bad(f"支払い {ref} は取り消せません")
            # The file first: were it left, its bills could be paid by it and by a new run.
            path = transfer.path_of(self.books, ref)
            handed = os.path.exists(path)
            if handed:
                os.remove(path)
            ledger.append([{"kind": "pay-state", "date": str(self.today), "data": {"batch": ref, "state": "cancelled"}}])
        warning = ["振込データを銀行に渡していたら、銀行でも取り消してください"] if handed else []
        if b.get("payment") and self.payments:
            try:
                left = self.payments.free(b["payment"], ledger, b, f"{ref} を取り消した")
            except CptError as e:
                left = e.message
            warning += [f"支払いの台帳にはまだ残っています（{left}）。次の pay file で、もう一度取り消します"] if left else []
        return {"schema": "cpt.office-pay/1", "batch": ref, "cancelled": True, "warning": "。".join(warning) or None}

    # ---------------------------------------------------------------- by hand

    def close(self, ref, state):
        with locked(self.books):
            ledger = self.ledger()
            if ref in ledger.leads and ledger.leads[ref]["state"] == "open":
                e = {"kind": "lead-close", "date": str(self.today), "data": {"lead": ref, "state": state}}
            elif ref in ledger.quotes and ledger.quotes[ref]["state"] in ("sent", "ordered"):
                e = {"kind": "quote-close", "date": str(self.today), "data": {"quote": ref, "state": state}}
            else:
                raise Bad(f"{ref} は、対応中の引き合いでも見積でもありません")
            ledger.append([e])
        return {"schema": "cpt.office-close/1", "id": ref, "state": state}

    def void(self, ref, reason):
        with locked(self.books):
            ledger = self.ledger()
            e = next((e for e in ledger.events if e.get("id") == ref), None)
            if e is None or ref in ledger.voided or e["kind"] not in ("invoice", "bill", "expense", "quote", "entry"):
                raise Bad(f"{ref} は取り消せません（台帳にないか、もう取り消したか、銀行の行です）")
            if ref in ledger.invoices and ledger.invoices[ref]["got"] or ref in ledger.bills and (ledger.bills[ref]["paid"] or ledger.bills[ref]["batch"]) or ref in ledger.expenses and ledger.expenses[ref]["paid"]:
                raise Bad(f"{ref} は入金か支払いと結び付いています。先に銀行の行を undo するか、pay cancel してください")
            if ref in ledger.quotes and (ledger.quotes[ref]["invoiced"] or ledger.quotes[ref]["state"] == "ordered"):
                raise Bad(f"{ref} は受注済みです。先に請求を取り消し、close {ref} lost にしてください")
            back = [{**x, "debit": x["credit"], "credit": x["debit"]} for x in e["entries"]]
            # The books of the day it was booked: before the return is filed, the year is right again.
            ledger.append([{"kind": "void", "date": e["date"], "data": {"id": ref, "reason": reason}, "entries": back}])
        return {"schema": "cpt.office-void/1", "id": ref, "reason": reason,
                "next": "相手に渡した請求書なら、取り消したことを伝え、正しいものを新しい番号で出します" if ref.startswith("INV") else None}

    def entry(self, on, debit, credit, amount, memo, rate=None):
        for a in (debit, credit):
            if a not in self.profile.all_accounts():
                near = difflib.get_close_matches(a, self.profile.all_accounts(), 3, 0.4)
                raise Bad(f"科目 {a} はありません" + (f"（近い科目: {'・'.join(near)}）" if near else ""))
        with locked(self.books):
            ledger = self.ledger()
            tag = lambda a: {"rate": self.taxed(a, rate, on), "qualified": False} if a == SALES or a in self.profile.expenses() else {}  # noqa: E731
            e = {"kind": "entry", "id": ledger.next_id("J", on), "date": str(on), "data": {"memo": memo},
                 "entries": [entry(debit, debit=whole(amount, "amount", 1), memo=memo, **tag(debit)), entry(credit, credit=amount, memo=memo, **tag(credit))]}
            ledger.append([e])
        return {"schema": "cpt.office-entry/1", "id": e["id"]}

    def answered(self, work, note):
        with locked(self.books):
            ledger = self.ledger()
            w = ledger.works.get(work)
            if not w or not w["questions"] or "answered" in w:
                raise Bad(f"{work} に、答えを待っている質問はありません")
            ledger.append([{"kind": "answered", "date": str(self.today), "data": {"work": work, "note": note}}])
        return {"schema": "cpt.office-close/1", "id": work, "state": "answered"}

    def year_state(self, year, closed, reason=""):
        """A year whose return was filed takes no more entries: its books stay what was filed."""
        with locked(self.books):
            ledger = self.ledger()
            if closed == (year in ledger.closed_years) or not self.profile.opening.year <= year < self.today.year:
                raise Bad(f"{year} 年は{'もう締めています' if year in ledger.closed_years else '締めていません' if not closed else 'まだ締められません（開業した年から去年までです）'}")
            left = [r["row"] for r in ledger.rows.values() if r["suspense"] and r["date"][:4] == str(year)]
            if closed and left:
                raise Bad(f"{year} 年に、何か分からない銀行の行が {len(left)} 件あります（{'・'.join(left[:5])}）。match で答えてから締めます")
            ledger.append([{"kind": "year", "date": str(self.today), "data": {"year": year, "closed": closed, "reason": reason}}])
        return {"schema": "cpt.office-close/1", "id": str(year), "state": "closed" if closed else "open"}

    # ---------------------------------------------------------------- dates and the day

    def deadlines(self, closed=()):
        p, t, o, out = self.profile, self.tax, self.profile.opening, []
        add = lambda key, d, title: out.append({"key": key, "date": str(t.open_day(d)), "title": title})  # noqa: E731
        first = dt.date(o.year + 1, 3, 15)
        add("open", first, "開業届（個人事業の開業・廃業等届出書）の提出期限")
        if p.blue:
            limit = dt.date(o.year, 3, 15) if o < dt.date(o.year, 1, 16) else add_months(o, 2)
            add("blue", limit, f"青色申告承認申請書の提出期限（過ぎると {o.year} 年分は白色になります）")
        add("prefecture", o + dt.timedelta(days=15), "都道府県への事業開始の届け出（期限は都道府県ごとに違うので確かめる）")
        if p.d.get("left_company_on"):
            add("insurance", day(p.d["left_company_on"], "left_company_on") + dt.timedelta(days=14), "国民健康保険と国民年金への切り替え（退職から14日以内）")
        if not p.registration and p.d.get("wants_registration_from"):
            add("registration", day(p.d["wants_registration_from"], "wants_registration_from") - dt.timedelta(days=15), "適格請求書発行事業者の登録申請（登録を受けたい日の15日前まで）")
        for y in (self.today.year - 1, self.today.year):
            if y < o.year or y in closed:
                continue
            add(f"income-{y}", dt.date(y + 1, 3, 15), f"{y} 年分の所得税の確定申告と納付")
            if p.registration and p.registered_from.year <= y:
                add(f"consumption-{y}", dt.date(y + 1, 3, 31), f"{y} 年分の消費税の確定申告と納付")
                if p.methods.get(str(y + 1)) == "simplified" and p.methods.get(str(y)) != "simplified":
                    out.append({"key": f"simplified-{y + 1}", "date": f"{y}-12-31", "title": f"{y + 1} 年から簡易課税にする届け出（前の年のうちに）"})
            out.append({"key": f"stock-{y}", "date": f"{y}-12-31", "title": f"{y} 年の年末の締め：棚卸し、未払い・未収、減価償却の確認"})
        return sorted((d for d in out if d["date"] >= str(self.today)), key=lambda d: d["date"])

    def dates(self, apply):
        items = self.deadlines(self.ledger().closed_years)
        if apply:
            have = self.cpt.call(["agenda", "--compartment", self.compartment, "--from", str(self.today - dt.timedelta(days=1)), "--to", str(self.today + dt.timedelta(days=800)), "--all"], "cpt.agenda/1", timeout=TIMEOUT).value["items"]
            refs = {r for i in have for r in (i.get("refs") or [])}
            for d in items:
                ref = f"office:{d['key']}"
                if ref in refs:
                    d["agenda"] = "already"
                    continue
                self.cpt.call(["agenda", "add", "--compartment", self.compartment, "--title", d["title"], "--at", d["date"], "--kind", "due", "--ref", ref], "cpt.agenda/1", timeout=TIMEOUT)
                d["agenda"] = "added"
        return {"schema": "cpt.office-dates/1", "items": items}

    def brief(self):
        l, now, soon = self.ledger(), str(self.today), str(self.today + dt.timedelta(days=30))
        name = lambda d: l.parties[d["party"]]["name"]  # noqa: E731
        out = [f"# {now} の仕事場", ""]

        def section(title, rows):
            if rows:
                out.extend([f"## {title}", ""] + [f"- {r}" for r in rows] + [""])

        works = self.cpt.call(["work", "list", "--compartment", self.compartment], "cpt.work-list/2", timeout=TIMEOUT).value["items"]
        mine = self.mine(works)
        late = [i for i in l.invoices.values() if i["open"] and i["due"] < now]
        suspense = [r for r in l.rows.values() if r["suspense"]]
        asked = [f"{q}（{w['date']}）→ 済んだら `office answered {w['work']}`" for w in l.works.values() if "answered" not in w for q in w["questions"]]
        last = self.today.year - 1
        first = [f"入金の遅れ: {name(i)} {i['id']} {yen(i['open'])}（期限 {i['due']}）→ `office draft {i['id']}` で確認のメール" for i in late]
        first += [f"銀行の行が何か分からない: {r['date']} {r['text']} {yen(r['in'] or r['out'])}{'（' + r['hint'] + '）' if r.get('hint') else ''} → `office match {r['row']} …`" for r in suspense]
        first += [f"支払い {b['id']} {yen(b['total'])} があなたの答えを待っています → `cpt queue`" for b in l.batches.values() if b["state"] == "asked"]
        first += [f"支払い {b['id']} {yen(b['total'])} は承認済みで、振込データがまだです → `office pay file {b['id']}`" for b in l.batches.values() if b["state"] == "approved"]
        first += [f"支払い {b['id']} {yen(b['total'])} を {b['on']} に銀行で承認し、明細を入れる" for b in l.batches.values() if b["state"] == "written"]
        first += [f"伝票 {w['work']} があなたの確認を待っています → `cpt work review {w['work']}`" for w in mine if w["status"] == "delivered"]
        waiting = [w for w in mine if w["status"] == "accepted" and w["work"] not in l.works]
        if waiting:
            first.append(f"受理したのに台帳にない伝票が {len(waiting)} 件 → `office take`")
        if self.today.month <= 3 and last >= self.profile.opening.year and last not in l.closed_years:
            first.append(f"{last} 年の申告の準備 → `office tax {last}` が、残っていることと税の見込みを出します（出し終えたら `office close-year {last}`）")
        section("先にすること", first)
        section("事務からの質問", asked[-10:] + ([f"ほかに {len(asked) - 10} 件"] if len(asked) > 10 else []))
        section("営業", [f"{x['name']}（{x['id']}）: {x['next_date']} {x['next_action']}{' ← 予定日を過ぎました' if x['next_date'] < now else ''}" for x in sorted(l.leads.values(), key=lambda x: x["next_date"]) if x["state"] == "open"]
                + [f"見積の返事待ち: {name(q)} {q['id']} {yen(q['total'])}（有効期限 {q['valid_until']}{'、過ぎています' if q['valid_until'] < now else ''}）" for q in l.quotes.values() if q["state"] == "sent"])
        section("進めている仕事", [f"{name(q)}「{q['title']}」 {q['id']}: 税抜 {yen(q['subtotal'] - q['invoiced'])} が未請求{'、納期 ' + q['delivery'] if q['delivery'] else ''}" for q in l.quotes.values() if q["state"] == "ordered" and q["invoiced"] < q["subtotal"]])
        coming = sorted((i for i in l.invoices.values() if i["open"] and i["due"] >= now), key=lambda i: i["due"])
        section("入る予定", [f"{i['due']} {name(i)} {i['id']} {yen(i['open'])}" for i in coming])
        bills = sorted((b for b in l.bills.values() if b["open"] and not b["batch"]), key=lambda b: b["due"])
        section("払う予定", [f"{b['due']} {name(b)} {b['id']} {yen(b['open'])}{' ← 期限を過ぎました' if b['due'] < now else ''}" for b in bills])
        cash = l.balance(BANK)
        card = -l.balance(UNPAID) - sum(b["open"] for b in l.bills.values() if b["credit"] == UNPAID)
        inside = sum(i["open"] for i in coming if i["due"] <= soon)
        outside = sum(b["open"] for b in l.bills.values() if b["open"] and b["due"] <= soon) + max(card, 0)
        section("お金", [f"事業用口座（帳簿） {yen(cash)}", f"30日のうちに 入る {yen(inside)} ・ 出る {yen(outside)} → 見込み {yen(cash + inside - outside)}（遅れている入金は数えていません）"])
        section("期限", [f"{d['date']} {d['title']}" for d in self.deadlines(l.closed_years) if d["date"] <= str(self.today + dt.timedelta(days=90))])
        if len(out) == 2:
            out.append("今日の仕事場は静かです。")
        return "\n".join(out).rstrip() + "\n"


def said_time(start, end):
    a, b = (dt.datetime.fromtimestamp(t, TOKYO) for t in (start, end))
    return f"{a.month}月{a.day}日（{WEEK[a.weekday()]}）{a:%H:%M}〜{b:%H:%M}"


VALUES = ("today", "on", "until", "reason", "debit", "credit", "amount", "memo", "at", "days", "minutes", "rate")
# command -> the options it takes
COMMANDS = {"brief": (), "take": (), "bank": (), "match": ("fee", "withheld", "rate"), "undo": ("reason",), "answered": ("memo",), "draft": (), "close": (), "void": ("reason",), "check": (),
            "pay plan": ("on", "until"), "pay file": (), "pay cancel": (), "slots": ("days", "minutes"), "book": ("at", "minutes", "memo"), "invite": ("at",), "dates": ("apply",),
            "year": (), "tax": (), "journal": (), "plan-check": (), "entry": ("on", "debit", "credit", "amount", "memo", "rate"), "close-year": (), "reopen-year": ("reason",)}


def main(argv):
    today, args, opts, it = dt.date.today(), [], {}, iter(argv)
    if len(argv) < 2 or argv[1] in ("help", "--help", "-h"):
        print(__doc__)
        return 0 if len(argv) == 2 else 2
    for a in it:
        if a.startswith("--") and a[2:] in VALUES:
            opts[a[2:]] = next(it, None) or fail(f"{a} には値が要ります", "usage")
        elif a in ("--fee", "--withheld", "--apply", "--json"):
            opts[a[2:]] = True
        elif a.startswith("--"):
            fail(f"知らない引数です: {a}（office help で一覧）", "usage")
        else:
            args.append(a)
    command = " ".join(args[1:3]) if args[1:2] == ["pay"] else "".join(args[1:2])
    if command not in COMMANDS:
        near = difflib.get_close_matches(command, COMMANDS, 1)
        fail(f"{command or '（空）'} という命令はありません" + (f"。{near[0]} ですか？" if near else "") + "（office help で一覧）", "usage")
    extra = sorted(set(opts) - {"today", "json"} - set(COMMANDS[command]))
    if extra:
        fail(f"{command} に --{extra[0]} は付けられません（office help で一覧）", "usage")
    if command in ("year", "tax", "journal", "plan-check"):
        import books  # it is built on this file
        return books.main([args[0]] + (["--today", opts["today"]] if "today" in opts else []) + args[1:] + (["--json"] if "json" in opts else []))
    try:
        if "today" in opts:
            today = day(opts["today"], "--today")
        office, rest = Office(args[0], today), args[1:]

        def need(k):
            return opts.get(k) or fail(f"{command} には --{k} が要ります", "usage")

        def number(k, default, low, high):
            if k not in opts:
                return default
            v = opts[k]
            return int(v) if v.isdigit() and low <= int(v) <= high else fail(f"--{k} は {low} から {high} までの数です", "usage")

        def moment():
            try:
                return dt.datetime.strptime(need("at"), "%Y-%m-%dT%H:%M").replace(tzinfo=TOKYO)
            except ValueError:
                fail("--at は 2026-10-14T14:00 の形です（日本時間）", "usage")

        if command == "brief" and len(rest) == 1:
            sys.stdout.write(office.brief())
            return 0
        if command == "check" and len(rest) == 2:
            out = office.check(rest[1])
        elif command == "take" and len(rest) == 1:
            out = office.take()
        elif command == "bank" and len(rest) == 2:
            out = office.settled(office.bank(rest[1]))
        elif command == "match" and len(rest) >= 3:
            out = office.settled(office.match(rest[1], rest[2:], "fee" in opts, "withheld" in opts, number("rate", None, 0, 100)))
        elif command == "undo" and len(rest) == 2:
            out = office.undo(rest[1], line(need("reason"), "--reason", 300))
        elif command == "answered" and len(rest) == 2:
            out = office.answered(rest[1], line(opts.get("memo"), "--memo", 300, True))
        elif command in ("close-year", "reopen-year") and len(rest) == 2 and re.match(r"20[0-9]{2}\Z", rest[1]):
            import books  # it is built on this file
            out = office.year_state(int(rest[1]), command == "close-year", "" if command == "close-year" else line(need("reason"), "--reason", 300))
            out["todo"] = books.Books(office, int(rest[1])).left()
        elif command == "pay plan" and len(rest) == 2:
            on = day(need("on"), "--on")
            out = office.pay_plan(on, day(opts["until"], "--until") if "until" in opts else on)
        elif command == "pay file" and len(rest) == 3:
            out = office.pay_file(rest[2])
        elif command == "pay cancel" and len(rest) == 3:
            out = office.pay_cancel(rest[2])
        elif command == "close" and len(rest) == 3 and rest[2] in ("lost", "done"):
            out = office.close(rest[1], rest[2])
        elif command == "void" and len(rest) == 2:
            out = office.void(rest[1], line(need("reason"), "--reason", 300))
        elif command == "entry" and len(rest) == 1:
            amount = need("amount")
            out = office.entry(day(need("on"), "--on"), need("debit"), need("credit"), int(amount) if amount.isdigit() else amount, line(need("memo"), "--memo"), number("rate", None, 0, 100))
        elif command == "draft" and len(rest) == 2:
            out = office.draft(rest[1])
        elif command == "slots" and len(rest) == 2:
            out = office.slots(rest[1], number("days", 14, 1, 60), number("minutes", 60, 15, 480))
        elif command == "book" and len(rest) == 2:
            out = office.book(rest[1], moment(), number("minutes", 60, 15, 480), line(opts.get("memo"), "--memo", 100, True))
        elif command == "invite" and len(rest) == 2:
            out = office.invite(rest[1], moment())
        elif command == "dates" and len(rest) == 1:
            out = office.dates("apply" in opts)
        else:
            fail(f"{command} の使い方: " + usage(command), "usage")
    except Bad as e:
        fail(str(e))
    out, code = out if isinstance(out, tuple) else (out, 0)
    show(out, "json" in opts)
    return code


def usage(command):
    """How a command is written: its line of the help."""
    return next(" ".join(x.split()) for x in __doc__.splitlines() if x.startswith(f"  {command} "))


def show(out, as_json):
    """JSON for a program; words for a person at a terminal, as cpt itself does."""
    if as_json or not sys.stdout.isatty() or os.environ.get("CPT_OUTPUT") == "json":
        print(json.dumps(out, ensure_ascii=False, indent=1))
    else:
        print(view(out))


if __name__ == "__main__":
    run(main, sys.argv[1:])
