"""M6: revocable continuous capture-I/O invocations (src/capture_io.rs, src/capture.rs).

One live invocation is open until its slot expires or `end-io` writes `ended`. A stream
validates it before opening the device and again at each periodic validation point while
it relays. Time, the stream, and the operator's end are interleaved.

Invariant: a validated relay unit is emitted only while the invocation is open and
unexpired. The implementation's wall-clock detection bound is the existing 100 ms capture
revalidation loop (M3); this model checks the invocation state machine at those points.
Known bad: `no_recheck` validates only when the device opens; `no_expiry` forgets the time
part of the check. Both relay after the authorization is over.
"""
import sys
from explore import check, report

T = 3
EXPIRES = 2
FRAMES = 2


def model(no_recheck=False, no_expiry=False):
    # state: (time, invocation, stream_pc, end_pc, device_open, frames, uses)
    # uses records (time, invocation-status) for every validated relay unit.
    init = (0, "open", "check", "end", False, 0, ())

    def valid(t, invocation):
        return invocation == "open" and (no_expiry or t < EXPIRES)

    def actions(s):
        t, invocation, spc, epc, opened, frames, uses = s
        out = []
        if t < T:
            out.append(("time passes", (t + 1, invocation, spc, epc, opened, frames, uses)))
        if epc == "end":
            out.append(("operator: end-io writes ended", (t, "ended", spc, "done", opened, frames, uses)))
        if spc == "check":
            if valid(t, invocation):
                out.append(("stream: invocation valid; open device", (t, invocation, "frame", epc, True, frames, uses)))
            else:
                out.append(("stream: invocation refused before open", (t, invocation, "done", epc, False, frames, uses)))
        elif spc == "frame":
            if no_recheck or valid(t, invocation):
                uses2 = uses + ((t, invocation),)
                frames2 = frames + 1
                out.append(("stream: relay one validated unit", (t, invocation, "close" if frames2 >= FRAMES else "frame", epc, opened, frames2, uses2)))
            else:
                out.append(("stream: invocation ended; close device", (t, invocation, "done", epc, False, frames, uses)))
        elif spc == "close":
            out.append(("stream: input finished; close device", (t, invocation, "done", epc, False, frames, uses)))
        return out

    def invariant(s):
        for at, invocation in s[6]:
            if invocation != "open" or at >= EXPIRES:
                return f"validated relay unit emitted at t={at} while invocation was {invocation}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("M6 capture I/O invocations: end and expiry fail the next validation")
    ok = report("as the code is", check(*model()))
    bad_recheck = check(*model(no_recheck=True))
    bad_expiry = check(*model(no_expiry=True))
    print("  known bad (expect counterexamples):")
    ok &= not report("no revalidation while the device is open", bad_recheck)
    ok &= not report("expiry missing from validation", bad_expiry)
    sys.exit(0 if ok else 1)
