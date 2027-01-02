"""One request may start a Work or publish one finite route, never both.

Code: projects/workflow/src/bin/compartment/steward.rs execute, src/agreement/link.rs run,
  src/autonomy/matching.rs opt_in
Property: A monthly tick never links or creates a compartment. A route needs
  exact authority, fresh metadata and an unused path. Rechecking under the
  writer lock prevents two contenders from committing the same plan.
  A prior kit installation cannot invalidate later monthly plans.
Result: All input combinations and both writer orders pass. Dropping the
  final check or admitting a general rule yields a counterexample.

A stable local tree and cooperative agreement writers are assumed. This model
does not simulate manual filesystem edits or grant enforcement by the OS.
"""
from itertools import permutations, product


def effects(tick, wants_link, bound_root, enrolled, active, known, fresh,
            exact, general, free):
    if not bound_root or not active or not known:
        return set()
    if tick:
        return {"monthly"} if enrolled and fresh else set()
    if wants_link:
        return {"link"} if fresh and exact and free else set()
    return {"work"} if fresh else set()


def writers(order, recheck):
    commits = []
    for actor in order:
        # Both writers previewed the same empty path and configuration.
        if not recheck or not commits:
            commits.append(actor)
    return commits


def monthly_batch(installed, replan):
    snapshot = installed
    results = []
    for _ in range(2):
        planned = installed if replan else snapshot
        results.append(planned == installed)
        installed = True
    return results


if __name__ == "__main__":
    for initial in (True, False):
        assert all(monthly_batch(initial, True))
    assert monthly_batch(False, False) == [True, False]
    mutant = False
    for facts in product((False, True), repeat=10):
        tick, link, root, monthly, active, known, fresh, exact, general, free = facts
        result = effects(*facts)
        assert len(result) <= 1
        if tick:
            assert result <= {"monthly"}
        assert ("monthly" in result) == (tick and monthly and root and active and known and fresh)
        assert ("link" in result) == (not tick and link and root and active and known and fresh and exact and free)
        if general and not exact:
            mutant |= "link" in effects(*facts[:7], True, general, free)
    assert mutant
    for order in permutations(("operator", "rule")):
        assert writers(order, True) == [order[0]]
        assert len(writers(order, False)) == 2
