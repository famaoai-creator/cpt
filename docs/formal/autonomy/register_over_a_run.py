"""Registering a loop's OS job again on macOS while a run of it may be going.

Code: src/cli/intake.rs os_schedule; src/cli/loops.rs `cpt loop schedule <name> install`
  (the lock it takes: src/loops.rs lock_all, group_lock)
Property: no run that started its program is cut; an install that was not refused leaves the job
  registered; the run the new job starts does its work (it does not find the lock taken by the
  install itself)
Result: holds in all 11 reachable states. Without the lock a run is cut (the code before, 3
  steps); without the wait the OS refuses the new job and none is left (the code before, 5 steps);
  with the lock kept until the job is in place, its first run skips, so a daily loop waits a day

The OS starts the loop's run while the job is registered; a run holds the loop's lock, and one
that finds it taken skips (it does nothing, but it is a process the OS waits for). Taking the
job away asks its run to end, and launchd keeps the job listed until it has: a new one is refused
until then. The steps of the install, the others interleaving:

  lock:   try the loop's lock             -> a run has it: refused, nothing changed
  remove: take the job away (its run, if any, is asked to end)
  gone:   wait until the OS lists it no more
  unlock
  add:    put the job in place            -> the OS starts a run at once

The wait is bounded in the code (10 s; launchd kills a run 5 s after asking it to end): past it
the OS's refusal is the install's error. Elsewhere than on macOS the run goes on when its job is
taken away, and the lock is not taken. Two installs at once are kept apart by the schedule's own
lock (a7_schedule_registration.py).
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report

# pc of the install; job: on | ending (removed, its run not ended yet) | off
# run: none | going | skipping | ending; lock: None | "run" | "install"; bad: what went wrong


def model(lock=True, wait=True, unlock_first=True):
    def actions(s):
        pc, job, run, owner, bad = s
        # The OS starts a run on its timer. Once the new job is in, its start is `add`'s.
        if job == "on" and run == "none" and pc in ("lock", "remove"):
            if owner is None:
                yield "a run starts", (pc, job, "going", "run", bad)
            else:
                yield "a start finds the lock taken", (pc, job, "skipping", owner, bad)
        if run == "going":
            yield "the run ends", (pc, job, "none", None, bad)
        if run == "skipping":
            yield "the start skips", (pc, job, "none", owner, bad)
        if run == "ending":
            yield "the process has ended", (pc, "off" if job == "ending" else job, "none", None if owner == "run" else owner, bad)
        if pc == "lock":
            if not lock:
                yield "no lock", ("remove", job, run, owner, bad)
            elif owner is None:
                yield "lock", ("remove", job, run, "install", bad)
            else:
                yield "refused", ("refused", job, run, owner, bad)
        if pc == "remove":
            ends = run != "none"
            yield "remove", ("gone", "ending" if ends else "off", "ending" if ends else run, owner, bad or (run == "going" and "a run was cut") or None)
        if pc == "gone" and (not wait or job == "off"):
            yield "gone", ("add", job, run, None if unlock_first and owner == "install" else owner, bad)
        if pc == "add":
            if job == "ending":
                yield "the OS refuses it", ("failed", job, run, owner, bad or "the job was left unregistered")
            elif owner == "install":
                yield "add", ("done", "on", run, None, bad or "the first run was skipped")
            else:
                yield "add", ("done", "on", "going", "run", bad)

    def invariant(s):
        pc, job, _, _, bad = s
        if bad:
            return bad
        if pc in ("done", "refused") and job != "on":
            return "the install ended without a registered job"
        return None

    return check(("lock", "on", "none", None, False), actions, invariant)


if __name__ == "__main__":
    assert not report("no lock: a going run is cut", model(lock=False))
    assert not report("no wait: the OS refuses the new job", model(wait=False))
    assert not report("the lock kept while the job is put in place", model(unlock_first=False))
    assert report("lock, remove, wait until gone, unlock, add", model())
