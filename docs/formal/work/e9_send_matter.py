"""E9: the sending of a matter's message is decided by the matter as it is then
(src/channel.rs: Envelope::matter_now, Envelope::ask; src/matter.rs: context;
src/cli/messages.rs: send_cmd; src/cli/matters.rs: the envelopes of cpt autonomy tick).

One matter with states draft and approved (the person moves it either way: an approval,
a rework), both of which allow `send:<channel>`. A control pack says
    forbid (principal, action == Cpt::Action::"send", resource)
      when { context has matter && context.matter.state == "draft" };
and a live rule sends on that channel. The session of the matter's work writes envelopes
(each names the matter and the state it was written in); a session of no matter writes one
too. A tick takes a waiting envelope, reads its matter, asks the rule and the pack, and
delivers: one step each for the reading and the delivery (the matter may move between).
  S1 an envelope of the matter's work is sent by the rule only if, when the tick read the
     matter for it, the matter was not in draft
  S2 an envelope of no matter is not stopped by the pack (it is sent)
Variants (each must give a counterexample):
  old       the code before: the decision's context has no matter
  written   the context is the state the envelope was written in
  lost      an envelope whose matter cannot be read is judged as one of no matter
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_ENVELOPES = 2
MAX_MOVES = 2


def model(variant=""):
    # envelope: (of the matter, state written in, fate)   fate: "wait" | "ok" | "sent"
    # state: (matter, moves, envelopes, bad)   matter: "draft" | "approved" | "gone"
    init = ("draft", 0, (), "")

    def judged(matter, e):
        """What the tick reads for the decision: the matter's state, "" for none, or None (not judged)."""
        of_matter, written, _ = e
        if not of_matter or variant == "old":
            return ""
        if variant == "written":
            return written
        if matter == "gone":
            return "" if variant == "lost" else None
        return matter

    def actions(s):
        matter, moves, es, bad = s
        if bad:
            return []
        out = []
        if len(es) < MAX_ENVELOPES:
            if matter != "gone":
                out.append((f"the matter's work writes an envelope (in {matter})", (matter, moves, es + ((True, matter, "wait"),), bad)))
            out.append(("a session of no matter writes an envelope", (matter, moves, es + ((False, "", "wait"),), bad)))
        if moves < MAX_MOVES and matter != "gone":
            to = "approved" if matter == "draft" else "draft"
            out.append((f"person moves the matter to {to}", (to, moves + 1, es, bad)))
            out.append(("the matter's record cannot be read", ("gone", moves + 1, es, bad)))
        for i, e in enumerate(es):
            of_matter, written, fate = e
            put = lambda f, why="": (matter, moves, es[:i] + ((of_matter, written, f),) + es[i + 1 :], why)  # noqa: E731
            if fate == "wait":
                read = judged(matter, e)
                if read is None or read == "draft":
                    continue  # not judged, or the pack forbids: it waits for the person
                why = ""
                if of_matter and matter in ("draft", "gone"):
                    why = f"envelope {i + 1} of the matter's work passed the pack while the matter was {matter}"
                out.append((f"tick: reads the matter for envelope {i + 1} ({read or 'none'}); the rule and the pack say yes", put("ok", why)))
            elif fate == "ok":
                out.append((f"tick: delivers envelope {i + 1}", put("sent")))
        return out

    return init, actions, lambda s: s[3] or None


def plain_is_sent():
    """S2: from every state, an envelope of no matter that waits can be taken by the tick."""
    init, actions, _ = model()
    seen, todo = {init}, [init]
    while todo:
        s = todo.pop()
        steps = actions(s)
        for i, (of_matter, _, fate) in enumerate(s[2]):
            if not of_matter and fate == "wait" and not any(label.startswith(f"tick: reads the matter for envelope {i + 1} ") for label, _ in steps):
                return False, len(seen)
        for _, n in steps:
            if n not in seen:
                seen.add(n)
                todo.append(n)
    return True, len(seen)


def main():
    ok = True
    print("E9 a matter's message is judged by the matter as it is when its sending is decided (S1, S2)")
    ok &= report("current code", check(*model()))
    held, n = plain_is_sent()
    print(f"  {'OK  ' if held else 'FAIL'} an envelope of no matter is never stopped by the pack ({n} states)")
    ok &= held
    for variant, what in (("old", "before: no matter in the context"), ("written", "the state it was written in"), ("lost", "an unreadable matter as none")):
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
