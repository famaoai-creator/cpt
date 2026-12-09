"""S4: secret values taken out of what the bridge tells the agent (src/mcp_bridge.rs redact,
used by Out::answer and Out::fail).

A connector's secrets are held by the bridge; texts it gives the agent (refusals, errors)
go through `redact(text, secrets)` first. The agent must not get any part of a secret value
that the text held: every character of the text that lies inside an occurrence of a secret
(of 4 characters or more: shorter ones are not taken out, by design) is gone.

The model runs the redaction a step at a time with explore.py: the first step chooses the
text and the secrets (every text of up to 6 characters over {a, b}, every ordered pair of
secrets of 4 or 5 characters), each further step is one `replace` (old) or the whole
covering pass (fixed). Every character keeps where it came from, so the invariant is stated
on provenance, not by comparing with the fixed code:
  no character of the output came from a position of the text covered by a secret.
Old code: `for v in secrets { out = out.replace(v, "***") }`. Once one secret is replaced,
the rest of an overlapping or longer one no longer matches and stays.
"""
import sys
import os
from itertools import product
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

ALPHA = "ab"
TEXTS = [""] + ["".join(p) for n in range(1, 7) for p in product(ALPHA, repeat=n)]
SECRETS = ["".join(p) for n in (4, 5) for p in product(ALPHA, repeat=n)]
MARK = (("*", None),) * 3


def covered(text, secrets):
    c = set()
    for v in secrets:
        if len(v) >= 4:
            for i in range(len(text) - len(v) + 1):
                if text.startswith(v, i):
                    c.update(range(i, i + len(v)))
    return c


def replace(seq, v):
    """str::replace on characters with provenance: non-overlapping, left to right."""
    out, i = [], 0
    chars = "".join(ch for ch, _ in seq)
    while i < len(seq):
        if chars.startswith(v, i):
            out.extend(MARK)
            i += len(v)
        else:
            out.append(seq[i])
            i += 1
    return tuple(out)


def cover_pass(seq, secrets):
    """The fixed redact: every position inside any occurrence (overlapping too) is covered;
    each run of covered positions becomes one ***."""
    chars = "".join(ch for ch, _ in seq)
    c = covered(chars, secrets)
    out, i = [], 0
    while i < len(seq):
        if i in c:
            out.extend(MARK)
            while i in c:
                i += 1
        else:
            out.append(seq[i])
            i += 1
    return tuple(out)


def model(fixed):
    # state: "start", or (text, secrets, step, seq)
    def actions(s):
        if s == "start":
            return [(f"text {t!r}, secrets {a!r}, {b!r}", (t, (a, b), 0, tuple((ch, i) for i, ch in enumerate(t))))
                    for t in TEXTS for a in SECRETS for b in SECRETS if a != b]
        text, secrets, step, seq = s
        if fixed:
            return [("cover every occurrence", (text, secrets, 2, cover_pass(seq, secrets)))] if step == 0 else []
        if step < len(secrets):
            v = secrets[step]
            return [(f"replace {v!r}", (text, secrets, step + 1, replace(seq, v)))]
        return []

    def invariant(s):
        if s == "start":
            return None
        text, secrets, step, seq = s
        if step < len(secrets):  # judged when redact returns (old: after the last replace)
            return None
        c = covered(text, secrets)
        leaked = [text[i] + f"@{i}" for _, i in seq if i is not None and i in c]
        out = "".join(ch for ch, _ in seq)
        return f"output {out!r} keeps {leaked} of a secret" if leaked else None

    return "start", actions, invariant


if __name__ == "__main__":
    ok = True
    print("S4 no part of a secret in the bridge's texts to the agent")
    ok &= not report("before the fix: replace each secret in turn (expect a counterexample)", check(*model(fixed=False)))
    ok &= report("with the fix: cover every occurrence, then replace", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
