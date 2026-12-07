#!/usr/bin/env python3
"""CPT Voice TTS worker for an installed macOS system voice."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave


def main():
    if sys.platform != "darwin":
        raise ValueError("this worker requires macOS")
    if len(sys.argv) != 5 or sys.argv[1] != "cpt.voice-tts/1":
        raise ValueError("expected cpt.voice-tts/1 <say voice> <language> <output-wav>")
    _, _, voice, language, destination = sys.argv
    raw = sys.stdin.buffer.read(128 * 1024 + 1)
    if len(raw) > 128 * 1024:
        raise ValueError("TTS request is too large")
    content = json.loads(raw)["text"]
    if not isinstance(content, str) or not content.strip() or len(content.encode()) > 32 * 1024:
        raise ValueError("TTS requires nonempty text within 32 KiB")

    listing = subprocess.run(
        ["/usr/bin/say", "-v", "?"], capture_output=True, text=True, check=True, timeout=3,
    )
    requested_language = language.replace("_", "-").split("-", 1)[0].lower()
    installed = False
    for line in listing.stdout.splitlines():
        fields = line.partition("#")[0].rsplit(None, 1)
        if len(fields) == 2:
            name, locale = fields
            if (voice in (name, name.split(" (", 1)[0])
                and locale.split("_", 1)[0] == requested_language):
                installed = True
                break
    if not installed:
        raise ValueError("select an installed say voice for the configured language")

    output = Path(destination)
    with tempfile.TemporaryDirectory(dir=output.parent) as scratch:
        folder = Path(scratch)
        source = folder / "input.txt"
        aiff = folder / "speech.aiff"
        wav_path = folder / "speech.wav"
        source.write_text(content, encoding="utf-8")
        subprocess.run(
            ["/usr/bin/say", "-v", voice, "-f", source, "-o", aiff], check=True, timeout=18,
        )
        subprocess.run(
            ["/usr/bin/afconvert", "-f", "WAVE", "-d", "LEI16@16000", "-c", "1", aiff, wav_path],
            check=True, timeout=5,
        )
        with wave.open(str(wav_path)) as audio:
            if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) != (1, 2, 16000):
                raise ValueError("unexpected WAV audio format")
            if not 0 < audio.getnframes() <= 480_000:
                raise ValueError("speech must be nonempty and at most 30 seconds")
            samples = audio.readframes(audio.getnframes())
            if len(samples) != audio.getnframes() * 2 or not any(samples):
                raise ValueError("speech WAV is incomplete or silent")
        os.link(wav_path, output)


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, ValueError, subprocess.SubprocessError, wave.Error) as error:
        # Subprocess errors can carry paths, so only print the error class for them.
        detail = error if isinstance(error, ValueError) else type(error).__name__
        sys.exit(f"macOS TTS: {detail}")
