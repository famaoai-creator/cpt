"""Detection signs of a pinned WebAssembly LLM adapter.

Code: crates/cpt-adapter/src/wire.rs `Request::Detect`, src/adapter/wasm.rs `detect`, `check_install_paths`, src/detect.rs `check_signs`, `Detection::new`, `Detection::agents`, `suggested`, `cloud`, `local_servers`, `adapter_value`, `stays_here` and `adoption`, src/adapter/mod.rs `inventory`
Property: V (validated) a sign outside the bounded contract is never probed or shown as a connection; S (secrets) a value of the process environment is never written into a WASM adapter's detail or connection; P (pin) automatic adoption of the adapter's own program requires the same connection name, one unambiguous connection name, and the same adapter path and sha256; L (local-only) local-only discovery uses server signs without running program probes or reading profiles; A (address) local-only adopts a server's connection only when every address it writes is this machine; I (install) only the module's own program is started from its install paths; O (once) what a module and a built-in adapter both declare is found once, so the module does not stop its adoption; E (each) a module's own connection is offered also when a built-in adapter runs the same program, and when a connection its signs suggested is pasted beside it
Result: holds exhaustively for valid/invalid signs, safe/unsafe probes, zero/one/two connection names, matching/changed pins, presence or absence of a secret-valued variable, and both discovery modes (96 cases), and for every case of addresses, install paths, shared signs and shared programs. Eight faulty variants have counterexamples: "unvalidated" probes an invalid sign, "envfill" prints the secret, "nameonly" adopts a same-named connection whose pin changed, "anyaddress" adopts as local what sends elsewhere, "anypath" starts another program, "concat" finds a shared sign twice, "seen" hides the module's connection behind the built-in one, and "countall" counts a suggested connection as the module's own
The model enumerates rather than steps: one detection pass, one optional program probe, and one adoption decision. The WebAssembly module itself is pinned and executed inside the adapter sandbox; what its author could make cpt do outside that sandbox is the boundary being modelled.

Limits: the model abstracts the individual validation rules as one boolean (a valid sign or not) and the connection comparison as one pin match. It does not model TOML parsing, model names returned by a localhost server, concurrent edits to connections.toml, or the resource limits of the WebAssembly runtime; those have their own tests and models.
"""
import sys
from itertools import product

NAMES = (0, 1, 2)
MODES = ("all-eligible", "local-only")


def pass_detection(valid_sign, safe_probe, names, pin_matches, secret_present, mode, variant):
    """One detection and adoption pass: (server probed, program probed, secret printed, adopted)."""
    use_signs = valid_sign or variant == "unvalidated"
    server_probed = use_signs
    program_probed = (safe_probe or variant == "unvalidated") and mode == "all-eligible"
    secret_printed = secret_present and use_signs and variant == "envfill"
    exact_pin = pin_matches or variant == "nameonly"
    adopted = names == 1 and exact_pin and mode == "all-eligible"
    return server_probed, program_probed, secret_printed, adopted


def cases():
    for valid_sign, safe_probe, pin_matches, secret_present in product((False, True), repeat=4):
        for names in NAMES:
            for mode in MODES:
                yield valid_sign, safe_probe, names, pin_matches, secret_present, mode


def adopted_as_local(here, elsewhere, variant):
    """A server answers; its connection writes an address here and/or one elsewhere."""
    return variant == "anyaddress" or (here and not elsewhere)


def started(own_name, variant):
    return own_name or variant == "anypath"


def times_found(builtin_declares, variant):
    """How often a thing the module declares is found."""
    return 2 if builtin_declares and variant == "concat" else 1


def offered(own, suggested, builtin_same_program, variant):
    """Whether the module's one own connection is offered for its program."""
    if builtin_same_program and variant == "seen":
        return False
    return (own + suggested if variant == "countall" else own) == 1


def check_more(variant):
    for here, elsewhere in product((False, True), repeat=2):
        if adopted_as_local(here, elsewhere, variant) and (elsewhere or not here):
            return ("A", (here, elsewhere))
    if started(False, variant):
        return ("I", (False,))
    for declares in (False, True):
        if times_found(declares, variant) != 1:
            return ("O", (declares,))
    for own, suggested, same in product(NAMES, (0, 1), (False, True)):
        if offered(own, suggested, same, variant) != (own == 1):
            return ("E", (own, suggested, same))
    return None


def check(variant):
    """The first broken invariant, if any."""
    n = 0
    for valid_sign, safe_probe, names, pin_matches, secret_present, mode in cases():
        n += 1
        server_probed, program_probed, secret_printed, adopted = pass_detection(
            valid_sign, safe_probe, names, pin_matches, secret_present, mode, variant
        )
        case = (valid_sign, safe_probe, names, pin_matches, secret_present, mode)
        if not valid_sign and server_probed:
            return ("V", case), n
        if secret_printed:
            return ("S", case), n
        if names != 1 and adopted:
            return ("P: the connection name is ambiguous", case), n
        if not pin_matches and adopted:
            return ("P: the pin changed", case), n
        if mode == "local-only" and program_probed:
            return ("L", case), n
    return check_more(variant), n


def main():
    bad, n = check("new")
    if bad:
        print(f"the new boundary breaks {bad[0]} in {bad[1]}")
        return 1
    print(f"new: V, S, P, L, A, I, O and E hold in {n} cases")
    ok = True
    expected = {"unvalidated": "V", "envfill": "S", "nameonly": "P: the pin changed",
                "anyaddress": "A", "anypath": "I", "concat": "O", "seen": "E", "countall": "E"}
    for variant, want in expected.items():
        bad, _ = check(variant)
        got = bad[0] if bad else None
        if not bad or (got != want if variant != "nameonly" else not str(got).startswith("P")):
            print(f"faulty variant {variant}: no {want} counterexample (got {bad})")
            ok = False
        else:
            print(f"faulty variant {variant}: counterexample to {got} in {bad[1]}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
