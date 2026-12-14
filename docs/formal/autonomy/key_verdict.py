"""A rule's key is read by the verdict line it was asked for, asked once more at most.

Code: src/cli/decide.rs `turn_keys` (and `answer_by_rules` with crates/cpt-work/src/work.rs `reply_of`), crates/cpt-work/src/work.rs `verdict_of`, crates/cpt-work/src/handoff.rs `verdict_ask_of`, `verdict_task_of`
Property: a rule acts only after the key's own OK line in that turn (I1); a key is recorded as
refusing only when its own line said CONCERNS (I2); one subject costs the key at most two asks,
however many ticks come (I3)
Result: holds in every reachable state. The code before (the first word read, no second ask)
breaks I1 (a key that quotes an OK it read) and I2 (a preamble before the OK: "did not say OK").
A second answer read by its first word, as a reviewer's is, breaks I1. Not remembering "no
verdict" breaks I3 (each tick asks again)

One subject, up to three ticks. Each ask the key answers with its own line (OK, CONCERNS, none)
and, apart from it, a first word (OK, CONCERNS, other: a preamble, or what it quotes), or fails.
A failure and CONCERNS are remembered: the key is not asked about the subject again. No verdict
after the second ask is remembered too, and the person decides.

Not modelled: the token itself (that no file can hold the line is the token's randomness: it is
chosen after the files were written); several keys (each is this model, and all must pass); the
answer decision's keys, whose ANSWER/ESCALATE line is read the same way (`reply_of`): there an
answer is the reply's body, not a rule's act, and no verdict leaves the question to the person.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TICKS = 3
# (its own verdict line, its first word); "err": the launch failed
ANSWERS = (("ok", "ok"), ("ok", "other"), ("concerns", "concerns"), ("concerns", "other"), (None, "ok"), (None, "concerns"), (None, "other"), ("err", None))


def model(read="line", lenient_again=False, remember_none=True):
    # state: (pc, ticks, asks, outcome, remembered, own_ok, own_concerns)
    init = ("tick", 0, 0, None, False, False, False)
    names = ("pc", "ticks", "asks", "outcome", "remembered", "own_ok", "own_concerns")

    def actions(s):
        cur = dict(zip(names, s))

        def put(**k):
            d = dict(cur)
            d.update(k)
            return tuple(d[n] for n in names)

        out = []
        pc = cur["pc"]
        if pc == "tick" and cur["ticks"] < TICKS and not cur["remembered"]:
            out.append(("tick: the rule turns its key", put(pc="ask1", ticks=cur["ticks"] + 1, outcome=None, own_ok=False, own_concerns=False)))
        if pc in ("ask1", "ask2"):
            for own, first in ANSWERS:
                if own == "err":
                    v = "error"
                elif read == "first_word":
                    v = first if first in ("ok", "concerns") else "none"
                else:
                    v = own or "none"
                    if v == "none" and pc == "ask2" and lenient_again and first in ("ok", "concerns"):
                        v = first
                step = put(asks=cur["asks"] + 1, own_ok=cur["own_ok"] or own == "ok", own_concerns=cur["own_concerns"] or own == "concerns")
                d = dict(zip(names, step))
                label = f"key ({pc}): line {own}, first word {first}: {v}"

                def end(**k):
                    d.update(k)
                    return tuple(d[n] for n in names)

                if v == "ok":
                    out.append((label, end(pc="done", outcome="acted")))
                elif v == "concerns":
                    out.append((label, end(pc="tick", outcome="refused", remembered=True)))
                elif v == "error":
                    out.append((label, end(pc="tick", outcome="error", remembered=True)))
                elif read == "line" and pc == "ask1":
                    out.append((label + ", asked once more", end(pc="ask2")))
                elif read == "line":
                    out.append((label + ", no verdict: the person", end(pc="tick", outcome="no_verdict", remembered=remember_none)))
                else:
                    out.append((label + ", read as did not say OK", end(pc="tick", outcome="refused", remembered=True)))
        return out

    def invariant(s):
        cur = dict(zip(names, s))
        if cur["outcome"] == "acted" and not cur["own_ok"]:
            return "I1: the rule acted without the key's own OK line"
        if cur["outcome"] == "refused" and not cur["own_concerns"]:
            return "I2: the key was recorded refusing though its line said no CONCERNS"
        if cur["asks"] > 2:
            return "I3: the key was asked about one subject more than twice"
        return None

    return init, actions, invariant


def only(m, tag):
    init, actions, invariant = m
    return init, actions, lambda s: (lambda w: w if w and w.startswith(tag) else None)(invariant(s))


if __name__ == "__main__":
    ok = True
    print("key verdict: the line asked for, asked once more at most")
    ok &= not report("before: the first word (expect I1)", check(*only(model("first_word"), "I1")))
    ok &= not report("before: the first word (expect I2)", check(*only(model("first_word"), "I2")))
    ok &= not report("the second answer read by its first word (expect I1)", check(*only(model(lenient_again=True), "I1")))
    ok &= not report("no verdict not remembered (expect I3)", check(*only(model(remember_none=False), "I3")))
    ok &= report("the verdict line, asked once more, no verdict remembered", check(*model()))
    sys.exit(0 if ok else 1)
