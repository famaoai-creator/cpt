"""Check adapter identity and explicit approval routing.

Code: src/adapter/mod.rs checked_modules, src/hook.rs render_verdict, src/adapter/wasm.rs render_allow
Property: no selected identity has another pin, only Allow requests explicit authorization
Result: holds for all consistent triples among 512 candidates and all verdict/capability combinations. First-wins and shared allow rendering fail.

Only loadable modules are modeled. Guests must honor the meaning of render and
translate_answer. This checks dispatch, not the content of arbitrary guest JSON.
"""
from itertools import product


def dispatch(verdict, capability, reply):
    if verdict != "allow":
        return verdict
    if capability == "absent" or (capability == "legacy" and reply == "unknown"):
        return "pass"
    return {"null": "pass", "ok": "allow"}.get(reply, "deny")


def check():
    identities = list(product(range(2), repeat=3))  # pin, name, suffix
    first_wins_failed = False
    for entries in product(identities, repeat=3):
        # One pin describes one immutable module.
        if len(dict(entries_by_pin := [(p, (n, s)) for p, n, s in entries])) != len(set(entries_by_pin)):
            continue
        owners, conflicts = {}, set()
        for p, n, s in entries:
            for key in (("name", n), ("suffix", s)):
                if owners.setdefault(key, p) != p:
                    conflicts.add(key)
        for i, (p, n, s) in enumerate(entries):
            allowed = not conflicts.intersection({("name", n), ("suffix", s)})
            safe = all(q == p or (a != n and b != s) for q, a, b in entries)
            assert allowed == safe
            first_wins_failed |= i == 0 and not safe
    assert first_wins_failed

    for v, c, r in product(("allow", "pass", "deny"), ("legacy", "present", "absent"), ("ok", "null", "error", "unknown")):
        out = dispatch(v, c, r)
        assert out != "allow" or (v == "allow" and c != "absent" and r == "ok")
        if v == "allow" and c == "present" and r in ("error", "unknown"):
            assert out == "deny"
        if v != "allow":
            assert out == v
    assert dispatch("pass", "present", "ok") != dispatch("allow", "present", "ok")


if __name__ == "__main__":
    check()
    print("adapter identities and approval dispatch hold")
