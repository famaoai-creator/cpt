"""Validate the Windows device CLI. --capture opts in to the hardware tests."""
import argparse
import json
import math
from pathlib import Path
import struct
import subprocess
import tempfile
import time
import wave


def checked(*args):
    result = subprocess.run(args, capture_output=True, timeout=25)
    assert result.returncode == 0, result.stderr.decode("utf-8", errors="replace")
    return result.stdout


def read_wave(path, seconds):
    with wave.open(str(path)) as wav:
        assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (1, 2, 16000)
        assert wav.getnframes() == 16000 * seconds
        return wav.readframes(wav.getnframes())


def main(worker, capture_inputs):
    with tempfile.TemporaryDirectory(prefix="cpt device cli test ") as directory:
        output = Path(directory) / "output.wav"
        for args, message in (
            (["record", "loopback", "default", "0", output], b"duration"),
            (["stream", "microphone", "default", "301"], b"duration"),
            (["video", "default", "31", output], b"duration"),
            (["photo", "", output], b"camera ID"),
        ):
            invalid = subprocess.run([worker, *args], capture_output=True, timeout=10)
            assert invalid.returncode == 1 and message in invalid.stderr, invalid.stderr
            assert not output.exists()
    if not capture_inputs:
        print("Windows device CLI checks passed.")
        return

    devices = json.loads(checked(worker, "devices"))
    assert all(device["id"] and device["name"] for group in devices.values() for device in group)
    with tempfile.TemporaryDirectory(prefix="cpt device test ") as directory:
        tmp = Path(directory)
        tone = tmp / "test tone.wav"
        with wave.open(str(tone), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(b"".join(struct.pack("<h", int(1800 * math.sin(i * 2 * math.pi * 440 / 16000))) for i in range(8000)))

        recording = tmp / "loopback.wav"
        with subprocess.Popen([worker, "record", "loopback", "default", "3", recording], stderr=subprocess.PIPE) as loopback:
            try:
                time.sleep(0.6)
                checked(worker, "play", "default", tone)
                _, errors = loopback.communicate(timeout=15)
                assert loopback.returncode == 0, errors
            finally:
                if loopback.poll() is None:
                    loopback.kill()
        samples = [value for (value,) in struct.iter_unpack("<h", read_wave(recording, 3))]
        # Match the played tone, rather than accepting unrelated audio on the same endpoint.
        energy = max(
            abs(sum(sample * math.sin(i * 2 * math.pi * 440 / 16000) for i, sample in enumerate(samples[offset:offset + 800])))
            + abs(sum(sample * math.cos(i * 2 * math.pi * 440 / 16000) for i, sample in enumerate(samples[offset:offset + 800])))
            for offset in range(0, len(samples), 800)
        )
        assert energy > 1000, "loopback did not capture the played test tone"

        assert len(checked(worker, "stream", "loopback", "default", "1")) == 32000
        existing = subprocess.run([worker, "record", "loopback", "default", "1", recording], capture_output=True, timeout=5)
        assert existing.returncode == 1 and b"already exists" in existing.stderr
        read_wave(recording, 3)

        microphone = devices["microphones"][0]["id"]
        mic_file = tmp / "microphone.wav"
        checked(worker, "record", "microphone", microphone, "1", mic_file)
        read_wave(mic_file, 1)
        assert len(checked(worker, "stream", "microphone", microphone, "1")) == 32000

        camera = devices["cameras"][0]["id"]
        photo = tmp / "photo.jpg"
        checked(worker, "photo", camera, photo)
        assert photo.read_bytes().startswith(b"\xff\xd8\xff")
        video = tmp / "video.mp4"
        checked(worker, "video", camera, "1", video)
        assert video.read_bytes()[4:8] == b"ftyp"
    print("Windows device checks passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    main(args.worker.resolve(strict=True), args.capture)
