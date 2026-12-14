"""A11: a rule that asks for its key's record decides live only by a key whose own engine
earned that record (crates/cpt-services/src/judgment.rs: tally, Engines::counts; src/judgment.rs:
other_engine, refresh;
src/cli/decide.rs: turn_keys; src/autonomy/decide.rs: consider = gather (the kept records) +
src/autonomy/kernel.rs: decide; src/autonomy/policy.rs: KeyRecord::short).

One rule with one key (a role) in one compartment for one decision, asking for NEED settled
judgments. The key is run by an engine (the role's LLM connection, model and effort): A or
B. The
person may change it in the label. cpt keeps, at each refresh (`cpt autonomy tick`), the
engine of the key's latest judgment and the record of that engine.
  change     the person changes the key's engine
  refresh    cpt reads the log: kept.current = the engine of the latest judgment, kept.record
             = the settled judgments of that engine
  decide     the rule is considered with what was kept. Record short: the rule is in the
             shadow, the key is asked, the person decides (the judgment is settled, for the
             engine that judged). Record there: the key is asked and says OK; if its engine is
             not kept.current, the rule does not decide (the person does) and cpt refreshes;
             else the rule decides, live.
  J1 the rule decides live only when the engine that judged has itself NEED settled
     judgments here
Variants (each must give a counterexample):
  old        the code before engines: one record for the key, whatever ran it
  no_check   the record is the engine's, but the engine that judges is not compared with
             the one whose record the rule read
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

NEED = 2
MAX_CHANGES = 2
ENGINES = ("A", "B")


def model(variant=""):
    # state: (engine, changes, settled {A,B}, latest judged, kept current, kept record, bad)
    init = ("A", 0, (0, 0), None, None, 0, "")

    def actions(s):
        engine, changes, settled, latest, kept_now, kept_record, bad = s
        if bad:
            return []
        out = []
        i = ENGINES.index(engine)
        if changes < MAX_CHANGES:
            other = ENGINES[1 - i]
            out.append((f"person changes the key's engine to {other}", (other, changes + 1, settled, latest, kept_now, kept_record, bad)))
        # refresh
        if variant == "old":
            record = min(NEED, sum(settled))
        else:
            record = settled[ENGINES.index(latest)] if latest else 0
        out.append(("refresh", (engine, changes, settled, latest, latest, record, bad)))
        # decide
        if kept_record < NEED:
            more = tuple(min(NEED, n + (1 if k == i else 0)) for k, n in enumerate(settled))
            out.append((f"shadow: the key ({engine}) is asked, the person decides", (engine, changes, more, engine, kept_now, kept_record, bad)))
        elif variant not in ("old", "no_check") and kept_now != engine:
            record = settled[i]
            out.append((f"the key is now run by {engine}, the record is {kept_now}'s: the person decides; refresh", (engine, changes, settled, engine, engine, record, bad)))
        else:
            why = "" if settled[i] >= NEED else f"live by a key run by {engine}, which has {settled[i]} settled here (the rule asks {NEED})"
            out.append((f"live: the key ({engine}) says OK, the rule decides", (engine, changes, settled, engine, kept_now, kept_record, why)))
        return out

    return init, actions, lambda s: s[6] or None


def main():
    ok = True
    print("A11 a key's record is its engine's (J1)")
    ok &= report("current code", check(*model()))
    for variant, what in (("old", "before engines"), ("no_check", "no comparison when the key judges")):
        seen, bad = check(*model(variant))
        found = bad is not None
        print(f"  {'OK  ' if found else 'FAIL'} {what}: {'counterexample in ' + str(len(bad[1])) + ' steps: ' + bad[0] if found else 'no counterexample (the model checks nothing)'}")
        if found:
            for n, step in enumerate(bad[1], 1):
                print(f"         {n:2}. {step}")
        ok &= found
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
