"""Card confirmation remains a one-way transition even if a browser response is lost.

Code: projects/payment/src/main.rs transition and run, projects/browser/extension/tax-payment.js
Property: only a matching, fresh review emits a request. At most one claim per bill
  and one click per document. No successful click establishes payment receipt.
Result: two competing operators, with and without a delivered response. Removing
  the CAS or the final comparison produces a counterexample.
"""
from itertools import product


def check(cas=True, compare=True):
    for review, live, delivered, final, lost in product([False, True], repeat=5):
        state, claims, clicks = "review", 0, 0
        for _ in range(2):
            if not review or (cas and state != "review"):
                continue
            state = "unknown"
            claims += 1
            if live and delivered and (final or not compare):
                clicks += 1
                if lost:
                    continue
            if state != "unknown":
                return False
        if claims > 1 or clicks > 1 or (clicks and not (review and live and delivered and final)):
            return False
    return True


if __name__ == "__main__":
    assert check() and not check(cas=False) and not check(compare=False)
    print("payment_submission: single claim and final matching check")
