#!/usr/bin/env python3
"""books: what the solo-office ledger says about a year, and an estimate of its taxes.

The commands of `office` about a year (office.py passes them on; it runs alone too):
Usage: books.py <cpt> year <YYYY>        profit and loss, balance sheet, what is still open
       books.py <cpt> tax <YYYY>         income, consumption and business tax, estimated
       books.py <cpt> journal <YYYY>     the journal, as CSV
       books.py <cpt> plan-check <YYYY> <forecast.json>   the year against the business plan

The same settings and ledger as office.py; it only reads. The answers are JSON (journal: CSV),
or words at a terminal without --json.
Exit 0, 1 when something has to be settled before the return can be made, 2 an error.
The estimate is for keeping money aside and for checking the return: the return itself is made
in e-Tax by the person (or their tax accountant)."""
import csv
import datetime as dt
import io
import json
import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import FOUND, fail, run  # noqa: E402
from office import Office, show  # noqa: E402
from officelib import (ASSETS, BANK, CAPITAL, DEBTS, DEPRECIATION, INCOME, OPENING, OWNER_IN, OWNER_OUT, SALES,  # noqa: E402
                       SUSPENSE_IN, SUSPENSE_OUT, TOOLS, Bad, day, read_capped, whole)


class Books:
    def __init__(self, office, year):
        self.o, self.p, self.tax, self.year, self.l = office, office.profile, office.tax, year, office.ledger()
        if year < self.p.opening.year:
            raise Bad(f"{year} 年はまだ開業していません")
        self.start, self.end = f"{year}-01-01", f"{year}-12-31"
        # A voided event and its void cancel out: leave both, except where rows are listed.
        self.mine = [e for e in self.l.events if self.start <= e["date"] <= self.end]

    def rows(self, accounts):
        """(event, row) of the year for these accounts, without what was voided."""
        for e in self.mine:
            if e["kind"] != "void" and e.get("id") not in self.l.voided:
                for x in e["entries"]:
                    if x["account"] in accounts:
                        yield e, x

    def moved(self, account):
        return sum(x["debit"] - x["credit"] for e in self.mine for x in e["entries"] if x["account"] == account)

    def profit(self):
        income = {a: -self.moved(a) for a in INCOME}
        costs = {a: self.moved(a) for a in self.p.expenses()}
        return ({k: v for k, v in income.items() if v}, {k: v for k, v in costs.items() if v}, sum(income.values()) - sum(costs.values()))

    def statement(self):
        income, costs, profit = self.profit()
        until = lambda a: self.l.balance(a, self.end)  # noqa: E731
        assets = {a: until(a) for a in ASSETS if a != OWNER_OUT and until(a)}
        debts = {a: -until(a) for a in DEBTS if a not in (OWNER_IN, CAPITAL) and until(a)}
        # 元入金: what was put in, and every earlier year's result and private in and out rolled in.
        before = f"{self.year - 1}-12-31"
        early = -sum(self.l.balance(a, before) for a in (CAPITAL, OWNER_IN, OWNER_OUT) + INCOME + self.p.expenses())
        capital = early - self.moved(CAPITAL)
        owner_out, owner_in = self.moved(OWNER_OUT), -self.moved(OWNER_IN)
        left, right = sum(assets.values()) + owner_out, sum(debts.values()) + owner_in + capital + profit
        months = {f"{m:02d}": 0 for m in range(1, 13)}
        for e, x in self.rows((SALES,)):
            months[e["date"][5:7]] += x["credit"] - x["debit"]
        todo = []
        for a in (SUSPENSE_IN, SUSPENSE_OUT):
            if until(a):
                todo.append(f"{a} が {abs(until(a)):,}円 残っています。銀行の行を office match で片付けてください")
        if until(TOOLS) > 0 and not any(x["credit"] for e, x in self.rows((TOOLS,)) if e["kind"] == "entry"):
            todo.append(f"{TOOLS} {until(TOOLS):,}円 の今年の減価償却がまだです（office entry --debit {DEPRECIATION} --credit {TOOLS}）")
        if until(OPENING):
            todo.append(f"{OPENING} {until(OPENING):,}円 は好きな年に好きな額だけ償却できます（office entry --debit {DEPRECIATION} --credit {OPENING}）。利益の多い年まで残してもかまいません")
        unbilled = [q for q in self.l.quotes.values() if q["state"] == "ordered" and q["invoiced"] < q["subtotal"]]
        for q in unbilled:
            todo.append(f"{q['id']}「{q['title']}」は未請求が税抜 {q['subtotal'] - q['invoiced']:,}円 あります。{self.year} 年に納めた分があれば、その年の売上です")
        if left != right:
            raise Bad(f"貸借対照表が合いません（{left:,} と {right:,}）。台帳が壊れています")
        return {"schema": "cpt.office-year/1", "year": self.year, "income": income, "costs": costs, "profit_before_blue_deduction": profit, "sales_by_month": months,
                "balance_sheet": {"assets": assets, "debts": debts, OWNER_OUT: owner_out, OWNER_IN: owner_in, CAPITAL: capital, "profit": profit},
                "small_assets": [{"date": e["date"], "id": e["id"], "memo": x["memo"], "amount": x["gross"], "cost": x["debit"]} for e, x in self.rows((DEPRECIATION,)) if x.get("special")],
                "receivable_open": [{"id": i["id"], "open": i["open"] or i["receivable"], "due": i["due"]} for i in self.l.invoices.values() if i["date"] <= self.end and (i["open"] or i["paid"] > self.end)],
                "todo": todo}

    def left(self):
        """What the return needs done; 開業費 may wait for any year."""
        return [t for t in self.statement()["todo"] if not t.startswith(OPENING)]

    def consumption(self):
        """消費税. Each step rounds the way 国税庁 No.6371 says."""
        method = self.p.method(self.year)
        turnover = sum(x["credit"] - x["debit"] for _, x in self.rows((SALES,)))
        if method == "exempt":
            return {"method": method, "payable": 0, "notes": []}
        notes, sales = [], {}
        since = str(self.p.registered_from) if self.p.registered_from and self.p.registered_from.year == self.year else self.start
        for e, x in self.rows((SALES,)):
            if x["rate"] and e["date"] >= since:
                sales[x["rate"]] = sales.get(x["rate"], 0) + x["credit"] - x["debit"]
        if since > self.start:
            notes.append(f"登録日（{since}）からの売上だけを数えました（それより前が免税のとき）")
        out_tax, base = 0, {}
        for rate, gross in sales.items():
            base[rate] = gross * 100 // (100 + rate) // 1000 * 1000
            out_tax += base[rate] * rate * 78 // 10000
        y = self.tax.year(self.year)
        if method in ("special-2", "special-3"):
            if method not in y["consumption_methods"]:
                raise Bad(f"{method} は {self.year} 年分では使えません（{TAX_WORDS[method]}）")
            # 1% food: the tax on the purchases counts as the same as on the sales (Q&A 問3-6).
            food = base.get(1, 0) * 78 // 10000
            deduct = food + (out_tax - food) * (100 - y["consumption_methods"][method]) // 100
        elif method == "simplified":
            share = self.tax.d["simplified_percent"].get(self.p.simplified_class)
            if share is None:
                raise Bad("simplified_class は 1 から 6 です")
            food = base.get(1, 0) * 78 // 10000
            deduct = food + (out_tax - food) * share // 100
            notes.append(f"簡易課税の第{self.p.simplified_class}種（みなし仕入率 {share}%）だけで計算しました")
        else:
            whole_, part = {}, {}
            for e, x in self.rows(self.p.expenses() + (TOOLS, OPENING)):
                if e["date"] < since or not x.get("rate"):
                    continue
                gross = x["debit"] - x["credit"]
                percent = 100 if x.get("qualified") or (e["data"].get("total", gross) < 10_000 and e["date"] <= self.tax.d["small_purchase_until"]) else self.tax.without_invoice(day(e["date"]))
                (whole_ if percent == 100 else part).setdefault((x["rate"], percent), []).append(gross)
            deduct = sum(sum(g) * rate * 78 // (100 * (100 + rate)) for (rate, _), g in whole_.items())
            deduct += sum(sum(g) * rate * 78 * percent // (100 * (100 + rate) * 100) for (rate, percent), g in part.items())
            notes.append("税込1万円未満の仕入れは帳簿だけで控除できる少額特例を使いました（2年前の課税売上が1億円以下のとき）")
        national = out_tax - deduct
        if national < 0:
            return {"method": method, "sales_base": base, "tax_on_sales": out_tax, "deducted": deduct, "payable": national + national * 22 // 78, "notes": notes + ["還付です"]}
        national = national // 100 * 100
        local = national * 22 // 78 // 100 * 100
        return {"method": method, "sales_base": base, "tax_on_sales": out_tax, "deducted": deduct, "national": national, "local": local, "payable": national + local, "turnover": turnover, "notes": notes}

    def taxes(self):
        y, (_, _, profit) = self.tax.year(self.year), self.profit()
        todo, notes = self.left(), []
        # 青色申告特別控除
        blue = 0
        if self.p.blue:
            b = y["blue_deduction"]
            blue = b["etax"] if self.p.etax else b["paper"]
            notes.append(f"青色申告特別控除 {blue:,}円 は、期限（翌年3月15日）までに{'e-Tax で' if self.p.etax else ''}出したときの額です")
        business = profit - min(blue, max(profit, 0))
        person = self.p.d.get("personal", {}).get(str(self.year), {})
        extra = {k: whole(v, f"personal.{self.year}.{k}") for k, v in person.get("deductions", {}).items()}
        other = whole(person.get("other_income", 0), "other_income")
        withheld_else = whole(person.get("withheld_elsewhere", 0), "withheld_elsewhere")
        if not person:
            notes.append(f"定義に personal.{self.year} が無いので、社会保険料などの控除と、給与などほかの所得を数えていません。実際の税額とは大きく変わります")
        total = max(business + other, 0)
        basic = next(r["deduction"] for r in y["basic_deduction"] if total <= r["income_up_to"])
        taxable = max(total - basic - sum(extra.values()), 0) // 1000 * 1000
        rate = next(r for r in self.tax.d["income_brackets"] if taxable <= r["up_to"])
        income_tax = taxable * rate["percent"] // 100 - rate["less"]
        surtax = income_tax * y["surtax_per_mille"] // 1000
        # Tax held back belongs to the year of the sale, paid yet or not (未納付の源泉徴収税額).
        cut = [i for i in self.l.invoices.values() if i["withheld"] and self.start <= i["date"] <= self.end]
        held, unpaid = sum(i["withheld"] for i in cut), sum(i["withheld"] for i in cut if not i["paid"] or i["paid"] > self.end)
        if unpaid:
            notes.append(f"源泉徴収 {unpaid:,}円 は年末にまだ入金前です。申告書の「未納付の源泉徴収税額」にも書きます")
        due = income_tax + surtax - held - withheld_else
        due = due // 100 * 100 if due > 0 else due
        months = 12 if self.p.opening.year < self.year else 13 - self.p.opening.month
        exempt = -(-self.tax.d["business_tax_exempt"] * months // 12 // 1000 * 1000)
        local = max(profit - exempt, 0) // 1000 * 1000 * self.p.business_tax // 100
        vat = self.consumption()
        return {"schema": "cpt.office-tax/1", "year": self.year, "profit": profit, "blue_deduction": min(blue, max(profit, 0)), "business_income": business,
                "income_tax": {"total_income": total, "basic_deduction": basic, "other_deductions": extra, "taxable": taxable, "tax": income_tax, "surtax": surtax, "withheld": held + withheld_else, "withheld_unpaid": unpaid, "payable": due},
                "consumption_tax": vat, "business_tax": {"exempt": exempt, "months": months, "payable": local, "note": f"{self.year + 1} 年8月と11月に都道府県へ（業種によってはかかりません）"},
                "set_aside": max(due, 0) + max(vat["payable"], 0) + local,
                "not_counted": ["住民税", "国民健康保険料", "予定納税"], "todo": todo, "notes": notes, "sources": self.tax.d.get("sources", [])}

    def journal(self):
        out = io.StringIO()
        w = csv.writer(out, lineterminator="\n")
        w.writerow(["行", "日付", "番号", "種類", "借方科目", "借方金額", "貸方科目", "貸方金額", "税率", "適格請求書", "相手・摘要", "元の伝票"])
        for e in self.mine:
            d = e["data"]
            who = d.get("payee") or (self.l.parties[d["party"]]["name"] if d.get("party") else None) or d.get("text") or d.get("memo") or (f"{d['id']} の取り消し: {d['reason']}" if e["kind"] == "void" else "")
            for x in e["entries"]:
                note = " ".join(filter(None, [who, x.get("memo") if x.get("memo") != who else None, x.get("special")]))
                if note[:1] in "=+-@":
                    note = "'" + note  # a spreadsheet would run it as a formula
                w.writerow([e["seq"], e["date"], e.get("id") or "", e["kind"], x["account"] if x["debit"] else "", x["debit"] or "", x["account"] if x["credit"] else "", x["credit"] or "",
                            x.get("rate", ""), {True: "あり", False: "なし"}.get(x.get("qualified"), ""), note, (e.get("source") or {}).get("work", "")])
        return out.getvalue()

    def against(self, path):
        plan = json.loads(read_capped(path, 4 * 1024 * 1024, "計画").decode("utf-8"))
        if plan.get("schema") != "cpt.plan-forecast/1":
            raise Bad("計画は business-plan キットの forecast.py の答え（cpt.plan-forecast/1）です")
        today, rows = str(self.o.today), []
        for m in plan["months"]:
            if m["month"].startswith(f"{self.year}-") and m["month"] <= today[:7]:
                sales = sum(x["credit"] - x["debit"] for e, x in self.rows((SALES,)) if e["date"].startswith(m["month"]))
                cash = self.l.balance(BANK, m["month"] + "-31")
                rows.append({"month": m["month"], "sales_plan": m["sales"], "sales": sales, "cash_plan": m["cash"], "cash": cash})
        return {"schema": "cpt.office-plan-check/1", "year": self.year, "months": rows,
                "behind": [r["month"] for r in rows if r["sales"] < r["sales_plan"] * 8 // 10], "cash_below_plan": [r["month"] for r in rows if r["cash"] < r["cash_plan"]]}


TAX_WORDS = {"special-2": "2割特例は令和8年9月30日を含む課税期間まで", "special-3": "3割特例は令和9年分と令和10年分だけ"}


def main(argv):
    today, as_json, argv = dt.date.today(), "--json" in argv, [a for a in argv if a != "--json"]
    try:
        if len(argv) > 2 and argv[1] == "--today":
            today, argv = day(argv[2], "--today"), [argv[0]] + argv[3:]
        if len(argv) not in (3, 4) or not re.match(r"20\d\d\Z", argv[2]) or (argv[1] == "plan-check") != (len(argv) == 4):
            fail("year・tax・journal は <年>（4桁）、plan-check は <年> <forecast.json> を付けます", "usage")
        b = Books(Office(argv[0], today), int(argv[2]))
        if argv[1] == "journal":
            sys.stdout.write(b.journal())
            return 0
        if argv[1] == "plan-check":
            out = b.against(argv[3])
        elif argv[1] in ("year", "tax"):
            out = b.statement() if argv[1] == "year" else b.taxes()
        else:
            fail(__doc__, "usage")
    except Bad as e:
        fail(str(e))
    show(out, as_json)
    return FOUND if out.get("todo") and argv[1] == "tax" else 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
