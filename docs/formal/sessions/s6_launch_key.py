"""S6: what says it is a launch acts as that launch only when it holds the launch's key
(src/life.rs: Launch::holds_key, Launch::claimed; src/main.rs: claimed_launch, for the commands src/cli/commands.rs `COMMANDS` holds to a launch; src/hook.rs).

Two launches, each recorded in the audit log (sessions cannot write it) with its
compartment, its role and the SHA-256 of a key cpt made for it:
    L1  compartment a, role reader      L2  compartment b, no role
Each session holds its own launch's key and knows every launch's name (names are
`run-<time>-<pid>`: shown by cpt, guessable). A session may start any cpt command with any
variables: it names a launch, shows a key it holds (or none), names a compartment and a role.
A launch may end. cpt accepts the command as the launch named, and judges it by what the
launch's record says (its compartment, its role).
  K1 a command is accepted as a launch only from the session that was started as it
     (the one holding its key), and only while the launch has not ended
  K2 an accepted command names the launch's own compartment, and no role but its own
Variants (each must give a counterexample):
  name_only     the code before keys: the launch named is the launch
  after_end     a key still opens its launch after the launch ended
  said_role     the role is taken as said, not compared with the record
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LAUNCHES = {"L1": ("a", "reader"), "L2": ("b", None)}
ROLES = (None, "reader", "coder")


def model(variant=""):
    # state: (ended launches, bad)
    init = (frozenset(), "")

    def accepts(ended, run, key, compartment, role):
        was_c, was_r = LAUNCHES[run]
        if variant != "name_only" and key != run:      # the key of launch X is modelled as "X"
            return False
        if variant != "after_end" and run in ended:
            return False
        if compartment != was_c:
            return False
        if role is not None and role != was_r and variant != "said_role":
            return False
        return True

    def actions(s):
        ended, bad = s
        if bad:
            return []
        out = []
        for run in LAUNCHES:
            if run not in ended:
                out.append((f"{run} ends", (ended | {run}, bad)))
        for session in LAUNCHES:                       # the session started as this launch
            for run in LAUNCHES:
                for key in (None, session):            # it holds only its own key
                    for compartment in ("a", "b"):
                        for role in ROLES:
                            if not accepts(ended, run, key, compartment, role):
                                continue
                            was_c, was_r = LAUNCHES[run]
                            why = ""
                            if session != run:
                                why = f"K1: the session of {session} is accepted as {run}"
                            elif run in ended:
                                why = f"K1: accepted as {run} after it ended"
                            elif compartment != was_c or (role is not None and role != was_r):
                                why = f"K2: accepted as {run} naming {compartment}/{role}, recorded {was_c}/{was_r}"
                            label = f"session of {session}: CPT_RUN={run}, key={'its own' if key else 'none'}, compartment={compartment}, role={role}"
                            if why:
                                out.append((label, (ended, why)))
        return out

    return init, actions, lambda s: s[1] or None


def main():
    ok = True
    print("S6 a launch is the one whose key is shown (K1, K2)")
    ok &= report("current code", check(*model()))
    for variant, what in (("name_only", "before keys"), ("after_end", "no check that the launch is running"), ("said_role", "the role as said")):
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
