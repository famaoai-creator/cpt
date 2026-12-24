"""The rules a slip has to pass, the ledger, and what the figures come to. The whole flow
through the real cpt is eval/solo-business-pilot.py."""
import contextlib
import datetime as dt
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

try:
    import tomllib
except ImportError:  # Python before 3.11: cpt itself gives the programs JSON
    tomllib = None

KIT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(KIT / "bin"))
import officelib as lib  # noqa: E402
from books import Books  # noqa: E402
from office import COMMANDS, Office, main, usage  # noqa: E402
from view import view  # noqa: E402

DAY = dt.date(2026, 11, 30)
BILL = """請求書 No.7 発行日 2026年11月20日 お支払期限 2026年12月25日
さくらイラスト 挿絵 合計 55,000円 振込先 みなと信用金庫(8888) 港支店(012) 普通 7654321 サクラ ハナコ"""
ACCOUNT = {"bank_code": "8888", "branch_code": "012", "type": "普通", "number": "7654321", "holder_kana": "サクラ ハナコ"}


def bill(**more):
    return {"kind": "bill", "party": "さくらイラスト", "number": "7", "date": "2026-11-20", "due": "2026-12-25", "total": 55000, "account": ACCOUNT,
            "lines": [{"account": "外注工賃", "amount": 55000, "rate": 10, "memo": "挿絵"}], **more}


@unittest.skipIf(tomllib is None, "the examples are TOML")
class Case(unittest.TestCase):
    def setUp(self):
        with open(KIT / "examples/solo-profile.toml", "rb") as f:
            self.about = tomllib.load(f)
        with open(KIT / "examples/jp-tax.toml", "rb") as f:
            self.tax = lib.Tax(tomllib.load(f))
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = temp.name

    def ledger(self):
        return lib.Ledger(self.folder)

    def book(self, text, *slips, today=DAY):
        """Take a slip file made from `text`; gives what was appended."""
        ledger = self.ledger()
        t = lib.Taker(ledger, lib.Profile(self.about), self.tax, text, today)
        t.take({"schema": "cpt.office-slip/1", "source": "inbox/office/x.md", "slips": list(slips), "questions": []})
        self.notes = t.notes
        return ledger.append(t.events)

    def refused(self, why, text, *slips, **more):
        with self.assertRaisesRegex(lib.Bad, why):
            self.book(text, *slips, **more)
        self.assertEqual([e for e in self.ledger().events if e["kind"] == slips[-1]["kind"]], [])

    def party(self, name, **more):
        self.book(name, {"kind": "party", "name": name, **more})

    def books(self, year):
        class Office:
            profile, tax = lib.Profile(self.about), self.tax
            ledger = staticmethod(self.ledger)
        return Books(Office, year)


class Slips(Case):
    def test_a_bill_is_taken_once_and_only_as_printed(self):
        self.party("さくらイラスト")
        self.refused("元の書類", BILL, bill(total=56000, lines=[{"account": "外注工賃", "amount": 56000, "rate": 10, "memo": "挿絵"}]))
        self.refused("合いません", BILL, bill(lines=[{"account": "外注工賃", "amount": 5000, "rate": 10, "memo": "挿絵"}]))
        self.refused("元の書類", BILL, bill(due="2026-12-26"))
        self.refused("口座", BILL, bill(account={**ACCOUNT, "number": "1112223"}))
        self.refused("登録番号", BILL, bill(registration_number="T1234567890123"))
        self.refused("知らない|ありません", BILL, bill(note="extra"))
        self.assertEqual(self.book(BILL, bill())[0]["id"], "B-2026-001")
        with self.assertRaisesRegex(lib.Bad, "B-2026-001"):
            self.book(BILL, bill())

    def test_a_mail_address_is_the_items_and_a_changed_one_is_asked_about(self):
        self.refused("元の書類", "青葉商事", {"kind": "party", "name": "青葉商事", "email": "a@x.example"})
        self.party("青葉商事")
        self.book("青葉商事 a@x.example", {"kind": "party", "name": "青葉商事", "email": "a@x.example"})
        t = lib.Taker(self.ledger(), lib.Profile(self.about), self.tax, "青葉商事 b@y.example", DAY)
        asks = t.take({"schema": lib.SLIP, "source": "x", "slips": [{"kind": "party", "name": "青葉商事", "email": "b@y.example"}], "questions": []})
        self.assertIn("変わりました", asks[0])

    def test_a_date_worked_out_says_how(self):
        self.party("さくらイラスト")
        text = BILL.replace("お支払期限 2026年12月25日", "翌月末払い")
        self.refused("元の書類|derived", text, bill(due="2026-12-31"))
        self.assertEqual(self.book(text, bill(due="2026-12-31", derived={"due": "翌月末払い"}))[0]["data"]["due"], "2026-12-31")

    def test_an_invoice_stays_within_its_quote(self):
        self.party("青葉商事")
        items = [{"name": "改修", "qty": 1, "unit_price": 300000, "rate": 10}]
        text = "青葉商事 改修 300,000円 2026-10-12 2026-10-20 2026-11-27 200,000円"
        self.book(text, {"kind": "quote", "party": "青葉商事", "title": "改修", "items": items, "date": "2026-10-12"})
        invoice = {"kind": "invoice", "quote": "Q-2026-001", "delivered_on": "2026-11-27"}
        self.refused("Q-2026-001", text, invoice)  # not ordered yet
        self.book(text, {"kind": "order", "quote": "Q-2026-001", "date": "2026-10-20"})
        part = {**invoice, "items": [{"name": "改修 前半", "qty": 1, "unit_price": 200000, "rate": 10}]}
        self.assertEqual(self.book(text, part)[0]["data"]["due"], "2026-12-31")
        with self.assertRaisesRegex(lib.Bad, "超える"):
            self.book(text, part)

    def test_withholding_follows_the_tax_office_table(self):
        self.assertEqual([lib.withholding(n) for n in (100_000, 1_000_000, 1_500_000)], [10_210, 102_100, 204_200])

    def test_tax_is_rounded_once_for_each_rate(self):
        t = lib.totals([{"rate": 10, "amount": 105}, {"rate": 10, "amount": 105}, {"rate": 8, "amount": 99}])
        self.assertEqual((t["tax"], t["total"]), (21 + 7, 309 + 28))

    def test_amounts_are_read_as_they_are_written(self):
        said = lib.numbers_in("33万円、1万5千円、１，２００円、1.5万")
        self.assertTrue({330_000, 15_000, 1_200} <= said, said)
        self.assertNotIn(345_000, said)


class Costs(Case):
    def spend(self, account, amount, on, memo="x"):
        slip = {"kind": "expense", "date": on, "payee": "店", "total": amount, "paid_by": "owner", "lines": [{"account": account, "amount": amount, "rate": 10, "memo": memo}]}
        return {x["account"]: x["debit"] - x["credit"] for x in self.book(f"店 {on} {amount}円", slip)[0]["entries"]}

    def test_a_tool_is_a_cost_or_an_asset_by_price_and_day(self):
        self.assertEqual(self.spend("消耗品費", 99_000, "2026-10-05")["消耗品費"], 99_000)
        self.assertEqual(self.spend("消耗品費", 390_000, "2026-10-06")["減価償却費"], 390_000)  # below 400,000 from 2026-04
        self.assertEqual(self.spend("消耗品費", 400_000, "2026-10-07")["工具器具備品"], 400_000)
        self.assertEqual(self.spend("研修費", 20_000, "2026-09-01")["開業費"], 20_000)  # before opening

    def test_the_private_share_is_not_a_cost(self):
        self.assertEqual(self.spend("通信費", 10_000, "2026-10-05"), {"通信費": 8_000, "事業主貸": 2_000, "事業主借": -10_000})


class TheLedger(Case):
    def test_a_changed_line_stops_everything(self):
        self.party("さくらイラスト")
        self.book(BILL, bill())
        path = Path(self.folder, "ledger.jsonl")
        path.write_text(path.read_text(encoding="utf-8").replace("さくらイラスト", "さくらイラスド", 1), encoding="utf-8")
        with self.assertRaisesRegex(lib.Bad, "つながりません"):
            self.ledger()

    def test_a_cut_line_stops_everything(self):
        self.party("さくらイラスト")
        path = Path(self.folder, "ledger.jsonl")
        path.write_bytes(path.read_bytes()[:-5])
        with self.assertRaisesRegex(lib.Bad, "途中で切れて"):
            self.ledger()

    def test_a_broken_batch_writes_nothing(self):
        with self.assertRaises(lib.Bad):
            self.ledger().append([{"kind": "entry", "id": "E-1", "date": "2026-10-01", "data": {}, "entries": [lib.entry("雑費", debit=1)]}])
        self.assertEqual(self.ledger().events, [])


class Taxes(Case):
    def sell(self, net, rate=10, on="2026-11-27"):
        self.party("青葉商事")
        self.book(f"青葉商事 {net}円 {on}", {"kind": "invoice", "party": "青葉商事", "title": "仕事", "delivered_on": on, "items": [{"name": "仕事", "qty": 1, "unit_price": net, "rate": rate}]},
                  today=dt.date.fromisoformat(on))

    def test_two_and_three_tenths(self):
        self.about.update(registration_number="T1234567890123", registered_from="2026-10-01")
        self.about["consumption_tax"] = {"2026": "special-2", "2027": "special-3"}
        self.sell(1_000_000)
        self.sell(1_000_000, on="2027-02-10")
        for year, share in ((2026, 20), (2027, 30)):
            vat = self.books(year).taxes()["consumption_tax"]
            national = 78_000 * share // 100 // 100 * 100
            self.assertEqual((vat["tax_on_sales"], vat["national"], vat["local"]), (78_000, national, national * 22 // 78 // 100 * 100))

    def test_income_tax_by_hand(self):
        # 4,000,000 sold; 650,000 blue; 1,040,000 basic: 2,310,000 x 10% - 97,500 = 133,500; x 1.021 = 136,303, to the hundred.
        self.about["personal"]["2026"]["deductions"] = {}
        self.sell(4_000_000 * 100 // 110 + 1, on="2026-11-27")
        out = self.books(2026).taxes()
        self.assertEqual(out["profit"], 4_000_000)
        self.assertEqual((out["income_tax"]["taxable"], out["income_tax"]["tax"], out["income_tax"]["payable"]), (2_310_000, 133_500, 136_300))

    def test_a_year_without_figures_is_refused(self):
        with self.assertRaises(lib.Bad):
            self.books(2040).taxes()


class TheBank(Case):
    """office.py on a statement, with the rows a bank writes."""
    def setUp(self):
        super().setUp()
        self.office = Office.__new__(Office)
        self.office.profile, self.office.tax, self.office.books, self.office.today = lib.Profile(self.about), self.tax, self.folder, dt.date(2027, 1, 20)

    def sell(self, name, net, on="2026-11-27", **more):
        self.party(name, **more)
        slip = {"kind": "invoice", "party": name, "title": "仕事", "delivered_on": on, "items": [{"name": "仕事", "qty": 1, "unit_price": net, "rate": 10}]}
        return self.book(f"{name} {net}円 {on}", slip, today=dt.date.fromisoformat(on))[0]["id"]

    def bank(self, *rows):
        """(day, in, out, text) after what the last statement ended with."""
        c, balance = self.about["bank"]["csv"], getattr(self, "money", 0)
        out = [",".join(c[k] for k in ("date", "in", "out", "text", "balance"))]
        for on, i, o, text in rows:
            balance += i - o
            out.append(f"{on},{i or ''},{o or ''},{text},{balance}")
        self.money = balance
        path = Path(self.folder, "x.csv")
        path.write_text("\n".join(out) + "\n", encoding=c.get("encoding", "cp932"))
        return self.office.bank(str(path))[0]["rows"]

    def test_a_customers_spelling_is_learned_but_never_a_word_on_every_transfer(self):
        first, second = self.sell("青葉商事", 100_000), self.sell("青葉商事", 200_000, "2026-11-28")
        row = self.bank(("2026-12-01", 110_000, 0, "振込"))[0]
        self.assertIsNone(self.office.match(row["row"], [first], False)["learned"])
        row = self.bank(("2026-12-02", 220_000, 0, "振込 ベツノヒト"))[0]
        self.assertTrue(row["suspense"])
        self.assertEqual(self.office.match(row["row"], [second], False)["learned"], "ベツノヒト")
        third = self.sell("青葉商事", 5_000, "2026-12-01")
        self.assertEqual(self.bank(("2026-12-03", 5_500, 0, "ﾌﾘｺﾐ ﾍﾞﾂﾉﾋﾄ"))[0]["settles"], [third])

    def test_a_short_name_is_not_found_inside_another(self):
        self.assertFalse(lib.names("フリコミ コバヤシ", "林", "ヤシ"))
        self.assertTrue(lib.names("振込 林", "林"))

    def test_two_customers_the_row_could_name_are_asked_about(self):
        self.sell("青葉商事", 100_000)
        self.sell("青葉商事東京", 100_000)
        self.assertTrue(self.bank(("2026-12-01", 110_000, 0, "青葉商事東京"))[0]["suspense"])

    def test_an_invoice_is_paid_in_parts_and_a_wrong_answer_is_taken_back(self):
        ident = self.sell("青葉商事", 1_000_000, withholding=True)  # 1,100,000 less 102,100
        a, b = self.bank(("2026-12-01", 400_000, 0, "青葉商事"), ("2026-12-20", 597_900, 0, "青葉商事"))
        self.assertIn(f"{ident}=400000", a["hint"])
        self.office.match(a["row"], [f"{ident}=400000"], False)
        self.assertEqual(self.ledger().invoices[ident]["open"], 597_900)
        with self.assertRaisesRegex(lib.Bad, "結び付いて"):
            self.office.void(ident, "x")
        self.office.match(b["row"], [ident], False)
        done = self.ledger()
        self.assertEqual((done.invoices[ident]["paid"], done.balance("売掛金"), done.balance("仮受金"), done.balance("事業主貸")), ("2026-12-20", 0, 0, 102_100))
        self.office.undo(a["row"], "別の入金だった")
        back = self.ledger()
        self.assertEqual((back.invoices[ident]["open"], back.invoices[ident]["paid"], back.balance("仮受金")), (400_000, None, -400_000))
        self.assertEqual(back.balance(lib.BANK), 997_900)
        self.office.match(a["row"], [ident], False)
        again = self.ledger()
        self.assertEqual((again.invoices[ident]["open"], again.balance("売掛金"), again.balance("仮受金"), again.balance("事業主貸")), (0, 0, 0, 102_100))

    def test_what_undo_takes_back_on_arrival_is_a_question(self):
        ident = self.sell("青葉商事", 100_000)
        row = self.bank(("2026-12-01", 110_000, 0, "青葉商事"))[0]
        self.assertEqual(row["settles"], [ident])
        self.office.undo(row["row"], "x")
        l = self.ledger()
        self.assertEqual((l.invoices[ident]["open"], l.balance("仮受金"), l.balance("売掛金")), (110_000, -110_000, 110_000))
        with self.assertRaisesRegex(lib.Bad, "まだ何も"):
            self.office.undo(row["row"], "x")

    def test_tax_a_customer_held_back_unasked_is_counted(self):
        ident = self.sell("青葉商事", 100_000)
        row = self.bank(("2026-12-25", 99_790, 0, "ｱｵﾊﾞ"))[0]
        self.assertIn("--withheld", row["hint"])
        self.office.match(row["row"], [ident], False, withheld=True)
        self.assertEqual(self.books(2026).taxes()["income_tax"]["withheld"] - self.about["personal"]["2026"].get("withheld_elsewhere", 0), 10_210)
        self.office.undo(row["row"], "x")
        self.assertEqual((self.ledger().invoices[ident]["withheld"], self.ledger().invoices[ident]["open"]), (0, 110_000))

    def test_a_cost_drawn_from_the_account_meets_its_row(self):
        slip = {"kind": "expense", "date": "2026-12-01", "payee": "港不動産", "total": 100_000, "paid_by": "bank", "lines": [{"account": "地代家賃", "amount": 100_000, "rate": 0, "memo": "家賃"}]}
        ident = self.book("港不動産 2026-12-01 100,000円", slip, today=dt.date(2026, 12, 1))[0]["id"]
        self.about["bank_rule"] = []
        self.office.profile = lib.Profile(self.about)
        row = self.bank(("2026-12-02", 0, 100_000, "ミナトフドウサン"))[0]
        self.assertIn(ident, row["hint"])
        self.office.match(row["row"], [ident], False)
        self.assertEqual(self.ledger().balance("未払金"), 0)

    def test_a_statement_is_taken_whole_or_not_at_all(self):
        real = lib.Ledger.write
        self.money = 500_000
        with mock.patch.object(lib.Ledger, "write", side_effect=OSError("died")), self.assertRaises(OSError):
            self.bank(("2026-12-01", 1_000, 0, "リソク"))
        self.assertEqual(self.ledger().events, [])
        with mock.patch.object(lib.Ledger, "write", autospec=True, side_effect=real) as writes:
            self.money = 500_000
            self.bank(("2026-12-01", 1_000, 0, "リソク"), ("2026-12-02", 1_000, 0, "リソク"))
        self.assertEqual((writes.call_count, self.ledger().balance(lib.BANK)), (1, 502_000))

    def test_a_sale_by_hand_says_its_tax(self):
        with self.assertRaisesRegex(lib.Bad, "--rate"):
            self.office.entry(dt.date(2026, 12, 1), "現金", "売上高", 11_000, "現金の売上")
        self.office.entry(dt.date(2026, 12, 1), "現金", "売上高", 1_100_000, "現金の売上", 10)
        self.about.update(registration_number="T1234567890123", registered_from="2026-10-01")
        self.about["consumption_tax"] = {"2026": "special-2"}
        self.assertEqual(self.books(2026).taxes()["consumption_tax"]["tax_on_sales"], 78_000)

    def test_a_filed_year_takes_no_more_entries(self):
        ident = self.sell("青葉商事", 100_000)
        row = self.bank(("2026-12-30", 7, 0, "ナゾ"))[0]
        with self.assertRaisesRegex(lib.Bad, row["row"]):
            self.office.year_state(2026, True)
        self.office.match(row["row"], ["雑収入"], False)
        self.office.year_state(2026, True)
        for late in (lambda: self.office.void(ident, "x"), lambda: self.office.undo(row["row"], "x"), lambda: self.sell("青葉商事", 1_000, "2026-12-29")):
            with self.assertRaisesRegex(lib.Bad, "申告済み"):
                late()
        self.assertEqual(self.bank(("2027-01-06", 110_000, 0, "青葉商事"))[0]["settles"], [ident])
        self.assertNotIn("income-2026", [d["key"] for d in self.office.deadlines(self.ledger().closed_years)])
        self.office.year_state(2026, False, "修正申告")
        self.office.void(self.sell("青葉商事", 1_000, "2026-12-29"), "x")

    def test_every_answer_reads_as_words(self):
        self.sell("青葉商事", 100_000)
        path = Path(self.folder, "x.csv")
        self.bank(("2026-12-01", 110_000, 0, "青葉商事"), ("2026-12-02", 5, 0, "ナゾ"))
        said = view(self.office.bank(str(path))[0]) + view(self.books(2026).taxes()) + view(self.books(2026).statement())
        self.assertIn("所得税", said)
        self.assertNotIn("None", said)

    def test_files_are_for_the_owner_only(self):
        path = Path(self.folder, "P-1.txt")
        lib.save(str(path), b"x")
        lib.save(str(path), b"y")
        self.assertEqual(path.read_bytes(), b"y")
        if os.name != "nt":
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)


class Words(unittest.TestCase):
    def test_a_command_misspelled_is_answered_shortly(self):
        for argv, said in ((["/x/cpt", "breif"], "brief ですか"), (["/x/cpt", "take", "--fee"], "--fee"), (["/x/cpt"], "help")):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(err), self.assertRaises(SystemExit):
                sys.exit(main(argv))
            if argv[1:]:
                self.assertIn(said, err.getvalue())
                self.assertLess(len(err.getvalue()), 300)

    def test_every_command_is_in_the_help(self):
        for c in COMMANDS:
            if c not in ("tax", "journal"):
                self.assertTrue(c == "year" or usage(c), c)


if __name__ == "__main__":
    unittest.main()
