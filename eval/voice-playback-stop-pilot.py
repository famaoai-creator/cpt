"""Measure a controlled playback stop through a macOS microphone."""
import argparse
from array import array
import hashlib
import json
import math
import os
from pathlib import Path
from queue import Empty, SimpleQueue
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
from threading import Event, Thread
from select import select
import time


SAMPLES = 320
FREQUENCY = 1750
RATE = 16000
TONE = struct.pack("<" + "h" * SAMPLES, *[
    round(2000 * math.sin(2 * math.pi * FREQUENCY * index / RATE)) for index in range(SAMPLES)
])
WINDOW = [math.sin(2 * math.pi * FREQUENCY * index / RATE) for index in range(SAMPLES)]
QUADRATURE = [math.cos(2 * math.pi * FREQUENCY * index / RATE) for index in range(SAMPLES)]


def spectral_amplitude(pcm, channels):
    samples = array("h")
    samples.frombytes(pcm)
    if sys.byteorder != "little":
        samples.byteswap()
    left = samples[::channels]
    real = sum(sample * coefficient for sample, coefficient in zip(left, WINDOW))
    imaginary = sum(sample * coefficient for sample, coefficient in zip(left, QUADRATURE))
    return math.hypot(real, imaginary) * 2 / SAMPLES


def read_frames(stream, output, stop, channels):
    buffered = bytearray()
    frame_bytes = SAMPLES * 2 * channels
    while not stop.is_set() and not stream.closed:
        if not select([stream], [], [], 0.05)[0]:
            continue
        block = os.read(stream.fileno(), frame_bytes)
        if not block:
            return
        buffered.extend(block)
        while len(buffered) >= frame_bytes:
            output.put((time.monotonic(), spectral_amplitude(buffered[:frame_bytes], channels)))
            del buffered[:frame_bytes]


def probe(command, frames, env, folder, attempts):
    baseline = sorted(frames.get(timeout=6)[1] for _ in range(15))
    threshold = max(12, baseline[10] * 5)
    results = []
    for _ in range(attempts):
        while not frames.empty():
            frames.get_nowait()
        with subprocess.Popen(command, env=env, cwd=folder, stdin=subprocess.PIPE,
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as player:
            start = time.monotonic()
            audible = None
            last_frame = None
            recent_tone = 0
            for frame in range(100):
                player.stdin.write(struct.pack("<H", len(TONE)) + TONE)
                player.stdin.flush()
                delay = start + (frame + 1) * 0.02 - time.monotonic()
                if delay > 0:
                    time.sleep(delay)
                while not frames.empty():
                    arrived, amplitude = frames.get_nowait()
                    if amplitude >= threshold:
                        recent_tone += 1
                        if recent_tone >= 3:
                            audible = audible or arrived
                            last_frame = arrived
                    else:
                        recent_tone = 0
                if audible and time.monotonic() - audible >= 0.25 and recent_tone >= 3:
                    break
            requested = time.monotonic()
            tone_before_reset = last_frame is not None and requested - last_frame <= 0.06
            player.stdin.write(struct.pack("<H", 0))
            player.stdin.flush()
            quiet = 0
            stopped = None
            until = requested + 1.5
            while time.monotonic() < until:
                try:
                    arrived, amplitude = frames.get(timeout=0.1)
                except Empty:
                    continue
                if amplitude >= threshold:
                    audible = audible or arrived
                    last_frame = arrived
                    quiet = 0
                elif audible and arrived >= requested:
                    quiet += 1
                    if quiet == 3:
                        stopped = arrived
                        break
            player.stdin.write(struct.pack("<H", 65535))
            _, stderr = player.communicate(timeout=5)
            if player.returncode:
                raise RuntimeError(stderr.decode())
            results.append({
                "tone_observed": audible is not None,
                "tone_present_before_reset": tone_before_reset,
                "startup_to_first_detection_ms": round((audible - start) * 1000) if audible else None,
                "reset_to_last_tone_frame_ms": round((last_frame - requested) * 1000) if last_frame and tone_before_reset else None,
                "reset_to_confirmed_quiet_ms": round((stopped - requested) * 1000) if stopped and tone_before_reset else None,
                "detection_threshold_pcm": round(threshold, 2),
            })
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--wasm", type=Path, required=True)
    parser.add_argument("--microphone", required=True, help="CPT device selector")
    parser.add_argument("--loopback", required=True, help="CPT device selector")
    parser.add_argument("--attempts", type=int, default=3, choices=range(1, 7))
    parser.add_argument("--player", type=Path, help="trusted FFplay-compatible test executable")
    parser.add_argument("--output-route", help="name of the physical or virtual output being measured")
    parser.add_argument("--mono-capture", action="store_true", help="open only the measurement input")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    ffmpeg = shutil.which("ffmpeg")
    ffplay = str(args.player.resolve(strict=True)) if args.player else shutil.which("ffplay")
    if not ffmpeg or not ffplay:
        parser.error("FFmpeg and FFplay must be available")
    terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
    cpt = args.bin_dir.resolve() / "cpt"
    with tempfile.TemporaryDirectory(prefix="cpt-play-stop-") as temp:
        base = Path(temp).resolve()
        folder = base / "tree" / "voice-test"
        (folder / "work" / "clips").mkdir(parents=True)
        (folder.parent / ".cpt-root.toml").touch()
        (folder / ".label.toml").write_text('compartment = "voice-test"\n')
        config = base / "config"
        (config / "ext").mkdir(parents=True)
        driver = (config / "media.wasm")
        shutil.copyfile(args.wasm, driver)
        digest = hashlib.sha256(driver.read_bytes()).hexdigest()
        (config / "devices.toml").write_text(f'[meeting_audio]\ndriver = "media.wasm"\nsha256 = "{digest}"\n')
        now = int(time.time())
        (config / "ext" / "meeting-audio.toml").write_text(
            f'folder = {json.dumps(str(folder))}\nffmpeg = {json.dumps(ffmpeg)}\n'
            f'ffplay = {json.dumps(ffplay)}\noutput = "work/clips"\nsegment_seconds = 55\n'
            f'[[grants]]\nevent = "stop-test"\nstart_unix = {now}\nend_unix = {now + 55}\n'
            'stream = true\nplayback = true\n[cpt]\nscopes = ["voice-test"]\n'
        )
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
        base_command = [cpt, "meeting-audio"]
        terminal([*base_command, "select", "stop-test", args.microphone, args.loopback], folder, env)
        opened = subprocess.run(
            [cpt, "handle", "open", "--kind", "meeting-audio", "--seconds", "300",
             "--purpose", "stop-test"],
            cwd=folder, env=env, capture_output=True, timeout=5)
        assert opened.returncode == 0, opened.stderr
        session = json.loads(opened.stdout)["handle"]
        command = (["stream-mono", "stop-test", "microphone"] if args.mono_capture
                   else ["stream", "stop-test"])
        channels = 1 if args.mono_capture else 2
        with subprocess.Popen([*base_command, *command, "--session", session], cwd=folder, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as capture:
            stop = Event()
            frames = SimpleQueue()
            reader = Thread(target=read_frames, args=(capture.stdout, frames, stop, channels), daemon=True)
            reader.start()
            try:
                results = probe([*base_command, "play-controlled", "stop-test", "--session", session],
                                frames, env, folder, args.attempts)
            finally:
                stop.set()
                reader.join(timeout=2)
                # Close the consumer pipe and let the CPT seam stop and reap its capture backend.
                capture.stdout.close()
                capture.wait(timeout=8)
        summary = {"attempts": len(results),
                   "tone_present_before_reset": sum(r["tone_present_before_reset"] for r in results)}
        for metric in ("reset_to_last_tone_frame_ms", "reset_to_confirmed_quiet_ms"):
            values = sorted(r[metric] for r in results if r[metric] is not None)
            summary[metric] = {
                "observations": len(values),
                "p50": values[math.ceil(len(values) * 0.5) - 1] if values else None,
                "p95": values[math.ceil(len(values) * 0.95) - 1] if values else None,
            }
        report = {"schema": "cpt.voice-playback-acoustic/1", "backend": "WASM",
                  "player": "configured" if args.player else "ffplay",
                  "input_selector": args.microphone, "loopback_selector": args.loopback,
                  "capture_channels": channels,
                  "output_route": args.output_route, "summary": summary,
                  "results": results}
        with args.out.open("x", encoding="utf-8") as out:
            json.dump(report, out, indent=2)
            out.write("\n")
        print(json.dumps(report))


if __name__ == "__main__":
    main()
