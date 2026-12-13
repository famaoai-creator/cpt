"""Local synthetic camera and isolated app-window. Requires FFmpeg, libx264 and ffprobe."""
import concurrent.futures
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import time


def pilot(cpt, base):
    seconds, segment = (305, 300) if "--long" in sys.argv else (5, 3)
    cfg, work = base / "cfg", base / "tree" / "lab"
    env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(cfg), CPT_STATE_DIR=str(base / "state"))
    (cfg / "ext").mkdir(parents=True)
    clips = work / "work/clips"
    clips.mkdir(parents=True)
    (work.parent / ".cpt-root.toml").touch()
    (work / ".label.toml").write_text('compartment = "lab"\nallow = []\n')
    ffmpeg = shutil.which("ffmpeg")
    assert ffmpeg and shutil.which("ffprobe")
    backend = base / "fixture"
    backend.write_text(f"""#!{sys.executable}
import os, sys
args = sys.argv[1:]
if '-list_devices' in args:
    print('[av] AVFoundation video devices:\\n[av] [0] Synthetic  [uid:cam]\\n[av] AVFoundation audio devices:', file=sys.stderr)
    sys.exit(1)
if '-sources' in args:
    print('Auto-detected sources for video4linux2,v4l2:\\n* /dev/video0 [Synthetic]')
    sys.exit(0)
if 'mpjpeg' in args:
    i = args.index('-i')
    assert args[i+1] in ('0:none','/dev/video0')
    args[args.index('-f'):i+2] = ['-re','-f','lavfi','-i','testsrc=size=320x180:rate=30']
else:
    assert args[args.index('-i')+1] == 'pipe:0'
    if os.path.exists({str(base / "short")!r}):
        args[args.index('-vf')+1] += ',select=not(n)'
os.execv({ffmpeg!r}, [{ffmpeg!r}, *args])
""")
    backend.chmod(0o700)
    window = base / "window"
    window.write_text("""#!/bin/sh
dir=$(dirname "$0")
cp "$dir/frame.png" "$3"
printf '%s\\t%s\\t%s\\n' "$1" "$2" "$(cat "$dir/id")"
printf x >> "$dir/seen"
""")
    window.chmod(0o700)
    (base / "id").write_text("42")
    runpy.run_path(str(Path(__file__).with_name("meeting-pilot.py")))["fake_screen"](base / "frame.png", 42)
    (cfg / "devices.toml").write_text(
        '[backend.fixture]\ndevice="app-window"\nos=["darwin","linux"]\n'
        f'command=["{window}","{{app}}","{{title}}","{{out}}"]\n')
    now = int(time.time())
    media = cfg / "ext/media.toml"
    grants = ""
    for event in ("pilot", "short", "still", "switch", "stop", "revoke"):
        grants += (f'[[grants]]\nevent="{event}"\nstart_unix={now-1}\nend_unix={now+600}\n'
                   'camera=true\nwindow={app="Example",title="Demo"}\n')
        if event != "still":
            grants += "camera_video=true\nwindow_video=true\n"
    media.write_text(f'folder="{work}"\nffmpeg="{backend}"\noutput="work/clips"\nsegment_seconds={segment}\n'
                     + grants + '[cpt]\nscopes=["lab"]\n')

    def call(*args, ok=True):
        result = subprocess.run([cpt, *args], cwd=work, env=env, text=True, capture_output=True, timeout=seconds + 15)
        assert (result.returncode == 0) == ok, (args, result.stdout, result.stderr)
        return json.loads(result.stdout) if ok else result.stderr

    for kind in ("camera", "window"):
        help_text = subprocess.check_output([cpt, "capture-" + kind, "record", "--help"], cwd=work, env=env, text=True)
        assert kind + "_video = true" in help_text and "capture-audio stop" in help_text
        assert "43200" in call("capture-" + kind, "record", "pilot", "--seconds", "43201", ok=False)
        assert "_video = true" in call("capture-" + kind, "record", "still", ok=False)
    (base / "short").touch()
    failed = call("capture-window", "record", "short", "--seconds", "2", ok=False)
    assert "frame count" in failed and not list(clips.glob("short*")), failed
    (base / "short").unlink()
    terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
    terminal([cpt, "capture-camera", "select", "pilot", "label:Synthetic"], work, env)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        jobs = [pool.submit(call, "capture-" + kind, "record", "pilot", "--seconds", str(seconds)) for kind in ("window", "camera")]
        recorded = {}
        for job in jobs:
            report = job.result()
            print(report, flush=True)
            assert report["segments"] == 2 and report["end_reason"] == "duration"
            assert report["duration_us"] == report["frames"] * 1000000 // report["fps"]
            recorded[report["source"] + "-video"] = report
        evidence = call("capture-audio", "evidence", "pilot")["artifacts"]
        assert len(evidence) == 4
        for kind, report in recorded.items():
            rows = [row for row in evidence if row["kind"] == kind]
            for field in ("frames", "repeated_frames"):
                assert sum(row[field] for row in rows) == report[field]
        for a in evidence:
            assert a["status"] == "verified"
            path = clips / a["file"]
            info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-count_frames", "-show_streams", "-of", "json", path]))
            stream, = info["streams"]
            assert stream["codec_name"] == "h264" and int(stream["nb_read_frames"]) == a["frames"]
            assert a["pts_us"] in (0, segment * 1000000)
        def start_window(*args, **kwargs):
            seen = base / "seen"
            seen.unlink(missing_ok=True)
            job = pool.submit(call, "capture-window", "record", *args, **kwargs)
            deadline = time.monotonic() + 5
            while not seen.exists() or seen.stat().st_size < 2:
                assert not job.done(), job.result()
                assert time.monotonic() < deadline, "window backend did not start"
                time.sleep(0.02)
            return job

        switch = start_window("switch", "--seconds", "5", ok=False)
        (base / "id").write_text("43")
        assert "window changed" in switch.result() and not list(clips.glob("switch*"))
        early = start_window("stop", "--seconds", "5")
        assert "busy" in call("capture-window", "record", "stop", "--seconds", "1", ok=False)
        call("capture-audio", "stop", "stop")
        assert early.result()["segments"] == 1 and early.result()["end_reason"] == "stopped"
        revoked = start_window("revoke", "--seconds", "5", ok=False)
        media.write_text(media.read_text().replace(f"segment_seconds={segment}", "segment_seconds=4"))
        assert "revoked" in revoked.result() and not list(clips.glob("revoke*"))
    print("verified H.264 frame counts, clocks, evidence, window identity, stop and revocation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        pilot(Path(sys.argv[1]).resolve(), Path(tmp).resolve())
