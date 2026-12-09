"""F3: an extension's registration is used only as the person accepted it (sha256 match)
(src/ext.rs `require`, `accept_file`, `registration_accepted`; src/main.rs `extensions_ok`;
src/cli/messages.rs `cpt store|dialog|settings`; src/cli/matters.rs `cpt act read --ext`;
src/meeting_audio.rs `run`; src/proposal.rs applying a `cpt ext propose` grant).

(a) Use. A governed command that runs on its own (not the person at a terminal):
  check:  `extensions_ok` -> `ext::require`: the fingerprint of the operator's files equals
          the accepted one, or it is refused;
  read:   `store::registered(config, name)` reads <config>/ext/<name>.toml (its bytes);
  verify: (fixed) `ext::registration_accepted`: the sha256 of those bytes is the accepted one;
  use:    scopes, settings, the meeting-audio grant.
  Meanwhile another writer (an editor, the console, a kit) changes the file (v0 -> v1), and the
  person may run `cpt ext accept` (which accepts what is there: the person's act).
  Invariant: what is used is something the person accepted.

(b) Apply. `cpt queue answer <q> apply` of a proposed grant (proposal.rs, What::Ext):
  base:   the file is still what the proposal was written against;
  write:  write tmp, rename over ext/<name>.toml (the text the person applied, v1);
  hash:   `accept_file` hashes the file at the path;
  check:  (fixed) that hash is the sha256 of the text applied;
  record: accepted.json gets that hash.
  Meanwhile another writer writes v2 to the same file.
  Invariant: the person's accepted set holds only what the person saw (v0, v1).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def use_model(fixed):
    # state: (file, accepted, ever_accepted, p_pc, p_bytes, w_done, k_done)
    init = ("v0", "v0", frozenset({"v0"}), "check", None, False, False)

    def actions(s):
        f, acc, ever, pc, b, wd, kd = s
        out = []
        if not wd:
            out.append(("writer: changes ext/x.toml to v1", ("v1", acc, ever, pc, b, True, kd)))
        if not kd:
            out.append((f"person: cpt ext accept ({f})", (f, f, ever | {f}, pc, b, wd, True)))
        if pc == "check":
            if f == acc:
                out.append(("program: extensions_ok: files as accepted", (f, acc, ever, "read", b, wd, kd)))
            else:
                out.append(("program: extensions_ok: changed, refused", (f, acc, ever, "done", b, wd, kd)))
        elif pc == "read":
            out.append((f"program: store::registered reads {f}", (f, acc, ever, "verify" if fixed else "use", f, wd, kd)))
        elif pc == "verify":
            if b == acc:
                out.append(("program: registration_accepted: sha256 is the accepted one", (f, acc, ever, "use", b, wd, kd)))
            else:
                out.append(("program: registration_accepted: not accepted, refused", (f, acc, ever, "done", b, wd, kd)))
        elif pc == "use":
            out.append((f"program: uses {b}", (f, acc, ever, "used", b, wd, kd)))
        return out

    def invariant(s):
        f, acc, ever, pc, b, wd, kd = s
        if pc == "used" and b not in ever:
            return f"used {b}, which the person never accepted"
        return None

    return init, actions, invariant


def apply_model(fixed):
    # state: (file, ever_accepted, a_pc, hashed, w_done)
    init = ("v0", frozenset({"v0"}), "base", None, False)

    def actions(s):
        f, ever, pc, h, wd = s
        out = []
        if not wd:
            out.append(("writer: writes v2 to ext/x.toml", ("v2", ever, pc, h, True)))
        if pc == "base":
            if f == "v0":
                out.append(("apply: the file is still the proposal's base", (f, ever, "write", h, wd)))
            else:
                out.append(("apply: base changed, refused", (f, ever, "done", h, wd)))
        elif pc == "write":
            out.append(("apply: write and rename v1 (the text applied)", ("v1", ever, "hash", h, wd)))
        elif pc == "hash":
            out.append((f"apply: accept_file hashes the file ({f})", (f, ever, "check" if fixed else "record", f, wd)))
        elif pc == "check":
            if h == "v1":
                out.append(("apply: hash is the text applied", (f, ever, "record", h, wd)))
            else:
                out.append(("apply: hash is not the text applied, not accepted", (f, ever, "done", h, wd)))
        elif pc == "record":
            out.append((f"apply: accepted.json records {h}", (f, ever | {h}, "done", h, wd)))
        return out

    def invariant(s):
        bad = s[1] - {"v0", "v1"}
        return f"accepted what the person never saw: {sorted(bad)}" if bad else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F3 extension registrations: used only as accepted")
    ok &= not report("(a) use, before the fix: checked at the start only (expect a counterexample)", check(*use_model(fixed=False)))
    ok &= report("(a) use, with the fix: the bytes read are checked", check(*use_model(fixed=True)))
    ok &= not report("(b) apply, before the fix: accept_file hashes whatever is there (expect a counterexample)", check(*apply_model(fixed=False)))
    ok &= report("(b) apply, with the fix: accepted only as written", check(*apply_model(fixed=True)))
    sys.exit(0 if ok else 1)
