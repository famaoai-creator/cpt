"""One accepted source revision opens at most one receiving Work.

Code: src/work/transfer.rs inspect and handoff_to, src/work.rs retract and
  open_record, src/life.rs share_as
Property: Publishing requires approval of the current acceptance with an
  open route and the same configured target. After an interrupted publication a retry cannot create a second
  Work. Retraction removes the copy. Completion requires the receiving verdict
  and evidence for the accepted result.
Result: Exhaustive two-attempt interleavings pass. Dropping the recheck
  after approval allows a stale publication. Dropping the source reference
  permits two openings after a lost response. Trusting the verdict alone
  reports completion even after the evidence changes.

Model two workers with the same preview, identical bytes after reacceptance,
and a fixed source/destination pair. Publication and opening are separate
steps because a process can stop between them. A locked step serializes
the acceptance check with publication. Administrative edits inside that step
and filesystem faults within a single write are outside this model.
"""
from collections import deque
from typing import NamedTuple


class State(NamedTuple):
    revision: int = 1
    active: bool = True
    target_matches: bool = True
    copy: int = 0
    opened: int = 0
    workers: tuple = ("ready", "ready")
    accepted: bool = False
    evidence: bool = False


def steps(s, stale, duplicate):
    if s.revision == 1:
        yield s._replace(revision=2, copy=0)
    if s.target_matches:
        yield s._replace(target_matches=False)
    if s.active:
        yield s._replace(active=False)
    if s.opened and not s.accepted:
        yield s._replace(accepted=True, evidence=True)
    if s.evidence:
        yield s._replace(evidence=False)
    for i, stage in enumerate(s.workers):
        def advance(to, **changes):
            workers = list(s.workers)
            workers[i] = to
            return s._replace(workers=tuple(workers), **changes)
        if stage == "ready" and s.active and s.target_matches and s.revision == 1:
            yield advance("approved")
        if stage == "approved" and (stale or (s.active and s.target_matches and s.revision == 1)):
            yield advance("published", copy=1)
        if stage == "published" and s.copy and s.active and s.target_matches and s.revision == 1:
            yield advance("done", opened=s.opened + 1 if duplicate else 1)
        if stage in ("approved", "published"):
            yield advance("done")  # crash or refusal, other attempt may retry


def explore(stale=False, duplicate=False, trust_verdict=False):
    queue = deque([State()])
    seen = set(queue)
    while queue:
        s = queue.popleft()
        linked = s.active and s.copy == s.revision and s.opened == 1
        completed = linked and s.accepted and (trust_verdict or s.evidence)
        if completed and not s.evidence:
            return "unverified"
        for n in steps(s, stale, duplicate):
            if n.copy and (n.revision != n.copy or (not s.copy and not (s.active and s.target_matches))):
                return "stale"
            if n.opened > s.opened and not s.target_matches:
                return "stale"
            if n.opened > 1:
                return "duplicate"
            if n not in seen:
                seen.add(n)
                queue.append(n)
    assert any(s.active and s.copy and s.opened and s.accepted and s.evidence for s in seen)
    assert any(s.copy and not s.opened for s in seen)
    assert any(s.accepted and not s.evidence for s in seen)
    print(len(seen), "states")


if __name__ == "__main__":
    assert explore() is None
    assert explore(stale=True) == "stale"
    assert explore(duplicate=True) == "duplicate"
    assert explore(trust_verdict=True) == "unverified"
