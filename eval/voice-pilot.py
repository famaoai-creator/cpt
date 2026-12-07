"""Exercise the operator CLI with two distinguishable WAV tracks and replaceable workers."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import wave


def main(bin_dir):
    with tempfile.TemporaryDirectory(prefix="cpt-voice-") as tmp:
        base = Path(tmp).resolve()
        folder = base / "recordings"
        folder.mkdir()
        config = base / "config"
        (config / "ext").mkdir(parents=True)
        fixture = folder / "meeting.wav"
        audio = struct.pack("<hh", 1000, -2000) * 16000
        with wave.open(str(fixture), "wb") as wav:
            wav.setparams((2, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(audio)
        worker = base / "worker"
        worker.write_text(f"""#!{sys.executable}
import json, struct, sys, time, wave
schema, model, language, track, file = sys.argv[1:]
assert schema == "cpt.voice-transcribe/1"
with wave.open(file) as wav:
    assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (1, 2, 16000)
    expected = 1000 if track == "microphone" else -2000
    assert wav.readframes(16000) == struct.pack("<h", expected) * 16000
if model == "slow":
    time.sleep(10)
end = 1001 if model == "bad-time" else 900
print(json.dumps({{"schema": "cpt.voice-transcript/1", "segments": [
    {{"start_ms": 100, "end_ms": end, "text": f"{{model}}:{{language}}:{{track}}"}}
]}}))
if model == "fails" and track == "playback":
    sys.exit(7)
""")
        worker.chmod(0o700)
        definitions = [("first", "model-a", "ja"), ("second", "model-b", "en"),
                       ("bad-time", "bad-time", "ja"), ("fails", "fails", "ja"),
                       ("slow", "slow", "ja")]
        (config / "ext" / "voice.toml").write_text(
            f"folder = {json.dumps(str(folder))}\n" + "".join(
                f"[providers.{name}]\ncommand = {json.dumps(str(worker))}\n"
                f'model = "{model}"\nlanguage = "{lang}"\ntimeout_seconds = 1\n'
                for name, model, lang in definitions
            )
        )
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))

        def run(provider, path="meeting.wav", **extra_env):
            return subprocess.run(
                [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt",
                 "transcribe-meeting", path, provider],
                env={**env, **extra_env}, capture_output=True, text=True, timeout=8,
            )

        for name, model, lang in definitions[:2]:
            result = run(name)
            assert result.returncode == 0, result.stderr
            report = json.loads(result.stdout)
            assert report["schema"] == "cpt.meeting-transcript/1"
            assert report["source_pcm_sha256"] == hashlib.sha256(audio).hexdigest()
            assert report["duration_ms"] == 1000
            assert report["provider"] == name
            assert [(t["track"], t["segments"][0]["text"]) for t in report["tracks"]] == [
                (track, f"{model}:{lang}:{track}") for track in ("microphone", "playback")
            ]

        (base / "outside.wav").write_bytes(fixture.read_bytes())
        (folder / "outside.wav").symlink_to(base / "outside.wav")
        for result, expected in [
            (run("bad-time"), "invalid transcript"),
            (run("fails"), "worker failed on playback"),
            (run("slow"), "timed out"),
            (run("first", "outside.wav"), "outside"),
            (run("first", CPT_SESSION="fixture"), "operator process"),
        ]:
            assert result.returncode != 0 and not result.stdout, result
            assert expected in result.stderr, result.stderr
    print("Voice pilot passed (synthetic PCM, fixture workers)")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug").resolve())
