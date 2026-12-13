"""A matter that ends during an orchestrated round starts none of the round's remaining steps.

Code: src/orchestrate.rs `run`, `ended_since`, `direct` (the grant's `matter_ended`), src/mcp.rs
`delegate`, src/handoff.rs `hand_one`
Property: after the matter ends, a round begun while it was under way starts at most one more
step: the one already past its check, which is not cut off (O1); a round a person began after
the end is not stopped by it (O2)
Result: holds in every reachable state. The code before (no check between steps) breaks O1:
the matter ends before the first step's check and every step still starts. Checking only
whether the matter ended, not whether it ended since the round began, breaks O2: a person
names the work after the end and its first step is refused

One work of one matter; a round is a sequence of STEPS agent starts (planning again, a plan's
steps, a directing session's delegations: each is read the same way before it starts).
  end      a program abandons the matter, or a person moves it to a final state. Any time.
  begin    a poll hands the work on (only while the matter is under way, E10), or a person
           names it (at any time). The round remembers whether its matter had ended.
  check    before a step: cpt reads the work again (its matter with it) and stops the round,
           or lets the step start. The matter may end between the check and the start.
  start    the step's agent starts; it runs to its end (not cut off).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

STEPS = 3


def model(stop="since"):
    """stop: "since" (as fixed), "never" (before), "ended" (the end alone, a mutation)."""
    # state: (ended, began_ended, pc, step, started_after_end)
    init = (False, False, "idle", 0, 0)

    def actions(s):
        ended, began, pc, step, after = s
        out = []
        if not ended:
            out.append(("the matter ends", (True, began, pc, step, after)))
        if pc == "idle":
            if not ended:
                out.append(("a poll hands the work on", (ended, False, "check", 0, after)))
            out.append(("a person names the work", (ended, ended, "check", 0, after)))
        elif pc == "check":
            if step == STEPS:
                out.append(("the round's steps are done", (ended, began, "done", step, after)))
            else:
                stops = {"since": ended and not began, "never": False, "ended": ended}[stop]
                if stops:
                    out.append(("check: the matter ended since the round began: stop", (ended, began, "stopped", step, after)))
                else:
                    out.append(("check: the step may start", (ended, began, "start", step, after)))
        elif pc == "start":
            out.append(("the step's agent starts", (ended, began, "run", step, after + ended)))
        elif pc == "run":
            out.append(("the step's agent ends", (ended, began, "check", step + 1, after)))
        return out

    def invariant(s):
        ended, began, pc, step, after = s
        if not began and after > 1:
            return "O1: steps started after the matter ended, beyond the one past its check"
        if began and pc == "stopped":
            return "O2: a round a person began after the end was stopped by it"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("orchestrated round: the matter's end stops the steps that remain")
    ok &= not report("before: no check between steps (expect O1)", check(*model("never")))
    ok &= not report("the end alone stops the round (expect O2)", check(*model("ended")))
    ok &= report("as fixed: O1, O2", check(*model("since")))
    sys.exit(0 if ok else 1)
