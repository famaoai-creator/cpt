"""Compare two local answer_metrics panel snapshots, pairing graded cases only."""
import argparse
import json
import math
import re
from pathlib import Path
from statistics import mean

LIMIT = 8 << 20
GRADES = {"answer": {"correct", "incorrect"}, "escalate": {"appropriate", "unnecessary"}}


def load(path):
    with Path(path).open("rb") as stream:
        data = stream.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise ValueError("panel exceeds 8 MiB")
    return json.loads(data)


def cases(panel):
    if panel["schema"] != "cpt.panel/1" or panel["view"]["type"] != "table":
        raise ValueError("expected an answer_metrics table")
    result = {}
    seen = set()
    excluded = {"ungraded": 0, "uncertain": 0, "failed": 0}
    scheduled = set()
    priority = 0
    for row in panel["view"]["rows"]:
        detail = row["detail"]
        for sample in detail["samples"]:
            pin = sample["sample"]
            if not re.fullmatch("[0-9a-f]{64}", pin) or pin in seen:
                raise ValueError("invalid or repeated observation")
            seen.add(pin)
            assessment = sample.get("assessment", {})
            if not isinstance(assessment, dict) or not isinstance(assessment.get("priority", False), bool):
                raise ValueError("invalid assessment")
            priority += assessment.get("priority", False)
            outcome, grade = sample["outcome"], sample["grade"]
            if outcome == "failed" and grade in (None, "uncertain"):
                excluded["failed"] += 1
                continue
            if outcome not in GRADES:
                raise ValueError("unknown outcome")
            if grade is None:
                excluded["ungraded"] += 1
                continue
            key = (row["compartment"], sample["case"], sample["rubric"])
            if not all(isinstance(v, str) and re.fullmatch("[a-zA-Z0-9_-]{1,128}", v) for v in key):
                raise ValueError("missing comparison key")
            if key in scheduled:
                raise ValueError("ambiguous paired cases")
            scheduled.add(key)
            if grade == "uncertain":
                excluded["uncertain"] += 1
                continue
            if grade not in GRADES[outcome]:
                raise ValueError("grade does not match outcome")
            result[key] = dict(sample, currency=detail["currency"])
    return result, excluded, seen, priority


def metrics(samples):
    grades = [s["grade"] for s in samples]
    correct, wrong = grades.count("correct"), grades.count("incorrect")
    good, excess = grades.count("appropriate"), grades.count("unnecessary")
    return dict(correct=correct, incorrect=wrong, appropriate=good, unnecessary=excess,
                accuracy=correct / (correct + wrong) if correct + wrong else None,
                escalation_rate=(good + excess) / len(samples))


def complete_total(sample):
    """A missing price for a linked review must never become a free review."""
    total = sample.get("combined_cost")
    linked = sample.get("review_linked")
    review = sample.get("review_cost")
    if type(total) not in (int, float) or not math.isfinite(total) or total < sample["cost"]:
        return False
    if linked is False:
        return review is None and total == sample["cost"]
    return (linked is True and type(review) in (int, float) and math.isfinite(review)
            and review >= 0 and math.isclose(total, sample["cost"] + review, rel_tol=1e-12))


def mean_change(pairs):
    """Use the same relative tolerance as cost reconciliation, including for display."""
    if not pairs:
        return None
    before, after = (mean(values) for values in zip(*pairs))
    return 0.0 if math.isclose(before, after, rel_tol=1e-12) else after - before


def compare(before, after):
    left, excluded_before, seen_before, priority_before = cases(before)
    right, excluded_after, seen_after, priority_after = cases(after)
    shared = left.keys() & right.keys()
    keys = sorted(k for k in shared if isinstance(left[k].get("basis"), str)
                  and re.fullmatch("[0-9a-f]{64}", left[k]["basis"])
                  and left[k]["basis"] == right[k].get("basis"))
    basis_mismatch = len(shared) - len(keys)
    if not keys:
        raise ValueError("no common graded cases with matching evidence; regenerate legacy panels")
    pairs = [(left[k], right[k]) for k in keys]
    if seen_before & seen_after:
        raise ValueError("same observation on both sides")
    first, second = (metrics(side) for side in zip(*pairs))
    direct = [(a, b) for a, b in pairs if a["outcome"] == b["outcome"] == "answer"]
    comparable = [metrics(side)["accuracy"] for side in zip(*direct)] if direct else None
    # A lower overall error count can conceal a regression on a critical case.
    worse = [dict(compartment=c, case=case, rubric=rubric, before=a["grade"], after=b["grade"])
             for (c, case, rubric), (a, b) in zip(keys, pairs)
             if a["grade"] in ("correct", "appropriate") and b["grade"] in ("incorrect", "unnecessary")]
    regressions = len(worse)
    priced = [(a, b) for a, b in pairs if a["currency"] and a["currency"] == b["currency"]
              and all(type(s["cost"]) in (int, float) and math.isfinite(s["cost"])
                      and s["cost"] >= 0 for s in (a, b))]
    combined = [(a["combined_cost"], b["combined_cost"]) for a, b in priced
                if complete_total(a) and complete_total(b)]
    combined_change = mean_change(combined)
    currencies = {a["currency"] for a, _ in priced}
    if len(currencies) > 1:
        raise ValueError("cannot pool currencies")
    advice = []
    if basis_mismatch:
        advice.append("check_grading_basis")
    if priority_before or priority_after:
        advice.append("review_priority_samples")
    if any(excluded_before.values()) or any(excluded_after.values()) or left.keys() != right.keys():
        advice.append("check_incomplete_comparison")
    if regressions or second["incorrect"]:
        advice.append("review_incorrect_or_regressed_cases")
    if second["unnecessary"]:
        advice.append("check_access_to_reference_material")
    if len(combined) < len(pairs):
        advice.append("complete_usage_records")
    if not advice and combined_change is not None and combined_change < 0:
        advice.append("validate_lower_cost_route_on_holdout")
    if not advice:
        advice.append("repeat_on_independent_cases")
    return dict(basis_mismatch=basis_mismatch, priority_before=priority_before, priority_after=priority_after,
                excluded_before=excluded_before, excluded_after=excluded_after, regressed_cases=worse,
                paired=len(keys), unmatched_before=len(left)-len(keys), unmatched_after=len(right)-len(keys),
                before=first, after=second, regressions=regressions, priced_pairs=len(priced),
                both_answered=len(direct), accuracy_on_both_before_after=comparable,
                currency=next(iter(currencies), None),
                combined_priced_pairs=len(combined),
                mean_combined_cost_change=combined_change,
                mean_cost_change=mean_change([(a["cost"], b["cost"]) for a, b in priced]),
                review=advice)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    args = parser.parse_args()
    try:
        print(json.dumps(compare(load(args.before), load(args.after)), indent=2, allow_nan=False))
    except (OSError, ValueError, KeyError, TypeError, OverflowError, RecursionError):
        parser.error("need two distinct answer_metrics snapshots with common graded cases, matching evidence and comparable units; regenerate old snapshots")
