#!/usr/bin/env python3
"""materials-prep: bring one meeting's materials into the compartment, only as its
cpt.source-ledger/1 definitions say.

Usage:
  materials-prep.py --cpt <cpt> --compartment <c> --event <event id>
                    [--source materials] [--ext materials-prep]

Run outside sessions (a person, a scheduler), in the tree. It asks cpt for everything:
  - the compartment's ledgers: cpt def list / cpt def show (cpt.source-ledger/1). No ledger:
    it says so and does nothing;
  - the meeting: cpt agenda (the entry whose refs name meeting:<event> or intake:<src>/<event>);
  - where materials land: the compartment's drop source (cpt intake status, drop_into of
    [intake.<source>], kind = "drop"). It writes nowhere else;
  - a connector's tools: cpt act read (only the connector's reads, as the compartment);
  - a person's confirmation: cpt dialog (confirm, in the person's queue; registered as
    <config>/ext/<ext>.toml with [cpt] scopes = ["<c>"]).

For each [[source]] of a ledger:
  how = "connector:<conn>:<search tool>"  search with args (strings may hold {title}, {date},
      {event}), take the first `take` items (items = JSON pointer, default /items; id = /id),
      then read each with `fetch` (a tool of the same connector, called with {"id": ...},
      answering name, content_base64 and optionally sha256). confirm = true: nothing is
      searched or fetched until the person answers yes in the queue (run again after).
  how = "file"     where = a path in the compartment: recorded (sha256), not copied.
  how = "person"   listed under ask_person: never fetched another way.
  anything else    refused.
An item older than `fresh` (e.g. "30d", "12h") before the meeting's start is listed as
stale, not fetched.

Fetched files land as <drop>/<event-sid>--<kind>--<source-id>--<name>, and the record of the run as
<drop>/<event-sid>--materials.json (cpt.materials/1: what, from which connector and tool,
the source's id, sha256, bytes). cpt intake poll takes them in (and logs their hashes); the
source has no recipe, so no Work opens for them: they are material for the minutes Work.

Prints cpt.materials/1 JSON. Exit 0 when done (things may still wait for the person), 2 when
a source failed or on bad input (cpt.error/1 on stderr). Standard library only."""
import base64
import datetime
import hashlib
import json
import os
import re
import subprocess
import sys

# What the kit's programs share (kitlib.py, next to this one).
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kitlib import fail, run  # noqa: E402


MAX_FILE = 16 << 20
MAX_TAKE = 10
NAME_MAX = 100


class Cpt:
    def __init__(self, exe):
        self.exe = exe

    def run(self, args, stdin=None):
        p = subprocess.run([self.exe] + args, input=stdin, capture_output=True, text=True)
        try:
            v = json.loads(p.stdout) if p.stdout.strip() else None
        except json.JSONDecodeError:
            v = None
        err = next((l for l in (p.stderr or "").splitlines() if l.strip() and not l.startswith("{")), "")
        return p.returncode, v, err.removeprefix("cpt: ").strip()

    def must(self, args, stdin=None):
        code, v, err = self.run(args, stdin)
        if v is None:
            fail(f"cpt {' '.join(args[:2])}: {err or 'no answer'}")
        return v


def body(v):
    """The answer of cpt's JSON without its schema wrapper."""
    if isinstance(v, dict) and "schema" in v and len(v) == 2:
        return next(x for k, x in v.items() if k != "schema")
    return v


def sid(text):
    s = re.sub(r"[^A-Za-z0-9._-]", "_", text)[:64]
    if s != text:
        s = f"{s[:55]}-{hashlib.sha256(text.encode()).hexdigest()[:8]}"
    return s


def take_of(s):
    """How many items a source takes: 0..MAX_TAKE (3 when not given; more is MAX_TAKE). None
    when `take` is not a whole number of 0 or more (the source's error)."""
    v = s.get("take", 3)
    if isinstance(v, bool) or not isinstance(v, int) or v < 0:
        return None
    return min(v, MAX_TAKE)


def safe_name(name):
    n = "".join(ch for ch in name if ch.isprintable() and ch not in "/\\:*?\"<>|")
    n = n.strip().lstrip(".").replace(" ", "_")
    if len(n) > NAME_MAX:
        stem, dot, ext = n.rpartition(".")
        n = (stem[: NAME_MAX - len(ext) - 1] + "." + ext) if dot and len(ext) <= 10 else n[:NAME_MAX]
    return n or "file"


def pointer(v, p):
    if not p:
        return v
    for part in p.lstrip("/").split("/"):
        part = part.replace("~1", "/").replace("~0", "~")
        if isinstance(v, list):
            v = v[int(part)] if part.isdigit() and int(part) < len(v) else None
        elif isinstance(v, dict):
            v = v.get(part)
        else:
            return None
    return v


def parse_time(s):
    if not isinstance(s, str) or not s:
        return None
    try:
        t = datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))
    except ValueError:
        try:
            t = datetime.datetime.fromisoformat(s[:10])
        except ValueError:
            return None
    return t if t.tzinfo else t.replace(tzinfo=datetime.timezone.utc)


def seconds(fresh):
    m = re.fullmatch(r"(\d{1,5})([dhm])", fresh or "")
    if not m:
        return None
    return int(m.group(1)) * {"d": 86400, "h": 3600, "m": 60}[m.group(2)]


def render(value, fields):
    """Fill {title} {date} {event} in a ledger's strings; an unknown name is an error."""
    if isinstance(value, str):
        def one(m):
            k = m.group(1)
            if k not in fields:
                raise ValueError(f"{{{k}}} is not a meeting field ({', '.join('{' + f + '}' for f in fields)})")
            return fields[k]
        return re.sub(r"\{([a-z_]+)\}", one, value)
    if isinstance(value, dict):
        return {k: render(x, fields) for k, x in value.items()}
    if isinstance(value, list):
        return [render(x, fields) for x in value]
    return value


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def write_new(path, data):
    """Write `data` at `path` through a dot-file (which intake does not take) and a rename."""
    tmp = os.path.join(os.path.dirname(path), "." + os.path.basename(path) + ".part")
    with open(tmp, "wb") as f:
        f.write(data)
    os.replace(tmp, path)


def main():
    args, it = {}, iter(sys.argv[1:])
    for a in it:
        if a in ("--cpt", "--compartment", "--event", "--source", "--ext"):
            args[a[2:]] = next(it, None) or fail(f"{a} needs a value")
        else:
            fail("usage: materials-prep.py --cpt <cpt> --compartment <c> --event <event id> [--source materials] [--ext materials-prep]")
    for k in ("cpt", "compartment", "event"):
        if k not in args:
            fail(f"--{k} is required")
    c, event = args["compartment"], args["event"]
    source_name, ext = args.get("source", "materials"), args.get("ext", "materials-prep")
    cpt = Cpt(args["cpt"])
    out = {"schema": "cpt.materials/1", "compartment": c, "event": event, "status": "done",
           "ledgers": [], "items": [], "waiting": [], "declined": [], "ask_person": [], "stale": [], "errors": []}

    # 1. The ledgers: none, nothing.
    listed = body(cpt.must(["def", "list", c, "--type", "cpt.source-ledger/1"]))
    listed = listed.get("items", []) if isinstance(listed, dict) else (listed or [])
    ledgers = []
    for d in listed:
        if d.get("error"):
            out["errors"].append({"ledger": d.get("name"), "error": d["error"]})
            continue
        shown = body(cpt.must(["def", "show", c, "cpt.source-ledger/1", d["name"]]))
        content = shown.get("content") if isinstance(shown, dict) else None
        if not isinstance(content, dict) or content.get("schema") != "cpt.source-ledger/1":
            out["errors"].append({"ledger": d["name"], "error": "not a cpt.source-ledger/1 definition"})
            continue
        ledgers.append((d["name"], d.get("sha256"), content))
        out["ledgers"].append({"name": d["name"], "sha256": d.get("sha256")})
    if not ledgers:
        out["status"] = "no-ledger"
        out["note"] = f"{c} has no cpt.source-ledger/1 definition: nothing is taken. Add one with cpt def add {c} <ledger.toml> (kits/meeting-minutes/types/source-ledger.md)."
        print(json.dumps(out, ensure_ascii=False))
        return 0

    # 2. Where materials land: this compartment's drop source, nowhere else.
    status = body(cpt.must(["intake", "status"]))
    rows = status.get("items", status) if isinstance(status, dict) else status
    drop = next((r.get("drop_into") for r in rows or [] if r.get("compartment") == c and r.get("source") == source_name and r.get("kind") == "drop"), None)
    if not drop:
        fail(f"{c} has no drop source '{source_name}': its label needs [intake.{source_name}] kind = \"drop\" (no recipe: materials open no Work)")
    os.makedirs(drop, exist_ok=True)

    # 3. The meeting.
    agenda = body(cpt.must(["agenda", "--compartment", c, "--all"]))
    entries = agenda.get("items", agenda) if isinstance(agenda, dict) else agenda
    want = {f"meeting:{event}"}
    meeting = next((e for e in entries or [] if any(r in want or (r.startswith("intake:") and r.rsplit("/", 1)[-1] == event) for r in e.get("refs", []))), None)
    if meeting is None:
        fail(f"no meeting {event} on {c}'s agenda (an entry with ref meeting:{event} or intake:<source>/{event})")
    start = parse_time(meeting.get("start"))
    fields = {"title": meeting.get("title", ""), "date": (meeting.get("start") or "")[:10], "event": event}
    out["meeting"] = {"title": meeting.get("title"), "start": meeting.get("start"), "end": meeting.get("end"), "agenda": meeting.get("id")}
    esid = sid(event)

    manifest_path = os.path.join(drop, f"{esid}--materials.json")
    before = {}
    try:
        with open(manifest_path, encoding="utf-8") as f:
            for i in json.load(f).get("items", []):
                before[(i.get("kind"), i.get("sha256"))] = i.get("fetched_at")
    except (OSError, ValueError):
        pass
    now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat()

    for lname, _, ledger in ledgers:
        for n, s in enumerate(ledger.get("source", []) or []):
            if not isinstance(s, dict):
                continue
            kind = s.get("kind") or f"source-{n + 1}"
            label = {"ledger": lname, "kind": kind, "what": s.get("what")}
            if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,39}", kind):
                out["errors"].append({**label, "error": "kind is 1 to 40 of a-z, 0-9, - and _"})
                continue
            how = s.get("how", "")
            take = take_of(s)
            if take is None and how != "person":
                out["errors"].append({**label, "error": f"take {s.get('take')!r}: a whole number, 0 to {MAX_TAKE}"})
                continue
            fresh = s.get("fresh")
            limit = seconds(fresh) if fresh else None
            if fresh and limit is None:
                out["errors"].append({**label, "error": f"fresh {fresh!r}: a number and d, h or m"})
                continue

            def is_stale(t):
                return limit is not None and t is not None and start is not None and (start - t).total_seconds() > limit

            if how == "person":
                out["ask_person"].append({**label, "note": s.get("note")})
                continue
            if how == "file":
                where = s.get("where", "")
                comp_dir = os.path.dirname(os.path.dirname(drop.rstrip("/")))
                comp_real = os.path.realpath(comp_dir)
                path = os.path.realpath(os.path.join(comp_dir, where))
                if os.path.isabs(where) or not path.startswith(comp_real + os.sep):
                    out["errors"].append({**label, "error": "where is a path inside the compartment"})
                    continue
                files = [path] if os.path.isfile(path) else sorted(
                    (os.path.join(path, f) for f in os.listdir(path) if not f.startswith(".") and os.path.isfile(os.path.join(path, f))),
                    key=os.path.getmtime, reverse=True) if os.path.isdir(path) else []
                # A link inside the compartment to a file outside it is not listed.
                files = [p for p in files if os.path.realpath(p).startswith(comp_real + os.sep)]
                for p in files[:take]:
                    t = datetime.datetime.fromtimestamp(os.path.getmtime(p), datetime.timezone.utc)
                    row = {**label, "how": "file", "path": os.path.relpath(os.path.realpath(p), comp_real), "sha256": sha256_file(p), "bytes": os.path.getsize(p)}
                    (out["stale"] if is_stale(t) else out["items"]).append(row)
                continue
            m = re.fullmatch(r"connector:([A-Za-z0-9_.-]+):([A-Za-z0-9_.-]+)", how)
            if not m:
                out["errors"].append({**label, "error": f"how {how!r}: connector:<name>:<tool>, file or person"})
                continue
            conn, tool = m.groups()
            fetch = s.get("fetch")
            if not isinstance(fetch, str) or not re.fullmatch(r"[A-Za-z0-9_.-]+", fetch):
                out["errors"].append({**label, "error": "a connector source names its fetch tool (fetch = \"<tool>\")"})
                continue
            try:
                call_args = render(s.get("args", {}), fields)
            except ValueError as e:
                out["errors"].append({**label, "error": str(e)})
                continue
            if s.get("confirm") is True:
                prompt = (f"Fetch the materials \"{s.get('what') or kind}\" for the meeting \"{fields['title']}\" ({fields['date']}) "
                          f"through {conn}:{tool} with {json.dumps(call_args, ensure_ascii=False)} into {c}'s inbox/{source_name}/? "
                          f"(source ledger {lname}, {kind})")
                req = {"schema": "cpt.dialog/1", "op": "ask", "ext": ext, "scope": c, "kind": "confirm", "prompt": prompt[:1900],
                       "reference": f"materials:{esid}:{kind}"[:128]}
                code, v, err = cpt.run(["dialog"], json.dumps(req, ensure_ascii=False))
                q = body(v) if v else None
                if not isinstance(q, dict) or "status" not in q:
                    out["errors"].append({**label, "error": f"the person's confirmation could not be asked: {err or v}"})
                    continue
                if q.get("status") != "answered" or q.get("value") not in ("yes", "no"):
                    out["waiting"].append({**label, "question": q.get("id"), "next": "the person answers in cpt queue; run materials-prep again"})
                    continue
                if q.get("value") != "yes":
                    out["declined"].append({**label, "question": q.get("id")})
                    continue
            code, v, err = cpt.run(["act", "read", c, "--tool", f"{conn}:{tool}", "--args", json.dumps(call_args, ensure_ascii=False), "--ext", ext])
            r = body(v) if v else None
            if not isinstance(r, dict) or r.get("outcome") != "ok":
                out["errors"].append({**label, "error": (r or {}).get("error") or err or "the search failed"})
                continue
            found = pointer(r.get("values"), s.get("items", "/items"))
            if not isinstance(found, list):
                out["errors"].append({**label, "error": "the search's answer has no list at " + s.get("items", "/items")})
                continue
            for item in found[:take]:
                iid = pointer(item, s.get("id", "/id"))
                if not isinstance(iid, (str, int)):
                    continue
                iid = str(iid)
                if is_stale(parse_time(pointer(item, "/modified_at"))):
                    out["stale"].append({**label, "source_id": iid, "modified_at": pointer(item, "/modified_at")})
                    continue
                code, v, err = cpt.run(["act", "read", c, "--tool", f"{conn}:{fetch}", "--args", json.dumps({"id": iid}), "--ext", ext])
                g = body(v) if v else None
                vals = g.get("values") if isinstance(g, dict) and g.get("outcome") == "ok" else None
                if not isinstance(vals, dict) or not isinstance(vals.get("content_base64"), str):
                    out["errors"].append({**label, "source_id": iid, "error": (g or {}).get("error") or err or "the fetch answered no content_base64"})
                    continue
                try:
                    data = base64.b64decode(vals["content_base64"], validate=True)
                except ValueError:
                    out["errors"].append({**label, "source_id": iid, "error": "content_base64 is not base64"})
                    continue
                digest = hashlib.sha256(data).hexdigest()
                if len(data) > MAX_FILE or (vals.get("sha256") and vals["sha256"] != digest):
                    out["errors"].append({**label, "source_id": iid, "error": "too large, or not the sha256 the connector gave"})
                    continue
                # The source id keeps two items of one name (in two folders) apart.
                name = f"{esid}--{kind}--{safe_name(iid)}--{safe_name(str(vals.get('name') or iid))}"
                path = os.path.join(drop, name)
                if not (os.path.isfile(path) and sha256_file(path) == digest):
                    write_new(path, data)
                out["items"].append({**label, "how": "connector", "connection": conn, "tool": fetch, "source_id": iid,
                                     "name": vals.get("name"), "modified_at": vals.get("modified_at"),
                                     "path": f"inbox/{source_name}/{name}", "sha256": digest, "bytes": len(data),
                                     "fetched_at": before.get((kind, digest)) or now,
                                     "answer_sha256": g.get("answer_sha256")})

    manifest = {k: out[k] for k in ("schema", "compartment", "event", "meeting", "ledgers", "items", "waiting", "declined", "ask_person", "stale")}
    write_new(manifest_path, (json.dumps(manifest, ensure_ascii=False, indent=1) + "\n").encode())
    out["manifest"] = f"inbox/{source_name}/{esid}--materials.json"
    if out["waiting"]:
        out["status"] = "waiting"
    elif out["errors"]:
        out["status"] = "incomplete"
    print(json.dumps(out, ensure_ascii=False))
    return 2 if out["errors"] else 0


if __name__ == "__main__":
    run(main)
