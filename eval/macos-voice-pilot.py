"""Run real macOS speech synthesis and translation through CPT Voice."""

import argparse
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import wave


def pilot(bin_dir, folder, weights=None, apple_stt=None, apple_reason=False, avspeech=False):
    config = folder / "config"
    (config / "ext").mkdir(parents=True)
    with wave.open(str(folder / "input.wav"), "wb") as audio:
        audio.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        audio.writeframes(b"\x00\x10" * 640 + b"\x00\x00" * 4000)

    fixture = folder / "fixture"
    fixture.write_text(f"#!{sys.executable}\n" + '''
import json
import sys
if sys.argv[1] == "cpt.voice-transcribe/1":
    print(json.dumps({"schema": "cpt.voice-transcript/1", "segments": [
        {"start_ms": 0, "end_ms": 40, "text": "明日の会議は午前十時です。"}
    ]}))
else:
    assert sys.argv[1] == "cpt.voice-reason/1"
    json.load(sys.stdin)
    print(json.dumps({"schema": "cpt.voice-reply/1", "text": "明日の会議は午前十時です。"}))
''')
    fixture.chmod(0o700)
    adapters = Path(__file__).resolve().parents[1] / "projects/voice/adapters/macos"
    tts = adapters / "tts.py"
    japanese_voice, english_voice = "Kyoko", "Samantha"
    if avspeech:
        tts = folder / "tts-avspeech"
        subprocess.run(
            ["swiftc", "-swift-version", "5", "-module-cache-path", folder / "modules",
             adapters / "tts-avspeech.swift", "-o", tts], timeout=60, check=True,
        )
        japanese_voice = english_voice = "system"
    translator = folder / "translator"
    subprocess.run(
        ["swiftc", "-parse-as-library", "-module-cache-path", folder / "modules",
         adapters / "translate.swift", "-o", translator], timeout=60, check=True,
    )
    settings = f'''
folder = {json.dumps(str(folder))}
[providers.fixture]
command = {json.dumps(str(fixture))}
model = "fixture"
language = "ja"
[cascade.test]
vad_peak = 100
stt = "fixture"
[cascade.test.reasoning]
command = {json.dumps(str(fixture))}
model = "fixture"
[cascade.test.tts]
command = {json.dumps(str(tts))}
model = {json.dumps(japanese_voice)}
[cascade.invalid]
stt = "fixture"
vad_peak = 100
[cascade.invalid.reasoning]
command = {json.dumps(str(fixture))}
model = "fixture"
[cascade.invalid.tts]
command = {json.dumps(str(tts))}
model = "unavailable fixture voice"
[translation.test]
stt = "fixture"
window_ms = 1000
vad_peak = 100
[translation.test.translator]
command = {json.dumps(str(translator))}
model = "system"
[translation.test.tts]
command = {json.dumps(str(tts))}
model = {json.dumps(english_voice)}
[streams.test]
translation_profile = "test"
modes = ["translation"]
language = "ja"
target_language = "en"
'''
    if apple_reason:
        reasoner = folder / "reasoner"
        subprocess.run(
            ["swiftc", "-parse-as-library", "-module-cache-path", folder / "modules",
             adapters / "reason.swift", "-o", reasoner], timeout=60, check=True,
        )
        cases = [
            ("明日の会議は午前十時です。", "会議はいつですか？", ("十時", "10時")),
            ("田中さんは427件を承認しません。", "田中さんは承認しましたか？",
             ("しません", "しなかった", "していません")),
            ("締切は火曜日です。訂正、締切は木曜日です。", "締切は何曜日ですか？", ("木曜",)),
        ]
        for history, question, expected in cases:
            reply = subprocess.check_output(
                [reasoner, "cpt.voice-reason/1", "system", "ja"], text=True, timeout=30,
                input=json.dumps({"history": [history], "text": question}),
            )
            response = json.loads(reply)
            assert response["schema"] == "cpt.voice-reply/1"
            assert any(term in response["text"] for term in expected), response
        settings = settings.replace(
            f'[cascade.test.reasoning]\ncommand = {json.dumps(str(fixture))}\nmodel = "fixture"',
            f'[cascade.test.reasoning]\ncommand = {json.dumps(str(reasoner))}\nmodel = "system"',
        )
    provider = "fixture"
    if weights is not None:
        provider = "whisper"
        whisper = shutil.which("whisper-cli")
        if whisper is None:
            raise RuntimeError("install whisper-cli to test real STT")
        settings += f'''
[providers.whisper]
adapter = "whisper-cpp"
command = {json.dumps(whisper)}
weights = {json.dumps(str(weights))}
model = "whisper"
language = "ja"
'''
    if apple_stt is not None:
        provider = "apple"
        recognizer = folder / "recognizer"
        subprocess.run(
            ["swiftc", "-parse-as-library", "-module-cache-path", folder / "modules",
             adapters / "transcribe.swift", "-o", recognizer], timeout=60, check=True,
        )
        settings += f'''
[providers.apple]
adapter = "command"
command = {json.dumps(str(recognizer))}
model = {json.dumps(apple_stt)}
language = "ja"
'''
    if provider != "fixture":
        settings = settings.replace(
            '[translation.test]\nstt = "fixture"\nwindow_ms = 1000',
            f'[translation.test]\nstt = "{provider}"\nwindow_ms = 6000',
        )
    (config / "ext/voice.toml").write_text(settings)
    env = {key: value for key, value in os.environ.items() if not key.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(folder / "state"))
    command = [
        bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-half-duplex",
        "input.wav", "test", "--output",
    ]
    completed = subprocess.run(
        [*command, "speech.wav"], env=env, capture_output=True, text=True, timeout=45,
    )
    assert completed.returncode == 0, completed.stderr
    result = json.loads(completed.stdout)
    assert result["models"]["tts"] == japanese_voice
    assert result["models"]["reasoning"] == ("system" if apple_reason else "fixture")
    assert len(result["turns"]) == 1
    with wave.open(str(folder / "speech.wav"), "rb") as audio:
        assert (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) == (1, 2, 16000)
        frames = audio.getnframes()
        assert frames > 0 and any(audio.readframes(frames))
    refused = subprocess.run(
        [*command[:-2], "invalid", "--output", "missing.wav"], env=env, capture_output=True, text=True, timeout=45,
    )
    assert refused.returncode != 0 and "cpt.voice-tts/1 worker failed" in refused.stderr, refused.stderr
    assert not (folder / "missing.wav").exists()
    translated = subprocess.run(
        [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-translation",
         "speech.wav" if provider != "fixture" else "input.wav", "test", "--output", "translated.wav"],
        env=env, capture_output=True, text=True, timeout=60,
    )
    assert translated.returncode == 0, translated.stderr
    report = json.loads(translated.stdout)
    caption = " ".join(item["text"] for item in report["captions"]).lower()
    assert "tomorrow" in caption and ("10" in caption or "ten" in caption), caption
    with wave.open(str(folder / "translated.wav"), "rb") as audio:
        assert audio.getnframes() > 0 and any(audio.readframes(audio.getnframes()))
    return {"stage": "AVSpeechSynthesizer" if avspeech else "macOS say", "frames": frames, "unavailable_voice": "refused",
            "stt": apple_stt or provider, "reasoning": result["models"]["reasoning"],
            "translation_caption": caption}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    recognizer = parser.add_mutually_exclusive_group()
    recognizer.add_argument("--whisper-weights", type=Path)
    recognizer.add_argument("--apple-stt", choices=["speech", "dictation"])
    parser.add_argument("--apple-reason", action="store_true")
    parser.add_argument("--avspeech", action="store_true")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this pilot requires macOS 26 with Japanese–English language assets and Kyoko/Samantha voices")
    with tempfile.TemporaryDirectory(prefix="cpt-macos-voice-") as temporary:
        weights = args.whisper_weights.resolve(strict=True) if args.whisper_weights else None
        print(json.dumps(pilot(
            args.bin_dir.resolve(), Path(temporary).resolve(), weights, args.apple_stt, args.apple_reason, args.avspeech,
        )))
