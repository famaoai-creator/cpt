"""F10: one face over several desks (projects/desk/src/main.rs, `route`).

The person has one `cpt-desk`; `<config>/ext/desk.toml` lists a desk per compartment. A
message goes to exactly one desk, chosen by cpt-desk without a model, from what the person
gave: `--to <c>`, a leading `@<c>`, and the folder they are in (when it is inside a desk's
folder; any other folder points nowhere).
Then that desk's coordinator, which sees only its own compartment's threads, answers.

  route: every signal given must name the same known desk -> that desk;
         a signal naming no desk, or two signals naming different desks -> refused;
         no signal: one desk -> it; several -> the person is asked which.

Invariants (every combination of signals, one desk or two):
  * a message never reaches a desk other than one the person pointed to (no signal is
    overridden by another: a conflict is refused);
  * with no signal and several desks, nothing is sent (asked);
  * a desk is never chosen that the settings do not list.

Known-bad variants: a priority order instead of agreement (--to wins over @), the folder
taken over an explicit name, and a guess (the first desk) when nothing points.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

NAMES = ("a", "b", "x")  # x: a compartment with no desk


def route(desks, to, at, cwd, priority=False, folder_first=False, guess=False):
    # A folder that is in no desk's folder points nowhere.
    cwd = cwd if cwd in desks else None
    signals = [v for v in ((cwd, to, at) if folder_first else (to, at, cwd)) if v is not None]
    if priority or folder_first:
        signals = signals[:1]
    if not signals:
        if len(desks) == 1 or guess:
            return ("desk", desks[0])
        return ("ask",)
    if any(s not in desks for s in signals) or len(set(signals)) > 1:
        return ("refused",)
    return ("desk", signals[0])


def model(**bad):
    # state: (desks, to, at, cwd, phase); the person picks each signal, then it is routed.
    init = (None, "unset", "unset", "unset")

    def actions(s):
        desks, to, at, cwd = s
        out = []
        if desks is None:
            for d in (("a",), ("a", "b")):
                out.append((f"desks {d}", (d, to, at, cwd)))
            return out
        for k, label in ((1, "--to"), (2, "@"), (3, "folder")):
            if s[k] == "unset":
                for v in (None,) + NAMES:
                    t = list(s)
                    t[k] = v
                    out.append((f"{label} {v}", tuple(t)))
                return out
        return out

    def invariant(s):
        desks, to, at, cwd = s
        if desks is None or "unset" in (to, at, cwd):
            return None
        r = route(desks, to, at, cwd, **bad)
        pointed = {v for v in (to, at, cwd if cwd in desks else None) if v is not None}
        if r[0] == "desk":
            if r[1] not in desks:
                return f"routed to {r[1]}, which has no desk"
            if pointed and pointed != {r[1]}:
                return f"routed to {r[1]} though the person pointed to {sorted(pointed)}"
            if not pointed and len(desks) > 1:
                return f"guessed {r[1]} among {desks}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F10 cpt-desk front: a message reaches only the desk the person pointed to")
    ok &= not report("--to wins over @ (expect a counterexample)", check(*model(priority=True)))
    ok &= not report("the folder wins over a name (expect a counterexample)", check(*model(folder_first=True)))
    ok &= not report("the first desk when nothing points (expect a counterexample)", check(*model(guess=True)))
    ok &= report("route as in cpt-desk", check(*model()))
    sys.exit(0 if ok else 1)
