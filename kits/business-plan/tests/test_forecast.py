import copy
import json
import sys
import unittest
from pathlib import Path

KIT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(KIT / "bin"))
import forecast  # noqa: E402

BASE = {"schema": "cpt.plan-assumptions/1", "name": "p", "start": "2027-01", "months": 15, "opening_cash": {"amount": 1000, "why": "w", "sure": True},
        "living": {"amount": 0, "why": "w", "sure": True}, "tax_percent_of_profit": 10, "sales": [{"name": "s", "unit_price": 100, "per_month": [1, 2], "collect_after": 1, "cost_percent": 25, "why": "w", "sure": False}]}


def plan(**more):
    return forecast.Plan({**copy.deepcopy(BASE), **more}).forecast()


class Forecast(unittest.TestCase):
    def test_months_by_hand(self):
        f = plan(costs=[{"name": "c", "monthly": 60, "why": "w", "sure": True}])
        months = f["months"]
        # January sells 100 and costs 25 + 60; the 100 comes in February, when 200 is sold.
        self.assertEqual([m["cash"] for m in months[:3]], [1000 - 85, 915 + 100 - 110, 905 + 200 - 110])
        # 2027's profit: 100 + 200 x 11 = 2,300, less 25% and 60 x 12: 1,005; a tenth of it in March 2028.
        self.assertEqual([m["tax"] for m in months if m["tax"]], [100])
        self.assertEqual(months[-1]["month"], "2028-03")
        self.assertEqual(f["break_even_sales"], 80)
        self.assertEqual([g["what"] for g in f["guesses"]], ["sales: s"])

    def test_a_loan_is_paid_back_to_the_yen(self):
        f = plan(months=30, loans=[{"name": "l", "amount": 1000, "month": "2027-02", "years": 1, "grace_months": 5, "rate_per_mille": 120, "why": "w", "sure": False}])
        months = f["months"]
        self.assertEqual(sum(m["repaid"] for m in months), 1000)
        self.assertEqual([m["interest"] for m in months[1:8]], [0, 10, 10, 10, 10, 10, 10])
        self.assertEqual(sum(m["interest"] > 0 for m in months), 12)
        self.assertLess(f["cases"]["without_the_loans"]["cash"], f["cases"]["as_planned"]["cash"] + 1000)

    def test_a_sale_ends_at_until(self):
        s = {**BASE["sales"][0], "per_month": [1], "from": "2027-02", "until": "2027-02"}
        self.assertEqual([m["month"] for m in plan(sales=[s])["months"] if m["sales"]], ["2027-02"])

    def test_what_is_not_right_is_named(self):
        for more, why in (({"extra": 1}, "extra"), ({"sales": []}, "sales"), ({"start": "2027-13"}, "start"), ({"months": 600}, "months"),
                          ({"opening_cash": {"amount": 1, "sure": True}}, "why"), ({"opening_cash": {"amount": 1.5, "why": "w", "sure": True}}, "整数"),
                          ({"sales": [{**BASE["sales"][0], "sure": "yes"}]}, "sure"), ({"sales": [{**BASE["sales"][0], "from": "2030-01"}]}, "期間")):
            with self.assertRaisesRegex(forecast.Bad, why):
                plan(**more)

    def test_the_example_is_good(self):
        f = forecast.Plan(json.loads((KIT / "examples/assumptions.json").read_text(encoding="utf-8"))).forecast()
        self.assertIn("売上が3割少ない", forecast.markdown(f))


if __name__ == "__main__":
    unittest.main()
