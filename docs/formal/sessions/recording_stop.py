"""A recording stopped by a signal keeps what it recorded: an interrupt is a stop.

Code: src/capture.rs `Segment::video` and `Segment::sample` (they listen, and their one
  `Segment::stop_now` is true once `interrupt::by` is set); src/capture/video.rs `Recording::record` (the stop is looked at
  every 100 ms and while a push or the encoder's end waits; the camera source is dropped
  at once; a source that fails once the stop came, as a window's snapshot does at a signal,
  ends the recording as the stop does), the const assert against `runtime::STOP_GRACE`; src/seam/video.rs `Worker`'s
  drop (`platform::end(now)`: the camera's group is killed at once), `Encoder::push`
  (`PUSH_TIMEOUT`), `Encoder::finish` (`FINISH_WAIT`, not shortened by the signal, and
  `seam/media.rs` `THREAD_WAIT` for each of its two threads); src/main.rs `main` (exit 130).
  Audio: src/seam/media.rs `collect_until` (a program found ended without success is a stop
  if `finish` turns true within `RECHECK`, `ended_by_stop`; after a stop both readers are
  waited for `THREAD_WAIT` together, then the segment fails closed), src/seam/audio.rs
  `forward_pcm` (the same rule at the first end of an input short of its plan)
Property: a signal comes at any time while the camera records; an outer runner (`cpt loop
  run` past its timeout, a person's Ctrl-C) kills cpt at the signal plus its grace.
  R1: the file holds only frames accepted before `by()` (the signal plus INTERRUPT_GRACE).
  R2: the camera's group is empty by `by()`.
  R3: with an encoder that works (it takes a frame within PUSH_TIMEOUT and ends within
  FINISH_WAIT once its input is closed), the frames accepted are published and the end is
  recorded before the outer kill.
  Audio (`audio_model`, in ticks of 100 ms): the capture program is in cpt's group and may
  die of the same signal at any time, before or after the flag. R2: it is gone by `by()`.
  R3: the PCM read is published and the rows written before the outer kill. R4: a segment
  whose output ended is not failed (only one whose output a child holds fails, closed).
Result: holds in every reachable state with the outer grace of STOP_GRACE. Before (cpt did
  not listen), the signal ended cpt at once: the camera, in a group of its own, ran on (R2)
  and the file was lost (R3). Giving the encoder only until `by()` (the plan's D5) loses the
  file when the encoder takes its time (R3). A source failure after the signal taken as the
  recording's (a window's snapshot ends at the signal) loses the file too (R3). Under an outer grace of INTERRUPT_GRACE (`cpt
  ask`'s 2 s, for a `cpt capture-camera` an agent ran) the file can be lost (R3, expected;
  the README says so).
  Audio: holds in every reachable state (261) with the flag set within the settle, and
  under `cpt ask`'s 2 s when the publish takes at most 1 s (assumed, not measured: a 300 s
  stereo WAV is 19.2 MB); with a 2 s publish the segment can be lost (R3, expected). With
  a child holding the output the segment fails closed within THREAD_WAIT (149 states; it
  kept the whole segment before, a stated breaking change). Before (cpt did not listen), the
  PCM was lost and the program could run on (R2). Taking the program's death seen before
  the flag as a device failure loses the segment (R3, the race the settle closes), as does a
  flag later than the settle (R3, expected: as before). An unbounded join with a child
  holding the output waits past the outer grace (R3).
  Stated exceptions, not modelled: a second signal exits 130 at once, and SIGKILL is never
  seen; the audio streams (`stream`, `stream-mono`) do not listen.

For video, time is in half seconds. The recorder's steps are urgent once their time is up. The encoder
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


# The audio segment, in ticks of 100 ms.
A_INTERRUPT_GRACE, A_STOP_GRACE = 20, 100  # 2 s, 10 s
A_RECHECK = 1  # the loop looks at the stop every 100 ms, and at the program every 10 ms
A_SETTLE = 1  # an ended program is held for 100 ms before it counts as a failure
A_THREAD = 5  # THREAD_WAIT, for both readers together
A_PUBLISH = 10  # the WAV written and hashed, and the rows (assumed; not measured)
A_LAG = 1  # the handler thread sets the flag within 100 ms of the signal, before a settle
# begun at the signal ends (assumed: ctrlc's thread waits on a pipe and runs at once)
A_HORIZON = 3


def audio_model(listens=True, settle=True, bounded=True, held=False, outer=A_STOP_GRACE, publish=A_PUBLISH, lag=A_LAG):
    """`listens`: the segment branch listens (the code). `settle`: a program found ended
    without success looks at the stop again for A_SETTLE (the code); without, it fails at
    once. `bounded`: after the stop both readers are waited for A_THREAD at most, then the
    segment fails closed (the code). `held`: the driver's command leaves a child holding the
    output, so the reader never ends of itself. `outer`: the outer runner's grace. `lag`:
    the latest the flag is set after the signal."""
    # state: time, signal time, the flag (by() is set), recorder ("loop", "settle", "join",
    #        "publish", "saved", "failed", "lost"), when its step began, the program runs,
    #        the program died unseen (when)
    init = (0, None, False, "loop", 0, True, None)

    def actions(st):
        t, sig, flag, pc, since, prog, died = st
        out = []
        if pc in ("saved", "failed", "lost"):
            return out
        urgent = False
        if sig is None and t <= A_HORIZON:
            if listens:
                out.append(("S: a signal", (t, t, flag, pc, since, prog, died)))
            else:
                out.append(("S: a signal ends cpt at once", (t, t, flag, "lost", since, prog, died)))
        if sig is not None and t >= sig + outer:
            return [("O: the outer runner kills cpt", (t, sig, flag, "lost", since, prog, died))]
        if sig is not None and not flag:
            if t >= sig + lag:
                return [("H: the handler sets the flag", (t, sig, True, pc, since, prog, died))]
            out.append(("H: the handler sets the flag", (t, sig, True, pc, since, prog, died)))
        # The capture program is in cpt's group: it may die of the same signal, at any time.
        if sig is not None and prog:
            out.append(("P: dies of the signal", (t, sig, flag, pc, since, False, t)))
        if pc == "loop":
            if flag:
                # The stop is seen at the next recheck: the program is killed, if it runs.
                out.append(("R: the stop is seen; the program is killed", (t, sig, flag, "join", t, False, None)))
                urgent |= t >= sig + lag + A_RECHECK
            if died is not None:
                if settle:
                    out.append(("R: the program ended; settle", (t, sig, flag, "settle", t, prog, None)))
                else:
                    out.append(("R: the program ended: a device failure", (t, sig, flag, "lost", t, prog, None)))
                urgent = True
        if pc == "settle":
            if flag:
                out.append(("R: the stop came: closed early", (t, sig, flag, "join", t, prog, died)))
                urgent = True
            elif t >= since + A_SETTLE:
                return [("R: no stop: a device failure", (t, sig, flag, "lost", t, prog, died))]
        if pc == "join":
            if not held:
                # The program is gone: its output ends at once.
                out.append(("R: the readers end", (t, sig, flag, "publish", t, prog, died)))
                urgent = True
            if bounded and t >= since + A_THREAD:
                return [("R: the output did not end: fail closed, say why", (t, sig, flag, "failed", t, prog, died))]
        if pc == "publish":
            out.append(("R: the WAV is published, the rows written", (t, sig, flag, "saved", t, prog, died)))
            urgent |= t >= since + publish
        if not urgent and (sig is not None or t <= A_HORIZON):
            out.append(("time passes", (t + 1, sig, flag, pc, since, prog, died)))
        return out

    def invariant(st):
        t, sig, flag, pc, _, prog, _ = st
        if sig is not None and prog and (pc in ("lost", "failed") or t >= sig + A_INTERRUPT_GRACE):
            return "R2: the capture program was left running past by()"
        if pc == "lost":
            return "R3: the PCM read was not published"
        if pc == "failed" and not held:
            return "R4: a segment whose output ended failed"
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
    print("R2-R4 a signal stops an audio segment and keeps what it recorded")
    ok &= not report("before: cpt does not listen; the PCM is lost, and the program can run on (expect R2)", check(*audio_model(listens=False)))
    ok &= not report("variant: the program's death seen before the flag is a device failure (expect R3)", check(*audio_model(settle=False)))
    ok &= not report("variant: the flag later than the settle (expect R3)", check(*audio_model(lag=A_SETTLE + 1)))
    ok &= not report("variant: an unbounded join, a child holding the output (expect R3)", check(*audio_model(bounded=False, held=True)))
    ok &= not report("under cpt ask's grace (2 s), a publish of 2 s: the segment can be lost (expect R3)", check(*audio_model(outer=A_INTERRUPT_GRACE, publish=20)))
    ok &= report("a child holding the output: the segment fails closed within THREAD_WAIT", check(*audio_model(held=True)))
    ok &= report("under cpt ask's grace (2 s), a publish within 1 s", check(*audio_model(outer=A_INTERRUPT_GRACE)))
    ok &= report("the segment branch listens; an ended program is a stop if the flag comes within the settle", check(*audio_model()))
    sys.exit(0 if ok else 1)
