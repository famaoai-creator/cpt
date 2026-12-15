"""A proof solver with no time limit of its own (z3) is bounded by cpt: one deadline for the
whole proof, its standard error sent nowhere, and its answers capped.

Code: src/analyze/solver.rs `Bounded` (`start`, `line`, `model`, `stop`, `Drop`), `DEADLINE`,
  `ANSWER_LIMIT`; src/analyze.rs `prove_with_config` (the built-in solvers whose recipe says
  `bounded`); src/stdio_rpc.rs `Reader::next`; src/platform.rs `end`;
  crates/cpt-adapter/src/driver/solvers.rs `Solver::bounded`
Property: whatever the solver does (answers, stays silent forever, writes to its standard
  error without end, writes a model without end), SD1 the proof returns by the deadline (plus
  the stop) and the solver is no longer running then; SD2 a solver that answers by the
  deadline has its answer used, however much it wrote to its standard error; SD3 what cpt
  holds of one answer never exceeds the answer limit.
Result: holds in every reachable state (26 states). Before (symcc's `LocalSolver` for z3: no deadline,
  standard error piped and never read, models read with no limit): a silent solver keeps the
  proof forever (SD1); a solver that fills its standard error blocks before it answers (SD2,
  and SD1 with it); a model without end is held whole (SD3). With the deadline alone, the
  proof returns, but a solver blocked on its standard error still loses an answer it would
  have given (SD2); a solver dropped without being stopped runs on after the proof (SD1).

Time is in ticks; cpt's steps are urgent. The stderr pipe holds PIPE writes.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DEADLINE, PIPE, LIMIT = 4, 1, 3


def model(deadline=True, stderr_null=True, limit=True, drop_kills=True):
    # state: time, cpt's pc, the solver's plan ("answer" at some tick, "silent", "model": a
    #        model without end), when it answers, its stderr writes waiting in the pipe,
    #        it is blocked on stderr, solver alive, the model lines cpt holds, the answer used
    init = (0, "choose", None, None, 0, False, True, 0, False)

    def actions(st):
        t, pc, plan, at, err, blocked, alive, held, used = st
        if pc == "choose":
            out = [(f"S: answers at {a}", (t, "wait", "answer", a, err, blocked, alive, held, used)) for a in range(DEADLINE)]
            out.append(("S: never answers", (t, "wait", "silent", None, err, blocked, alive, held, used)))
            out.append(("S: a model without end", (t, "wait", "model", None, err, blocked, alive, held, used)))
            return out
        if pc == "done":
            return []
        out = []
        # The solver writes to its standard error, as much as it likes.
        if alive and not blocked:
            if stderr_null:
                pass  # nowhere: never fills
            elif err < PIPE:
                out.append(("S: writes to its standard error", (t, pc, plan, at, err + 1, blocked, alive, held, used)))
            else:
                out.append(("S: its standard error is full: it blocks", (t, pc, plan, at, err, True, alive, held, used)))
        # cpt.
        urgent = None
        if pc == "wait":
            if plan == "answer" and alive and not blocked and t >= at:
                urgent = ("C: the answer is read and used; the proof returns and drops the solver", (t, "done", plan, at, err, blocked, alive and not drop_kills, held, True))
            elif plan == "model" and alive and not blocked:
                if limit and held >= LIMIT:
                    urgent = ("C: the answer is over the limit: stop the solver", (t, "done", plan, at, err, blocked, False, held, used))
                else:
                    urgent = ("C: a model line is read and held", (t, pc, plan, at, err, blocked, alive, held + 1, used))
            elif deadline and t >= DEADLINE:
                urgent = ("C: the deadline: stop the solver", (t, "done", plan, at, err, blocked, False, held, used))
        if urgent:
            out.append(urgent)
        elif t <= DEADLINE + 2:
            out.append(("time passes", (t + 1, pc, plan, at, err, blocked, alive, held, used)))
        return out

    def invariant(st):
        t, pc, plan, at, err, blocked, alive, held, used = st
        if pc == "done" and alive:
            return "SD1: the proof returned and left the solver running"
        if pc not in ("done", "choose") and t > DEADLINE:
            return "SD1: the proof had not returned by the deadline"
        if pc == "done" and plan == "answer" and at is not None and at < DEADLINE and not used:
            return "SD2: an answer given by the deadline was lost"
        if held > LIMIT:
            return "SD3: cpt held an answer over the limit"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("SD1 the proof returns by the deadline; SD2 an answer in time is used; SD3 an answer is capped")
    ok &= not report("variant: before (no deadline, stderr piped, no limit) (expect a violation)", check(*model(False, False, False, False)))
    ok &= not report("variant: no deadline (expect SD1)", check(*model(deadline=False)))
    ok &= not report("variant: dropping the solver does not stop it (expect SD1)", check(*model(drop_kills=False)))
    ok &= not report("variant: the deadline, stderr piped and never read (expect SD2)", check(*model(stderr_null=False)))
    ok &= not report("variant: no answer limit (expect SD3)", check(*model(limit=False)))
    ok &= report("Bounded: deadline, stderr to null, answer limit", check(*model()))
    sys.exit(0 if ok else 1)
