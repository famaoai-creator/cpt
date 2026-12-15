"""A video recording stopped by a signal keeps what it recorded: an interrupt is a stop.

Code: src/capture.rs `run` (the video branch listens, and its stop closure is true once
  `interrupt::by` is set); src/capture/video.rs `Recording::record` (the stop is looked at
  every 100 ms and while a push or the encoder's end waits; the camera source is dropped
  at once; a source that fails once the stop came, as a window's snapshot does at a signal,
  ends the recording as the stop does), the const assert against `runtime::STOP_GRACE`; src/seam/video.rs `Worker`'s
  drop (`platform::end(now)`: the camera's group is killed at once), `Encoder::push`
  (`PUSH_TIMEOUT`), `Encoder::finish` (`FINISH_WAIT`, not shortened by the signal, and
  `seam/media.rs` `THREAD_WAIT` for each of its two threads); src/main.rs `main` (exit 130)
Property: a signal comes at any time while the camera records; an outer runner (`cpt loop
  run` past its timeout, a person's Ctrl-C) kills cpt at the signal plus its grace.
  R1: the file holds only frames accepted before `by()` (the signal plus INTERRUPT_GRACE).
  R2: the camera's group is empty by `by()`.
  R3: with an encoder that works (it takes a frame within PUSH_TIMEOUT and ends within
  FINISH_WAIT once its input is closed), the frames accepted are published and the end is
  recorded before the outer kill.
Result: holds in every reachable state with the outer grace of STOP_GRACE. Before (cpt did
  not listen), the signal ended cpt at once: the camera, in a group of its own, ran on (R2)
  and the file was lost (R3). Giving the encoder only until `by()` (the plan's D5) loses the
  file when the encoder takes its time (R3). A source failure after the signal taken as the
  recording's (a window's snapshot ends at the signal) loses the file too (R3). Under an outer grace of INTERRUPT_GRACE (`cpt
  ask`'s 2 s, for a `cpt capture-camera` an agent ran) the file can be lost (R3, expected;
  the README says so).
  Stated exceptions, not modelled: a second signal exits 130 at once, and SIGKILL is never
  seen; the audio recording does not listen.

Time is in half seconds. The recorder's steps are urgent once their time is up. The encoder
takes a pushed frame, and ends once its input is closed, at a time of its choosing within
its limits; the threads and the publishing take a time of their choosing within theirs.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

INTERRUPT_GRACE, STOP_GRACE = 4, 20  # 2 s, 10 s
PUSH, FINISH, THREADS, PUBLISH = 4, 6, 2, 2  # 2 s, 3 s, 2 x 0.5 s, the rows and the file
SEEN = 1  # the loop looks at the stop at least every 100 ms (within a tick)
HORIZON = 6  # the signal comes by then


def model(listens=True, finish_until_by=False, outer=STOP_GRACE, failure_is_stop=True):
    """`listens`: the video branch listens (the code); without, the signal ends cpt at once.
    `finish_until_by`: the encoder's end is waited for only until `by()` (the variant).
    `outer`: the outer runner's grace after the signal. `failure_is_stop`: a source that
    fails once the signal came (a window's snapshot, a bounded run, ends at the signal) ends
    the recording as the stop does (the code); otherwise the failure is the recording's."""
    # state: time, signal time, recorder ("loop", "push", "finish", "threads", "publish",
    #        "saved", "lost"), when its step began, the stop was seen, the camera runs,
    #        a frame was accepted after by()
    init = (0, None, "loop", 0, False, True, False)

    def actions(st):
        t, sig, pc, since, seen, cam, late = st
        out = []
        if pc in ("saved", "lost"):
            return out
        by = None if sig is None else sig + INTERRUPT_GRACE
        urgent = False
        if sig is None and t <= HORIZON:
            if listens:
                out.append(("S: a signal", (t, t, pc, since, seen, cam, late)))
            else:
                out.append(("S: a signal ends cpt at once", (t, t, "lost", since, seen, cam, late)))
        if sig is not None and t >= sig + outer:
            return [("O: the outer runner kills cpt", (t, sig, "lost", since, seen, cam, late))]
        # The stop is looked at in the loop and in a push's wait: the camera goes at once.
        if sig is not None and not seen and pc in ("loop", "push"):
            out.append(("R: the stop is seen; the camera is killed at once", (t, sig, pc, since, True, False, late)))
            urgent |= t >= sig + SEEN
        if pc == "loop" and sig is not None and not seen:
            if failure_is_stop:
                out.append(("R: the source fails after the signal: a stop", (t, sig, pc, since, True, False, late)))
            else:
                out.append(("R: the source fails after the signal: the recording fails", (t, sig, "lost", since, seen, False, late)))
        if pc == "loop":
            if seen:
                out.append(("R: close the encoder's input; wait for its end", (t, sig, "finish", t, seen, cam, late)))
                urgent = True
            else:
                out.append(("R: accept a frame and push it", (t, sig, "push", t, seen, cam, late or (by is not None and t >= by))))
        if pc == "push":
            out.append(("E: takes the frame", (t, sig, "loop", t, seen, cam, late)))
            urgent |= t >= since + PUSH
        if pc == "finish":
            limit = since + FINISH
            if finish_until_by and by is not None:
                limit = min(limit, by)
            out.append(("E: ends", (t, sig, "threads", t, seen, cam, late)))
            if t > limit:
                out = [("R: the encoder did not finish in time; the file is lost", (t, sig, "lost", t, seen, cam, late))]
                urgent = True
            urgent |= t >= since + FINISH
        if pc == "threads":
            out.append(("R: its threads are done", (t, sig, "publish", t, seen, cam, late)))
            urgent |= t >= since + THREADS
        if pc == "publish":
            out.append(("R: the file is published, the end recorded", (t, sig, "saved", t, seen, cam, late)))
            urgent |= t >= since + PUBLISH
        if not urgent and (sig is not None or t <= HORIZON):
            out.append(("time passes", (t + 1, sig, pc, since, seen, cam, late)))
        return out

    def invariant(st):
        t, sig, pc, _, _, cam, late = st
        if late:
            return "R1: a frame accepted after by() was kept"
        if sig is not None and cam and (pc == "lost" or t >= sig + INTERRUPT_GRACE):
            return "R2: the camera's group was left running past by()"
        if pc == "lost":
            return "R3: the frames accepted were not published"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("R1-R3 a signal stops a video recording and keeps what it recorded")
    ok &= not report("before: cpt does not listen (expect R2)", check(*model(listens=False)))
    ok &= not report("variant: the encoder's end waited for only until by() (expect R3)", check(*model(finish_until_by=True)))
    ok &= not report("under cpt ask's grace (2 s): the file can be lost (expect R3)", check(*model(outer=INTERRUPT_GRACE)))
    ok &= not report("variant: a source failing after the signal fails the recording (expect R3)", check(*model(failure_is_stop=False)))
    ok &= report("the video branch listens; the camera is killed at once, the encoder has its full time", check(*model()))
    sys.exit(0 if ok else 1)
