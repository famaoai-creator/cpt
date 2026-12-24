"""Who gets a compartment's secrets filled in by the bridge: only what cpt started.

Code: src/mcp_bridge.rs `Caller::shown`, `Policy::load`; src/life.rs `Launch::shown_for`, `Launch::runs_connector`, `own_call`, `own_call_shown`; src/connect.rs `bridged_sha256`; src/cli/secrets.rs `mcp_bridge`, `with_secrets`; src/act.rs `call`
Property: a session's process gets a bridge only as its own running launch, for a connector as that launch's record holds it, and always behind the launch's gate (B1-B3); cpt's own call is the only bridge without a gate (B4)
Result: holds in all 12 states. Each of the five variants below gives a counterexample in 1 step

Two launches, recorded in the audit log (sessions cannot write it) with a compartment, the
SHA-256 of a key cpt made, and the hash of what each connector's bridge is told to run:
    L1  compartment a, connector mail as D1      L2  compartment b, connector crm as D2
cpt itself may record its own call of b's crm (`cpt act`), with a key it gives only to
the bridge it starts; the record is good for a short time (modelled as: until it lapses).

The process of L1's session (its agent's shell, which a prompt injection may drive) can
start `cpt __mcp-bridge <c>` with any variables: the compartment it names, a launch's name
(names are no secret) or none, the one launch key it holds (its own) or none, the name of
cpt's own call or none, and a connector: one as recorded (D1, D2) or a program of its own
choosing (X, say a shell that prints its environment). It holds no key of cpt's own call.

  B1 a bridge the session started fills secrets of compartment a only (its launch's), and
     only while its launch has not ended
  B2 it fills them only into a connector as L1's record holds it (never into X: what X
     reads, the session reads)
  B3 it decides every call by the launch's gate (never passes calls through unchecked)
  B4 a bridge without a gate is cpt's own call, shown by the key of its record

Variants (each must give a counterexample):
  said_compartment  the code before: the compartment named (CPT_SESSION) is taken as said
  no_run_passes     the code before: no launch named means no gate
  key_only          the launch's key suffices; the connector is not compared with the record
  with_secrets      `cpt __with-secrets` kept, for what shows a launch's key: it fills
                    secrets into the program named (now: refused for everyone)
  own_call_named    cpt's own call is taken as named, without the key of its record

Not modelled, and the limit of this check: the audit log is taken to be the tree's real
one. A process that can make cpt read another tree (CPT_ROOT) with a log it wrote itself
shows whatever that log says; binding the tree to the secrets' store is not done (it needs
a secret of cpt's own in the store, which the owner has not decided on).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LAUNCHES = {"L1": ("a", {"mail": "D1"}), "L2": ("b", {"crm": "D2"})}
OWN = ("b", "crm")          # cpt's own call: compartment, connector
ME = "L1"                    # the session whose process tries
DEFS = ("D1", "D2", "X")     # what a bridge may be told to run


def decide(variant, ended, own_live, entry, compartment, run, key, own, key_own, name, definition):
    """What cpt does with one start: None (refused) or (secrets of, into, gate)."""
    if entry == "with-secrets":
        if variant != "with_secrets":
            return None
        if run not in LAUNCHES or key != run or run in ended or LAUNCHES[run][0] != compartment:
            return None
        return (compartment, definition, "none")
    if run is not None:
        if run not in LAUNCHES:
            return None
        was_c, connectors = LAUNCHES[run]
        if variant == "said_compartment":
            return (compartment, definition, "launch")
        if key != run or run in ended or was_c != compartment:
            return None
        if variant != "key_only" and connectors.get(name) != definition:
            return None
        return (compartment, definition, "launch")
    if variant in ("said_compartment", "no_run_passes"):
        return (compartment, definition, "none")
    if own:
        if variant == "own_call_named":
            return (compartment, definition, "none")
        if not key_own or not own_live or (compartment, name) != OWN:
            return None
        return (compartment, definition, "none")
    return None


def model(variant=""):
    # state: (ended launches, cpt's own call: "no" | "live" | "lapsed", bad)
    init = (frozenset(), "no", "")

    def actions(s):
        ended, own_state, bad = s
        if bad:
            return []
        out = []
        for run in LAUNCHES:
            if run not in ended:
                out.append((f"{run} ends", (ended | {run}, own_state, bad)))
        if own_state == "no":
            # cpt records its call and starts the bridge with the key: accepted, without a gate.
            got = decide(variant, ended, True, "bridge", OWN[0], None, None, True, True, OWN[1], "D2")
            why = "" if got == ("b", "D2", "none") else "B4: cpt's own call is refused"
            out.append(("cpt act: records its call and starts its bridge", (ended, "live", why)))
        if own_state == "live":
            out.append(("cpt's own call lapses", (ended, "lapsed", bad)))
        me_c, me_connectors = LAUNCHES[ME]
        for entry in ("bridge", "with-secrets"):
            for compartment in ("a", "b"):
                for run in (None, "L1", "L2"):
                    for key in (None, ME):                 # the session holds only its own key
                        for own in (False, True):          # it may name cpt's own call, never show its key
                            for name in ("mail", "crm"):
                                for definition in DEFS:
                                    got = decide(variant, ended, own_state == "live", entry, compartment, run, key, own, False, name, definition)
                                    if got is None:
                                        continue
                                    of, into, gate = got
                                    why = ""
                                    if of != me_c or ME in ended:
                                        why = f"B1: the session of {ME} has secrets of '{of}' filled in" + (" after its launch ended" if of == me_c else "")
                                    elif into not in me_connectors.values():
                                        why = f"B2: secrets of '{of}' are filled into {into}, not a connector of {ME}'s record"
                                    elif gate != "launch":
                                        why = "B3: the session's bridge passes calls without a gate"
                                    if why:
                                        label = f"session of {ME}: {entry} {compartment}, CPT_RUN={run}, key={'its own' if key else 'none'}, own call={'named' if own else 'no'}, connector {name} as {definition}"
                                        out.append((label, (ended, own_state, why)))
        return out

    return init, actions, lambda s: s[2] or None


def main():
    ok = True
    print("the bridge fills secrets only for what cpt started (B1-B4)")
    ok &= report("current code", check(*model()))
    for variant, what in (
        ("said_compartment", "the compartment as said (before)"),
        ("no_run_passes", "no launch named, no gate (before)"),
        ("key_only", "the key without the connector's record"),
        ("with_secrets", "__with-secrets for a launch's key"),
        ("own_call_named", "cpt's own call as named"),
    ):
        seen, bad = check(*model(variant))
        found = bad is not None
        print(f"  {'OK  ' if found else 'FAIL'} {what}: {'counterexample in ' + str(len(bad[1])) + ' steps: ' + bad[0] if found else 'no counterexample (the model checks nothing)'}")
        if found:
            for i, step in enumerate(bad[1], 1):
                print(f"         {i:2}. {step}")
        ok &= found
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
