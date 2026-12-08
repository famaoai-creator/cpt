#!/usr/bin/env python3
"""segment-monitor: are a meeting's closed recording segments audible, and is any missing?

Usage:
  cpt meeting-audio evidence <event> | segment-monitor.py [--last N] [--silence-dbfs -50] [--strict]
  segment-monitor.py --evidence <file> [...]

Reads only what cpt's evidence (cpt.meeting-audio/1) lists: the audio segments cpt verified
(closed and hashed in the audit log), in the folder it names, each checked again against
its sha256. A segment is one stereo WAV (left: microphone, right: loopback) or, with
`tracks = "split"`, one mono WAV per track (`track`: "mic" | "loopback"). It measures each
track's peak and RMS in dBFS and reports:
  - a segment whose both tracks are below the silence level ("silent"),
  - a segment with one silent track ("one-track-silent": e.g. the loopback carries no
    meeting audio, or the microphone is muted),
  - slots already past with no verified segment ("missing").
It reports; it never starts, stops or changes a recording. Prints cpt.segment-monitor/1
JSON. Exit 0 (with --strict: 1 when there are warnings); 2 on bad input (cpt.error/1 on stderr).
Standard library only."""
import array
import hashlib
import json
import math
import os
import sys
import wave

# What the kit's programs share (kitlib.py, next to this one).
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kitlib import fail, FOUND  # noqa: E402


TRACKS = ("microphone", "loopback")
MAX_SEGMENT = 64 * 1024 * 1024


def dbfs(x):
    return round(20 * math.log10(x / 32768), 1) if x > 0 else -120.0


# The track a split segment's file holds, as cpt names it, and as this report does.
SPLIT = {"mic": "microphone", "loopback": "loopback"}


def loudness(ch):
    peak = max((abs(s) for s in ch), default=0)
    rms = math.sqrt(sum(s * s for s in ch) / len(ch)) if len(ch) else 0.0
    return {"peak_dbfs": dbfs(peak), "rms_dbfs": dbfs(rms)}


def read_pcm(path, channels):
    with wave.open(path, "rb") as w:
        if w.getnchannels() != channels or w.getsampwidth() != 2:
            raise ValueError("not 16-bit " + ("stereo" if channels == 2 else "mono"))
        frames = w.readframes(w.getnframes())
    samples = array.array("h")
    samples.frombytes(frames)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def measure(path):
    samples = read_pcm(path, 2)
    return {name: loudness(samples[i::2]) for i, name in enumerate(TRACKS)}, len(samples) // 2


def measure_track(path):
    samples = read_pcm(path, 1)
    return loudness(samples), len(samples)


def checked(folder, a):
    """The artifact's path once it is verified and unchanged; else (None, its status)."""
    name = a.get("file", "")
    if a.get("status") != "verified":
        return None, a.get("status", "unknown")
    if not name or "/" in name or name.startswith("."):
        fail(f"evidence names a file outside its folder: {name!r}")
    path = os.path.join(folder, name)
    with open(path, "rb") as f:
        data = f.read(MAX_SEGMENT + 1)
    if len(data) > MAX_SEGMENT or hashlib.sha256(data).hexdigest() != a.get("sha256"):
        return None, "changed"
    return path, None


def main(argv):
    last, level, strict, source = None, -50.0, False, None
    it = iter(argv)
    for a in it:
        if a == "--last":
            last = int(next(it, "0"))
            if last < 1:
                fail("--last is a positive number")
        elif a == "--silence-dbfs":
            level = float(next(it, "-50"))
        elif a == "--strict":
            strict = True
        elif a == "--evidence":
            source = next(it, None) or fail("--evidence needs a file")
        else:
            fail(f"unknown argument {a!r}")
    raw = open(source, "rb").read(8 * 1024 * 1024) if source else sys.stdin.buffer.read(8 * 1024 * 1024)
    try:
        ev = json.loads(raw)
    except json.JSONDecodeError as e:
        fail(f"evidence is not JSON: {e}")
    if ev.get("schema") != "cpt.meeting-audio/1" or not isinstance(ev.get("artifacts"), list):
        fail("expected cpt meeting-audio evidence (cpt.meeting-audio/1)")
    folder = ev.get("folder")
    if not isinstance(folder, str) or not os.path.isabs(folder):
        fail("evidence names no absolute recording folder")
    audio = sorted((a for a in ev["artifacts"] if a.get("kind") == "audio"), key=lambda a: a.get("slot", 0))
    # One segment per slot: its stereo file, or its track files.
    slots = {}
    for a in audio:
        slots.setdefault(a.get("slot"), []).append(a)
    segments = sorted(slots.items(), key=lambda kv: kv[0] if isinstance(kv[0], int) else 0)
    if last:
        segments = segments[-last:]
        audio = [a for _, parts in segments for a in parts]
    items, warnings = [], []
    for slot, parts in segments:
        split = [a for a in parts if a.get("track") is not None]
        item = {"slot": slot, "file": ",".join(a.get("file", "") for a in parts)}
        if split and any(a.get("track") not in SPLIT for a in split):
            fail(f"evidence names an unknown track at {slot}")
        try:
            problem, tracks, frames = None, {}, 0
            if split:
                item["layout"] = "split"
                for a in sorted(split, key=lambda a: a.get("track")):
                    path, problem = checked(folder, a)
                    if problem:
                        break
                    tracks[SPLIT[a["track"]]], frames = measure_track(path)
                if not problem and set(tracks) != set(TRACKS):
                    problem = "incomplete"
            else:
                path, problem = checked(folder, parts[0])
                if not problem:
                    tracks, frames = measure(path)
        except (OSError, ValueError, EOFError, wave.Error) as e:
            item["status"] = "unreadable"
            item["error"] = str(e)
            warnings.append(f"segment at {slot} is unreadable")
            items.append(item)
            continue
        if problem:
            item["status"] = problem
            warnings.append(f"segment at {slot} changed since it was recorded" if problem == "changed" else f"segment at {slot} is {problem}")
            items.append(item)
            continue
        silent = [t for t in TRACKS if tracks[t]["peak_dbfs"] < level]
        for t in TRACKS:
            tracks[t]["silent"] = t in silent
        item.update({"tracks": tracks, "seconds": round(frames / 16000, 2)})
        if len(silent) == 2:
            item["status"] = "silent"
            warnings.append(f"segment at {slot} is silent on both tracks (peak below {level} dBFS): check the microphone and the meeting's audio output now")
        elif silent:
            item["status"] = "one-track-silent"
            warnings.append(f"segment at {slot}: the {silent[0]} track is silent")
        else:
            item["status"] = "ok"
        items.append(item)
    # A slot is past once a later segment was recorded, or the meeting ended: only those
    # count as missing (the slot under way is not).
    latest = max((a.get("slot", 0) for a in ev["artifacts"] if a.get("kind") == "audio"), default=None)
    starts = [
        s for s in ev.get("missing_audio_slots", [])
        if isinstance(s, int) and (ev.get("ended") is True or (latest is not None and s < latest))
    ]
    if last:
        known = [a.get("slot") for a in audio]
        floor = min(known) if known else None
        starts = [s for s in starts if floor is None or s >= floor]
    for s in starts:
        warnings.append(f"no verified segment for the slot at {s}")
    report = {
        "schema": "cpt.segment-monitor/1",
        "event": ev.get("event"),
        "silence_dbfs": level,
        "items": items,
        "missing_slots": starts,
        "warnings": warnings,
        "ok": not warnings,
    }
    print(json.dumps(report, ensure_ascii=False))
    sys.exit(FOUND if strict and warnings else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
