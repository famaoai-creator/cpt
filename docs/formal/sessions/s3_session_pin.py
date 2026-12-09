"""S3: the compartment a Claude session is pinned to (src/hook.rs session_pinned).

Without CPT_SESSION (Claude Code with cpt's hook installed for every session), the first
hook call of a session pins the compartment of its working directory in
`<state>/sessions/<session_id>`; later calls use the pin, so `cd ../company-b` does not
change who the session is. Hook calls of one session run as separate processes, and may
overlap (Claude Code runs hooks of parallel tool calls at once). Each call, one step per
system call:
  read      read_to_string(pin): text -> parse it (\"-\": no compartment; \"\": an error, so
            the call is refused); NotFound -> on.
  create    OpenOptions::create_new(pin): ok -> write; AlreadyExists -> reread.
  write     write_all(text) (one write(2) of a few bytes: readers see all or nothing).
  reread    read_to_string(pin) -> parse.
Invariant: every call of the session that decides (is not refused) decides for the same
compartment.
Known-bad variants: `truncate` opens with File::create (truncating) instead of create_new;
`empty_is_none` reads an empty pin as \"no compartment\" instead of an error.
"""
import sys
import os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

CALLS = (("H1", "company-a"), ("H2", "company-b"), ("H3", "-"))  # H3's directory is in no compartment


def model(truncate=False, empty_is_none=False):
    # state: (pin: None (absent) or text, pcs, decided)
    init = (None, tuple("read" for _ in CALLS), tuple(None for _ in CALLS))

    def parse(text):
        if text == "":
            return "-" if empty_is_none else "REFUSED"
        return text

    def actions(s):
        pin, pcs, dec = s
        out = []
        for k, (h, here) in enumerate(CALLS):
            pc = pcs[k]

            def go(new_pc, *, pin=pin, decided=None, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                dec2 = dec[:k] + ((decided if decided is not None else dec[k]),) + dec[k + 1:]
                out.append((f"{h}: {label}", (pin, pcs2, dec2)))

            if pc == "read":
                if pin is None:
                    go("create", label="read pin: not found")
                else:
                    go("done", decided=parse(pin), label=f"read pin: {pin!r}")
            elif pc == "create":
                if truncate:
                    go("write", pin="", label="File::create(pin) (truncates)")
                elif pin is None:
                    go("write", pin="", label="create_new(pin): created, empty")
                else:
                    go("reread", label="create_new(pin): already exists")
            elif pc == "write":
                go("done", pin=here, decided=here, label=f"write {here!r}")
            elif pc == "reread":
                go("done", decided=parse(pin), label=f"read pin again: {pin!r}")
        return out

    def invariant(s):
        _, _, dec = s
        decided = {d for d in dec if d not in (None, "REFUSED")}
        return f"one session acts as {sorted(decided)}" if len(decided) > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S3 one Claude session, one compartment (hook calls at once)")
    ok &= not report("pin written with File::create (expect a counterexample)", check(*model(truncate=True)))
    ok &= not report("an empty pin read as no compartment (expect a counterexample)", check(*model(empty_is_none=True)))
    ok &= report("as merged: create_new, an empty pin refuses", check(*model()))
    sys.exit(0 if ok else 1)
