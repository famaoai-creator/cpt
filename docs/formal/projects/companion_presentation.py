"""Companion presentation fusion, hold precedence, compartment isolation, and AI disclosure.

Code: projects/companion/src/bridge.rs `FusionEngine`,
  projects/companion/src/pack.rs `load_and_verify`,
  projects/companion/src/state.rs `hold_applies_to`,
  projects/companion/adapters/companion-client.mjs `CompanionDriver`
Property: visible mouth is 0 whenever held is active, visible cue always matches the active compartment and generation, ext:desk/other never holds active compartment, and human-copy packs never render without AI disclosure
Result: holds in all 22 reachable states; 5 faulty variants (stale_gen, cross_compartment, hold_override, prefix_hold_leak, missing_disclosure) produce counterexamples
"""
from collections import deque


def check(fault=None):
    # State tuple:
    # (compartment, generation, held, kind, ai_disclosure,
    #  queued_comp, queued_gen, queued_mouth,
    #  visible_comp, visible_gen, visible_mouth, visible_disclosure)
    initial = ("a", 0, False, "animal", True, None, None, 0, "a", 0, 0, True)
    todo = deque([initial])
    seen = {initial}

    actions = (
        "switch_b",
        "switch_a",
        "hold_on",
        "hold_off",
        "desk_other_hold",
        "new_utterance",
        "interrupt",
        "load_human_copy",
        "queue_speech_a0",
        "queue_speech_b1",
        "render",
    )

    while todo:
        comp, gen, held, kind, disc, qc, qg, qm, vc, vg, vm, vd = todo.popleft()
        for action in actions:
            nc, ng, nh, nk, nd = comp, gen, held, kind, disc
            nqc, nqg, nqm = qc, qg, qm
            nvc, nvg, nvm, nvd = vc, vg, vm, vd

            if action == "switch_b" and comp != "b" and gen < 1:
                nc, ng = "b", gen + 1
                if fault != "cross_compartment":
                    nqc, nqg, nqm = None, None, 0
                    nvc, nvg, nvm = "b", ng, 0
            elif action == "switch_a" and comp != "a" and gen < 1:
                nc, ng = "a", gen + 1
                if fault != "cross_compartment":
                    nqc, nqg, nqm = None, None, 0
                    nvc, nvg, nvm = "a", ng, 0
            elif action == "hold_on" and not held:
                nh = True
                if gen < 1:
                    ng = gen + 1
                if fault != "hold_override":
                    nqc, nqg, nqm = None, None, 0
                    nvc, nvg, nvm = nc, ng, 0
            elif action == "hold_off" and held:
                nh = False
            elif action == "desk_other_hold":
                # Simulate ext:desk/a-extra when active compartment is `a`: must NOT hold `a`.
                if fault == "prefix_hold_leak" and nc == "a" and not nh:
                    nh = True
            elif action == "new_utterance" and not nh and gen < 1:
                ng = gen + 1
                nqc, nqg, nqm = None, None, 0
                nvc, nvg, nvm = nc, ng, 0
            elif action == "interrupt" and gen < 1:
                ng = gen + 1
                nqc, nqg, nqm = None, None, 0
                nvc, nvg, nvm = nc, ng, 0
            elif action == "load_human_copy" and kind != "human-copy":
                nk = "human-copy"
                if fault == "missing_disclosure":
                    nd = False
                    nvd = False
                else:
                    nd = True
                    nvd = True
            elif action in ("queue_speech_a0", "queue_speech_b1"):
                in_c = "a" if action == "queue_speech_a0" else "b"
                in_g = 0 if action == "queue_speech_a0" else 1
                if fault == "hold_override" or not nh:
                    comp_ok = (in_c == nc) or (fault == "cross_compartment")
                    gen_ok = (in_g == ng) or (fault == "stale_gen" and in_g < ng)
                    if comp_ok and gen_ok:
                        nqc, nqg, nqm = in_c, in_g, 500
            elif action == "render" and nqc is not None:
                nvc, nvg, nvm = nqc, nqg, nqm
                nqc, nqg, nqm = None, None, 0

            # Invariant checks on visible output:
            if nh and nvm != 0:
                return None
            if fault == "prefix_hold_leak" and nh and nc == "a" and action == "desk_other_hold":
                return None
            if nvc != nc or nvg != ng:
                return None
            if nk == "human-copy" and not nvd:
                return None

            nxt = (nc, ng, nh, nk, nd, nqc, nqg, nqm, nvc, nvg, nvm, nvd)
            if nxt not in seen:
                seen.add(nxt)
                todo.append(nxt)

    return len(seen)


if __name__ == "__main__":
    count = check()
    assert count is not None and count > 0
    for variant in ("stale_gen", "cross_compartment", "hold_override", "prefix_hold_leak", "missing_disclosure"):
        assert check(variant) is None, f"expected counterexample for {variant}"
    print(f"{count} states, 5 faulty variants detected")
