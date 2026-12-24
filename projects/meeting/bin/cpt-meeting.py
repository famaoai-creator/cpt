#!/usr/bin/env python3
"""Production meeting orchestration for CPT.

One tick reads a fresh calendar snapshot, asks cpt to record meetings that are due, resumes
Voice transcription as segments close, and publishes a completed clean transcript through
`cpt intake put` (never by writing a compartment inbox directly).

Usage:
  cpt-meeting.py /absolute/path/to/cpt tick [--live]

Operator settings in <config>/ext/meeting.toml:
  folder = "/absolute/path/to/company-a"        # a folder inside the compartment
  calendar_snapshot = "/absolute/path/calendar.json"
  max_snapshot_age_seconds = 300
  source = "transcripts"                        # drop source, default transcripts
  events = ["manual-event-id"]                  # optional exact-window grants

  [voice]
  command = "/absolute/path/to/cpt-voice"
  provider = "local"
  publish = true

  [join]                                        # optional: open the meeting's link when it starts
  command = ["/usr/bin/open"]                   # an absolute program; the link is its last argument
  hosts = ["meet.google.com", "*.zoom.us"]      # only links to these are opened
  opened = "/absolute/operator/joined"          # an existing folder: one mark per meeting opened
"""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

from cpt_client import Cpt, CptError, run

SCHEMA = "cpt.meeting-orchestration-tick/1"
CALENDAR_SCHEMAS = {"cpt.meeting-calendar/1", "cpt.calendar-events/1"}
MAX_CALENDAR = 256 * 1024
MAX_TRANSCRIPT = 256 * 1024
MAX_VOICE_OUTPUT = 1024 * 1024
MAX_WORKER_ERRORS = 512
RULE_LEAD_SECONDS = 10 * 60
RULE_OVERRUN_SECONDS = 30 * 60
JOIN_LEAD_SECONDS = 2 * 60
HOST = re.compile(r"(\*\.)?[a-z0-9-]+(\.[a-z0-9-]+)+\Z")
EVENT_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}\Z")


def fail(message):
    raise ValueError(message)


def absolute(value, key):
    if not isinstance(value, str) or not value or len(value) > 1000 or any(ord(c) < 32 for c in value):
        fail(f"{key} must be an absolute path")
    path = Path(value)
    if not path.is_absolute():
        fail(f"{key} must be an absolute path")
    return path


def text(value, key, limit=300):
    if not isinstance(value, str) or not value or len(value) > limit or any(ord(c) < 32 for c in value):
        fail(f"{key} must be text of at most {limit} characters")
    return value


def integer(value, key, low, high):
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        fail(f"{key} must be {low}–{high}")
    return value


def read_settings(cpt):
    answer = cpt.call(["settings", "meeting"], "cpt.settings/1", timeout=30)
    if not answer.held or not isinstance(answer.value.get("settings"), dict):
        fail("cpt did not return ext/meeting.toml settings")
    settings = answer.value["settings"]
    unknown = sorted(set(settings) - {"folder", "calendar_snapshot", "max_snapshot_age_seconds", "source", "events", "voice", "join"})
    if unknown:
        fail(f"ext/meeting.toml has unknown key {unknown[0]!r}")
    folder = absolute(settings.get("folder"), "folder").resolve(strict=True)
    snapshot = absolute(settings.get("calendar_snapshot"), "calendar_snapshot")
    max_age = integer(settings.get("max_snapshot_age_seconds", 300), "max_snapshot_age_seconds", 1, 3600)
    source = text(settings.get("source", "transcripts"), "source", 100)
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", source):
        fail("source must use lowercase letters, digits, _ or -")
    events = settings.get("events", [])
    if not isinstance(events, list) or len(events) > 256 or any(not isinstance(x, str) or not x or len(x) > 300 or any(ord(c) < 32 for c in x) for x in events):
        fail("events must be a list of at most 256 event ids")
    voice = settings.get("voice")
    if voice is not None:
        if not isinstance(voice, dict) or sorted(set(voice) - {"command", "provider", "publish", "prompt_file"}):
            fail("voice may have command, provider, publish and prompt_file")
        voice = {
            "command": absolute(voice.get("command"), "voice.command"),
            "provider": text(voice.get("provider"), "voice.provider", 100),
            "publish": voice.get("publish", True),
            "prompt_file": voice.get("prompt_file"),
        }
        if not isinstance(voice["publish"], bool):
            fail("voice.publish must be true or false")
        if voice["prompt_file"] is not None:
            prompt = text(voice["prompt_file"], "voice.prompt_file", 200)
            if "/" in prompt or prompt.startswith(".") or not prompt.endswith(".txt"):
                fail("voice.prompt_file must be a plain .txt file name in the Voice folder")
            voice["prompt_file"] = prompt
    join = settings.get("join")
    if join is not None:
        if not isinstance(join, dict) or set(join) != {"command", "hosts", "opened"}:
            fail("join has command, hosts and opened")
        command, hosts = join["command"], join["hosts"]
        if not isinstance(command, list) or not 1 <= len(command) <= 20:
            fail("join.command is a list: an absolute program and its arguments")
        if not isinstance(hosts, list) or not 1 <= len(hosts) <= 50 or any(not isinstance(h, str) or not HOST.match(h) for h in hosts):
            fail("join.hosts is a list of host names in lower case (*.zoom.us for the names under zoom.us)")
        join = {"command": [str(absolute(command[0], "join.command"))] + [text(a, "join.command", 1000) for a in command[1:]],
                "hosts": hosts, "opened": absolute(join["opened"], "join.opened")}
        if not join["opened"].is_dir():
            fail("join.opened must be an existing folder")
    scopes = answer.value.get("scopes")
    if not isinstance(scopes, list) or len(scopes) > 256 or any(not isinstance(x, str) or not x or len(x) > 100 or any(ord(c) < 32 for c in x) for x in scopes):
        fail("cpt did not return ext/meeting.toml's accepted [cpt] scopes")
    return {"folder": folder, "snapshot": snapshot, "max_age": max_age, "source": source, "events": set(events), "voice": voice, "join": join, "scopes": set(scopes)}


def read_calendar(path, now, max_age):
    if path.is_symlink():
        fail("calendar snapshot must not be a link")
    with open(path, "rb") as stream:
        data = stream.read(MAX_CALENDAR + 1)
    if len(data) > MAX_CALENDAR:
        fail("calendar snapshot exceeds 256 KiB")
    try:
        value = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        fail("calendar snapshot is not valid JSON")
    if not isinstance(value, dict) or value.get("schema") not in CALENDAR_SCHEMAS or not isinstance(value.get("events"), list):
        fail("calendar snapshot must be cpt.meeting-calendar/1 or cpt.calendar-events/1")
    generated = integer(value.get("generated_at_unix"), "generated_at_unix", 0, 4102444800)
    if not now - max_age <= generated <= now:
        fail("calendar snapshot is stale or from the future")
    events = []
    seen = set()
    for raw in value["events"]:
        if not isinstance(raw, dict):
            fail("a calendar event is not an object")
        event_id = text(raw.get("id"), "event id", 300)
        if event_id in seen:
            fail("calendar snapshot contains duplicate event IDs")
        seen.add(event_id)
        start = integer(raw.get("start_unix"), "event start_unix", 0, 4102444800)
        end = integer(raw.get("end_unix"), "event end_unix", 0, 4102444800)
        if end <= start:
            fail("an event ends before it starts")
        confirmed = raw.get("confirmed")
        if not isinstance(confirmed, bool):
            fail("event confirmed must be true or false")
        events.append({"id": event_id, "start": start, "end": end, "confirmed": confirmed, "join_url": raw.get("join_url")})
    events.sort(key=lambda e: (e["start"], e["id"]))
    return events


def voice_json(command, args, cwd):
    try:
        done = subprocess.run(
            [str(command)] + args,
            cwd=str(cwd),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=900,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        fail(f"voice transcription did not finish: {type(exc).__name__}")
    if len(done.stdout) > MAX_VOICE_OUTPUT:
        fail("voice transcription output exceeded 1 MiB")
    if done.returncode != 0:
        detail = done.stderr.decode("utf-8", "replace").replace("\n", " ")[:MAX_WORKER_ERRORS]
        fail(f"voice transcription failed: {detail}")
    try:
        return json.loads(done.stdout.decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        fail("voice transcription did not answer JSON")


def allowed_link(url, hosts):
    """Whether the link is plain https, on its usual port, to a host the operator names."""
    if not isinstance(url, str) or len(url) > 1000 or not re.fullmatch(r"https://[!-~]+", url) or "\\" in url:
        return False
    try:
        parts = urlsplit(url)
        host, port = parts.hostname, parts.port
    except ValueError:
        return False
    if not host or "@" in parts.netloc or port not in (None, 443):
        return False
    return any(host == h or (h.startswith("*.") and host.endswith(h[1:])) for h in hosts)


def join_meeting(join, event):
    """Open the meeting's link for the person, once: the mark is made before the link is opened,
    so two ticks at a time open it once, and a tick that dies does not open it again."""
    if event["join_url"] is None:
        return {"status": "no-link"}
    if not allowed_link(event["join_url"], join["hosts"]):
        return {"status": "refused", "reason": "the link is not https to one of join.hosts"}
    mark = join["opened"] / hashlib.sha256(f"{event['id']}\n{event['start']}".encode("utf-8")).hexdigest()
    try:
        os.close(os.open(mark, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600))
    except FileExistsError:
        return {"status": "already-opened"}
    try:
        # In its own session, and never stopped: it may be the browser the meeting runs in.
        started = subprocess.Popen(join["command"] + [event["join_url"]], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    except OSError as exc:
        mark.unlink()  # nothing was started: the next tick may try again
        return {"status": "failed", "reason": type(exc).__name__}
    try:
        code = started.wait(timeout=10)
    except subprocess.TimeoutExpired:
        return {"status": "opened"}
    return {"status": "opened"} if code == 0 else {"status": "failed", "reason": f"the program ended with {code}; it is not tried again"}


def covers(event, start, end, manual=False):
    if manual:
        return (start, end) == (event["start"], event["end"])
    return event["start"] - RULE_LEAD_SECONDS <= start <= event["start"] and event["end"] <= end <= event["end"] + RULE_OVERRUN_SECONDS


def evidence_for(client, event, manual=False):
    answer = client.call(["capture-audio", "evidence", event["id"]], "cpt.capture-audio/1", 4 * 1024 * 1024, timeout=30)
    value = answer.value
    if not answer.held or value.get("event") != event["id"]:
        fail("meeting evidence is missing or names another event")
    start = value.get("start_unix")
    end = value.get("end_unix")
    if not isinstance(start, int) or not isinstance(end, int) or not covers(event, start, end, manual):
        fail("meeting evidence does not match the scheduled occurrence")
    if not isinstance(value.get("compartment"), str) or not value["compartment"]:
        fail("meeting evidence has no compartment")
    return value, (start, end)


def transcribe(client, cpt_path, voice, event, manual=False, compartment=None):
    evidence, (start, end) = evidence_for(client, event, manual)
    if compartment is not None and evidence["compartment"] != compartment:
        fail("meeting evidence is for another compartment")
    folder_name = text(evidence.get("folder"), "evidence folder", 1000)
    evidence_folder = Path(folder_name)
    if not evidence_folder.is_absolute() or not evidence_folder.is_dir():
        fail("meeting evidence does not name an existing absolute recording folder")
    args = ["--settings", str(cpt_path), "transcribe-progress", event["id"], voice["provider"]]
    if voice.get("prompt_file"):
        args.extend(["--prompt-file", voice["prompt_file"]])
    args.extend(["--window", str(start), str(end)])
    out = voice_json(voice["command"], args, evidence_folder)
    if not isinstance(out, dict) or out.get("schema") != "cpt.meeting-transcript-progress/1" or out.get("event") != event["id"]:
        fail("voice did not confirm this meeting's transcript")
    if out.get("start_unix") != start:
        fail("voice returned a transcript for another occurrence")
    return {"status": out.get("status", "unknown"), "complete": out.get("complete") is True, "files": out.get("files", {}), "evidence_compartment": evidence["compartment"], "evidence_folder": str(evidence_folder)}


def first_clean(files):
    if not isinstance(files, dict) or not files:
        return None
    for language in sorted(files):
        item = files[language]
        if isinstance(item, dict) and isinstance(item.get("clean"), str):
            name = item["clean"]
            if name and "/" not in name and "\\" not in name and not name.startswith(".") and name.endswith(".md"):
                return language, name, item.get("clean_sha256")
    return None


def publish_transcript(client, source, transcript, event):
    chosen = first_clean(transcript.get("files"))
    if chosen is None:
        return {"status": "no-clean-transcript"}
    language, name, _hash = chosen
    if not EVENT_NAME.fullmatch(event["id"]):
        return {"status": "not-published", "reason": "event id is not a plain intake file name"}
    folder_name = transcript.get("evidence_folder")
    if not isinstance(folder_name, str) or not Path(folder_name).is_absolute():
        return {"status": "not-published", "reason": "meeting evidence did not name the recording folder"}
    path = Path(folder_name) / name
    if path.is_symlink() or not path.is_file():
        return {"status": "not-published", "reason": "voice named a transcript that is not a plain file"}
    with open(path, "rb") as stream:
        data = stream.read(MAX_TRANSCRIPT + 1)
    if not data or len(data) > MAX_TRANSCRIPT:
        return {"status": "not-published", "reason": "transcript is empty or exceeds cpt intake put's 256 KiB limit"}
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return {"status": "not-published", "reason": "transcript is not UTF-8"}
    if not isinstance(_hash, str) or not re.fullmatch(r"[0-9a-f]{64}", _hash):
        return {"status": "not-published", "reason": "voice did not name the transcript's SHA-256"}
    if hashlib.sha256(data).hexdigest() != _hash:
        return {"status": "not-published", "reason": "transcript does not match the SHA-256 voice reported"}
    intake_name = f"{event['id']}-{event['start']}.md"
    if len(intake_name) > 100:
        return {"status": "not-published", "reason": "intake file name would exceed 100 characters"}
    # cpt reads the file after this program has read it. Publish a private copy of the bytes
    # whose hash was checked, never the mutable transcript path itself.
    fd, tmp = tempfile.mkstemp(prefix="cpt-meeting-transcript-", suffix=".md")
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        try:
            answer = client.call(
                ["intake", "put", transcript["evidence_compartment"], source, "--name", intake_name, "--file", tmp],
                "cpt.intake-put/1",
                1024 * 1024,
                timeout=30,
            )
        except CptError as exc:
            if "already there" in exc.message:
                return {"status": "already-present", "name": intake_name, "language": language}
            raise
    finally:
        try:
            os.unlink(tmp)
        except OSError:
            pass
    if not answer.held or answer.value.get("compartment") != transcript["evidence_compartment"] or answer.value.get("source") != source:
        fail("cpt did not confirm transcript intake")
    return {"status": "published", "name": intake_name, "language": language, "sha256": answer.value.get("sha256")}


def tick(cpt_path, live):
    base = Cpt(str(cpt_path))
    caller = base.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        fail("run meeting orchestration as an operator, outside CPT sessions")
    settings = read_settings(base)
    folder = settings["folder"]
    client = Cpt(str(cpt_path), cwd=folder)
    location = client.call(["which", "."], "cpt.which/1", timeout=30).value
    if not location.get("compartment") or not location.get("label_dir"):
        fail("folder must be inside a CPT compartment")
    compartment = location["compartment"]
    if "*" not in settings["scopes"] and compartment not in settings["scopes"]:
        fail("ext/meeting.toml [cpt] scopes does not include this compartment")
    now = int(time.time())
    events = read_calendar(settings["snapshot"], now, settings["max_age"])
    items = []
    for index, event in enumerate(events):
        item = {"event": event["id"], "status": "not-confirmed" if not event["confirmed"] else "outside-calendar-window"}
        manual = event["id"] in settings["events"]
        if manual:
            capture_open = event["start"] <= now < event["end"]
            transcribe_open = now >= event["start"]
        else:
            next_start = min((other["start"] for other in events[index + 1:] if other["confirmed"] and other["start"] > event["start"]), default=None)
            overrun_end = event["end"] + RULE_OVERRUN_SECONDS
            if next_start is not None:
                overrun_end = min(overrun_end, max(next_start, event["end"]))
            capture_open = event["start"] - RULE_LEAD_SECONDS <= now < overrun_end
            transcribe_open = now >= event["start"] - RULE_LEAD_SECONDS
        # Before the recording, which may take minutes to answer. Opening a link records nothing.
        joined = None
        if settings["join"] is not None and event["confirmed"] and event["start"] - JOIN_LEAD_SECONDS <= now < event["end"]:
            joined = join_meeting(settings["join"], event) if live else {"status": "due"}
        if event["confirmed"] and capture_open and live:
            request = ["capture-audio", "capture", event["id"]]
            if manual:
                request.extend(["--window", str(event["start"]), str(event["end"])])
            try:
                answer = client.call(request, "cpt.capture-audio/1", 1024 * 1024, timeout=360)
                if answer.held:
                    item = {"event": event["id"], "status": answer.value.get("status", "recorded"), "capture": answer.value}
                else:
                    item["status"] = "not-authorized"
            except CptError as exc:
                item = {"event": event["id"], "status": "capture-failed", "error": exc.message}
        elif event["confirmed"] and capture_open:
            item["status"] = "capture-due"
        elif event["confirmed"] and now >= event["end"]:
            item["status"] = "ended"
        if event["confirmed"] and live and settings["voice"] is not None and transcribe_open:
            try:
                transcript = transcribe(client, cpt_path, settings["voice"], event, manual, location.get("compartment"))
                item["transcript"] = transcript
                if transcript.get("complete") is True and settings["voice"].get("publish"):
                    item["intake"] = publish_transcript(client, settings["source"], transcript, event)
                if item["status"] in ("outside-calendar-window", "not-confirmed"):
                    item["status"] = "ended"
            except CptError as exc:
                item["transcript"] = {"status": "not-transcribed", "error": exc.message}
            except ValueError as exc:
                item["transcript"] = {"status": "not-transcribed", "error": str(exc)}
        if joined is not None:
            item["join"] = joined
        items.append(item)
    return {"schema": SCHEMA, "live": live, "compartment": location.get("compartment"), "source": settings["source"], "items": items}


def main():
    args = sys.argv[1:]
    if len(args) not in (2, 3) or args[1] != "tick" or (len(args) == 3 and args[2] != "--live"):
        raise ValueError("usage: cpt-meeting.py /absolute/path/to/cpt tick [--live]")
    cpt_path = Path(args[0])
    if not cpt_path.is_absolute():
        raise ValueError("the cpt executable must be an absolute path")
    out = tick(cpt_path, len(args) == 3)
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    run(main)
