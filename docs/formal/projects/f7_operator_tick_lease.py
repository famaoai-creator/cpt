"""F7: one live `cpt-operator tick` at a time per project (projects/operator/src/main.rs,
`TickLease`), kept in the operator's store with `kv.get` and `kv.cas`.

Steps (one step = one store request):
  read:    `kv.get tick-lease:<project>`: the lease's `until` and its version;
           busy when `until` is later than now.
  take:    `kv.cas` with that version: {pid, until: now + SECONDS}; refused when someone
           changed the key since the read.
  work:    the tick's work (it may take any time, or the process may be killed in it).
  release: `kv.cas` {until: 0} with the version it took; refused when the lease ran out and
           someone took it since.
The clock moves on at any time (SECONDS = 2 steps of it here).

Invariant: never two ticks working at once while each still holds an unexpired lease. (A tick
that works past its lease may overlap the next one: Workflow's reservation, F1, still keeps a
Work revision to one launch.)

Known-bad variants: take with a plain put (no version), and release by deleting the key.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TICKS = ("T1", "T2", "T3")
SECONDS = 2
MAX_CLOCK = 4


def model(cas_take=True, cas_release=True):
    # state: (clock, lease: (version, until), pcs, mine: per tick (version read or taken, until))
    init = (0, (0, 0), tuple("start" for _ in TICKS), tuple(None for _ in TICKS))

    def actions(s):
        clock, (version, until), pcs, mine = s
        out = []
        if clock < MAX_CLOCK:
            out.append(("clock moves on", (clock + 1, (version, until), pcs, mine)))
        for k, t in enumerate(TICKS):
            pc = pcs[k]

            def go(new_pc, label, lease=(version, until), mine_k=mine[k]):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                mine2 = mine[:k] + (mine_k,) + mine[k + 1:]
                out.append((f"{t}: {label}", (clock, lease, pcs2, mine2)))

            if pc == "start":
                if until > clock:
                    go("done", f"kv.get: busy until {until}")
                else:
                    go("take", f"kv.get: free (version {version})", mine_k=(version, 0))
            elif pc == "take":
                if cas_take and version != mine[k][0]:
                    go("done", "kv.cas refused: taken meanwhile")
                else:
                    v = version + 1
                    go("work", f"takes the lease (version {v}, until {clock + SECONDS})", lease=(v, clock + SECONDS), mine_k=(v, clock + SECONDS))
            elif pc == "work":
                go("release", "work done")
                go("killed", "killed while working (the lease runs out by itself)")
            elif pc == "release":
                if cas_release and version != mine[k][0]:
                    go("done", "kv.cas release refused: not its lease any more")
                else:
                    go("done", "gives the lease back", lease=(version + 1, 0))
        return out

    def invariant(s):
        clock, _, pcs, mine = s
        timely = [t for k, t in enumerate(TICKS) if pcs[k] == "work" and clock < mine[k][1]]
        return f"two ticks work at once, each within its lease: {timely}" if len(timely) > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F7 cpt-operator tick lease: one tick at a time per project")
    ok &= not report("take with a plain put (expect a counterexample)", check(*model(cas_take=False)))
    ok &= not report("release by deleting the key (expect a counterexample)", check(*model(cas_release=False)))
    ok &= report("take and release with kv.cas", check(*model()))
    sys.exit(0 if ok else 1)
