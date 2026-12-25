"""F4: a device grant (microphone, camera, the meeting's window) is used only inside its
window, proved with Z3 (src/capture.rs `limit`, `run` (`Session::segment`, `Segment::running`), `screen`; the window's arithmetic is
crates/cpt-services/src/capture.rs `event_window` and `slot_window`).

Times are Unix seconds (as `clock::now_unix()`); `t0 <= t1 <= t2` are the successive reads of
the clock in one call.

Segment (`limit` then `run`): the grant [start, end), 0 < end - start <= 12 h, a segment of
s >= 1 seconds. At t0 `limit` refuses unless start <= t0 < end, then
  slot = start + (t0 - start) / s * s,  e = min(end, slot + s).
At t1 `run` refuses unless e - t1 >= 3 and t1 >= slot; at t2 the capture is given
budget = e - t2 (refused under 3) and records [t2, t2 + budget].
Claim: start <= slot <= t2 and t2 + budget <= end, and the segment's file name (slot) is on
the grant's grid (slot - start is a multiple of s). Known-bad: e = slot + s (no `min`).

Screenshot (`screen`): at t0 start <= t0 < end; authorize at t1 checks t1 < end; the backend
starts at t2 >= t1 and is given at most `timeout` seconds.
Claim: t2 + timeout <= end (+1 for the clock's whole seconds, see README). With the fix
timeout = min(15, end - t2) (refused under 1); before it, 15 s whatever was left.
"""
import sys
from z3 import And, If, Int, Not, Solver, unsat


def segment(with_min=True):
    start, end, s, t0, t1, t2 = (Int(x) for x in ("start", "end", "s", "t0", "t1", "t2"))
    q = Int("q")
    S = Solver()
    S.add(end > start, end - start <= 12 * 3600, s >= 1, s <= 3600)
    S.add(start <= t0, t0 < end, t1 >= t0, t2 >= t1)
    S.add(q == (t0 - start) / s)  # t0 - start >= 0: Z3's division is Rust's here
    slot = start + q * s
    e = If(slot + s < end, slot + s, end) if with_min else slot + s
    S.add(e - t1 >= 3, t1 >= slot)
    budget = e - t2
    S.add(budget >= 3)
    S.add(Not(And(start <= slot, slot <= t2, t2 + budget <= end, (slot - start) % s == 0)))
    return S.check()


def screenshot(fixed=True):
    start, end, t0, t1, t2 = (Int(x) for x in ("start", "end", "t0", "t1", "t2"))
    S = Solver()
    S.add(end > start, end - start <= 12 * 3600)
    S.add(start <= t0, t0 < end, t1 >= t0, t1 < end, t2 >= t1)
    if fixed:
        left = end - t2
        S.add(left >= 1)
        timeout = If(left < 15, left, 15)
    else:
        timeout = 15
    S.add(Not(t2 + timeout <= end))
    return S.check()


if __name__ == "__main__":
    ok = True
    print("F4 device grants: used only inside their window (Z3)")
    for name, got, want in [
        ("segment, as the code is: inside [start, end)", segment(True), unsat),
        ("segment without min(end, ...) (expect a counterexample)", segment(False), "sat"),
        ("screenshot, with the fix: the backend stopped at the grant's end", screenshot(True), unsat),
        ("screenshot before the fix: 15 s whatever was left (expect a counterexample)", screenshot(False), "sat"),
    ]:
        good = (got == unsat) if want is unsat else (got != unsat)
        print(f"  {'OK  ' if good else 'FAIL'} {name}: {got}")
        ok &= good
    sys.exit(0 if ok else 1)
