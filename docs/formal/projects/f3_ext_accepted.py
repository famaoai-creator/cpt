"""F3: an extension's registration is used only as the person accepted it (sha256 match)
(src/ext.rs `require`, `accept_file`, `registration_accepted`; src/main.rs `extensions_ok`,
for the commands src/cli/commands.rs `COMMANDS` says are governed;
src/cli/messages.rs `cpt store|dialog|settings`; src/cli/matters.rs `cpt act read --ext`;
src/capture.rs `run` (`registered_media`); src/proposal.rs applying a `cpt ext propose` grant).

(a) Use. A governed command that runs on its own (not the person at a terminal):
  check:  `extensions_ok` -> `ext::require`: the fingerprint of the operator's files equals
          the accepted one, or it is refused;
  read:   `store::registered(config, name)` reads <config>/ext/<name>.toml (its bytes);
  verify: (fixed) `ext::registration_accepted`: the sha256 of those bytes is the accepted one;
  use:    scopes, settings, the capture-audio grant.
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


def watch_model(fixed):
    # (c) The watch. state: (file, accepted, ever_accepted, writer_done, accept_done, pc, used)
    init = ("v0", "v0", frozenset({"v0"}), False, False, "check", None)

    def actions(s):
        f, acc, ever, wd, kd, pc, u = s
        out = []
        # The writer acts at a round's edge, never inside one: a change that lands in the
        # middle of a round (after its check, before a read) is the same window every
        # single-shot command accepts between `extensions_ok` and its reads; the round
        # after it is covered here (see README's assumptions).
        if not wd and pc == "check":
            out.append(("writer: changes connections.toml to v1", ("v1", acc, ever, True, kd, pc, u)))
        if not kd and f != acc:
            out.append((f"person or rule: cpt ext accept ({f})", (f, f, ever | {f}, wd, True, pc, u)))
        if pc == "check":
            if fixed:
                # Every round looks at the operator's files again; a round whose files are
                # not the accepted ones does not poll.
                if f == acc:
                    out.append(("round: the files are the accepted ones", (f, acc, ever, wd, kd, "use", u)))
                else:
                    out.append(("round: changed, the round is skipped", (f, acc, ever, wd, kd, "check", u)))
            else:
                # Before the fix the check ran once, when the watch started; a round after
                # it reads what is there without looking again.
                out.append(("round: no check (checked at the start only)", (f, acc, ever, wd, kd, "use", u)))
        elif pc == "use":
            out.append((f"round: polls as {f} says", (f, acc, ever, wd, kd, "check", f)))
        return out

    def invariant(s):
        u = s[6]
        if u is not None and u not in s[2]:
            return f"a round polled as {u} says, which was never accepted"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F3 extension registrations: used only as accepted")
    ok &= not report("(a) use, before the fix: checked at the start only (expect a counterexample)", check(*use_model(fixed=False)))
    ok &= report("(a) use, with the fix: the bytes read are checked", check(*use_model(fixed=True)))
    ok &= not report("(b) apply, before the fix: accept_file hashes whatever is there (expect a counterexample)", check(*apply_model(fixed=False)))
    ok &= report("(b) apply, with the fix: accepted only as written", check(*apply_model(fixed=True)))
    ok &= not report("(c) watch, before the fix: the operator's files checked once, at the start (expect a counterexample)", check(*watch_model(fixed=False)))
    ok &= report("(c) watch, with the fix: every round re-checks, a changed round is skipped", check(*watch_model(fixed=True)))
    sys.exit(0 if ok else 1)
