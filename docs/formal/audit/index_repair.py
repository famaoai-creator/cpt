"""A damaged index of the audit log is written again from the log, once.

Code: src/index.rs `load`, `repair`, `damaged`, `put_in_place`; `checkpoint` (called by `audit::seal` under the log's lock)
Property: R1 no two processes wait for each other (a loader that mends the index and a seal that keeps a copy of it); R2 one damage is mended by one rebuild, however many loaders meet it; R3 a loader that returns Ok read an index that is whole; R4 with a log that does not verify, the damaged index is never replaced
Result: holds in all 130 reachable states with a log that verifies and all 36 with one that does not. Looking for damage only before the index is held lets two loaders rebuild it one after the other (8 steps); adding the note to the log while the index is held leaves a loader and a seal waiting for each other (6 steps); skipping the check of the log replaces the index from a log that does not verify (4 steps)

Two loaders (`cpt run`, `cpt sessions`, a hook) meet the same damaged index.db while a
seal runs. One step of the model is one system call or one critical section:

  loader: load fails -> `damaged` (no lock) -> `audit::verify_snapshot` (no lock)
          -> take the index's lock (`hold`) -> `damaged` again -> build from the log and
          move the damaged file aside (`repair`) -> release -> load again
  seal:   take the log's lock -> write the seal -> `checkpoint`: load the index, which
          takes the index's lock when the index is behind -> release both

The mutations are the designs not taken: no second look under the lock; a line added to
the log (the log's lock) while the index is held, as `cpt audit verify` adds its note
outside any lock; and no check of the log before the rebuild.

Limits: the model does not look inside the rebuild (reading the log while it is sealed is
audit/a2_readers_and_seal.py) and takes `damaged` as exact: an index that is whole as a
database but holds wrong rows is not mended here (`cpt audit verify` compares the rows).
A loader inside a seal (`checkpoint` meeting a damaged index) verifies the log without
taking its lock, which the seal already holds: that is the same `verify_snapshot` step.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LOADERS = 2


def model(log_verifies=True, recheck=True, note_under_hold=False, verify_log=True):
    # state: (index, rebuilds, log_lock, index_lock, loaders, sealer, bad_ok, replaced_unverified)
    #   index: "damaged" | "whole"; rebuilds: how many times it was rebuilt
    #   log_lock / index_lock: None or the holder's name
    #   loaders: per loader, its program counter; sealer: its program counter
    init = ("damaged", 0, None, None, ("start",) * LOADERS, "start", False, False)

    def actions(s):
        index, rebuilds, log_lock, index_lock, loaders, sealer, bad_ok, replaced_unverified = s
        out = []

        def with_loader(i, pc, **kw):
            new = dict(index=index, rebuilds=rebuilds, log_lock=log_lock, index_lock=index_lock, sealer=sealer, bad_ok=bad_ok, replaced_unverified=replaced_unverified)
            new.update(kw)
            ls = loaders[:i] + (pc,) + loaders[i + 1:]
            return (new["index"], new["rebuilds"], new["log_lock"], new["index_lock"], ls, new["sealer"], new["bad_ok"], new["replaced_unverified"])

        for i, pc in enumerate(loaders):
            me = f"loader{i}"
            if pc == "start":
                # load_now: Ok on a whole index, an error on a damaged one.
                if index == "whole":
                    out.append((f"{me} loads the index", with_loader(i, "ok")))
                else:
                    out.append((f"{me} fails to load and finds the index damaged", with_loader(i, "verify")))
            elif pc == "verify":
                if not verify_log or log_verifies:
                    out.append((f"{me} verifies the log (no lock)", with_loader(i, "want-hold")))
                else:
                    out.append((f"{me} finds the log does not verify: the error stays", with_loader(i, "error")))
            elif pc == "want-hold":
                if index_lock is None:
                    out.append((f"{me} holds the index", with_loader(i, "held", index_lock=me)))
            elif pc == "held":
                if recheck and index == "whole":
                    out.append((f"{me} finds it mended meanwhile and lets go", with_loader(i, "reload", index_lock=None)))
                else:
                    out.append((
                        f"{me} builds the index from the log and puts it in place",
                        with_loader(i, "note" if note_under_hold else "reload", index="whole", rebuilds=rebuilds + 1,
                                    index_lock=index_lock if note_under_hold else None,
                                    replaced_unverified=replaced_unverified or not log_verifies),
                    ))
            elif pc == "note":
                # The design not taken: append a note to the log while the index is held.
                if log_lock is None:
                    out.append((f"{me} adds a note to the log and lets go", with_loader(i, "reload", index_lock=None)))
            elif pc == "reload":
                out.append((f"{me} loads the index again", with_loader(i, "ok", bad_ok=bad_ok or index != "whole")))

        def with_sealer(pc, **kw):
            new = dict(log_lock=log_lock, index_lock=index_lock)
            new.update(kw)
            return (index, rebuilds, new["log_lock"], new["index_lock"], loaders, pc, bad_ok, replaced_unverified)

        if sealer == "start":
            if log_lock is None:
                out.append(("the seal takes the log's lock and writes its seal", with_sealer("sealed", log_lock="sealer")))
        elif sealer == "sealed":
            # checkpoint -> load: the index is behind the new seal line, so it is held.
            if index_lock is None:
                out.append(("the seal holds the index to keep its copy", with_sealer("copying", index_lock="sealer")))
        elif sealer == "copying":
            out.append(("the seal lets both go", with_sealer("done", log_lock=None, index_lock=None)))
        return out

    def invariant(s):
        index, rebuilds, log_lock, index_lock, loaders, sealer, bad_ok, replaced_unverified = s
        if bad_ok:
            return "R3: a loader returned an index that is not whole"
        if rebuilds > 1:
            return "R2: one damage was rebuilt twice"
        if replaced_unverified:
            return "R4: the index was replaced from a log that does not verify"
        finished = all(pc in ("ok", "error") for pc in loaders) and sealer == "done"
        if not finished and not actions(s):
            return "R1: a loader and the seal wait for each other"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("index::load: a damaged index is written again from the log, once")
    good = True
    good &= not report("no second look once the index is held (expect a counterexample)", check(*model(recheck=False)))
    good &= not report("a note added to the log while the index is held (expect a counterexample)", check(*model(note_under_hold=True)))
    good &= not report("no check of the log before the rebuild (expect a counterexample)", check(*model(log_verifies=False, verify_log=False)))
    good &= report("verify the log, hold the index, look again, rebuild", check(*model()))
    good &= report("a log that does not verify: nothing is replaced", check(*model(log_verifies=False)))
    sys.exit(0 if good else 1)
