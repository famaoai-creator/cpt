"""What the external MCP tool `waiting` tells of the person's questions, of stalled loops,
and of how the compartment's deliveries stand.

Code: src/mcp/external/waiting.rs `waiting`, `text`, `row`; src/mcp/external.rs `call` (mode,
profile, phase) and `require_egress`; src/loops.rs `stalled_word`; src/queue.rs `sync`;
src/channel.rs `delivery_health`, `error_class`
Property: W1 a question's text leaves only for a live grant whose mode, profile and phase
  allow the tool, to a destination the compartment allows, and only when the question is of
  the grant's compartment, carries nothing of another, and is of a kind that holds nothing the
  person has yet to let out or in and quotes no error, path or file; W2 that a question or a stalled loop exists is told only
  under the same grant, destination and compartment; W3 a loop's own error text never leaves,
  neither with the stalled loop nor in cpt's note (`inform`) about it;
  W4 a question that waits is never dropped silently: the grant that may read is told it
  exists, with its text or that the text is withheld
Result: holds in all 6144 combinations. Dropping the compartment check, the carried check, the
  list of kinds or the destination check, telling a kind nobody listed, telling notes (the code
before: an end-to-end run read a loop's error in one), quoting a loop's error,
  or leaving out what is withheld each gives a counterexample.
  Delivery health is the same shape as a stalled loop: counts, the oldest sending age and
  the last failure's class (a fixed word) exist only under the same grant, destination and
  compartment (W2), and the failure's own text never leaves (W3); a stuck delivery is
  never dropped silently (W4, as `exists`).

One question (or one stalled loop, or the delivery health) and one call. The kinds are the ones `text` lists, those it
withholds by name, and one added later that nobody listed. Not modelled: paging (tests), and
the queue's own concurrency (docs/formal/work/e11_queue_sync.py).
"""
import sys
from itertools import product

LISTED = ("accept", "answer")
NOTE = "inform"   # free text of cpt's own: it may quote an error, a path or a file
UNDECIDED = ("send", "act", "filter")   # their text waits to be let out or in
KINDS = LISTED + UNDECIDED + (NOTE, "proposal", "later")
GATES = ("grant", "mode", "profile", "phase", "destination")


def answer(call, item, broken=None):
    """What leaves: a set of "exists", "text", "withheld" and "error"."""
    if not all(call[g] for g in GATES if not (broken == "destination" and g == "destination")):
        return set()
    if not item["own"] and broken != "compartment":
        return set()
    if item["loop"] or item["delivery"]:
        return {"exists", "error"} if broken == "loop_error" else {"exists"}
    listed = item["kind"] in LISTED or broken == "kinds" or (broken == "new_kind" and item["kind"] not in UNDECIDED) or (broken == "notes" and item["kind"] == NOTE)
    if listed and (not item["carries"] or broken == "carries"):
        return {"exists", "text"} | ({"error"} if item["kind"] == NOTE else set())
    return set() if broken == "silent" else {"exists", "withheld"}


def violation(call, item, out):
    may = all(call.values()) and item["own"]
    if "error" in out and may and not item["carries"]:
        return "W3"
    if "text" in out and not (may and not item["carries"] and item["kind"] in LISTED):
        return "W1"
    if out and not may:
        return "W2"
    if "error" in out:
        return "W3"
    if may and not ("exists" in out and (item["loop"] or item["delivery"] or out & {"text", "withheld"})):
        return "W4"
    return None


def check(broken=None):
    n, found = 0, None
    for flags in product((False, True), repeat=len(GATES)):
        call = dict(zip(GATES, flags))
        for own, carries, shape, held, kind in product((False, True), (False, True),
                                                       ("question", "loop", "delivery"),
                                                       (False, True), KINDS):
            # `held`: a hold on the compartment. It stops actions, not this read.
            # A delivery-health row is told like a stalled loop, never with error text.
            item = {"own": own, "carries": carries, "loop": shape == "loop",
                    "delivery": shape == "delivery", "held": held, "kind": kind}
            n += 1
            found = found or violation(call, item, answer(call, item, broken))
    return n, found


if __name__ == "__main__":
    n, found = check()
    print(f"as implemented: {found or 'W1-W4 hold'} in {n} combinations")
    ok = found is None
    for broken, expect in [("compartment", "W"), ("carries", "W1"), ("kinds", "W1"), ("new_kind", "W"), ("notes", "W3"),
                           ("destination", "W"), ("loop_error", "W3"), ("silent", "W4")]:
        found = check(broken)[1]
        print(f"broken ({broken}): {found}")
        ok = ok and (found or "").startswith(expect)
    sys.exit(0 if ok else 1)
