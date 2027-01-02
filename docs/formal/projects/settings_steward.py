"""One request to the settings steward is proposed at most once, and only the person changes the label.

Code: kits/settings-steward/bin/settings-steward.py `run`, `lease`, `launch`, `propose`, `settle`; src/proposal.rs `insert`, `decide`
Property: over every interleaving of two runs, each of which may die between any two steps, with the person answering at any time, one request gets at most one proposal, and the label changes only by the person's apply
Result: holds in every reachable state. Not looking in the queue before proposing, or two runs without the lease, each give a counterexample: the proposal is made again after the person rejected it. A steward that applies what it proposes gives one for the label

The lease is taken to outlast a run that lives (LEASE is longer than the calls of one run),
so it ends only for a run that died. A waiting proposal of the same change is reused by cpt
(`insert`), so a second one needs the person's answer in between. A proposal cpt writes again when
the label changed is the same one here: `settle` follows it (boundaries/label_written_again.py).
"""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from explore import check, report  # noqa: E402

RUNS = 2
# state: (record, proposals, label, lease, runs). record: new | asked | answered | proposed |
# done. proposals: each waiting | applied | rejected. lease: the run that has it. A run is
# (step, whether it saw the proposal in the queue).
INIT = ("new", (), "old", None, (("start", False),) * RUNS)


def actions(variant):
    def step(s):
        record, proposals, label, lease, runs = s
        out = []

        def to(n, run, why, record=record, proposals=proposals, label=label, lease=lease):
            out.append((f"run {n}: {why}", (record, proposals, label, lease, tuple(run if i == n else r for i, r in enumerate(runs)))))

        for n, (at, saw) in enumerate(runs):
            if at == "start":
                if variant == "no-lease" or lease is None:
                    to(n, ("read", False), "takes the lease", lease=n)
            elif at == "read":
                if record in ("new", "asked"):
                    to(n, ("launched", False), "launches", record="asked")
                elif record == "answered":
                    to(n, ("look", False), "finds an answer")
                else:
                    to(n, ("end", False), "nothing to ask")
            elif at == "launched":
                to(n, ("look", False), "stores the answer", record="answered")
                to(n, ("end", False), "gets no usable answer")
            elif at == "look":
                to(n, ("put", bool(proposals) and variant != "no-look"), "looks in the queue")
            elif at == "put":
                if saw or "waiting" in proposals:
                    to(n, ("note", False), "takes the proposal that is there")
                else:
                    to(n, ("note", False), "proposes", proposals=(*proposals, "waiting"), label="new" if variant == "applies" else label)
            elif at == "note":
                to(n, ("end", False), "notes it", record="proposed")
            elif at == "end":
                to(n, ("start", False), "ends", lease=None, record="done" if record == "proposed" and "waiting" not in proposals else record)
            if at != "start":
                to(n, ("start", False), "dies, and its lease runs out", lease=None if lease == n else lease)
        for i, p in enumerate(proposals):
            if p == "waiting":
                for word in ("applied", "rejected"):
                    now = tuple(word if j == i else q for j, q in enumerate(proposals))
                    out.append((f"the person: {word}", (record, now, "new" if word == "applied" else label, lease, runs)))
        return [x for x in out if len(x[1][1]) <= 2]

    return step


def invariant(s):
    _, proposals, label, _, _ = s
    if len(proposals) > 1:
        return "one request was proposed twice"
    if label == "new" and "applied" not in proposals:
        return "the label changed without the person"
    return None


if __name__ == "__main__":
    ok = report("settings steward", check(INIT, actions(None), invariant))
    for variant in ("no-look", "no-lease", "applies"):
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
