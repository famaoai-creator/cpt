#!/usr/bin/env python3
"""Turn the person's corrections of a compartment's Work into knowledge flags for its curator.

Usage: correction-flags.py /absolute/path/to/cpt /path/to/compartment [--coverage /absolute/path/to/cpt-work-coverage]

Run by the operator (a timer), outside every session, in one compartment. It asks whoever
the person let it use as `corrections` ([cpt.uses.corrections] of ext/knowledge-factory.toml,
the contract cpt.work-corrections-read/1), or where none is declared the `cpt-work-coverage`
beside cpt (or --coverage), for the person's rework, reject and acceptance withdrawals
after the last one it flagged, and puts one flag per correction in that compartment's
inbox/flags/ (`cpt intake put`), where the knowledge-factory recipe `curate` opens the
curator's work. A flag is a pointer only (the Work, the audit line, the review rounds): the
curator reads the Work and the rounds itself, so what it read keeps its origin tags. The
cursor (`corrections.after_line`) is kept in `cpt store` (extension `knowledge-factory`,
scope the compartment) and moves only past flags that are in the inbox.

A flag's name is `corr-<work>-<audit line>.md`; a put of a name already there is taken as
done, so a run that stopped half way is run again safely.

Exit 0 done (the answer says which flags were put); 2 an error (nothing past the last flag
put is marked done).
"""
import json
import os
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import Cpt, CptError, run  # noqa: E402

SCHEMA = "cpt.correction-flags/1"
EXT = "knowledge-factory"
KEY = "corrections.after_line"
USE = "corrections"
CONTRACT = "cpt.work-corrections-read/1"
SOURCE = "flags"
EVENTS = ("rework", "reject", "acceptance_withdrawn")
WORK_ID = re.compile(r"^[A-Za-z0-9_-]{1,40}$")
ROUND = re.compile(r"^[A-Za-z0-9._@-]{1,100}--review-[0-9]{3}\.json$")
MAX_ANSWER = 4 * 1024 * 1024


def usage():
    raise CptError("usage", "correction-flags.py /absolute/path/to/cpt /path/to/compartment [--coverage /absolute/path/to/cpt-work-coverage]")


def store(client, compartment, op, **more):
    request = {"schema": "cpt.store/1", "op": op, "ext": EXT, "scope": compartment, "key": KEY}
    request.update(more)
    return client.send(["store"], request, "cpt.store/1", 1024 * 1024, timeout=60)


def cursor(client, compartment):
    """The audit line flagged last, and the version of the key (0: never written)."""
    v = store(client, compartment, "kv.get").value
    if not v.get("found"):
        return 0, 0
    after, version = v.get("value"), v.get("version")
    if isinstance(after, bool) or not isinstance(after, int) or after < 0 or isinstance(version, bool) or not isinstance(version, int) or version < 1:
        raise CptError("error", f"the store's {KEY} is not an audit line: a person fixes or deletes it")
    return after, version


def flag_text(c):
    """The flag: where to read the correction, never what the person said."""
    rounds = ", ".join(c["review_rounds"])
    return (
        "---\n"
        "target: missing\n"
        "kind: wrong\n"
        "source: correction\n"
        f"work: {c['work']}\n"
        f"event: {c['event']}\n"
        f"audit_line: {c['audit_line']}\n"
        f"rounds: [{rounds}]\n"
        "---\n\n"
        f"The person corrected work {c['work']} ({c['event']}). Read it with the cpt tool work_show "
        "and its review rounds in inbox/reviews/, then follow the curator skill's section on correction flags.\n"
    )


def checked(answer, compartment, after):
    """The corrections of `answer`, each checked: the compartment asked, after the cursor, in order."""
    if answer.get("compartment") != compartment or answer.get("after") != after:
        raise CptError("protocol", "the corrections are of another compartment or cursor")
    items = answer.get("corrections")
    if not isinstance(items, list) or len(items) > 200 or not isinstance(answer.get("truncated"), bool):
        raise CptError("protocol", "the corrections are not a list of at most 200")
    last = after
    for c in items:
        line = c.get("audit_line") if isinstance(c, dict) else None
        rounds = c.get("review_rounds") if isinstance(c, dict) else None
        if (
            isinstance(line, bool)
            or not isinstance(line, int)
            or line <= last
            or not isinstance(c.get("work"), str)
            or not WORK_ID.match(c["work"])
            or c.get("event") not in EVENTS
            or not isinstance(rounds, list)
            or len(rounds) > 20
            or not all(isinstance(r, str) and ROUND.match(r) for r in rounds)
        ):
            raise CptError("protocol", f"there is a correction that is not one: {str(c)[:200]}")
        last = line
    return items


def corrections(client, coverage, compartment, after):
    """What the provider the person named answers; `coverage` is the program where none is declared."""
    if coverage is not None:
        return Cpt(coverage, cwd=client.cwd).call(["--corrections", compartment, "--after", str(after)], "cpt.work-corrections/1", MAX_ANSWER, timeout=600).value
    answer = client.use(EXT, USE, compartment, CONTRACT, {"after": after}, within=600, max_bytes=MAX_ANSWER)
    if not answer.held:
        raise CptError("unavailable", f"{answer.value.get('message')}: no flag was put")
    return answer.value


def main(argv):
    if len(argv) not in (2, 4) or (len(argv) == 4 and argv[2] != "--coverage"):
        usage()
    exe, folder = argv[0], argv[1]
    coverage = argv[3] if len(argv) == 4 else None
    if not os.path.isabs(exe) or (coverage is not None and not os.path.isabs(coverage)):
        raise CptError("usage", "give cpt and cpt-work-coverage as absolute paths")
    folder = os.path.realpath(folder)
    client = Cpt(exe, cwd=folder)
    if client.call(["caller"], "cpt.caller/1", timeout=30).value.get("session"):
        raise CptError("people_only", "run correction-flags outside cpt sessions (the operator's timer)")
    compartment = client.call(["which", "."], "cpt.which/1", timeout=30).value.get("compartment")
    if not isinstance(compartment, str) or not compartment:
        raise CptError("usage", f"{folder} is not a compartment's folder")

    if USE not in (client.call(["settings", EXT], "cpt.settings/1", timeout=30).value.get("uses") or []):
        coverage = coverage or os.path.join(os.path.dirname(exe), "cpt-work-coverage")
    elif coverage is not None:
        raise CptError("usage", f"ext/{EXT}.toml names who gives the corrections ([cpt.uses.{USE}]): leave --coverage out")

    after, version = cursor(client, compartment)
    answer = corrections(client, coverage, compartment, after)
    items = checked(answer, compartment, after)

    put, present, done, failure = [], [], after, None
    for c in items:
        name = f"corr-{c['work'].lower()}-{c['audit_line']}.md"
        try:
            v = client.call(["intake", "put", compartment, SOURCE, "--name", name, "--text", flag_text(c)], "cpt.intake-put/1", 1024 * 1024, timeout=60)
            if not v.held or v.value.get("compartment") != compartment or v.value.get("source") != SOURCE:
                raise CptError("protocol", "cpt did not confirm the flag in the compartment's inbox")
            put.append(name)
        except CptError as e:
            if "already there" not in e.message:
                failure = e
                break
            present.append(name)
        done = c["audit_line"]
    if done != after:
        moved = store(client, compartment, "kv.cas", value=done, version=version).value
        if moved.get("committed") is not True:
            raise CptError("error", f"{KEY} changed while flagging (another run?): its flags are in the inbox; run again")
    if failure is not None:
        raise failure
    out = {"schema": SCHEMA, "compartment": compartment, "after": after, "cursor": done, "put": put, "already_there": present, "truncated": answer["truncated"]}
    sys.stdout.write(json.dumps(out, ensure_ascii=False) + "\n")
    return 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
