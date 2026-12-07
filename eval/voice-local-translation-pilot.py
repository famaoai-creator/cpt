"""Exercise paced local translation with real Whisper weights and macOS speech."""
import argparse
from array import array
import json
import os
import re
from pathlib import Path
import runpy
import shlex
import shutil
import sys
import tempfile
import wave


NEGATIVE_APPROVAL = (
    "will not approve", "won't approve", "does not approve", "doesn't approve",
    "did not approve", "didn't approve", "is not approving", "isn't approving",
    "not approved",
)


def preserves_claim(text):
    return any(
        "tanaka" in clause and re.search(r"\b427\b", clause)
        and any(negative in clause for negative in NEGATIVE_APPROVAL)
        for clause in re.split(r"[.!?。！？]", text.casefold())
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--weights", required=True, type=Path, action="append")
    parser.add_argument("--bin-dir", default=Path("target/debug"), type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--audio-dir", type=Path, help="retain output audio for listening review")
    parser.add_argument("--mlx-python", type=Path)
    parser.add_argument("--mlx-model", type=Path)
    parser.add_argument("--stt-prompt", help="also compare a staged trial with a source-language vocabulary hint")
    parser.add_argument("--cross-window", action="store_true",
                        help="place the first sentence across a six-second boundary and compare window extension")
    parser.add_argument("--early-commit", action="store_true",
                        help="compare committing after a pause before the six-second boundary")
    args = parser.parse_args()
    if bool(args.mlx_python) != bool(args.mlx_model):
        parser.error("--mlx-python and --mlx-model must be provided together")
    if args.stt_prompt and not args.mlx_model:
        parser.error("--stt-prompt requires staged translation")
    if args.early_commit and args.cross_window:
        parser.error("choose either --early-commit or --cross-window per comparison")
    ffmpeg, whisper = shutil.which("ffmpeg"), shutil.which("whisper-cli")
    if not ffmpeg or not whisper or not Path("/usr/bin/say").is_file():
        parser.error("macOS say, whisper-cli and FFmpeg are required")
    audio = runpy.run_path(str(Path(__file__).with_name("voice-interruption-benchmark.py")))["audio"]
    compare = runpy.run_path(str(Path(__file__).with_name("voice-model-benchmark.py")))["compare"]
    with tempfile.TemporaryDirectory(prefix="cpt-local-translation-") as temp:
        root = Path(temp).resolve()
        pcm = array("h", [0]) * 192000
        phrases = [
            (3500 if args.cross_window else 200, "田中さんは四百二十七件を承認しません。"),
            (8500 if args.cross_window else 6200, "明日の会議は午前九時です。"),
        ]
        previous_end = 0
        for idx, (offset, text) in enumerate(phrases):
            spoken = audio(root, str(idx), text, ffmpeg)
            first = offset * 16
            end = first + len(spoken)
            if not previous_end <= first < end <= len(pcm):
                raise ValueError("benchmark utterances overlap or exceed the fixture")
            if args.cross_window and idx == 0 and not first < 96000 < end:
                raise ValueError("the first utterance must cross the nominal window")
            previous_end = end
            pcm[first:first + len(spoken)] = spoken
        if sys.byteorder != "little":
            pcm.byteswap()
        with wave.open(str(root / "source.wav"), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(pcm.tobytes())

        tts = root / "tts"
        tts.write_text(f"#!{sys.executable}\n" + f"""
import json, sys, subprocess, tempfile
from pathlib import Path
abi, model, language, output = sys.argv[1:]
assert (abi, language) == ("cpt.voice-tts/1", "en")
with tempfile.TemporaryDirectory() as tmp:
    aiff = Path(tmp) / "speech.aiff"
    subprocess.run(["/usr/bin/say", "-v", model, "-o", aiff, json.load(sys.stdin)["text"]], check=True)
    subprocess.run([{ffmpeg!r}, "-v", "error", "-i", aiff, "-ac", "1", "-ar", "16000", output], check=True)
""", encoding="utf-8")
        tts.chmod(0o700)
        config = root / "config"
        (config / "ext").mkdir(parents=True)

        def quote(value):
            return json.dumps(str(value), ensure_ascii=False)

        translator = root / "translator"
        if args.mlx_python:
            adapter = Path(__file__).resolve().parent.parent / "projects/voice/adapters/translate-mlx.py"
            translator.write_text(
                f"#!/bin/sh\nexec {shlex.quote(str(args.mlx_python.absolute()))} "
                f'{shlex.quote(str(adapter))} "$@"\n', encoding="utf-8",
            )
            translator.chmod(0o700)

        rows = [f"folder = {quote(root)}"]
        profiles = []
        for i, weights in enumerate(args.weights):
            name = f"whisper-{i}"
            provider = f"""
adapter = "whisper-cpp"
command = {quote(whisper)}
model = {quote(weights.stem)}
weights = {quote(weights.resolve())}
language = "ja"
"""
            rows.append(f"[providers.{name}]\n{provider}")
            variants = [f"{name}-direct"]
            if args.mlx_model:
                variants.append(f"{name}-staged")
            if args.stt_prompt:
                variants.append(f"{name}-prompted")
                rows.append(f"[providers.{name}-prompted]\n{provider}initial_prompt = {quote(args.stt_prompt)}")
            profiles_and_windows = [(profile, profile, 0, "") for profile in variants]
            if args.cross_window:
                profiles_and_windows.extend((profile + "-extended", profile, 2500, "") for profile in variants)
            if args.early_commit:
                profiles_and_windows.extend((profile + "-early", profile, 2500, "early_commit_silence_ms = 500")
                                            for profile in variants)
            for profile, base_profile, extension, early_setting in profiles_and_windows:
                stt = base_profile if base_profile.endswith("-prompted") else name
                source_text_setting = "include_source_text = true" if not base_profile.endswith("-direct") else ""
                rows.append(f"""
[translation.{profile}]
stt = "{stt}"
vad_peak = 120
window_ms = 6000
window_extension_ms = {extension}
{early_setting}
{source_text_setting}
[translation.{profile}.tts]
command = {quote(tts)}
model = "Daniel"
[streams.{profile}]
translation_profile = "{profile}"
modes = ["translation"]
language = "ja"
target_language = "en"
""")
                if not base_profile.endswith("-direct"):
                    worker = root / profile
                    worker.symlink_to(translator)
                    rows.append(f"""
[translation.{profile}.translator]
command = {quote(worker)}
model = {quote(args.mlx_model.resolve())}
persistent = true
""")
                profiles.append({"name": profile, "mode": "translation"})
        (config / "ext/voice.toml").write_text("\n".join(rows), encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(root / "state"), HF_HUB_OFFLINE="1")
        report = compare(args.bin_dir.resolve(), root, {
            "schema": "cpt.voice-model-benchmark/1", "source": "macOS Japanese speech synthesis",
            "profiles": profiles,
            "cases": [{"name": "name-number-negation", "wav": "source.wav", "terms": {
                "translation": {"name": ["Tanaka"], "count_in_context": ["427 cases", "427 items", "427 reports"],
                                "negation": NEGATIVE_APPROVAL,
                                "meeting_time_in_context": ["meeting is at 9 o'clock", "meeting is at nine o'clock",
                                                            "meeting is at 9 a.m.", "meeting is at nine a.m.",
                                                            "meeting tomorrow is at 9 am"]},
            }}],
        }, env=env, audio_dir=args.audio_dir)
        for item in report["runs"]:
            if "transcript" in item:
                item["name_count_negation_in_one_clause"] = preserves_claim(item["transcript"])
        if args.mlx_model:
            for item in report["runs"]:
                windows = [
                    {"source_text": window["source_text"], "translated_text": window["text"]}
                    for window in item.get("source_windows", []) if "source_text" in window
                ]
                if windows:
                    item["translation_windows"] = windows
        with args.out.open("x", encoding="utf-8") as output:
            json.dump(report, output, ensure_ascii=False, indent=2)
            output.write("\n")
        for item in report["runs"]:
            print(json.dumps(item, ensure_ascii=False))


if __name__ == "__main__":
    main()
