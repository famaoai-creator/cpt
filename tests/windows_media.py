"""Exercise the Windows media worker with the installed English language assets."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave


def run(args, **kwargs):
    result = subprocess.run(args, capture_output=True, timeout=30, **kwargs)
    assert result.returncode == 0, result.stderr.decode("utf-8", errors="replace")
    return result.stdout


def main(worker, cpt, voice):
    inventory = json.loads(run([worker, "--list"]))
    assert any(language.lower() == "en-us" for language in inventory["ocr"]), inventory
    for feature in ("tts", "stt"):
        assert any(model["language"] == "en-US" for model in inventory[feature]), inventory

    with tempfile.TemporaryDirectory(prefix="cpt windows media ") as tmp:
        root = Path(tmp)
        image = root / "input image.png"
        run(["powershell.exe", "-NoProfile", "-Command", """
            Add-Type -AssemblyName System.Drawing
            $bitmap = [Drawing.Bitmap]::new(800, 180)
            $drawing = [Drawing.Graphics]::FromImage($bitmap)
            $font = [Drawing.Font]::new('Arial', 46)
            try {
                $drawing.Clear([Drawing.Color]::White)
                $drawing.DrawString('LOCAL OCR TEST', $font, [Drawing.Brushes]::Black, 30, 40)
                $bitmap.Save($env:CPT_TEST_IMAGE, [Drawing.Imaging.ImageFormat]::Png)
            } finally {
                $font.Dispose()
                $drawing.Dispose()
                $bitmap.Dispose()
            }
        """], env={**os.environ, "CPT_TEST_IMAGE": str(image)})
        assert run([worker, "ocr", "en-US", image]).strip() == b"LOCAL OCR TEST"

        audio = root / "speech output.wav"
        request = json.dumps({"text": "This is a test of local speech recognition. The quick brown fox jumps over the lazy dog."}).encode()
        speech_env = {name: os.environ[name] for name in ("PATH", "SYSTEMROOT", "WINDIR")}
        run([worker, "cpt.voice-tts/1", "system", "en-US", audio], input=request, env=speech_env)
        with wave.open(str(audio)) as wav:
            assert (wav.getnchannels(), wav.getframerate(), wav.getsampwidth()) == (1, 16000, 2)
            assert 0 < wav.getnframes() <= 480000
            assert any(wav.readframes(wav.getnframes()))

        transcript = json.loads(run([worker, "cpt.voice-transcribe/1", "system", "en-US", "microphone", audio]))
        assert transcript["schema"] == "cpt.voice-transcript/1"
        previous_end = 0
        for segment in transcript["segments"]:
            assert previous_end <= segment["start_ms"] < segment["end_ms"]
            previous_end = segment["end_ms"]
        assert any("local speech recognition" in segment["text"].lower() for segment in transcript["segments"]), transcript

        silence = root / "silence.wav"
        with wave.open(str(silence), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(bytes(32000))
        empty = json.loads(run([worker, "cpt.voice-transcribe/1", "system", "en-US", "playback", silence]))
        assert empty == {"schema": "cpt.voice-transcript/1", "segments": []}, empty

        config = root / "config"
        (config / "ext").mkdir(parents=True)
        (config / "ext" / "voice.toml").write_text(
            f"folder = {json.dumps(str(root))}\n"
            "[providers.windows]\n"
            'adapter = "command"\n'
            f"command = {json.dumps(str(worker))}\n"
            'model = "system"\nlanguage = "en-US"\nenv = ["SYSTEMROOT", "WINDIR"]\n',
            encoding="utf-8",
        )
        env = {name: value for name, value in os.environ.items() if not name.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(root / "state"))
        report = json.loads(run(
            [voice, "--settings", cpt, "transcribe-utterance", "windows"], input=audio.read_bytes(), env=env,
        ))
        assert report["schema"] == "cpt.voice-utterance/1", report
        assert "local speech recognition" in report["text"].lower(), report
    print("Windows OCR, TTS, STT and CPT Voice integration passed.")


if __name__ == "__main__":
    main(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]))
