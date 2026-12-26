"""Applying a previewed connector setup: connections.toml first, then the label, each pinned.

Code: src/cli/connectors/setup.rs `execute` (the `--apply` branch), with src/ext.rs
  `config_merge` (`if_sha256`, under `config_lock`) and src/label.rs `edit` (`was`)
Property: a grant is written only while connections.toml says exactly what the preview
  showed (S1); neither file is written unless it is as the preview read it (S2); of two
  appliers of one plan that changes something, at most one applies (S3)
Result: holds in all 1254 reachable states (4 previews). Variants that write the label first,
  do not compare connections.toml again under its lock, merge without `if_sha256`, or edit
  the label without `was` give counterexamples (2 to 4 steps)


One connector name. connections.toml is (definition, other): the definition of the name is
absent, `d` (what the detected server gives) or `x` (another definition); `other` stands for
the rest of the file. The label is (granted, other) in the same way. A sha256 is the
content, so equal content compares equal, as in the code.

Two appliers hold the same preview. Each, as `execute` does:
  check   read both files, compute the plan again, refuse unless it is the pinned one
  merge   under the config lock: refuse unless connections.toml is as read (`if_sha256`),
          then add the definition (only when the preview had none: the fragment)
  grant   under the config lock: refuse unless connections.toml is the previewed result,
          then, under the label's lock, refuse unless the label is as read (`was`), and
          add the grant
Meanwhile another writer changes either file through cpt (`cpt config put`,
`cpt label edit`), each a step under the same locks: it may replace or remove the
definition, and change the rest of either file. It does not grant the name: the grant is
the appliers' to write, so every grant seen comes from them.

The locks make `merge` and `grant` one step each; that a lock makes read-check-write
atomic is c3_label_narrow.py's, and the merge itself is config_merge.py's.

A partial result is reachable and meant: the definition written and the grant refused (the
label changed in between). A definition without a grant gives a compartment nothing; the
same selection previewed again offers the grant alone. The reverse (a grant with no
definition) is what S1 excludes.

Limits: a person editing a file by hand takes no lock and is not modeled (cpt cannot
stop that; the label is checked again when it is read). Removal (`remove`) writes the label
only, so it is the `grant` step alone with the roles of granted and not granted swapped.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

EDITS = 2  # how many changes the other writer makes


def model(label_first=False, compare_again=True, if_sha256=True, label_was=True, start=((None, 0), (False, 0))):
    pin_conn, pin_label = start
    fragment = pin_conn[0] is None
    desired = ("d", pin_conn[1]) if fragment else pin_conn
    wants_grant = not pin_label[0]
    changes = fragment or wants_grant
    # state: (conn, label, (pc of A, pc of B), edits left, violation)
    init = (pin_conn, pin_label, ("new", "new"), EDITS, None)
    order = ["check", "grant", "merge", "done"] if label_first else ["check", "merge", "grant", "done"]

    def step(conn, label, pc):
        """One step of an applier at `pc`: (conn, label, next pc, violation)."""
        if pc == "check":
            if (conn, label) != (pin_conn, pin_label):
                return conn, label, "refused", None
            return conn, label, order[1], None
        after = order[order.index(pc) + 1]
        if pc == "merge":
            if not fragment:
                return conn, label, after, None
            if if_sha256 and conn != pin_conn:
                return conn, label, "refused", None
            if conn[0] is not None:
                # Add-only: nothing merges into a definition that is there (`written` is false).
                return conn, label, "refused", None
            bad = None if conn == pin_conn else "S2 broken: connections.toml written though it changed since the preview"
            return ("d", conn[1]), label, after, bad
        # grant
        if not wants_grant:
            return conn, label, after, None
        if compare_again and not label_first and conn != desired:
            return conn, label, "refused", None
        if label_was and label != pin_label:
            return conn, label, "refused", None
        bad = None
        if conn != desired:
            bad = f"S1 broken: granted while connections.toml says {conn}, not the previewed {desired}"
        elif label != pin_label:
            bad = "S2 broken: label written though it changed since the preview"
        return conn, (True, label[1]), after, bad

    def actions(s):
        conn, label, pcs, edits, bad = s
        out = []
        for i, who in enumerate("AB"):
            pc = pcs[i]
            if pc == "new":
                pc = "check"
            if pc in ("done", "refused"):
                continue
            c2, l2, nxt, why = step(conn, label, pc)
            p2 = tuple(nxt if j == i else p for j, p in enumerate(pcs))
            out.append((f"{who}: {pc} -> {nxt}", (c2, l2, p2, edits, bad or why)))
        if edits:
            for d in (None, "d", "x"):
                if d != conn[0]:
                    out.append((f"other: the definition becomes {d}", ((d, conn[1]), label, pcs, edits - 1, bad)))
            out.append(("other: the rest of connections.toml changes", ((conn[0], 1 - conn[1]), label, pcs, edits - 1, bad)))
            out.append(("other: the rest of the label changes", (conn, (label[0], 1 - label[1]), pcs, edits - 1, bad)))
        return out

    def invariant(s):
        _, _, pcs, _, bad = s
        if bad:
            return bad
        if changes and pcs == ("done", "done"):
            return "S3 broken: both appliers of one plan applied"
        return None

    return init, actions, invariant


def main():
    ok = True
    seen = 0
    # The preview had no definition and no grant; a definition and no grant; both (nothing to do).
    starts = [((None, 0), (False, 0)), (("d", 0), (False, 0)), (("x", 0), (False, 0)), (("d", 0), (True, 0))]
    for start in starts:
        n, bad = check(*model(start=start))
        seen += n
        if bad:
            ok = report(f"as implemented, from {start}", (n, bad)) and ok
    ok = report("connector setup apply: as implemented (4 previews)", (seen, None)) and ok
    broken = [
        ("the label is written first", dict(label_first=True), starts[0]),
        ("connections.toml is not compared again under its lock", dict(compare_again=False), starts[0]),
        ("the merge does not pin connections.toml (no if_sha256)", dict(if_sha256=False), starts[0]),
        ("the label edit does not pin the label (no was)", dict(label_was=False), starts[1]),
    ]
    for name, variant, start in broken:
        n, bad = check(*model(start=start, **variant))
        if bad is None:
            print(f"  FAIL broken: {name}: no counterexample in {n} states (the model does not see the property)")
            ok = False
        else:
            why, trace = bad
            print(f"  OK   broken: {name}: counterexample found ({why}; {len(trace)} steps)")
    return ok


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
