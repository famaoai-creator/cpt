#!/usr/bin/env python3
"""minutes-relay: carry a recorded meeting from the timer to the minutes, and say how the
recording machine is doing while it records.

Usage:
  cpt-playground --settings "$CPT" meeting-tick --live \\
    | minutes-relay.py handoff "$CPT" --folder <compartment folder> --compartment <c> \\
        --transcripts <Voice folder> --state <file> [--language ja]
  minutes-relay.py health "$CPT" --folder <compartment folder> --event <event> \\
        [--machine <absolute cpt-machine.py>] [--min-free-gb 5] [--min-battery 20] [--strict]

handoff reads one Playground meeting-tick report (cpt.meeting-tick/1) and, for each meeting
whose transcript Voice has finished (the tick's `transcript` is complete, or
`already-transcribed`), puts it where the kit's recipe reads it, through `cpt intake put`
(audited, never replacing an item, refused while the compartment is held):
  - the cleaned transcript of --language: transcripts/<event>.md (opens the minutes Work),
  - the raw transcript of each language, and the cleaned one of the others:
    materials/<event>--transcript.<lang>.md and <event>--transcript.<lang>.clean.md
    (cited by the minutes; they open no Work).
Materials go first and the transcript last, so the Work finds what it cites. A meeting
handed once is noted in --state (an operator's file outside the tree) and never handed
again, even after the inbox item has moved on. A meeting still being recorded or
transcribed waits for a later tick. Only names the tick gives are read, as plain file
names in --transcripts.

health asks cpt for the event's evidence (cpt capture-audio evidence), runs
segment-monitor on its newest closed segment, and adds the free space where the recording
is written and, where the machine says, the battery. It reports; it never starts or stops
a recording.

Prints cpt.minutes-relay/1 or cpt.minutes-relay-health/1 JSON. Exit 0; 1 when a meeting
could not be handed (handoff) or, with --strict, when health warns; 2 on bad input or a
cpt error (cpt.error/1 on stderr). Standard library only."""
import argparse
import hashlib
import json
import os
import re
import shutil
import tempfile
import subprocess
import sys

# cpt's conventions (cpt_client.py, next to this one).
HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, HERE)
from cpt_client import Cpt, CptError, fail, run, DONE, FOUND  # noqa: E402

MAX_TICK = 4 * 1024 * 1024
# cpt intake put: a plain name of at most 100 characters, at most 256 KiB of text.
NAME = re.compile(r"^[A-Za-z0-9_-][A-Za-z0-9._-]{0,99}$")
PUT_BYTES = 256 * 1024
EVENT = re.compile(r"^[A-Za-z0-9_-]{1,128}$")
LANG = re.compile(r"^[a-z]{2,3}$")
STATE_SCHEMA = "cpt.minutes-relay-state/1"


class Refused(Exception):
    """One meeting cannot be handed; the others still are."""


def absolute_folder(path, what):
    if not os.path.isabs(path) or not os.path.isdir(path):
        fail(f"{what} is an absolute path of a folder, not {path!r}", "usage")
    return os.path.realpath(path)


# ----- handoff -------------------------------------------------------------------------

def read_tick(stream):
    data = stream.buffer.read(MAX_TICK + 1)
    if len(data) > MAX_TICK:
        fail(f"the meeting-tick report is more than {MAX_TICK} bytes", "usage")
    try:
        tick = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as e:
        fail(f"the meeting-tick report is not JSON: {e}", "usage")
    if not isinstance(tick, dict) or tick.get("schema") != "cpt.meeting-tick/1" or not isinstance(tick.get("items"), list):
        fail("expected a cpt.meeting-tick/1 report (cpt-playground meeting-tick --live) on standard input", "usage")
    return tick


def load_state(path):
    if not os.path.isabs(path):
        fail(f"--state is an absolute path, not {path!r}", "usage")
    try:
        with open(path, encoding="utf-8") as f:
            state = json.load(f)
    except FileNotFoundError:
        return {"schema": STATE_SCHEMA, "handed": {}}
    except (OSError, ValueError, UnicodeDecodeError) as e:
        fail(f"{path}: {e}")
    if not isinstance(state, dict) or state.get("schema") != STATE_SCHEMA or not isinstance(state.get("handed"), dict):
        fail(f"{path}: not a {STATE_SCHEMA} file")
    return state


def save_state(path, state):
    with tempfile.NamedTemporaryFile("w", dir=os.path.dirname(path), delete=False, encoding="utf-8") as f:
        tmp = f.name
        json.dump(state, f, ensure_ascii=False, indent=1, sort_keys=True)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def finished(transcript):
    """Whether Voice has transcribed all of the meeting (what the tick says of it)."""
    return isinstance(transcript, dict) and (transcript.get("status") == "already-transcribed" or transcript.get("complete") is True)


def empty(transcript, language):
    """Whether the finished transcript holds no segment (the tick says segments: 0)."""
    files = transcript.get("files") if isinstance(transcript, dict) else None
    f = files.get(language) if isinstance(files, dict) else None
    return isinstance(f, dict) and f.get("segments") == 0


def transcript_file(folder, name):
    """A file the tick named, as a plain name in Voice's folder: a regular file, not a link."""
    if not isinstance(name, str) or not NAME.match(name) or name.startswith("."):
        raise Refused(f"the tick names a transcript file that is not a plain name: {name!r}")
    path = os.path.join(folder, name)
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        raise Refused(f"{name} is not in the transcripts folder") from None
    if not os.path.isfile(path) or os.path.islink(path):
        raise Refused(f"{name} is not a regular file")
    if st.st_size == 0 or st.st_size > PUT_BYTES:
        raise Refused(f"{name}: {st.st_size} bytes; cpt intake put takes 1 to {PUT_BYTES}")
    with open(path, "rb") as f:
        if not os.path.samestat(st, os.fstat(f.fileno())):
            raise Refused(f"{name} changed while opening")
        data = f.read(PUT_BYTES + 1)
    if not data or len(data) > PUT_BYTES:
        raise Refused(f"{name}: invalid transcript size")
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        raise Refused(f"{name} is not UTF-8 text") from None
    return data


def plan(event, files, folder, language):
    """The puts for one meeting, in order: (source, name, data). Materials, then the transcript."""
    if not isinstance(files, dict) or not files:
        raise Refused("the tick names no transcript files")
    if len(files) > 32:
        raise Refused("too many transcript languages (maximum 32)")
    if language not in files:
        raise Refused(f"no {language} transcript among {sorted(files)}")
    puts = []
    for lang in sorted(files):
        if not isinstance(lang, str) or not LANG.match(lang):
            raise Refused(f"the tick names a language that is not a language code: {lang!r}")
        f = files[lang]
        if not isinstance(f, dict):
            raise Refused(f"the tick's {lang} files are not named")
        puts.append(("materials", f"{event}--transcript.{lang}.md", transcript_file(folder, f.get("raw"))))
        if lang != language:
            puts.append(("materials", f"{event}--transcript.{lang}.clean.md", transcript_file(folder, f.get("clean"))))
    puts.append(("transcripts", f"{event}.md", transcript_file(folder, files[language].get("clean"))))
    for _, name, _ in puts:
        if not NAME.match(name):
            raise Refused(f"{name}: longer than cpt intake put's 100 characters (the event id is long)")
    return puts


def put(cpt, compartment, source, name, data, folder):
    """Keep transcript text out of argv. Only retry an identical delivery."""
    digest = hashlib.sha256(data).hexdigest()
    try:
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "item.md")
            with open(path, "xb") as f:
                f.write(data)
            a = cpt.call(["intake", "put", compartment, source, "--name", name, "--file", path], "cpt.intake-put/1")
    except CptError as e:
        if "is already there" in e.message:
            inbox = os.path.join(folder, "inbox", source)
            if os.path.realpath(inbox) == inbox and transcript_file(inbox, name) == data:
                return {"source": source, "name": name, "status": "already-there", "sha256": digest}
            raise Refused(f"{source}/{name} already exists with different content") from None
        raise Refused(f"cpt intake put {source}/{name}: {e.message}") from None
    if not a.held:
        raise Refused(f"cpt intake put {source}/{name} did not hold")
    return {"source": source, "name": name, "status": "put", "sha256": a.value.get("sha256")}


def handoff(args):
    folder = absolute_folder(args.folder, "--folder")
    transcripts = absolute_folder(args.transcripts, "--transcripts")
    if not LANG.match(args.language):
        fail(f"--language is a language code, not {args.language!r}", "usage")
    tick = read_tick(sys.stdin)
    state = load_state(args.state)
    cpt = Cpt(args.cpt, cwd=folder)
    where = cpt.call(["which", "."], "cpt.which/1").value
    if where.get("compartment") != args.compartment or os.path.realpath(where.get("label_dir") or "/") != folder:
        fail("--folder must be the folder of --compartment", "usage")
    if any(not isinstance(v, dict) or v.get("compartment") != args.compartment for v in state["handed"].values()):
        fail("use a separate --state file for each compartment", "usage")
    items = []
    for item in tick["items"]:
        if not isinstance(item, dict) or not isinstance(item.get("event"), str):
            continue
        event = item["event"]
        transcript = item.get("transcript")
        if transcript is None:
            continue
        if not EVENT.match(event):
            items.append({"event": event, "status": "not-handed", "error": "not an event id cpt gives"})
            continue
        if event in state["handed"]:
            items.append({"event": event, "status": "already-handed"})
            continue
        if isinstance(transcript, dict) and transcript.get("status") == "transcript-expired":
            items.append({"event": event, "status": "not-handed", "error": "its transcript files were removed (keep_days) before it was handed"})
            continue
        if not finished(transcript):
            items.append({"event": event, "status": "waiting"})
            continue
        if empty(transcript, args.language):
            # Voice finished, but no segment was recorded (a failed capture): the minutes
            # would be written from nothing, so nothing goes to the inbox.
            items.append({"event": event, "status": "empty", "error": "its transcript has no recorded segment"})
            continue
        try:
            puts = plan(event, transcript.get("files"), transcripts, args.language)
            done = [put(cpt, args.compartment, source, name, data, folder) for source, name, data in puts]
        except Refused as e:
            items.append({"event": event, "status": "not-handed", "error": str(e)})
            continue
        state["handed"][event] = {"compartment": args.compartment, "transcript": f"transcripts/{event}.md",
                                  "sha256": done[-1]["sha256"]}
        save_state(args.state, state)
        items.append({"event": event, "status": "handed", "puts": done})
    print(json.dumps({"schema": "cpt.minutes-relay/1", "compartment": args.compartment, "items": items}, ensure_ascii=False))
    return FOUND if any(i["status"] == "not-handed" for i in items) else DONE


# ----- health --------------------------------------------------------------------------

def battery(machine):
    if not machine:
        return None
    if not os.path.isabs(machine):
        fail("--machine needs the absolute path of cpt-machine.py", "usage")
    try:
        result = subprocess.run([sys.executable, machine, "probe", "--battery"], check=True,
                                capture_output=True, timeout=25)
        doc = json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError) as e:
        fail(f"machine probe: {e}")
    if not isinstance(doc, dict) or doc.get("schema") != "cpt.machine/1" or "battery" not in doc:
        fail("machine probe did not report battery status")
    b = doc["battery"]
    if b is not None and not (isinstance(b, dict) and type(b.get("percent")) is int
                              and 0 <= b["percent"] <= 100 and isinstance(b.get("on_ac"), bool)):
        fail("invalid battery status")
    return b


def segment_report(evidence):
    """segment-monitor (next to this program) on the newest closed segment."""
    p = subprocess.run([sys.executable, os.path.join(HERE, "segment-monitor.py"), "--last", "1"],
                       input=json.dumps(evidence).encode("utf-8"), capture_output=True, timeout=120)
    if p.returncode not in (0, 1):
        raise CptError("error", f"segment-monitor: {p.stderr.decode('utf-8', 'replace').strip()}")
    return json.loads(p.stdout)


def health(args):
    folder = absolute_folder(args.folder, "--folder")
    if not EVENT.match(args.event):
        fail(f"--event is an event id, not {args.event!r}", "usage")
    evidence = Cpt(args.cpt, cwd=folder).call(["capture-audio", "evidence", args.event], "cpt.capture-audio/1")
    if not evidence.held:
        fail(f"cpt does not hold evidence of {args.event}", "refused")
    report = segment_report(evidence.value)
    warnings = [w for w in report.get("warnings", []) if isinstance(w, str)]
    written = evidence.value.get("folder") if isinstance(evidence.value.get("folder"), str) else folder
    usage = shutil.disk_usage(written if os.path.isdir(written) else folder)
    free_gb = round(usage.free / 1024 ** 3, 1)
    if free_gb < args.min_free_gb:
        warnings.append(f"low-disk: {free_gb} GB free where the recording is written (below {args.min_free_gb} GB)")
    batt = battery(args.machine)
    if batt and not batt["on_ac"] and batt["percent"] < args.min_battery:
        warnings.append(f"low-battery: {batt['percent']}% on battery (below {args.min_battery}%)")
    segments = report.get("items", [])
    print(json.dumps({
        "schema": "cpt.minutes-relay-health/1",
        "event": args.event,
        "segments_verified": len(evidence.value.get("artifacts") or []),
        "newest": segments[-1] if segments else None,
        "missing_slots": report.get("missing_slots", []),
        "disk_free_gb": free_gb,
        "battery": batt,
        "warnings": warnings,
    }, ensure_ascii=False))
    return FOUND if args.strict and warnings else DONE


def main():
    p = argparse.ArgumentParser(prog="minutes-relay.py", add_help=True)
    sub = p.add_subparsers(dest="command", required=True)
    h = sub.add_parser("handoff")
    h.add_argument("cpt")
    h.add_argument("--folder", required=True)
    h.add_argument("--compartment", required=True)
    h.add_argument("--transcripts", required=True)
    h.add_argument("--state", required=True)
    h.add_argument("--language", default="ja")
    c = sub.add_parser("health")
    c.add_argument("cpt")
    c.add_argument("--folder", required=True)
    c.add_argument("--event", required=True)
    c.add_argument("--min-free-gb", type=float, default=5.0)
    c.add_argument("--machine")
    c.add_argument("--min-battery", type=int, default=20)
    c.add_argument("--strict", action="store_true")
    try:
        args = p.parse_args()
    except SystemExit as e:
        if e.code:
            fail("usage: minutes-relay.py handoff|health <absolute cpt> ... (see the program's header)", "usage")
        raise
    return handoff(args) if args.command == "handoff" else health(args)


if __name__ == "__main__":
    run(main)
