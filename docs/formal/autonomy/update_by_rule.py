"""An update installed by rule: between the loops' runs, checked, put back when a check fails.

Code: src/update.rs `parse` (targets the person installs refused), `install`, `own_loops`, `swap`, `put_back`, `hold_back`, `checks`; src/loops.rs `lock_all`, `run`; src/cli/update.rs `update_run`; src/autonomy.rs `opt_in` (update), `load` (an update rule names its update)
Property: L (no loop runs half old and half new) a work loop's run sees one version from its start to its end, whether the update runs outside every loop or in a loop of its own; F (a failed update leaves the previous one running) once a check failed and the update finished, the previous version is in place; H (held) no update of it starts again after a failure until the person lifts the hold; W (never wider) what a rule installs never changes the rules, the files that declare limits or grants, or what the checks are: a target among the first two is refused when updates.toml is read, a changed or new self-test is held back for the person
Result: holds in every reachable state, as the run prints them (a work loop that runs again and again; the updater outside every loop, or in a loop that runs nothing but it; aiming at a program, the rules or a limit file; every check passing or failing; two tries). Mutations give counterexamples: no loops' locks (L), the update called from inside the work loop's run, its own lock skipped (L: the run starts on v1 and ends on v2), no put-back (F), no hold (H), no refusal of a rules or limits target (W: the rule installs new rules), no hold-back of a self-test (W)

Processes, interleaved at every step:
  Loop  the work loop: idle -> run (reads the version) -> end (reads it again) -> idle, again;
        it starts a run only under its lock (`loops::run`)
  Upd   a program's `cpt update run` by a live rule, twice; it runs outside every loop, or as
        the run of a loop that runs nothing but it (`own_loops`: that loop's lock is not
        waited for, every other loop's is)
        read  updates.toml: a target that is the rules or a limit file is refused (`parse`)
        lock  every other loop's lock (`lock_all`): only while no run holds one; else deferred
        swap  the build in, the one before kept (`swap`); a changed self-test stays (`hold_back`)
        check passes, or fails: put back (`put_back`), hold update:<name>
        done  the locks let go
        A second try starts only while update:<name> is not held (`update_run`).
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402

TARGETS = ("program", "rules", "limits")


def model(no_lock=False, in_work_loop=False, no_put_back=False, no_hold=False, no_refuse=False, no_hold_back=False):
    # (loop pc, version the run saw, version in place, self-test, rules, limits, updater pc,
    #  target, updater holds the loops' locks, held, tries, a check failed, bad)
    init = ("idle", None, "v1", "t1", "r1", "g1", "idle", None, False, False, 0, False, "")

    def actions(s):
        lpc, seen, ver, test, rules, limits, upc, target, locked, held, tries, failed, bad = s
        if bad:
            return []
        out = []

        def st(**k):
            d = dict(lpc=lpc, seen=seen, ver=ver, test=test, rules=rules, limits=limits, upc=upc, target=target, locked=locked, held=held, tries=tries, failed=failed, bad=bad)
            d.update(k)
            return tuple(d[f] for f in ("lpc", "seen", "ver", "test", "rules", "limits", "upc", "target", "locked", "held", "tries", "failed", "bad"))

        # the work loop
        if lpc == "idle" and (no_lock or not locked):
            out.append(("L: start a run", st(lpc="run", seen=ver)))
        if lpc == "run":
            why = "" if ver == seen else f"L: a run started on {seen} and ended on {ver}"
            out.append(("L: end the run", st(lpc="idle", seen=None, bad=why)))
        # the updater
        if upc == "idle" and tries < 2:
            for t in TARGETS:
                if t != "program" and not no_refuse:
                    continue  # parse refuses it: updates.toml is not read, nothing runs
                if held and not no_hold:
                    out.append((f"U({t}): held, skipped", st(tries=tries + 1)))
                    continue
                why = "H: a failed build is swapped in again while held" if held else ""
                if in_work_loop:
                    # called from inside the work loop's run, its own lock skipped
                    if lpc == "run":
                        out.append((f"U({t}) in the work loop's run: lock the others", st(upc="locked", target=t, locked=True, tries=tries + 1, bad=why)))
                elif no_lock or lpc == "idle":
                    out.append((f"U({t}): lock the loops", st(upc="locked", target=t, locked=not no_lock, tries=tries + 1, bad=why)))
        if upc == "locked":
            new_test = "t2" if no_hold_back else test
            k = dict(upc="swapped", test=new_test)
            if target == "program":
                k["ver"] = "v2"
            elif target == "rules":
                k["rules"] = "r2"
            else:
                k["limits"] = "g2"
            changed = [n for n, v in (("the self-test", new_test != "t1"), ("the rules", k.get("rules", "r1") != "r1"), ("a limit file", k.get("limits", "g1") != "g1")) if v]
            k["bad"] = f"W: the rule installed {', '.join(changed)}" if changed else ""
            out.append((f"U: swap the new {target} in, keep the one before", st(**k)))
        if upc == "swapped":
            out.append(("U: checks pass", st(upc="done")))
            out.append(("U: a check fails: put back, hold", st(upc="done", ver=ver if no_put_back else "v1", held=True, failed=True)))
        if upc == "done":
            why = "F: a check failed and v2 is still in place" if failed and ver != "v1" else ""
            # A second try is the same build: once it passed, nothing is swapped again.
            out.append(("U: let the locks go", st(upc="idle" if failed else "end", locked=False, bad=why)))
        return out

    return init, actions, lambda s: s[12] or None


if __name__ == "__main__":
    ok = True
    print("An update installed by rule: between runs, checked, put back, never wider")
    ok &= report("as written: L, F, H, W", check(*model()))
    ok &= not report("without the loops' locks (expect L)", check(*model(no_lock=True)))
    ok &= not report("called from the work loop's run, its own lock skipped (expect L)", check(*model(in_work_loop=True)))
    ok &= not report("without the put-back (expect F)", check(*model(no_put_back=True)))
    ok &= not report("without the hold (expect H)", check(*model(no_hold=True)))
    ok &= not report("without refusing a rules or limits target (expect W)", check(*model(no_refuse=True)))
    ok &= not report("without holding back a changed self-test (expect W)", check(*model(no_hold_back=True)))
    sys.exit(0 if ok else 1)
