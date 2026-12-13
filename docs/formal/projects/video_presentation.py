"""Session presentation and video publication with delayed callbacks.

Code: src/capture/video.rs Recording::record, projects/voice/src/events.rs level, projects/voice/adapters/presentation.mjs
Property: only authorized, finished segments are published and interrupted generations cannot reopen the mouth
Result: bounded exploration includes a late callback, one interruption, finalization and revocation. Three faulty variants have counterexamples.

One segment and two generations. A successful authorization check is the
linearization point for publication. File I/O, OS timing and signal quality
are outside this model.
"""
from collections import deque


def check(fault=None):
    initial = (True, False, False, 0, None, None)
    todo = deque([initial])
    seen = {initial}
    while todo:
        allowed, ready, published, generation, queued, visible = todo.popleft()
        for action in ("revoke", "finish", "publish", "reset", "old", "new", "render"):
            a, r, p, g, q, v = allowed, ready, published, generation, queued, visible
            if action == "revoke":
                a = False
            elif action == "finish":
                r = True
            elif action == "publish" and (a or fault == "stale") and (r or fault == "early"):
                if not (a and r):
                    return None
                p = True
            elif action == "reset" and g == 0:
                g, q, v = 1, None, None
            elif action in ("old", "new"):
                incoming = int(action == "new")
                if incoming == g or (fault == "late" and incoming < g):
                    q = incoming
            elif action == "render" and q is not None:
                q, v = None, q
            if v is not None and v != g:
                return None
            state = a, r, p, g, q, v
            if state not in seen:
                seen.add(state)
                todo.append(state)
    return len(seen)


if __name__ == "__main__":
    count = check()
    assert count
    for variant in ("late", "stale", "early"):
        assert check(variant) is None
    print(f"{count} states, 3 faulty variants detected")
