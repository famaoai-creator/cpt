"""Outer-loop (`cpt-ops`) CAS ledger merge and 3-class self-healing safety invariants.

Code: projects/ops/src/store.rs `update_state`,
  projects/ops/src/runner.rs `say` and `tick_inner`,
  projects/ops/src/repair.rs `diagnose` / `diagnose_hold` / `diagnose_loop` / `diagnose_work`,
  projects/ops/src/reconcile.rs `execute_action` / `apply_repair_strategy`
Property: (1) concurrent `tick`, `say`, and `pause` over CAS+merge never lose a committed goal or revert a paused goal; (2) no automated retry/open/unhold/reinstall occurs in a compartment with an unknown/unsettled act, person/disagreed-breaker/forbidden holds are never auto-unheld, and repair attempts never exceed MAX_REPAIRS
Result: holds in all 79 reachable states (ledger_cas_model) and all 60 reachable states (safety_model); 4 faulty variants (blind_put, ignore_unknown_act, unhold_disagreed, no_budget_cap) produce counterexamples
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_REPAIRS = 2


def ledger_cas_model(blind_put=False):
    """Model concurrent `tick`, `say` (g2), and `pause` (g1) sharing `ledger/state`.

    State: (
        store_ver, g1_status, g2_present,
        tick_pc, tick_snap_ver, tick_snap_g2,
        say_pc, say_snap_ver, say_committed,
        pause_pc, pause_snap_ver, pause_committed,
    )
    """
    init = (1, "active", False, "read", 0, False, "read", 0, False, "read", 0, False)

    def actions(s):
        (
            ver, g1, g2,
            t_pc, t_ver, t_g2,
            s_pc, s_ver, s_done,
            p_pc, p_ver, p_done,
        ) = s
        out = []

        # Concurrent tick: read snapshot -> work -> CAS-merge commit (or blind put in faulty variant)
        if t_pc == "read":
            out.append(("tick: load_state", (ver, g1, g2, "work", ver, g2, s_pc, s_ver, s_done, p_pc, p_ver, p_done)))
        elif t_pc == "work":
            if blind_put:
                # Faulty: overwrites store with stale snapshot (g1="waiting_person" or "active", g2=t_g2)
                out.append(("tick: blind save_state", (ver + 1, "waiting_person", t_g2, "done", t_ver, t_g2, s_pc, s_ver, s_done, p_pc, p_ver, p_done)))
            else:
                # CAS-merge: load latest, only update g1 if not Paused/Done, keep g2 if present
                new_g1 = g1 if g1 in ("paused", "done") else "waiting_person"
                out.append(("tick: cas_merge commit", (ver + 1, new_g1, g2, "done", t_ver, t_g2, s_pc, s_ver, s_done, p_pc, p_ver, p_done)))

        # Concurrent say(g2): read -> cas commit (retries on CAS conflict)
        if s_pc == "read":
            out.append(("say: load_versioned", (ver, g1, g2, t_pc, t_ver, t_g2, "commit", ver, s_done, p_pc, p_ver, p_done)))
        elif s_pc == "commit":
            if blind_put or ver == s_ver:
                out.append(("say: cas commit g2", (ver + 1, g1, True, t_pc, t_ver, t_g2, "done", s_ver, True, p_pc, p_ver, p_done)))
            else:
                out.append(("say: cas conflict -> retry", (ver, g1, g2, t_pc, t_ver, t_g2, "read", 0, s_done, p_pc, p_ver, p_done)))

        # Concurrent pause(g1): read -> cas commit (retries on CAS conflict)
        if p_pc == "read":
            out.append(("pause: load_versioned", (ver, g1, g2, t_pc, t_ver, t_g2, s_pc, s_ver, s_done, "commit", ver, p_done)))
        elif p_pc == "commit":
            if blind_put or ver == p_ver:
                out.append(("pause: cas commit g1=paused", (ver + 1, "paused", g2, t_pc, t_ver, t_g2, s_pc, s_ver, s_done, "done", p_ver, True)))
            else:
                out.append(("pause: cas conflict -> retry", (ver, g1, g2, t_pc, t_ver, t_g2, s_pc, s_ver, s_done, "read", 0, p_done)))

        return out

    def invariant(s):
        _, g1, g2, _, _, _, _, _, s_done, _, _, p_done = s
        if s_done and not g2:
            return "committed goal g2 was lost"
        if p_done and g1 != "paused":
            return f"paused goal g1 was overwritten to {g1}"
        return None

    return init, actions, invariant


def safety_model(ignore_unknown_act=False, unhold_disagreed=False, no_budget_cap=False):
    """Model 3-class diagnosis and execution guardrails in a compartment.

    State: (
        unknown_act,        # True if cpt act list has an unsettled write in this compartment
        hold_kind,          # "none" | "person" | "breaker_disagreed" | "breaker_loop" | "forbidden_all"
        work_transient_err, # True if open work has a transient error
        repairs_used,       # 0..MAX_REPAIRS (+1 in faulty variant)
        bad_auto_action,    # non-None if a forbidden automated action occurred
    )
    """
    init = (False, "none", False, 0, None)

    def actions(s):
        unknown_act, hold_kind, work_err, repairs, bad = s
        if bad is not None:
            return []
        out = []

        # Environment changes
        if not unknown_act:
            out.append(("env: unsettled act appears", (True, hold_kind, work_err, repairs, bad)))
        else:
            out.append(("env: person settles act", (False, hold_kind, work_err, repairs, bad)))

        if hold_kind == "none":
            for hk in ("person", "breaker_disagreed", "breaker_loop", "forbidden_all"):
                out.append((f"env: hold({hk})", (unknown_act, hk, work_err, repairs, bad)))
        if not work_err:
            out.append(("env: transient work error", (unknown_act, hold_kind, True, repairs, bad)))

        # Recovery clears repair budget when healthy (no hold and no work error)
        if hold_kind == "none" and not work_err and repairs > 0:
            out.append(("tick: target recovered -> reset repair_counts", (unknown_act, hold_kind, work_err, 0, bad)))

        # Ops tick: OpenWork
        if not unknown_act or ignore_unknown_act:
            bad_open = "auto open_work while unknown_act" if unknown_act else None
            out.append(("tick: open_work", (unknown_act, hold_kind, work_err, repairs, bad_open)))

        # Ops tick: Hold diagnosis & repair
        if hold_kind != "none":
            is_disagreed = hold_kind == "breaker_disagreed"
            is_allowed_breaker = hold_kind == "breaker_loop" or (unhold_disagreed and is_disagreed)
            blocked_by_act = unknown_act and not ignore_unknown_act
            under_budget = (repairs < MAX_REPAIRS) or no_budget_cap
            if is_allowed_breaker and not blocked_by_act and under_budget:
                bad_unhold = None
                if unknown_act:
                    bad_unhold = "auto unhold while unknown_act"
                elif hold_kind in ("person", "breaker_disagreed", "forbidden_all"):
                    bad_unhold = f"auto unhold of forbidden hold {hold_kind}"
                elif repairs >= MAX_REPAIRS:
                    bad_unhold = "repair exceeded MAX_REPAIRS"
                out.append((f"tick: class1 unhold({hold_kind})", (unknown_act, "none", work_err, repairs + 1, bad_unhold)))
            else:
                out.append((f"tick: escalate/file hold({hold_kind})", (unknown_act, hold_kind, work_err, repairs, bad)))

        # Ops tick: Work diagnosis & retry
        if work_err:
            blocked_by_act = unknown_act and not ignore_unknown_act
            under_budget = (repairs < MAX_REPAIRS) or no_budget_cap
            if not blocked_by_act and under_budget:
                bad_retry = None
                if unknown_act:
                    bad_retry = "auto retry_work while unknown_act"
                elif repairs >= MAX_REPAIRS:
                    bad_retry = "retry exceeded MAX_REPAIRS"
                out.append(("tick: class1 retry_work", (unknown_act, hold_kind, False, repairs + 1, bad_retry)))
            elif not blocked_by_act and repairs >= MAX_REPAIRS:
                out.append(("tick: class2 file improvement issue", (unknown_act, hold_kind, work_err, repairs, bad)))
            else:
                out.append(("tick: class3 escalate work (unknown_act)", (unknown_act, hold_kind, work_err, repairs, bad)))

        return out

    def invariant(s):
        _, _, _, repairs, bad = s
        if bad is not None:
            return bad
        if repairs > MAX_REPAIRS:
            return f"repair budget exceeded: {repairs} > {MAX_REPAIRS}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("ops_reconcile_safety: CAS ledger merge")
    ok &= not report("blind put without CAS/merge (expect counterexample)", check(*ledger_cas_model(blind_put=True)))
    ok &= report("CAS + merge across tick, say, and pause", check(*ledger_cas_model()))

    print("ops_reconcile_safety: 3-class repair & unknown-act guardrails")
    ok &= not report("ignore unknown act (expect counterexample)", check(*safety_model(ignore_unknown_act=True)))
    ok &= not report("auto-unhold disagreed breaker (expect counterexample)", check(*safety_model(unhold_disagreed=True)))
    ok &= not report("no repair budget cap (expect counterexample)", check(*safety_model(no_budget_cap=True)))
    ok &= report("full safety guardrails", check(*safety_model()))
    sys.exit(0 if ok else 1)
