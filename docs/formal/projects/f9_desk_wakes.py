"""F9: events wake cpt-desk threads (projects/desk/src/main.rs, `wake`).

The audit log grows (events of the compartment's intake sources). A `say` or `tick` (two
processes here: the lane may run out while one is still working) reads the log from the
desk's cursor and, in ONE store transaction, records a wake for each event a thread watches
and moves the cursor only if it is still where it read from:

  note:    INSERT wakes ...; UPDATE cursor SET line=<end> WHERE line=<read from>  (changed 1)
  deliver: UPDATE threads SET status='queued', pending=<wakes> WHERE status idle/failed/
           interrupted (changed 1); DELETE wakes <= the ones delivered             (one tx)

A thread that is queued or running keeps its wakes for a later tick.

Invariants:
  * no event is noted twice, and none is lost: when every process is done, each event
    before the cursor was delivered exactly once or still waits (never both, never neither);
  * a delivered wake is a turn asked for once.

Known-bad variants: a cursor moved without the compare (two readers note the same event), the
cursor moved in a transaction of its own before the wakes (a process killed between loses
the event), and a delivery that deletes the wakes apart from queueing the thread.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PROCS = ("P1", "P2")
EVENTS = 2


def model(cursor_compares=True, cursor_apart=False, delete_apart=False):
    # state: (log length, cursor, wakes (tuple of event ids), delivered (tuple of counts per
    # event), thread status, procs ((pc, read_from, read_to, delivering) per process))
    init = (0, 0, (), (0,) * EVENTS, "idle", tuple(("start", 0, 0, ()) for _ in PROCS))

    def actions(s):
        log, cursor, wakes, delivered, status, procs = s
        out = []
        if log < EVENTS:
            out.append(("an event is logged", (log + 1, cursor, wakes, delivered, status, procs)))
        if status == "queued":
            out.append(("the thread's turn runs", (log, cursor, wakes, delivered, "idle", procs)))
        for k, p in enumerate(PROCS):
            pc, frm, to, dl = procs[k]

            def go(pc2, label, frm2=frm, to2=to, dl2=dl, log2=log, cursor2=cursor, wakes2=wakes, delivered2=delivered, status2=status):
                procs2 = procs[:k] + ((pc2, frm2, to2, dl2),) + procs[k + 1:]
                out.append((f"{p}: {label}", (log2, cursor2, wakes2, delivered2, status2, procs2)))

            if pc == "start":
                go("read", f"reads the log from {cursor} to {log}", frm2=cursor, to2=log)
            elif pc == "read":
                new = tuple(range(frm, to))
                if cursor_apart:
                    go("note", "moves the cursor (own tx)", cursor2=to)
                elif cursor == frm or not cursor_compares:
                    go("deliver", f"notes wakes {new}, cursor -> {to}", wakes2=wakes + new, cursor2=to)
                else:
                    go("deliver", "cursor moved under it: notes nothing")
                go("killed", "killed")
            elif pc == "note":
                go("deliver", f"notes wakes {tuple(range(frm, to))}", wakes2=wakes + tuple(range(frm, to)))
                go("killed", "killed")
            elif pc == "deliver":
                if status in ("idle",) and wakes:
                    got = wakes
                    d2 = tuple(c + (1 if e in got else 0) for e, c in enumerate(delivered))
                    if delete_apart:
                        go("delete", f"queues the thread with {got}", delivered2=d2, status2="queued", dl2=got)
                    else:
                        go("done", f"queues the thread with {got}, deletes them", delivered2=d2, status2="queued", wakes2=())
                go("done", "nothing to deliver / thread busy")
                go("killed", "killed")
            elif pc == "delete":
                go("done", f"deletes wakes {dl}", wakes2=tuple(w for w in wakes if w not in dl))
                go("killed", "killed")
        return out

    def invariant(s):
        log, cursor, wakes, delivered, status, procs = s
        for e in range(EVENTS):
            if delivered[e] > 1:
                return f"event {e} delivered {delivered[e]} times"
            if wakes.count(e) > 1 or (wakes.count(e) and delivered[e]):
                return f"event {e} noted twice"
        if all(p[0] in ("done", "killed") for p in procs):
            for e in range(cursor):
                if delivered[e] == 0 and e not in wakes:
                    return f"event {e} is behind the cursor, never delivered nor waiting"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F9 cpt-desk wakes: each watched event wakes its thread once, none lost")
    ok &= not report("cursor moved without the compare (expect a counterexample)", check(*model(cursor_compares=False)))
    ok &= not report("cursor moved apart, before the wakes (expect a counterexample)", check(*model(cursor_apart=True)))
    ok &= not report("wakes deleted apart from the delivery (expect a counterexample)", check(*model(delete_apart=True)))
    ok &= report("note and deliver as in cpt-desk", check(*model()))
    sys.exit(0 if ok else 1)
