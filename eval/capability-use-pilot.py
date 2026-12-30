"""One edit changes who transcribes for two programs, with the real binaries.

cpt-meeting and the Playground's meeting-tick both ask for cpt.meeting-transcribe/1 of a
meeting that is over. First Voice provides it; then ext/voice.toml alone names another
program, and both get that one's answer. The console and the companion page, started for
real, ask for cpt.voice-dictate/1 of a spoken WAV the same way. Voice's own memo and
cpt-workflow refer to a note through cpt-knowledge (cpt.knowledge-find/1, -read/1). No microphone, model or
recording is used.

    python3 -B eval/capability-use-pilot.py target/debug
"""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import runpy
import select
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import wave

CONTRACT, EXPIRE, DICTATE = "cpt.meeting-transcribe/1", "cpt.meeting-transcripts-expire/1", "cpt.voice-dictate/1"
FIND, READ = "cpt.knowledge-find/1", "cpt.knowledge-read/1"
accept = runpy.run_path(str(Path(__file__).with_name("playground-pilot.py")))["terminal_accept"]


@contextlib.contextmanager
def page(command, header, cwd, env):
    """A local page's server: `say(wav, query)` posts what was said, as its page does."""
    server = subprocess.Popen([str(w) for w in command], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        seen, until = b"", time.monotonic() + 20
        while not (found := re.search(rb"(http://127\.0\.0\.1:\d+)/\S*#k=([0-9a-f]+)", seen)):
            assert time.monotonic() < until and select.select([server.stdout], [], [], 20)[0], seen
            more = os.read(server.stdout.fileno(), 4096)
            assert more, seen
            seen += more
        origin, key = (x.decode() for x in found.groups())

        def say(wav, query=""):
            request = urllib.request.Request(f"{origin}/api/voice{query}", data=wav, headers={"Content-Type": "audio/wav", header: key})
            try:
                with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=30) as answer:
                    return answer.status, json.load(answer)
            except urllib.error.HTTPError as error:
                return error.code, json.load(error)

        yield say
    finally:
        server.terminate()
        server.wait(timeout=10)


def pilot(bins):
    cpt, voice = bins / "cpt", bins / "cpt-voice"
    with tempfile.TemporaryDirectory(prefix="cpt-capability-use-") as tmp:
        base = Path(tmp).resolve()
        config, folder = base / "config", base / "tree/company-a"
        clips = folder / "work/clips"
        clips.mkdir(parents=True)
        (config / "ext").mkdir(parents=True)
        (folder.parent / ".cpt-root.toml").touch()
        (folder / ".label.toml").write_text('compartment = "company-a"\n')
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
        now = int(time.time())
        start, end = now - 100, now - 10
        calendar = base / "calendar.json"
        calendar.write_text(json.dumps({"schema": "cpt.meeting-calendar/1", "generated_at_unix": now,
                                        "events": [{"id": "m1", "confirmed": True, "start_unix": start, "end_unix": end}]}))
        q = json.dumps
        scopes = 'cpt.scopes = ["company-a"]\n'
        stt = base / "stt"
        stt.write_text(f"""#!{sys.executable}
import json
print(json.dumps({{"schema": "cpt.voice-transcript/1", "segments": [{{"start_ms": 0, "end_ms": 100, "text": "議事録を作って"}}]}}))
""")
        stt.chmod(0o700)
        spoken = io.BytesIO()
        with wave.open(spoken, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(16000)
            w.writeframes(bytes(3200))
        wav = spoken.getvalue()

        def write(name, text):
            (config / "ext" / f"{name}.toml").write_text(text)

        def provides(command, *contracts):
            pin = hashlib.sha256(Path(command[0]).read_bytes()).hexdigest()
            return "".join(f'[cpt.provides."{c}"]\ncommand = {q([str(w) for w in command])}\nsha256 = "{pin}"\n' for c in contracts)

        def provide(command):
            write("voice", scopes + f'folder = {q(str(clips))}\n[providers.local]\nadapter = "command"\nlanguage = "ja"\n'
                  f'command = {q(str(stt))}\nmodel = "none"\n[meeting_transcript]\nutc_offset_minutes = 540\n'
                  + provides(command, CONTRACT, EXPIRE, DICTATE) + use("find-notes", FIND) + use("read-note", READ))

        def use(name, contract):
            return f'[cpt.uses.{name}]\ncontract = "{contract}"\nneed = "optional"\n'

        write("media", scopes + f'folder = {q(str(folder))}\noutput = "work/clips"\nkeep_days = 30\nsegment_seconds = 60\n'
              f'[[grants]]\nevent = "m1"\nstart_unix = {start}\nend_unix = {end}\n')
        write("meeting", scopes + f'folder = {q(str(folder))}\ncalendar_snapshot = {q(str(calendar))}\nevents = ["m1"]\n'
              + use("transcribe", CONTRACT) + "[transcript]\npublish = false\n")
        write("playground", scopes + f'folder = {q(str(folder))}\n' + use("transcribe", CONTRACT) + use("expire-transcripts", EXPIRE)
              + f'[meeting_tick]\ncalendar_snapshot = {q(str(calendar))}\nevents = ["m1"]\nmax_snapshot_age_seconds = 300\n')

        for name in ("console", "companion"):
            write(name, 'cpt.scopes = ["company-a"]\n' + use("dictate", DICTATE))

        note = folder / "knowledge/schedule.md"
        note.parent.mkdir()
        note.write_text("会議の日程は毎週火曜です。\n")
        write("knowledge", scopes + provides([bins / "cpt-knowledge", cpt, ".", "provide"], FIND, READ))
        write("workflow", scopes + f'folder = {q(str(folder))}\n' + use("read-note", READ))

        def dictated():
            """What each page answers to the same words, and the console without a compartment."""
            console = page([bins / "cpt-console", "gui", "--no-open", "--port", "0", "--view-only", "--cpt", cpt], "X-Cpt-Console", folder, env)
            companion = page([bins / "cpt-companion", "serve", "--compartment", "company-a", "--cpt", cpt], "X-Cpt-Companion", folder, env)
            with console as to_console, companion as to_companion:
                status, answer = to_console(wav)
                assert status == 409 and "compartment" in answer["error"], answer
                return to_console(wav, "?compartment=company-a"), to_companion(wav)

        def run(*words):
            out = subprocess.run([str(w) for w in words], cwd=folder, env=env, capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
            assert out.returncode == 0, (words, out.stdout, out.stderr)
            return json.loads(out.stdout)

        def both():
            tick = run(bins / "cpt-playground", "--settings", cpt, "meeting-tick", "--live")
            return run(bins / "cpt-meeting", cpt, "tick", "--live")["items"][0]["transcript"], tick["items"][0]["transcript"], tick["transcripts_expired"]

        provide([voice, "--settings", cpt, "provide", "local"])
        accept(cpt, folder, env)
        for name in ("meeting", "playground"):
            assert run(cpt, "ext", "resolve", name, "transcribe", "--compartment", "company-a")["state"] == "ready"
        meeting, playground, expired = both()
        assert (meeting["status"], meeting["complete"]) == ("up-to-date", True), meeting
        assert (playground["status"], playground["complete"]) == ("up-to-date", True), playground
        assert expired["schema"] == EXPIRE and expired["removed"] == [], expired

        for status, answer in dictated():
            assert status == 200 and answer["text"] == "議事録を作って", answer

        # A memo and a run refer to the note, by whoever the person lets read it.
        sha = hashlib.sha256(note.read_bytes()).hexdigest()
        memo = run(voice, "--settings", cpt, "meeting-memo", "m1", "local", "会議の日程")
        assert [(n["note"], n["sha256"]) for n in memo["history"]] == [("schedule.md", sha)], memo
        work = run(cpt, "work", "open", "--goal", "report", "--artifact", "report.md")["work"]

        def planned(version):
            out = subprocess.run([str(w) for w in (bins / "cpt-workflow", cpt, folder, "plan", work, "writer", "--knowledge", "company-a", "schedule.md", version)],
                                 cwd=folder, env=env, capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
            assert out.returncode != 0, out
            return out.stderr

        # The note is read; what is missing after it is the role's agent, which this tree has none of.
        assert "launch plan" in planned(sha), planned(sha)
        assert "revision is unavailable" in planned("0" * 64), planned("0" * 64)

        # One edit, of ext/voice.toml only: another program for all.
        other = base / "other-stt"
        other.write_text(f"""#!{sys.executable}
import base64, json, sys
r = json.load(sys.stdin)
if r["schema"] == {DICTATE!r}:
    r["text"] = "heard " + str(len(base64.b64decode(r.pop("wav_base64"))))
    sys.exit(print(json.dumps(r)))
assert r["schema"] == sys.argv[1] and r["compartment"] == "company-a"
r.update({{"status": "transcribed", "complete": False, "files": {{"xx": {{"clean": "other.md"}}}}}} if r["schema"] == {CONTRACT!r} else {{"removed": ["other"]}})
print(json.dumps(r))
""")
        other.chmod(0o700)
        provide([other])
        # Until the person accepts it, nothing runs on its own.
        refused = subprocess.run([bins / "cpt-meeting", cpt, "tick", "--live"], cwd=folder, env=env, capture_output=True, text=True, timeout=30)
        assert refused.returncode != 0 and "ext accept" in refused.stderr, refused
        # Another meeting: the Playground keeps that the first one is transcribed.
        calendar.write_text(calendar.read_text().replace('"m1"', '"m2"'))
        for name in ("media", "meeting", "playground"):
            write(name, (config / "ext" / f"{name}.toml").read_text().replace('"m1"', '"m2"'))
        accept(cpt, folder, env)
        meeting, playground, expired = both()
        assert meeting["files"] == playground["files"] == {"xx": {"clean": "other.md"}}, (meeting, playground)
        assert expired["removed"] == ["other"], expired
        for status, answer in dictated():
            assert status == 200 and answer["text"] == f"heard {len(wav)}", answer
        # The program is replaced after it was accepted: not started, and both say so.
        with other.open("a") as f:
            f.write("# another build\n")
        for transcript in both()[:2]:
            assert transcript["status"] == "not-transcribed" and "changed" in transcript["error"], transcript
        for status, answer in dictated():
            assert status in (409, 501) and "changed" in answer["error"], (status, answer)
        return {"voice": "used by all", "one edit": "another program for all", "notes": "read by contract", "unaccepted": "refused", "replaced": "said, not started"}


if __name__ == "__main__":
    print(json.dumps(pilot(Path(sys.argv[1]).resolve())))
