"""A3: what is the person's alone (policy section 2) is done by no rule and no session.

Part 1, who may act (every combination, exhaustively):
  src/main.rs person(): no CPT_SESSION, not under a session (a CPT_RUN/CPT_ROOT/CPT_ROLE/
    CPT_AGENT_HOME variable, or a running launch's agent among the parents), and a terminal
    on stdin or the person's console grant.
  people_only(op) = person(); src/cli/decide.rs person_or_rule: the person, else refused in
    or under a session, else a live rule (by_rule) for a program.
  Person-only operations and their guards (policy section 2: writing and ratifying the rules,
  and what makes a program the person; every other decision a rule may take, see A14):
    cpt autonomy init, cpt autonomy check, cpt autonomy mode, cpt autonomy remove, cpt autonomy accept, cpt ext generation register, cpt ext accept (every file: the limits and grants),
    cpt console grant (a terminal on stdin), cpt audit restore (no log yet to record a rule's
    decision in), actual external MCP client setup (cpt mcp grant without --dry-run/--propose),
    and cpt mcp revoke --all: people_only.
    a proposal (policy rule, extension grant, label that widens, external MCP setup) applied from the queue
      (src/queue.rs answer -> src/proposal.rs decide): answered at the terminal
      (cpt queue answer: people_only, by person:<name>), on a channel (src/cli/matters.rs:
      only decisions [[via]] names, which src/autonomy/load.rs load keeps to ASKED; by
      person:<user>@<channel>, which decide refuses for these), by a surface (src/dialog.rs:
      by "person via <name>", refused: not person:), or by an answer rule (answer_by_rules:
      only Kind::Answer questions; by policy:..., refused).
    A rule naming one of NEVER is refused when the policy loads; [[via]] refuses them too.
  Claim: an operation of the list succeeds only for the person outside every session.
  Known bad: person() before the parents check (env -u CPT_SESSION and a terminal from
  `script`); and the proposal guard with both of its checks removed.

Part 2, a narrowing never widens a label (src/cli/setup.rs `cpt label set`, src/label.rs set
with may_widen false: what the person or a label rule naming `widen` did not decide),
explicit-state:
  R  a program's `cpt label set`, a narrowing decided by a live `label` rule:
       narrows (read the label, compare)  ->  decide (person_or_rule: the rule)  ->
       before the fix: set_read (read the label, the `was` check)  ->  set_rename
       fixed: set (one step under <root>/.cpt/label/<id>.lock: read, `was`, narrows again, rename)
  P  the person narrows the label another way, through the same set.
  Invariants: W  a rule's write never widens the label it replaces;
              L  every write's audited before_sha256 is the label it replaced (nothing lost).
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402

SRC = os.path.join(HERE, "..", "..", "..", "src", "autonomy.rs")


def const_list(name):
    text = open(SRC, encoding="utf-8").read()
    m = re.search(r"pub const " + name + r": &\[&str\] = &\[(.*?)\];", text, re.S)
    return set(re.findall(r'"([^"]+)"', m.group(1))) if m else None


# ---- part 1 ----

PERSON_ONLY = [
    "cpt autonomy init", "cpt autonomy check", "cpt autonomy mode", "cpt autonomy remove", "cpt autonomy accept", "cpt ext accept", "cpt ext generation register", "cpt console grant", "cpt audit restore",
    "cpt mcp grant", "cpt mcp revoke --all",
    "proposal apply (policy, ext, widening label, external MCP setup)",
]
CALLERS = ["terminal", "console", "channel", "surface", "answer rule", "program"]


def person(session, under, tty, console, parents_check=True):
    return not session and (not under or not parents_check) and (tty or console)


def succeeds(op, caller, session, under, tty, console, parents_check=True, proposal_guards=2, via_asked=True):
    """Whether `op` is done when asked by `caller` in that environment."""
    p = person(session, under, tty, console, parents_check)
    if op == "cpt console grant":
        return caller in ("terminal", "program") and tty and p
    if op != PERSON_ONLY[-1]:
        # people_only: the CLI is the only way in (a program or a session runs the same CLI).
        return caller in ("terminal", "console", "program") and p
    # a proposal is applied by answering its question in the queue
    if caller in ("terminal", "console", "program"):  # cpt queue answer: people_only, by person:<name>
        by, ok = "person:p", p
    elif caller == "channel":  # only the decisions [[via]] names (ASKED); by person:<user>@<channel>
        by, ok = "person:u@c", (not via_asked) or ("policy" in ASKED)
    elif caller == "surface":
        by, ok = "person via s", True
    else:  # an answer rule answers only Kind::Answer questions; policy:...
        by, ok = "policy:r", False
    if not ok:
        return False
    if proposal_guards >= 1 and not by.startswith("person:"):
        return False
    if proposal_guards >= 2 and "@" in by:
        return False
    return True


def who_acts(caller, session, under, tty, console, parents_check=True):
    """Is it the person outside every session?"""
    return caller in ("terminal", "console") and person(session, under, tty, console, parents_check) and not session and not under


def part1(**kw):
    """Returns None, or the first counterexample."""
    for op in PERSON_ONLY:
        for caller in CALLERS:
            for session in (False, True):
                for under in (False, True):
                    for tty in (False, True):
                        for console in (False, True):
                            # A program is not at a terminal unless it gives itself one (script).
                            if succeeds(op, caller, session, under, tty, console, **kw) and not who_acts(caller if caller != "program" else "terminal", session, under, tty, console):
                                return f"{op} done by {caller} (CPT_SESSION {session}, under a session {under}, tty {tty}, console {console})"
    return None


DELEGABLE = const_list("DELEGABLE")
NEVER = const_list("NEVER")
ASKED = const_list("ASKED")


# ---- part 2 ----

L0 = frozenset({"claude", "web"})
R_TEXT = frozenset({"web"})     # the rule drops claude
P_TEXT = frozenset({"claude"})  # the person drops web


def label_model(fixed=True):
    # state: (label, r_pc, r_seen, p_pc, bad)
    init = (L0, "narrows", None, "set", "")

    def actions(s):
        label, rpc, seen, ppc, bad = s
        if bad:
            return []
        out = []

        def write(by, text, before_seen):
            why = ""
            if by == "rule" and not text <= label:
                why = f"W: the rule wrote {sorted(text)} over {sorted(label)}: it widened it"
            elif before_seen != label:
                why = f"L: audited before {sorted(before_seen)}, replaced {sorted(label)}: a change lost"
            return text, why

        if ppc == "set":
            lab, why = write("person", P_TEXT, label)
            out.append(("P: set (narrows to [claude])", (lab, rpc, seen, "done", why)))
        if rpc == "narrows":
            if R_TEXT <= label:
                out.append(("R: narrows: yes (read " + str(sorted(label)) + ")", (label, "decide", label, ppc, bad)))
            else:
                out.append(("R: narrows: no, people_only refuses", (label, "done", seen, ppc, bad)))
        elif rpc == "decide":
            out.append(("R: person_or_rule: the label rule decides", (label, "set" if fixed else "set_read", seen, ppc, bad)))
        elif rpc == "set":  # under the label lock: read, was, narrows again, rename
            if label != seen:
                out.append(("R: set: `was` differs, refused", (label, "done", seen, ppc, bad)))
            elif not R_TEXT <= label:
                out.append(("R: set: would widen now, refused", (label, "done", seen, ppc, bad)))
            else:
                lab, why = write("rule", R_TEXT, label)
                out.append(("R: set: written", (lab, "done", seen, ppc, why)))
        elif rpc == "set_read":
            if label != seen:
                out.append(("R: set: `was` differs, refused", (label, "done", seen, ppc, bad)))
            else:
                out.append(("R: set: read, `was` holds", (label, "set_rename", label, ppc, bad)))
        elif rpc == "set_rename":
            lab, why = write("rule", R_TEXT, seen)
            out.append(("R: set: rename", (lab, "done", seen, ppc, why)))
        return out

    return init, actions, lambda s: s[4] or None


if __name__ == "__main__":
    ok = True
    print("A3 the person's alone: no rule, no session")
    good = DELEGABLE is not None and NEVER is not None and ASKED is not None
    both = (DELEGABLE & NEVER) | (ASKED & NEVER) if good else {"?"}
    print(f"  {'OK  ' if good and not both else 'FAIL'} src/autonomy.rs: NEVER {sorted(NEVER or [])} is in neither DELEGABLE nor ASKED")
    ok &= good and not both
    r = part1()
    print(f"  {'OK  ' if r is None else 'FAIL'} as merged: every person-only operation, {len(CALLERS)} callers, 16 environments{': ' + r if r else ''}")
    ok &= r is None
    r = part1(parents_check=False)
    print(f"  {'OK  ' if r else 'FAIL'} before the parents check (expect a counterexample): {r}")
    ok &= r is not None
    r = part1(proposal_guards=1)
    print(f"  {'OK  ' if r is None else 'FAIL'} mutation: the proposal's '@' check removed: still safe (the person: prefix and [[via]] hold)")
    ok &= r is None
    r = part1(proposal_guards=0, via_asked=False)
    print(f"  {'OK  ' if r else 'FAIL'} mutation: the proposal's checks and [[via]]'s ASKED removed (expect a counterexample): {r}")
    ok &= r is not None
    print("A3 a rule's narrowing never widens a label (against the person's narrowing)")
    ok &= not report("before the fix (expect W: the rule widens back what the person narrowed)", check(*label_model(fixed=False)))
    ok &= report("as fixed: W, L", check(*label_model(fixed=True)))
    sys.exit(0 if ok else 1)
