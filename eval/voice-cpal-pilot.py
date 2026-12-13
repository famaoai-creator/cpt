"""Opt-in acoustic test. Play three tones and measure the microphone without saving audio."""
import argparse
import json
import math
import os
from pathlib import Path
import queue
import runpy
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time


def read_tones(stream, frames):
    # Each 20 ms contains an integer number of cycles. Compare with nearby
    # bins to reject broadband noise, and keep only levels, never audio.
    bins = [[complex(math.cos(t), math.sin(t)) for t in
             (2 * math.pi * freq * n / 16000 for n in range(320))]
            for freq in (1750, 1600, 1900)]
    while True:
        raw = stream.read(640)
        if len(raw) != 640:
            return
        samples = struct.unpack("<320h", raw)
        tone, left, right = [abs(sum(x * c for x, c in zip(samples, coeff))) / 160 for coeff in bins]
        frames.put((time.monotonic(), tone if tone > 3 * max(left, right) else 0))


def measure(command, folder, env, frames, tone):
    baseline = [frames.get(timeout=6)[1] for _ in range(30)]
    threshold = max(15, 6 * statistics.median(baseline))
    report = []
    with subprocess.Popen(command, env=env, cwd=folder, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as player:
        start = time.monotonic()
        for index, offset in enumerate((1, 11, 31)):
            time.sleep(max(0, start + offset - time.monotonic()))
            sent = time.monotonic()
            for frame in range(50):
                delay = sent + frame * 0.02 - time.monotonic()
                if delay > 0:
                    time.sleep(delay)
                player.stdin.write(struct.pack("<H", len(tone)) + tone)
                player.stdin.flush()
            # Queue additional audio and cancel it during the second tone.
            reset = index == 1
            if reset:
                for _ in range(4):
                    player.stdin.write(struct.pack("<H", len(tone)) + tone)
                player.stdin.write(struct.pack("<H", 0))
                player.stdin.flush()
            end = time.monotonic()
            levels = []
            while True:
                arrived, amplitude = frames.get(timeout=5)
                if arrived > end + 1.5:
                    break
                if arrived >= sent:
                    levels.append((arrived, amplitude))
            # Isolated frames also occur in speech. Require at least 60 ms
            # of sustained energy at the test frequency.
            hits = []
            for i in range(len(levels) - 2):
                if all(v > threshold for _, v in levels[i:i + 3]):
                    hits.append(levels[i][0])
            report.append({
                "tone": index + 1,
                "reset": reset,
                "detected_windows": len(hits),
                "peak": round(max(v for _, v in levels), 2),
                "first_ms": round((hits[0] - sent) * 1000) if hits else None,
                "last_ms_after_send": round((hits[-1] - end) * 1000) + 40 if hits else None,
            })
        player.stdin.write(struct.pack("<H", 65535))
        player.stdin.close()
        if player.wait(timeout=5) != 0:
            raise RuntimeError("CPT playback failed")
        playback = json.load(player.stdout)["playback"]
        if playback["backend"] != "cpal" or playback["resets"] != 1 or not playback["discarded_frames"]:
            raise RuntimeError(f"CPAL did not discard queued frames: {playback}")
    print(json.dumps({"playback": playback, "threshold": round(threshold, 2), "tones": report}, indent=2))
    if any(item["detected_windows"] < 10 for item in report):
        raise SystemExit("not all three tones were detected")
    if report[1]["last_ms_after_send"] > 500:
        raise SystemExit("tone still detected 500 ms after cancellation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--microphone", required=True)
    parser.add_argument("--loopback", required=True, help="required for selection only, never opened")
    args = parser.parse_args()
    cpt = args.bin_dir.resolve() / "cpt"
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        parser.error("FFmpeg is required for microphone capture")
    helpers = runpy.run_path(str(Path(__file__).with_name("voice-playback-stop-pilot.py")))
    terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
    with tempfile.TemporaryDirectory(prefix="cpt-cpal-") as tmp:
        base = Path(tmp).resolve()
        folder = base / "tree" / "voice-test"
        (folder / "work" / "clips").mkdir(parents=True)
        (folder.parent / ".cpt-root.toml").touch()
        (folder / ".label.toml").write_text('compartment = "voice-test"\n')
        config = base / "config"
        (config / "ext").mkdir(parents=True)
        now = int(time.time())
        (config / "ext" / "media.toml").write_text(
            f'folder = {json.dumps(str(folder))}\nffmpeg = {json.dumps(ffmpeg)}\n'
            'playback_output = {backend="cpal", volume_percent=22}\n'
            'output="work/clips"\nsegment_seconds=45\n'
            f'[[grants]]\nevent="probe"\nstart_unix={now}\nend_unix={now + 45}\n'
            'stream=true\nstream_tail_seconds=5\nplayback=true\n[cpt]\nscopes=["voice-test"]\n'
        )
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
        command = [cpt, "capture-audio"]
        terminal([*command, "select", "probe", args.microphone, args.loopback], folder, env)
        with subprocess.Popen([*command, "stream-mono", "probe", "microphone"],
                              cwd=folder, env=env, stdout=subprocess.PIPE) as mic:
            frames = queue.SimpleQueue()
            reader = threading.Thread(target=read_tones, args=(mic.stdout, frames), daemon=True)
            reader.start()
            try:
                # Keep the effective level close to that of the original stop pilot.
                tone = struct.pack("<320h", *(4 * v for v in struct.unpack("<320h", helpers["TONE"])))
                measure([*command, "play-controlled", "probe"], folder, env, frames, tone)
            finally:
                if sys.exc_info()[0] is not None:
                    mic.stdout.close()
                status = mic.wait(timeout=10)
                reader.join(timeout=2)
            if status:
                raise RuntimeError("microphone stream failed")


if __name__ == "__main__":
    main()
