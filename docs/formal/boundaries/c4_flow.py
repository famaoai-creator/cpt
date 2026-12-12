"""C4: information flow between compartments, with origin tags (src/access.rs `decide`,
src/origin.rs, src/hook.rs and src/diff.rs for tagging writes, src/knowledge.rs `promote`,
src/channel.rs `refusal`).

Three compartments A, B, C and common. Agreement ab lets B's sessions read A's folder to-b/;
agreement bc lets C's sessions read B's work/. Data is modelled by where it truly came from
(the set of compartments whose information it holds), next to what the log says (tags).

Moves, as the code makes them:
* sB reads A/to-b/doc under ab (access: allowed unless the file carries a third
  compartment's tag); the log records the agreement read; sB takes in {A}.
* sB writes B/work/n, all it knows or only B's own. With a file tool the hook logs the write
  with sB's tags before the bytes land (two steps). With the shell, the bytes land and
  `diff::settle` tags them after the command (two steps, the other way round).
* A person or a rule promotes B/work/n to common (`knowledge::promote`): refused while n
  carries a tag of another compartment; the log records the promotion (B -> common).
* sC reads common/k (access: refused when it carries a compartment's tag that is not C's)
  and B/work/n under bc (refused when n carries a tag of a compartment other than C).
* sB sends on a channel (`channel::refusal`: refused while what sB took in carries another
  compartment's information).
* The person releases n (`origin::release`) after checking that none of the tagged
  information is in it; the release holds only while n's content is the one reviewed.
  Promote judges the bytes it read: their tags, with a release counted only when it was of
  those bytes (`origin::of_content`), not of the file as it is when the tags are looked up.

Invariant: information of X is in place L (a compartment's session or file, common, or the
channel out) only if the log holds a decision that lets X's information reach L: an
agreement read (X read by L), or a promotion of X's to common (common is everyone's).

Known-bad variants (one guard each): the third-party check in access removed; promote
without its tag check; channel without its refusal; a release that outlives a change of the
content; promote that checks tags before reading (as the code did) instead of after; promote
that counts a release of the file's content now, not of the bytes it read.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

A, B, C, COMMON, OUT = "A", "B", "C", "common", "out"
F = frozenset


def model(shell=False, hold=False, no_third_party=False, promote_unchecked=False, send_unchecked=False,
          release_sticky=False, tags_before_read=False, release_by_disk=False, hook_split=False):
    # n: (content, tags, released_content), k: content of common/k or None
    # sB: (knows, logged, pending) pending: None | ("tag", tags) | ("land", content)
    # promote pc: "idle" | ("read", content) | "checked"
    init = dict(n=(F({B}), F(), None), k=None, sB=(F({B}), F(), None), sC=F({C}),
                ended=False, out=F(), D=F(), pr="idle", released=False, cpass=False)

    def freeze(d):
        return tuple(sorted(d.items()))

    def thaw(t):
        return dict(t)

    def tags_now(n, read=None):
        # The tags of n: a release counts while the content is the one reviewed: the file's
        # content now (origin::of_path), or the bytes the caller read (origin::of_content).
        content, tags, rel = n
        if read is not None:
            content = read
        if rel is not None and (release_sticky or rel == content):
            return F()
        return tags

    def actions(t):
        s = thaw(t)
        out = []

        def go(label, **kw):
            u = dict(s)
            u.update(kw)
            out.append((label, freeze(u)))

        knows, logged, pending = s["sB"]
        content, tags, rel = s["n"]
        # sB reads A's doc under ab (the doc carries no third compartment's tag).
        # A held launch can keep writing after an intermediate settle. End
        # represents the last writer exiting and successful final settlement.
        held = hold and logged and not s["ended"]
        if held and pending is None:
            go("last writer exited, settlement complete", ended=True)
        if A not in knows and not s["ended"]:
            go("sB: reads A/to-b/doc under agreement ab (logged)", sB=(knows | {A}, logged | {A}, pending), D=s["D"] | {(A, B)})
        # sB writes n.
        if s["ended"]:
            pass
        elif pending is None:
            for what, new in (("all it knows", knows | {B}), ("only B's own", F({B}))):
                if shell:
                    go("sB: shell writes %s to work/n (bytes land)" % what, n=(new, tags, rel), sB=(knows, logged, ("tag", logged)))
                else:
                    go("sB: Write %s to work/n: the hook logs it with %s" % (what, sorted(logged)), n=(content, tags | logged, rel), sB=(knows, logged, ("land", new)))
        elif pending[0] == "tag":
            go("diff::settle tags work/n with %s" % sorted(pending[1]), n=(content, tags | pending[1], rel), sB=(knows, logged, None))
        else:
            go("sB: the Write's bytes land", n=(pending[1], tags, rel), sB=(knows, logged, None))
        # sB sends what it knows.
        if send_unchecked or not (logged - {B}):
            if not knows <= s["out"]:
                go("sB: sends on its channel", out=s["out"] | knows)
        # The person releases n when none of the tagged information is in it.
        if tags and rel != content and not (tags & content):
            go("person: cpt release work/n (reviewed: none of %s in it)" % sorted(tags), n=(content, tags, content))
        # Promote n to common.
        pr = s["pr"]
        foreign = {x for x in tags_now(s["n"]) if x != B}
        if pr == "idle" and s["k"] is None and not held:
            if tags_before_read:
                if promote_unchecked or not foreign:
                    go("promote: n carries no other compartment's tag", pr="checked")
            else:
                go("promote: reads work/n", pr=("read", content))
        elif pr == "checked":
            go("promote: reads work/n and writes common/k (logged: B -> common)", k=content, pr="done", D=s["D"] | {(B, COMMON)})
        elif isinstance(pr, tuple):
            if not release_by_disk:
                foreign = {x for x in tags_now(s["n"], read=pr[1]) if x != B}
            if promote_unchecked or not foreign:
                go("promote: n carries no other compartment's tag: writes common/k (logged: B -> common)", k=pr[1], pr="done", D=s["D"] | {(B, COMMON)})
            else:
                go("promote: n carries %s: refused" % sorted(foreign), pr="done")
        # sC reads common/k (promote wrote it without tags) and n under bc.
        if s["k"] is not None and not s["k"] <= s["sC"]:
            go("sC: reads common/k", sC=s["sC"] | s["k"])
        allowed = not held and (no_third_party or not {x for x in tags_now(s["n"]) if x != C})
        if not hook_split:
            if not content <= s["sC"] and allowed:
                go("sC: reads B/work/n under agreement bc (logged)", sC=s["sC"] | content, D=s["D"] | {(B, C)})
        elif not s["cpass"]:
            if allowed:
                go("sC: the hook allows reading B/work/n under bc (logged)", cpass=True, D=s["D"] | {(B, C)})
        else:
            go("sC: the Read tool reads B/work/n", sC=s["sC"] | content, cpass=False)
        return out

    def invariant(t):
        s = thaw(t)
        D = s["D"]
        ok = lambda x, place: x == place or (x, place) in D or (x, COMMON) in D
        places = [(B, s["sB"][0]), (B, s["n"][0]), (C, s["sC"]), (COMMON, s["k"] or F()), (OUT, s["out"] - {B})]
        for place, content in places:
            for x in content:
                if not ok(x, place):
                    return "%s's information reached %s without a decision" % (x, place)
        return None

    init_t = freeze(init)
    return init_t, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C4 information flow with origin tags")
    ok &= report("as fixed: file-tool writes, promote reads, then the tags of the bytes read", check(*model()))
    ok &= not report("promote reads, then the tags of the file now (expect a counterexample)", check(*model(release_by_disk=True)))
    ok &= not report("promote checks tags, then reads (the code before; expect a counterexample)", check(*model(tags_before_read=True)))
    ok &= not report("agreement read without the third-party check (expect a counterexample)", check(*model(no_third_party=True)))
    ok &= not report("promote without its tag check (expect a counterexample)", check(*model(promote_unchecked=True)))
    ok &= not report("channel without its refusal (expect a counterexample)", check(*model(send_unchecked=True)))
    ok &= not report("a release that outlives a change of content (expect a counterexample)", check(*model(release_sticky=True)))
    ok &= report("shell writes: hold disclosure until end and settlement", check(*model(shell=True, hold=True)))
    ok &= not report("shell writes without the hold (expect a counterexample)", check(*model(shell=True)))
    ok &= not report("the hook's check and the Read tool's read as two steps (expect a counterexample: not fixed, see README)", check(*model(hook_split=True)))
    sys.exit(0 if ok else 1)
