"""A2: control packs only narrow (Z3). src/autonomy.rs load/fold/consider/record, src/cedar.rs.

What one request gets, ranked from narrowest to widest:
  0 Person   1 Shadow (the person decides; what the rule would do is recorded)
  2 Live and sampled (the person checks it afterwards)   3 Live, not sampled
Claim: for any rule, any request and any packs, adding packs never raises the rank, and never
raises the breaker's limits.

One rule (the code, step by step):
  load   a TOML pack that forbids the decision, or whose keys_min the rule's keys do not
         reach, drops the rule
  fold   sample = max(rule, packs' sample_min); daily = min(rule, packs' daily_max) (None:
         no cap); windows = the rule's and every pack's hours; shadowed_by when a pack has
         live = false and the rule is live; shadow_agreed_min = max of the packs'
         until_max_days = min(rule, packs') for new (None: no limit)
  matches   new: an until_max_days the request has no until within -> no rule (Person)
  consider  close: a pack's close_requires_handover, data deleted, not handed over -> Person;
         close: a pack's close_requires_backup, data deleted, not backed up -> Person;
         backup: a pack's backup_requires_owner_consent, a part resting on a claim -> Person;
         held -> Person; a window does not hold -> Person; decided today >= daily ->
         Person; each Cedar pack in order: an error -> Person, a forbid -> Person, a forbid
         that is all @then("shadow") -> Shadow; the keys' record short -> Shadow;
         shadowed_by -> Shadow; agreed in a row < shadow_agreed_min -> Shadow
  record sampled when hash < sample (the hash is the same with and without the packs)
  breaker failures/disagreements = min(policy's, packs'), the policy's being the default
         (3 failures, 1 disagreement) when it names none. Before the fix the fold was over
         the Options, so a pack's looser limit replaced the default.

Several rules: consider takes the FIRST rule that takes the request. A pack's forbid drops
every rule of that decision, but keys_min drops only the rules with too few keys, so a later
rule with more keys may take the request instead. Checked as merged (a counterexample:
an open finding) and with the dropped rule refusing in its place (proved).

The gate (src/gate.rs ask): it is asked only after the core allowed; a Cedar forbid, a Cedar
error, the program's deny or failure refuse. Claim: allowed with the gate => allowed by the
core, and more gate policies never allow more.
"""
import sys
from z3 import And, Bool, BoolVal, If, Implies, Int, Not, Or, Real, Solver, sat, unsat

NPACKS = 3


def pack_vars(i):
    return dict(
        forbid=Bool(f"forbid{i}"), keys_min=Int(f"keys_min{i}"), live=Bool(f"live{i}"),
        sample_min=Real(f"sample_min{i}"), has_dmax=Bool(f"has_dmax{i}"), dmax=Int(f"dmax{i}"),
        in_hours=Bool(f"in_hours{i}"), has_agmin=Bool(f"has_agmin{i}"), agmin=Int(f"agmin{i}"),
        has_fail=Bool(f"has_fail{i}"), fail=Int(f"fail{i}"),
        cedar_err=Bool(f"cedar_err{i}"), cedar_forbid=Bool(f"cedar_forbid{i}"), cedar_shadow=Bool(f"cedar_shadow{i}"),
        has_umax=Bool(f"has_umax{i}"), umax=Int(f"umax{i}"), crh=Bool(f"crh{i}"),
        crb=Bool(f"crb{i}"), rco=Bool(f"rco{i}"),
    )


def domain(s, rule, packs, req):
    s.add(rule["sample"] >= 0, rule["sample"] <= 1, rule["daily"] >= 1, rule["keys"] >= 0)
    for p in packs:
        s.add(p["umax"] >= 0)
        s.add(p["keys_min"] >= 0, p["sample_min"] >= 0, p["sample_min"] <= 1, p["dmax"] >= 0, p["agmin"] >= 0, p["fail"] >= 1)
    s.add(rule["umax"] >= 0, req["until_days"] >= 0)
    s.add(req["decided"] >= 0, req["agreed"] >= 0, req["hash"] >= 0, req["hash"] < 1, req["fail_policy"] >= 1)


def outcome(rule, packs, present, req, daily_fold="min", breaker_fold="fixed", until_fold="min"):
    """The rank, and the breaker's failures limit, with the packs `present` (z3 Bools)."""
    dropped = Or([And(on, Or(p["forbid"], rule["keys"] < p["keys_min"])) for p, on in zip(packs, present)])
    # fold
    sample = rule["sample"]
    has_daily, daily = rule["has_daily"], rule["daily"]
    has_ag, ag = BoolVal(False), Int("unused_ag")
    shadowed = BoolVal(False)
    windows = rule["in_hours"]
    fail_has, fail = req["has_fail_policy"], req["fail_policy"]
    if breaker_fold == "fixed":  # Some(failures().min(n)): against the default 3
        fail_has, fail = BoolVal(True), If(fail_has, fail, 3)
    has_um, um = rule["has_umax"], rule["umax"]
    for p, on in zip(packs, present):
        pick_u = (lambda d, m: If(d < m, d, m)) if until_fold == "min" else (lambda d, m: If(d > m, d, m))
        um = If(And(on, p["has_umax"]), If(has_um, pick_u(um, p["umax"]), p["umax"]), um)
        has_um = Or(has_um, And(on, p["has_umax"]))
        sample = If(And(on, p["sample_min"] > sample), p["sample_min"], sample)
        pick = (lambda d, m: If(d < m, d, m)) if daily_fold == "min" else (lambda d, m: If(d > m, d, m))
        daily = If(And(on, p["has_dmax"]), If(has_daily, pick(daily, p["dmax"]), p["dmax"]), daily)
        has_daily = Or(has_daily, And(on, p["has_dmax"]))
        windows = And(windows, Implies(on, p["in_hours"]))
        shadowed = Or(shadowed, And(on, Not(p["live"]), rule["live"]))
        ag = If(And(on, p["has_agmin"]), If(has_ag, If(ag > p["agmin"], ag, p["agmin"]), p["agmin"]), ag)
        has_ag = Or(has_ag, And(on, p["has_agmin"]))
        fail = If(And(on, p["has_fail"]), If(fail_has, If(fail < p["fail"], fail, p["fail"]), p["fail"]), fail)
        fail_has = Or(fail_has, And(on, p["has_fail"]))
    # consider
    person = Or(dropped, req["held"], Not(windows), And(has_daily, req["decided"] >= daily))
    # matches (new): the until is within the folded until_max_days
    person = Or(person, And(req["is_new"], has_um, Or(Not(req["has_until"]), req["until_days"] > um)))
    # consider (close): a pack's close_requires_handover
    person = Or(person, Or([And(on, p["crh"], req["close_delete"], Not(req["handed_over"])) for p, on in zip(packs, present)]))
    # consider (close): a pack's close_requires_backup; (backup): backup_requires_owner_consent
    person = Or(person, Or([And(on, p["crb"], req["close_delete"], Not(req["backed_up"])) for p, on in zip(packs, present)]))
    person = Or(person, Or([And(on, p["rco"], req["is_backup"], Not(req["owner_consent"])) for p, on in zip(packs, present)]))
    live = rule["live"]
    for p, on in zip(packs, present):  # Cedar packs in order
        person = Or(person, And(on, p["cedar_err"]), And(on, Not(p["cedar_err"]), p["cedar_forbid"], Not(p["cedar_shadow"])))
        live = And(live, Not(And(on, p["cedar_forbid"], p["cedar_shadow"])))
    live = And(live, Not(rule["keyrec_short"]))
    live = And(live, Not(shadowed), Implies(has_ag, req["agreed"] >= ag))
    sampled = req["hash"] < sample
    rank = If(person, 0, If(Not(live), 1, If(sampled, 2, 3)))
    return rank, If(fail_has, fail, 3)  # Breaker::failures(): unwrap_or(3)


def one_rule(daily_fold="min", breaker_fold="fixed", until_fold="min"):
    rule = dict(live=Bool("r_live"), sample=Real("r_sample"), has_daily=Bool("r_has_daily"), daily=Int("r_daily"),
                in_hours=Bool("r_in_hours"), keys=Int("r_keys"), keyrec_short=Bool("r_keyrec_short"),
                has_umax=Bool("r_has_umax"), umax=Int("r_umax"))
    req = dict(held=Bool("held"), decided=Int("decided"), agreed=Int("agreed"), hash=Real("hash"),
               has_fail_policy=Bool("has_fail_policy"), fail_policy=Int("fail_policy"),
               is_new=Bool("is_new"), has_until=Bool("has_until"), until_days=Int("until_days"),
               close_delete=Bool("close_delete"), handed_over=Bool("handed_over"), backed_up=Bool("backed_up"),
               is_backup=Bool("is_backup"), owner_consent=Bool("owner_consent"))
    packs = [pack_vars(i) for i in range(NPACKS)]
    before = [Bool(f"in_before{i}") for i in range(NPACKS)]
    after = [Bool(f"in_after{i}") for i in range(NPACKS)]
    s = Solver()
    domain(s, rule, packs, req)
    s.add(And([Implies(b, a) for b, a in zip(before, after)]))  # after: more packs
    r0, f0 = outcome(rule, packs, before, req, daily_fold, breaker_fold, until_fold)
    r1, f1 = outcome(rule, packs, after, req, daily_fold, breaker_fold, until_fold)
    s.add(Or(r1 > r0, f1 > f0))
    return s.check()


def first_match(refuse_in_place=False, compare=False):
    """Two rules of one keyed decision (share), both matching; one pack's keys_min, absent
    or present. consider takes the first rule left. Modes only: the implementation compares
    the outcomes after the whole pipeline (windows, Cedar, the keys' record), of which the
    written modes here are the widest."""
    k1, k2, n = Int("k1"), Int("k2"), Int("keys_min")
    live1, live2, pack = Bool("live1"), Bool("live2"), Bool("pack")
    s = Solver()
    s.add(k1 >= 0, k2 >= 0, n >= 0)

    def rank(with_pack):
        drop1 = And(BoolVal(with_pack), pack, k1 < n)
        drop2 = And(BoolVal(with_pack), pack, k2 < n)
        r1 = If(live1, 3, 1)
        if compare:
            # The short rule never decides; what would decide instead goes on only when it
            # is no wider than what the short rule would have answered, else the person's.
            r2 = If(Not(drop2), If(live2, 3, 1), 0)
            return If(Not(drop1), r1, If(r2 <= r1, r2, 0))
        if refuse_in_place:
            return If(drop1, 0, r1)
        return If(Not(drop1), r1, If(Not(drop2), If(live2, 3, 1), 0))

    s.add(rank(True) > rank(False))
    r = s.check()
    return r, (s.model() if r == sat else None), (k1, k2, n, live1, live2)


def gate(more_policies=False):
    core, err, err2, f1, f2, cmd, prog = (Bool(x) for x in ("core", "err", "err2", "f1", "f2", "cmd", "prog_allow"))
    s = Solver()

    def ask(policies):  # Some(reason) = refused; asked only when the core allowed
        cedar_refuses = Or([Or(e, f) for e, f in policies])
        return And(core, Not(cedar_refuses), Or(Not(cmd), prog))

    if more_policies:
        s.add(ask([(err, f1), (err2, f2)]), Not(ask([(err, f1)])))
    else:
        s.add(ask([(err, f1)]), Not(core))
    return s.check()


if __name__ == "__main__":
    ok = True
    print("A2 control packs only narrow (Z3)")
    r = one_rule()
    print(f"  {'OK  ' if r == unsat else 'FAIL'} one rule, up to {NPACKS} packs added: never a wider outcome, sampling or breaker ({'proved' if r == unsat else 'counterexample'})")
    ok &= r == unsat
    r = one_rule(breaker_fold="option")
    print(f"  {'OK  ' if r == sat else 'FAIL'} before the fix: breaker limits folded as options (expect a counterexample: a pack's failures = 5 replaces the default 3): {'found' if r == sat else 'none?'}")
    ok &= r == sat
    r = one_rule("max")
    print(f"  {'OK  ' if r == sat else 'FAIL'} mutation: daily folded with max (expect a counterexample): {'found' if r == sat else 'none?'}")
    ok &= r == sat
    r = one_rule(until_fold="max")
    print(f"  {'OK  ' if r == sat else 'FAIL'} mutation: until_max_days folded with max (expect a counterexample): {'found' if r == sat else 'none?'}")
    ok &= r == sat
    r, m, (k1, k2, n, live1, live2) = first_match()
    if r == sat:
        print(f"  OK   several rules as merged (expect the open finding): adding keys_min = {m.eval(n)} turns "
              f"rule 1 (keys {m.eval(k1)}, {'live' if m.eval(live1) else 'shadow'}) into rule 2 (keys {m.eval(k2)}, {'live' if m.eval(live2) else 'shadow'}): wider")
    else:
        print("  FAIL several rules as merged: no counterexample?")
    ok &= r == sat
    r, _, _ = first_match(refuse_in_place=True)
    print(f"  {'OK  ' if r == unsat else 'FAIL'} several rules, a dropped rule refusing in its place: never wider ({'proved' if r == unsat else 'counterexample'})")
    ok &= r == unsat
    r, _, _ = first_match(compare=True)
    print(f"  {'OK  ' if r == unsat else 'FAIL'} several rules, a short rule measured against what takes its place (narrower goes on, wider is the person's): never wider ({'proved' if r == unsat else 'counterexample'})")
    ok &= r == unsat
    r1, r2 = gate(), gate(True)
    print(f"  {'OK  ' if r1 == unsat and r2 == unsat else 'FAIL'} the gate: allowed => the core allowed; more policies never allow more ({'proved' if r1 == unsat and r2 == unsat else 'counterexample'})")
    ok &= r1 == unsat and r2 == unsat
    sys.exit(0 if ok else 1)
