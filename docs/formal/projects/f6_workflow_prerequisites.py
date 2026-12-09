"""F6: a Work revision's plan or launch is built from exactly the prerequisites it has, and
none is added once the revision has an attempt (projects/workflow/src/main.rs).

The tables are in cpt's store: a step is one store request (a query, or one `tx` kept only if
every expectation holds) or one cpt call.

Steps:
  depend  (`add_dependency`): one `tx`: a guard that the revision has no attempt (rows:
          false), the insert of the edge, a guard that the edge is there (rows: true).
  plan/run (`dependency_inputs`, then `plan` / `start_attempt`): read the prerequisites (a
          query; cpt then gives their accepted artifacts, and the task is built from them);
          then one `tx`: a guard that the Work still has as many prerequisites
          (`dependencies_are`), and the insert of the attempt with the task's hash.
Prerequisites are only ever added, so the same count is the same set.

Invariant: an attempt's task was built from every prerequisite its Work has, now and later.

Known-bad variants: plan/run without the count guard, and depend without the no-attempt guard.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DEPENDS = ("D1", "D2")  # each adds a different prerequisite
PLANNERS = ("P1", "P2")


def model(count_guard=True, sealed_guard=True):
    procs = DEPENDS + PLANNERS
    # state: (deps: frozenset, attempt: None | frozenset the task was built from, pcs, read: per process)
    init = (frozenset(), None, tuple("start" for _ in procs), tuple(None for _ in procs))

    def actions(s):
        deps, attempt, pcs, read = s
        out = []
        for k, p in enumerate(procs):
            pc = pcs[k]

            def go(new_pc, label, deps=deps, attempt=attempt, read_k=read[k]):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                read2 = read[:k] + (read_k,) + read[k + 1:]
                out.append((f"{p}: {label}", (deps, attempt, pcs2, read2)))

            if p in DEPENDS:
                if pc == "start":
                    if sealed_guard and attempt is not None:
                        go("done", "tx: the revision has an attempt, nothing kept")
                    else:
                        go("done", f"tx: adds prerequisite {p}", deps=deps | {p})
            else:
                if pc == "start":
                    go("built", f"reads {len(deps)} prerequisites, builds the task", read_k=deps)
                elif pc == "built":
                    if attempt is not None:
                        go("done", "tx: the revision has an attempt, nothing kept")
                    elif count_guard and len(deps) != len(read[k]):
                        go("done", "tx: prerequisites changed, nothing kept")
                    else:
                        go("done", f"tx: attempt built from {sorted(read[k])}", attempt=read[k])
        return out

    def invariant(s):
        deps, attempt, _, _ = s
        if attempt is not None and attempt != deps:
            return f"the attempt was built from {sorted(attempt)}, but the Work has {sorted(deps)}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F6 cpt-workflow prerequisites: a plan or launch is built from all of them")
    ok &= not report("plan/run without the count guard (expect a counterexample)", check(*model(count_guard=False)))
    ok &= not report("depend without the no-attempt guard (expect a counterexample)", check(*model(sealed_guard=False)))
    ok &= report("both guards, each in its tx", check(*model()))
    sys.exit(0 if ok else 1)
