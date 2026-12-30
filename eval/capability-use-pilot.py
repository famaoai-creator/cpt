"""One edit changes who transcribes for two programs, with the real binaries.

cpt-meeting and the Playground's meeting-tick both ask for cpt.meeting-transcribe/1 of a
meeting that is over. First Voice provides it; then ext/voice.toml alone names another
program, and both get that one's answer. No microphone, model or recording is used.

    python3 -B eval/capability-use-pilot.py target/debug
"""
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time

CONTRACT, EXPIRE = "cpt.meeting-transcribe/1", "cpt.meeting-transcripts-expire/1"
accept = runpy.run_path(str(Path(__file__).with_name("playground-pilot.py")))["terminal_accept"]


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

        def write(name, text):
            (config / "ext" / f"{name}.toml").write_text(text)

        def provide(command):
            pin = hashlib.sha256(Path(command[0]).read_bytes()).hexdigest()
            write("voice", scopes + f'folder = {q(str(clips))}\n[providers.local]\nadapter = "command"\nlanguage = "ja"\n'
                  '[meeting_transcript]\nutc_offset_minutes = 540\n'
                  + "".join(f'[cpt.provides."{c}"]\ncommand = {q([str(w) for w in command])}\nsha256 = "{pin}"\n' for c in (CONTRACT, EXPIRE)))

        def use(name, contract):
            return f'[cpt.uses.{name}]\ncontract = "{contract}"\nneed = "optional"\n'

        write("media", scopes + f'folder = {q(str(folder))}\noutput = "work/clips"\nkeep_days = 30\nsegment_seconds = 60\n'
              f'[[grants]]\nevent = "m1"\nstart_unix = {start}\nend_unix = {end}\n')
        write("meeting", scopes + f'folder = {q(str(folder))}\ncalendar_snapshot = {q(str(calendar))}\nevents = ["m1"]\n'
              + use("transcribe", CONTRACT) + "[transcript]\npublish = false\n")
        write("playground", scopes + f'folder = {q(str(folder))}\n' + use("transcribe", CONTRACT) + use("expire-transcripts", EXPIRE)
              + f'[meeting_tick]\ncalendar_snapshot = {q(str(calendar))}\nevents = ["m1"]\nmax_snapshot_age_seconds = 300\n')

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

        # One edit, of ext/voice.toml only: another program for both.
        other = base / "other-stt"
        other.write_text(f"""#!{sys.executable}
import json, sys
r = json.load(sys.stdin)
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
        # The program is replaced after it was accepted: not started, and both say so.
        with other.open("a") as f:
            f.write("# another build\n")
        for transcript in both()[:2]:
            assert transcript["status"] == "not-transcribed" and "changed" in transcript["error"], transcript
        return {"voice": "used by both", "one edit": "another program for both", "unaccepted": "refused", "replaced": "said, not started"}


if __name__ == "__main__":
    print(json.dumps(pilot(Path(sys.argv[1]).resolve())))
