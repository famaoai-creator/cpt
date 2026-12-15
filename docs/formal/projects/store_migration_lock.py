"""Concurrent migrations of one store database (src/store.rs, `Sqlite::migrate`).

Code: src/store.rs Sqlite::migrate
Property: Concurrent identical migrations apply each step once without duplicate objects.
Result: 43 reachable states with the lock, a four-action counterexample without it.

A migration first reads `cpt_migrations`, then applies each step whose version is not in
that reading. One step's SQL and its row in `cpt_migrations` commit in one transaction, so
the two are one action here. Several programs (the two desk panels, for example) may start
together against the same database.

Without a lock around the whole migration, both read the table as empty; the first commits
`CREATE TABLE threads`, and the second — still working from its empty reading — tries the
same CREATE TABLE and fails even though the migration is exactly the same. The implementation
therefore holds one file lock per database for the whole migration. The steps themselves
still commit one at a time.

Invariant: the same migrations, started together, do not fail as duplicate objects; one
applies them and the others read them as applied. The known-bad variant removes the whole
migration lock while keeping each individual step atomic.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PROCS = ("P1", "P2", "P3")
STEPS = (1, 2)  # migration versions; bit 1 << (version - 1) is its object/record


def bit(version):
    return 1 << (version - 1)


def model(whole_migration_lock=True):
    # (applied migrations, created objects, lock holder, process pc, the migrations each read)
    init = (0, 0, None, tuple("start" for _ in PROCS), tuple(0 for _ in PROCS))

    def actions(s):
        applied, objects, lock, pcs, snapshots = s
        out = []
        for k, p in enumerate(PROCS):
            pc = pcs[k]

            def go(new_pc, label, applied2=applied, objects2=objects, lock2=lock, snapshot=snapshots[k]):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                snapshots2 = snapshots[:k] + (snapshot,) + snapshots[k + 1:]
                out.append((f"{p}: {label}", (applied2, objects2, lock2, pcs2, snapshots2)))

            if pc == "start":
                if whole_migration_lock and lock is not None:
                    continue
                lock2 = k if whole_migration_lock else lock
                go("s1", f"reads cpt_migrations as {applied:02b}", lock2=lock2, snapshot=applied)
                continue
            if not pc.startswith("s"):
                continue
            i = int(pc[1:]) - 1
            version = STEPS[i]
            mask = bit(version)
            last = i == len(STEPS) - 1
            next_pc = "done" if last else f"s{version + 1}"
            release = None if (last and whole_migration_lock) else lock
            if snapshots[k] & mask:
                go(next_pc, f"migration {version} is already in its reading", lock2=release)
            elif objects & mask:
                go("failed", f"migration {version}: its object already exists", lock2=None if whole_migration_lock else lock)
            else:
                go(
                    next_pc,
                    f"applies migration {version} and records it in one transaction",
                    applied2=applied | mask,
                    objects2=objects | mask,
                    lock2=release,
                )
        return out

    def invariant(s):
        _, _, _, pcs, _ = s
        failed = [p for k, p in enumerate(PROCS) if pcs[k] == "failed"]
        return f"the same migration failed as a duplicate object for {failed}" if failed else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("Store migrations: the same migrations may start together")
    ok &= not report("no whole-migration lock (expect a counterexample)", check(*model(whole_migration_lock=False)))
    ok &= report("one file lock per database for the whole migration", check(*model()))
    sys.exit(0 if ok else 1)
