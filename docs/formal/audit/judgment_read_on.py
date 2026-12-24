"""The judges' records read on from where the last refresh stopped.

Code: src/judgment.rs `refresh`, `Read`; crates/cpt-services/src/judgment.rs `Tally`; src/audit/stream.rs `scan_events_after`
Property: a refresh that reads on gives what a refresh that reads the whole kept log gives: the same settled judgments, the same open ones, the same count (J1)
Result: holds in all reachable states. Reading on after a prune, or beside a settled.json that is not the one it was written with, gives another record (the two known-bad variants)

`refresh` runs under <state>/judgment/refresh.lock, so it is one step here. It kept, in
read.json: the log's next line, the log's first kept line (`base`), the tally there (the
judgments not decided yet, the count), and which settled.json it was written with. The next
refresh reads on only when the log still starts at `base` and settled.json is that file;
else it reads the kept log from its start, as every refresh did before.

The log: `J s` (a judge's word on subject s), `D s` (the person's decision on s). A person
may prune the log's first lines once (the sealed segment), and may remove settled.json (as
its error message says they may). Both change what a whole reading gives: a judgment whose
line is pruned is no longer settled by a later decision, and one whose settled record is
removed is settled again from the lines still kept.

Not modelled: a log that is another history (restored, rewritten). The code reads on only
when the line before `next` still has the hash it kept (`scan_events_after`), and reads
from the start otherwise; here the log only grows and is pruned. The engines file is kept
and checked the same way as settled.json.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

SUBJECTS = ("a", "b")
MAX_LINES = 5
PRUNE_AT = 2  # the sealed segment: the first two lines


def feed(lines, settled, opened, judged):
    settled, opened = set(settled), set(opened)
    for kind, s in lines:
        if kind == "J":
            judged += 1
            if s not in settled:
                opened.add(s)
        elif s in opened:
            opened.discard(s)
            settled.add(s)
    return frozenset(settled), frozenset(opened), judged


def model(check_base=True, check_file=True):
    # state: (log, base, settled.json, read.json or None, why the last refresh was wrong)
    init = ((), 0, frozenset(), None, None)

    def actions(st):
        log, base, settled, read, bad = st
        out = []
        if bad:
            return out
        if len(log) < MAX_LINES:
            for s in SUBJECTS:
                out.append((f"judged {s}", (log + (("J", s),), base, settled, read, bad)))
                out.append((f"the person decides {s}", (log + (("D", s),), base, settled, read, bad)))
        if base == 0 and len(log) >= PRUNE_AT:
            out.append(("prune the first segment", (log, PRUNE_AT, settled, read, bad)))
        if settled:
            out.append(("a person removes settled.json", (log, base, frozenset(), read, bad)))
        whole = feed(log[base:], settled, (), 0)
        if read and (read[1] == base or not check_base) and (read[2] == settled or not check_file):
            got = feed(log[max(read[0], base):], settled, read[3], read[4])
            how = "refresh, reading on"
        else:
            got, how = whole, "refresh, from the start"
        wrong = None if got == whole else f"J1: reading on gave {got}, the whole kept log gives {whole}"
        out.append((how, (log, base, got[0], (len(log), base, got[0], got[1], got[2]), wrong)))
        return out

    return init, actions, lambda st: st[4]


if __name__ == "__main__":
    ok = True
    print("judgment: the records read on from the last refresh")
    ok &= not report("reading on across a prune (expect another record)", check(*model(check_base=False)))
    ok &= not report("reading on beside another settled.json (expect another record)", check(*model(check_file=False)))
    ok &= report("as written: read on only on the same log and files", check(*model()))
    sys.exit(0 if ok else 1)
