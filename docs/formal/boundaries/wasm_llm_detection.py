"""Detection signs of a pinned WebAssembly LLM adapter.

Code: crates/cpt-adapter/src/wire.rs `Request::Detect`, src/adapter/wasm.rs `detect`, src/detect.rs `check_signs`, `Detection::agents`, `cloud`, `local_servers`, `adapter_value` and `adoption`, src/adapter/mod.rs `inventory`
Property: V (validated) a sign outside the bounded contract is never probed or shown as a connection; S (secrets) a value of the process environment is never written into a WASM adapter's detail or connection; P (pin) automatic adoption of the adapter's own program requires the same connection name, one unambiguous connection name, and the same adapter path and sha256; L (local-only) local-only discovery uses server signs without running program probes or reading profiles
Result: holds exhaustively for valid/invalid signs, safe/unsafe probes, zero/one/two connection names, matching/changed pins, presence or absence of a secret-valued variable, and both discovery modes (96 cases). Three faulty variants have counterexamples: "unvalidated" probes an invalid sign, "envfill" prints the secret, and "nameonly" adopts a same-named connection whose pin changed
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
    return None, n


def main():
    bad, n = check("new")
    if bad:
        print(f"the new boundary breaks {bad[0]} in {bad[1]}")
        return 1
    print(f"new: V, S, P and L hold in {n} cases")
    ok = True
    expected = {"unvalidated": "V", "envfill": "S", "nameonly": "P: the pin changed"}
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
