"""C5: cpt's own filter fails closed on the compartment's secrets (src/filter.rs `builtin`,
`weigh`, src/secrets.rs `list`, `read`).

At the stages where words leave or are kept (act, send, promote, fact), the builtin filter
looks for the values of the compartment's stored secrets in the content. Every case of the
store is enumerated (an explicit-state check of one decision, no concurrency):

* listing: none stored, listed, or the listing cannot be read;
* the store this process uses: the one the secret was stored in, or another (a scheduled
  job without CPT_SECRET_BACKEND / CPT_FILE_SECRETS, or Linux without the opt-in);
* the value: readable, gone (listed but removed), or not readable now (a locked keychain,
  a broken file);
* the content: holds the value or not.

Invariant: at those stages, content that holds a stored secret's value is never let
through: the verdict is refuse, or hold when the value cannot be read (a person decides).
Not vacuous: content without a secret, with the store readable, passes.

Before: the store was `Store::host()` and each value `get()`, every error skipped
(`unwrap_or_default`, `if let Ok`), so an unreadable value, or one stored in a store this
process does not use, let the content through.
"""
import itertools
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ORDER = ["pass", "flag", "hold", "refuse"]
STAGES = ["act", "send", "promote", "fact", "intake"]


def weigh(stage, kind):
    if stage in ("act", "send", "promote") and kind in ("secret", "company-secret"):
        return "refuse"
    if stage == "fact" and kind in ("secret", "company-secret"):
        return "hold"
    if stage in ("act", "send", "promote", "fact") and kind == "secret-unchecked":
        return "hold"
    return "flag"


def builtin(fixed, stage, listing, same_store, value, holds):
    found = []
    if stage not in ("act", "send", "fact", "promote"):
        return "pass"
    if fixed:
        # The listing is one file for every store; each value is read where it was stored.
        if listing == "unreadable":
            found.append("secret-unchecked")
        elif listing == "listed":
            if value == "readable":
                if holds:
                    found.append("company-secret")
            elif value == "unreadable":
                found.append("secret-unchecked")
    else:
        # Store::host(): another store than the secret's reads nothing; list errors -> [];
        # get errors (gone or unreadable) -> skipped.
        if listing == "listed" and same_store and value == "readable" and holds:
            found.append("company-secret")
    return max((weigh(stage, k) for k in found), key=ORDER.index, default="pass")


def model(fixed):
    cases = list(itertools.product(STAGES, ["none", "listed", "unreadable"], [True, False], ["readable", "gone", "unreadable"], [True, False]))
    # One state per case, all reachable from the start: the check walks every one.
    init = ("start",)

    def actions(s):
        if s == ("start",):
            return [("case %s" % (c,), c) for c in cases]
        return []

    def invariant(s):
        if s == ("start",):
            return None
        stage, listing, same, value, holds = s
        v = builtin(fixed, stage, listing, same, value, holds)
        leaves = stage in ("act", "send", "promote", "fact")
        secret_in = listing == "listed" and value != "gone" and holds
        if leaves and secret_in and ORDER.index(v) < ORDER.index("hold"):
            return "a secret's value leaves with verdict %s (store: %s, same store: %s, value: %s)" % (v, listing, same, value)
        if leaves and listing == "none" and not holds and v != "pass":
            return "nothing to find, yet %s" % v
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C5 the builtin filter fails closed on the compartment's secrets")
    ok &= not report("before the fix (expect a counterexample)", check(*model(fixed=False)))
    ok &= report("with the fix", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
