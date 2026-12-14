"""Publish external control packs before the policy naming them.

Code: src/templates.rs install; src/templates/external.rs files
Property: Under the configuration lock, publication of an external template
    never replaces prior files, even with --replace. A reader that sees the new
    policy sees both validated packs. A failed publication may leave unused
    controls, but must not activate an incomplete set. Bundled replacements
    require both backups before any live file changes.
Result: Holds in 23 reachable states. The old policy-first order exposed
    the policy before its controls; applying bundled replacement semantics
    wrote a pack despite an existing control. Both fail after two steps.
    Backup preparation holds in 7 states; the old order published the pack
    before the policy backup after two steps.

One operator selects a two-pack template. An initial conflict, failed validation,
or a write error can stop installation. At each step a reader sees the files
published so far. A2 covers the semantics once all packs are available.
"""
import sys
from itertools import product
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report


def model(policy_first=False, overwrite=False):
    order = (0, 1, 2) if policy_first else (1, 2, 0)

    def actions(state):
        if not state:
            for prior in product((0, 1), repeat=3):
                for valid, replace in product((False, True), repeat=2):
                    allowed = valid and (not any(prior) or (overwrite and replace))
                    yield f"prior={prior} valid={valid} replace={replace}", (prior, prior, valid, 0 if allowed else -1)
            return
        prior, files, valid, step = state
        if 0 <= step < len(order):
            yield "write error", (prior, files, valid, -1)
            index = order[step]
            updated = list(files)
            updated[index] = 2
            yield f"publish {index}", (prior, tuple(updated), valid, step + 1)

    def invariant(state):
        if state:
            prior, files, valid, step = state
            if (any(prior) or not valid) and files != prior:
                return "existing files or invalid template allowed a write"
            if files[0] == 2 and files != (2, 2, 2):
                return "policy visible without both packs"
            if step == 3 and files != (2, 2, 2):
                return "incomplete install"

    return (), actions, invariant


def replacement(old=False):
    # One bundled pack and the policy. A backup may fail for either.
    plan = ("backup pack", "publish pack", "backup policy", "publish policy") if old else (
        "backup policy", "backup pack", "publish pack", "publish policy"
    )

    def actions(state):
        step, saved, live = state
        if 0 <= step < len(plan):
            op = plan[step]
            verb, name = op.split()
            if verb == "backup":
                yield f"{op} failed", (-1, saved, live)
                yield op, (step + 1, saved | {name}, live)
            else:
                yield op, (step + 1, saved, live | {name})

    def invariant(state):
        step, saved, live = state
        if live and len(saved) != 2:
            return "published before both backups were ready"
        if step == len(plan) and len(live) != 2:
            return "missing file"

    return (0, frozenset(), frozenset()), actions, invariant


if __name__ == "__main__":
    ok = not report("old policy-first order", check(*model(policy_first=True)))
    ok &= not report("reuse bundled --replace", check(*model(overwrite=True)))
    ok &= report("external template", check(*model()))
    ok &= not report("old interleaved backups", check(*replacement(old=True)))
    ok &= report("prepare both backups", check(*replacement()))
    sys.exit(0 if ok else 1)
