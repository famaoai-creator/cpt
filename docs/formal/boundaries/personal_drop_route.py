"""Single-window routing on personal drop sources (`personal = true`, non-handover).

Code: src/intake.rs `check`, `drop_scan`, `routed_rel`,
  src/classify.rs `rel_in`, `is_pending`,
  src/keep.rs `apply`
Property: Only personal non-handover drop sources may configure route or classify;
  cross-compartment drop delivery checks receiver filters before landing and keeps the file in self until landed;
  retention cleanup never deletes a drop file while it is pending in classify
Result: holds for all checked label configurations, routing/filter transitions, and retention states
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def label_allows(kind, personal, handover, has_route, has_classify, allow_non_personal=False):
    if kind == "drop" and (has_route or has_classify):
        if handover:
            return False
        return personal or allow_non_personal
    if kind == "routed":
        return not has_route and not has_classify
    return True


def check_label_matrix():
    for kind in ("drop", "pull", "routed"):
        for personal in (False, True):
            for handover in (False, True):
                for has_route in (False, True):
                    for has_classify in (False, True):
                        ok = label_allows(kind, personal, handover, has_route, has_classify)
                        if kind == "drop" and (has_route or has_classify):
                            assert ok == (personal and not handover), (kind, personal, handover, has_route, has_classify, ok)
                        if kind == "routed" and (has_route or has_classify):
                            assert not ok, (kind, has_route, has_classify)
    # Known-bad mutant: allowing non-personal drop routing violates the boundary.
    assert label_allows("drop", False, False, True, False, allow_non_personal=True) is True
    assert label_allows("drop", False, False, True, False, allow_non_personal=False) is False
    return True


def delivery_model(remove_before_land=False, skip_filter=False, keep_ignores_pending=False):
    # state: (in_self, in_recv, filter_verdict, pending, landed_ok, removed_ok, keep_ran)
    #   filter_verdict: "hold" | "go"
    #   pending: None | "waiting" | "proposed" | "held"
    init = (True, False, "hold", None, False, False, False)

    def actions(s):
        in_self, in_recv, verdict, pending, landed_ok, removed_ok, keep_ran = s
        out = []

        def st(**kw):
            d = dict(
                in_self=in_self, in_recv=in_recv, verdict=verdict,
                pending=pending, landed_ok=landed_ok, removed_ok=removed_ok, keep_ran=keep_ran,
            )
            d.update(kw)
            return (d["in_self"], d["in_recv"], d["verdict"], d["pending"], d["landed_ok"], d["removed_ok"], d["keep_ran"])

        if verdict == "hold":
            out.append(("person passes receiver filter", st(verdict="go")))

        if in_self and not in_recv and not landed_ok:
            if pending is None:
                out.append(("drop_scan: unmatched -> wait for classifier", st(pending="waiting")))
                if verdict == "hold":
                    if skip_filter:
                        out.append(("drop_scan: route ignores filter", st(in_recv=True, in_self=False, landed_ok=True, removed_ok=True)))
                    else:
                        out.append(("drop_scan: route held by filter", st(pending="held")))
                else:
                    if remove_before_land:
                        out.append(("drop_scan: remove before land", st(in_self=False, removed_ok=True)))
                    else:
                        out.append(("drop_scan: land in receiver then remove from self", st(in_recv=True, in_self=False, landed_ok=True, removed_ok=True)))
            elif pending == "waiting":
                out.append(("classify: propose compartment", st(pending="proposed")))
            elif pending == "held" and verdict == "go":
                out.append(("release_held: land in receiver then remove from self", st(in_recv=True, in_self=False, pending=None, landed_ok=True, removed_ok=True)))
            elif pending == "proposed" and verdict == "go":
                out.append(("decide: land in receiver then remove from self", st(in_recv=True, in_self=False, pending=None, landed_ok=True, removed_ok=True)))

        if in_self and not keep_ran:
            if pending is None:
                out.append(("keep: expire unpending drop", st(in_self=False, keep_ran=True)))
            elif keep_ignores_pending:
                out.append(("keep: expire pending drop", st(in_self=False, keep_ran=True)))

        return out

    def bad(s):
        in_self, in_recv, verdict, pending, landed_ok, removed_ok, keep_ran = s
        # Lost item before landing (remove-before-land or keep deleting a pending item).
        if not in_self and not in_recv and not landed_ok and pending is not None:
            return "pending drop file was deleted before delivery"
        if removed_ok and not landed_ok:
            return "drop file removed from self before landing in receiver"
        # Receiver filter bypass.
        if in_recv and verdict == "hold":
            return "drop file landed in receiver while held by filter"
        return None

    return init, actions, bad


def main():
    assert check_label_matrix(), "label matrix failed"
    good = report("personal drop route (as in src/intake.rs, src/classify.rs, src/keep.rs)", check(*delivery_model()))
    bad_remove = report("mutant: remove before land", check(*delivery_model(remove_before_land=True)))
    bad_filter = report("mutant: skip receiver filter", check(*delivery_model(skip_filter=True)))
    bad_keep = report("mutant: keep deletes pending drop", check(*delivery_model(keep_ignores_pending=True)))
    assert good, "valid model failed"
    assert not bad_remove, "remove-before-land mutant was not caught"
    assert not bad_filter, "skip-filter mutant was not caught"
    assert not bad_keep, "keep-ignores-pending mutant was not caught"
    return 0


if __name__ == "__main__":
    sys.exit(main())
