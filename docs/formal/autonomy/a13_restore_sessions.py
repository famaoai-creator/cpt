"""A13: a restore while sessions start in the same compartment (src/restore.rs `restore`;
src/life.rs `start`, `confirm_start`; src/label.rs `lock`).

A session starts in two steps: it records its start in the log, then reads the label again
(`confirm_start`) and runs only if the label says active; otherwise it ends at once. A running
session writes the compartment's files until it ends.

Part 1, `cpt restore --replace`: it replaces the compartment's files. Under the label lock it
looks at the runs, and, in the fix, marks the label `restoring` and looks at the runs again
(as `cpt close` does with `closing`), writes, and puts the generation's label back.

Invariant:
* the restore never writes while a session runs in the compartment.

Variants:
* before: one look at the runs, then it writes                       -> counterexample
* it marks the label restoring, without a second look                 -> counterexample
  (the session confirmed before the mark)
* the fix: the mark, then a second look; a session found then stops
  the restore (the label stays restoring, no session starts)          -> holds

Part 2, `cpt restore --missing`: it adds only files that are not there. A running session may
write the same file at any time.

Invariant:
* a file a session wrote is never overwritten by the restore.

Variants:
* it looks whether the file is there, then writes it                  -> counterexample
* the fix: it writes a whole copy beside, then links it in place only if nothing is there
  (one step: the link fails if the file is there)                    -> holds
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LAUNCHES = 2


def replace_model(mark, second_look):
    # state: (label, rpc, sessions, launches)
    #   label: "active" / "restoring"; rpc: the restore's step;
    #   sessions: tuple of each launch's step: "none", "recorded", "running", "ended".
    init = ("active", "lock", ("none",) * LAUNCHES)

    def running(ss):
        return any(x in ("recorded", "running") for x in ss)

    def actions(s):
        label, rpc, ss = s
        res = []
        for i, x in enumerate(ss):
            def put(v, what, lab=label):
                t = list(ss)
                t[i] = v
                res.append((f"launch {i}: {what}", (lab, rpc, tuple(t))))
            if x == "none":
                put("recorded", "records its start")
            elif x == "recorded":
                if label == "active":
                    put("running", "reads the label: active, runs")
                else:
                    put("ended", f"reads the label: {label}, ends")
            elif x == "running":
                put("ended", "ends")

        def r(pc, what, lab=label):
            res.append((f"restore: {what}", (lab, pc, ss)))

        if rpc == "lock":
            r("look", "takes the label lock")
        elif rpc == "look":
            if running(ss):
                r("done", "a session runs: refuses")
            else:
                r("mark" if mark else "write", "no session runs")
        elif rpc == "mark":
            r("look2" if second_look else "write", "marks the label restoring", lab="restoring")
        elif rpc == "look2":
            if running(ss):
                r("done", "a session started meanwhile: stops, the label stays restoring")
            else:
                r("write", "looks again: no session runs")
        elif rpc == "write":
            r("back", "writes the files")
        elif rpc == "back":
            r("done", "puts the generation's label back (active)", lab="active")
        return res

    def invariant(s):
        _, rpc, ss = s
        if rpc == "back" and any(x == "running" for x in ss):
            return "the restore wrote while a session runs"
        return None

    return init, actions, invariant


def missing_model(atomic):
    # state: (file, sess, rpc): file: "absent" / "session" / "restored" / "lost" (the session's
    # content overwritten); sess: "running" / "ended"; rpc: the restore's step.
    init = ("absent", "running", "look")

    def actions(s):
        f, sess, rpc = s
        res = []
        if sess == "running":
            res.append(("session: writes the file", ("session" if f != "lost" else "lost", sess, rpc)))
            res.append(("session: ends", (f, "ended", rpc)))
        if atomic:
            if rpc == "look":
                res.append(("restore: writes a copy beside", (f, sess, "link")))
            elif rpc == "link":
                if f == "absent":
                    res.append(("restore: links it in place (nothing there)", ("restored", sess, "done")))
                else:
                    res.append(("restore: the link fails (a file is there): kept beside", (f, sess, "done")))
        else:
            if rpc == "look":
                if f == "absent":
                    res.append(("restore: looks: not there", (f, sess, "write")))
                else:
                    res.append(("restore: looks: there, left alone", (f, sess, "done")))
            elif rpc == "write":
                res.append(("restore: writes the file", ("lost" if f == "session" else "restored", sess, "done")))
        return res

    def invariant(s):
        return "the restore overwrote what a session wrote" if s[0] == "lost" else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A13 a restore while sessions start in the compartment")
    ok &= not report("--replace, before: one look, then it writes (expect a counterexample)", check(*replace_model(False, False)))
    ok &= not report("--replace, the mark without a second look (expect a counterexample)", check(*replace_model(True, False)))
    ok &= report("--replace with the fix: the mark restoring, then a second look", check(*replace_model(True, True)))
    ok &= not report("--missing, look then write (expect a counterexample)", check(*missing_model(False)))
    ok &= report("--missing with the fix: a copy beside, linked in place only if nothing is there", check(*missing_model(True)))
    sys.exit(0 if ok else 1)
