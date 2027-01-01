#!/usr/bin/env python3
"""forecast: the months a business plan's assumptions lead to. An AI writes the assumptions
(cpt.plan-assumptions/1, each with its reason); this program does every sum.

Usage: forecast.py <assumptions.json> [--markdown]
Prints cpt.plan-forecast/1, or with --markdown the tables to put next to the plan. Exit 0; 1
when the money runs out in the plan as written (the answer says when and how much is short);
2 bad input. Reads that one file; standard library only."""
import json
import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import FOUND, fail, run  # noqa: E402

SCHEMA = "cpt.plan-assumptions/1"
MAX_FILE = 256 * 1024
MAX_YEN = 10 ** 12
MONTH = re.compile(r"(20\d\d)-(0[1-9]|1[0-2])\Z")


class Bad(Exception):
    """An assumption that is not right."""


def table(v, keys, what):
    if not isinstance(v, dict):
        raise Bad(f"{what} は表（オブジェクト）です")
    extra = sorted(set(v) - set(keys))
    if extra:
        raise Bad(f"{what} に知らない項目があります: {', '.join(extra)}")
    return v


def number(v, what, low=0, high=MAX_YEN):
    if isinstance(v, bool) or not isinstance(v, int) or not low <= v <= high:
        raise Bad(f"{what} は {low} から {high} までの整数です（{v!r}）")
    return v


def words(v, what, limit=300):
    if not isinstance(v, str) or not v.strip() or len(v) > limit or any(ord(c) < 32 for c in v):
        raise Bad(f"{what} は {limit} 文字までの1行です")
    return v.strip()


def rows(d, key):
    v = d.get(key, [])
    if not isinstance(v, list) or len(v) > 30:
        raise Bad(f"{key} は30件までの並びです")
    return v


class Plan:
    def __init__(self, d):
        table(d, ("schema", "name", "start", "months", "opening_cash", "keep_cash", "sales", "costs", "once", "living", "loans", "tax_percent_of_profit"), "ファイル")
        if d.get("schema") != SCHEMA:
            raise Bad(f"schema は {SCHEMA} です")
        self.guesses = []
        self.name = words(d.get("name"), "name", 100)
        if not isinstance(d.get("start"), str) or not MONTH.match(d["start"]):
            raise Bad("start は YYYY-MM です")
        self.start = int(d["start"][:4]) * 12 + int(d["start"][5:]) - 1
        self.months = number(d.get("months"), "months", 6, 60)
        self.opening = self.reasoned(d.get("opening_cash"), "opening_cash")
        self.keep = number(d.get("keep_cash", 0), "keep_cash")
        self.tax = number(d.get("tax_percent_of_profit", 20), "tax_percent_of_profit", 0, 70)
        self.living = self.reasoned(d.get("living"), "living")
        self.sales, self.costs, self.once, self.loans = [], [], [], []
        for s in rows(d, "sales"):
            table(s, ("name", "unit_price", "per_month", "from", "until", "collect_after", "cost_percent", "why", "sure"), "sales")
            per = s.get("per_month")
            if isinstance(per, int):
                per = [per]
            if not isinstance(per, list) or not 1 <= len(per) <= 60:
                raise Bad("per_month は月ごとの件数の並びです（最後の数が、そのあとも続きます）")
            self.sales.append({"name": self.why(s, "sales"), "price": number(s.get("unit_price"), "unit_price"), "per": [number(n, "per_month", 0, 100_000) for n in per],
                               "from": self.month(s.get("from"), "from"), "until": self.month(s.get("until"), "until", self.months - 1), "lag": number(s.get("collect_after", 1), "collect_after", 0, 6), "cost": number(s.get("cost_percent", 0), "cost_percent", 0, 100)})
        if not self.sales:
            raise Bad("sales がありません")
        for c in rows(d, "costs"):
            table(c, ("name", "monthly", "from", "until", "why", "sure"), "costs")
            self.costs.append({"name": self.why(c, "costs"), "monthly": number(c.get("monthly"), "monthly"), "from": self.month(c.get("from"), "from"), "until": self.month(c.get("until"), "until", self.months - 1)})
        for c in rows(d, "once"):
            table(c, ("name", "amount", "month", "why", "sure"), "once")
            self.once.append({"name": self.why(c, "once"), "amount": number(c.get("amount"), "amount"), "month": self.month(c.get("month"), "month")})
        for x in rows(d, "loans"):
            table(x, ("name", "amount", "month", "years", "grace_months", "rate_per_mille", "why", "sure"), "loans")
            loan = {"name": self.why(x, "loans"), "amount": number(x.get("amount"), "amount", 1), "month": self.month(x.get("month"), "month"), "term": number(x.get("years"), "years", 1, 20) * 12,
                    "grace": number(x.get("grace_months", 0), "grace_months", 0, 60), "rate": number(x.get("rate_per_mille"), "rate_per_mille", 0, 200)}
            if loan["grace"] >= loan["term"]:
                raise Bad("grace_months が返済期間より長くなっています")
            self.loans.append(loan)

    def reasoned(self, v, what):
        table(v, ("amount", "why", "sure"), what)
        self.guess(v, what, what)
        return number(v.get("amount"), what)

    def why(self, v, what):
        name = words(v.get("name"), f"{what}.name", 60)
        self.guess(v, what, name)
        return name

    def guess(self, v, what, name):
        words(v.get("why"), f"{name} の why（その数字の根拠）")
        if not isinstance(v.get("sure"), bool):
            raise Bad(f"{name} の sure は、契約や実績や見積もりで分かっているなら true、見込みなら false です")
        if not v["sure"]:
            self.guesses.append({"what": f"{what}: {name}" if what != name else name, "why": v["why"].strip()})

    def month(self, v, what, default=0):
        if v is None:
            return default
        if not isinstance(v, str) or not MONTH.match(v):
            raise Bad(f"{what} は YYYY-MM です")
        n = int(v[:4]) * 12 + int(v[5:]) - 1 - self.start
        if not 0 <= n < self.months:
            raise Bad(f"{what} {v} が計画の期間の外です")
        return n

    def label(self, n):
        return f"{(self.start + n) // 12}-{(self.start + n) % 12 + 1:02d}"

    def run(self, sales_percent=100, later=0, loans=True):
        """Month by month. Profit counts a sale when it is made; cash when it comes in."""
        cash, out, taken, profits = self.opening, [], [0] * (self.months + 12), {}
        for n in range(self.months):
            sales = variable = 0
            for s in self.sales:
                if s["from"] <= n <= s["until"]:
                    count = s["per"][min(n - s["from"], len(s["per"]) - 1)]
                    made = s["price"] * count * sales_percent // 100
                    sales += made
                    variable += made * s["cost"] // 100
                    taken[n + s["lag"] + later] += made
            fixed = sum(c["monthly"] for c in self.costs if c["from"] <= n <= c["until"])
            once = sum(c["amount"] for c in self.once if c["month"] == n)
            borrowed = repaid = interest = 0
            for x in self.loans if loans else []:
                k = n - x["month"]
                if k == 0:
                    borrowed += x["amount"]
                if 1 <= k <= x["term"]:
                    pays = x["term"] - x["grace"]
                    each = x["amount"] // pays
                    done = max(min(k - x["grace"] - 1, pays), 0)
                    left = x["amount"] - each * done
                    interest += left * x["rate"] // 12000
                    if k > x["grace"]:
                        repaid += left if k == x["term"] else each
            profit = sales - variable - fixed - once - interest
            # A year's taxes go out in the March after it: a rough share of a year in the black.
            year, month = divmod(self.start + n, 12)
            profits[year] = profits.get(year, 0) + profit
            tax = max(profits.get(year - 1, 0), 0) * self.tax // 100 if month == 2 else 0
            cash += taken[n] - variable - fixed - once - interest + borrowed - repaid - self.living - tax
            out.append({"month": self.label(n), "sales": sales, "collected": taken[n], "variable": variable, "fixed": fixed, "once": once, "interest": interest, "profit": profit,
                        "borrowed": borrowed, "repaid": repaid, "living": self.living, "tax": tax, "cash": cash})
        return out

    def low(self, months):
        m = min(months, key=lambda x: x["cash"])
        return {"month": m["month"], "cash": m["cash"], "short": max(self.keep - m["cash"], 0)}

    def forecast(self):
        base = self.run()
        last = base[-1]
        margin = [(s["price"] * s["per"][-1], s["cost"]) for s in self.sales if s["until"] == self.months - 1]
        volume = sum(v for v, _ in margin)
        rate = 100 - (sum(v * c for v, c in margin) // volume if volume else 0)
        # What a month has to sell to pay its costs, and to live on besides.
        need = lambda extra: -(-(last["fixed"] + last["interest"] + extra) * 100 // rate) if rate else None  # noqa: E731
        cases = {"as_planned": self.low(base), "sales_30_percent_less": self.low(self.run(70)), "paid_one_month_later": self.low(self.run(later=1)),
                 "both": self.low(self.run(70, 1))}
        if self.loans:
            cases["without_the_loans"] = self.low(self.run(loans=False))
        return {"schema": "cpt.plan-forecast/1", "name": self.name, "opening_cash": self.opening, "keep_cash": self.keep, "months": base, "cases": cases,
                "break_even_sales": need(0), "sales_to_live_on": need(self.living), "money_needed": self.low(self.run(loans=False))["short"], "guesses": self.guesses,
                "notes": ["税は、黒字の年の利益に tax_percent_of_profit を掛け、翌年3月に払うとした目安です", "消費税の預かり分は入れていません"]}


CASES = {"as_planned": "計画どおり", "sales_30_percent_less": "売上が3割少ない", "paid_one_month_later": "入金が1か月遅い", "both": "両方", "without_the_loans": "借りない"}


def markdown(f):
    man = lambda n: f"{n / 10000:,.1f}"  # noqa: E731
    out = [f"# {f['name']} の資金繰り（万円）", "", "| 月 | 売上 | 入金 | 仕入・外注 | 固定費 | 一時の費用 | 借入 | 返済・利息 | 生活費 | 税 | 月末の現金 |", "|---|" + "---:|" * 10]
    out += [f"| {m['month']} | {man(m['sales'])} | {man(m['collected'])} | {man(m['variable'])} | {man(m['fixed'])} | {man(m['once'])} | {man(m['borrowed'])} | {man(m['repaid'] + m['interest'])} | {man(m['living'])} | {man(m['tax'])} | {man(m['cash'])} |" for m in f["months"]]
    out += ["", "| 場合 | 現金がいちばん減る月 | そのときの現金 | 足りない額 |", "|---|---|---:|---:|"]
    out += [f"| {CASES[k]} | {c['month']} | {c['cash']:,}円 | {c['short']:,}円 |" for k, c in f["cases"].items()]
    out += ["", f"- 費用をまかなう月の売上: {f['break_even_sales']:,}円" if f["break_even_sales"] is not None else "", f"- 生活費もまかなう月の売上: {f['sales_to_live_on']:,}円" if f["sales_to_live_on"] is not None else "",
            f"- 借りずに、手元に {f['keep_cash']:,}円 を残すのに足りない額: {f['money_needed']:,}円", "", "見込みの数字（確かめていくもの）:", ""]
    return "\n".join(out + [f"- {g['what']} — {g['why']}" for g in f["guesses"]] + [""] + [f"※ {n}" for n in f["notes"]]) + "\n"


def main(argv):
    args = [a for a in argv if a != "--markdown"]
    if len(args) != 1 or args[0].startswith("-"):
        fail(__doc__, "usage")
    try:
        with open(args[0], "rb") as f:
            raw = f.read(MAX_FILE + 1)
        if len(raw) > MAX_FILE:
            raise Bad(f"前提のファイルは {MAX_FILE // 1024} KiB までです")
        f = Plan(json.loads(raw.decode("utf-8"))).forecast()
    except (OSError, ValueError, Bad) as e:
        fail(f"{args[0]}: {e}")
    if "--markdown" in argv:
        sys.stdout.write(markdown(f))
    else:
        print(json.dumps(f, ensure_ascii=False, indent=1))
    return FOUND if f["cases"]["as_planned"]["cash"] < 0 else 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
