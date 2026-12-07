"""Measure CPT Voice on timestamped Japanese and mixed-language synthetic speech."""
import argparse
from array import array
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unicodedata
import wave
from functools import partial


RATE = 16000
TRACKS = ("microphone", "playback")
TERMS = {
    ("japanese", "microphone"): {"九時": ("九時", "9時")},
    ("japanese", "playback"): {"田中": ("田中",), "三件": ("三件", "3件")},
    ("mixed", "microphone"): {"Project Cedar": ("Project Cedar",)},
    ("mixed", "playback"): {"427": ("four two seven", "427", "四二七", "四百二十七")},
    ("missing-playback", "microphone"): {"変更しません": ("変更しません",)},
}
CASES = [
    ("japanese", 0, [
        [("Kyoko", "明日の会議は午前九時です。", 400)],
        [("Kyoko", "田中さんが三件の報告書を確認します。", 800)],
    ]),
    ("mixed", 12000, [
        [("Kyoko", "次の項目は", 300), ("Daniel", "Project Cedar", 1800),
         ("Kyoko", "です。", 3400)],
        [("Kyoko", "承認番号は", 1000), ("Daniel", "four two seven", 2300),
         ("Kyoko", "です。", 4100)],
    ]),
    ("missing-playback", 24000, [
        [("Kyoko", "本番環境は変更しません。", 300)],
        [],
    ]),
]


def normalized(text):
    return "".join(c for c in unicodedata.normalize("NFKC", text).casefold()
                   if unicodedata.category(c)[0] in "LNM")


def edit_distance(left, right):
    row = list(range(len(right) + 1))
    for i, lchar in enumerate(left, 1):
        next_row = [i]
        for j, rchar in enumerate(right, 1):
            next_row.append(min(row[j] + 1, next_row[-1] + 1, row[j - 1] + (lchar != rchar)))
        row = next_row
    return row[-1]


def pcm_bytes(data):
    values = array("h", data)
    if sys.byteorder != "little":
        values.byteswap()
    return values.tobytes()


def clip(folder, index, voice, text, ffmpeg):
    aiff = folder / f"{index}.aiff"
    subprocess.run(["/usr/bin/say", "-v", voice, "-o", aiff, text], check=True, timeout=20)
    data = subprocess.check_output(
        [ffmpeg, "-v", "error", "-i", aiff, "-ac", "1", "-ar", str(RATE), "-f", "s16le", "-"],
        timeout=15,
    )
    samples = array("h")
    samples.frombytes(data)
    if sys.byteorder != "little":
        samples.byteswap()
    active = [i for i, sample in enumerate(samples) if abs(sample) > 128]
    assert len(active) > 100, (voice, text)
    return samples[active[0]:active[-1] + 1]


def fixture(folder, ffmpeg):
    manifest = {"schema": "cpt.voice-timeline/1", "vad_peak": 128, "captures": []}
    references = []
    index = 0
    for name, offset, sources in CASES:
        tracks = []
        for track, utterances in zip(TRACKS, sources):
            samples = array("h", [0]) * (RATE * 8)
            ranges = []
            for voice, phrase, delay in utterances:
                speech = clip(folder, index, voice, phrase, ffmpeg)
                index += 1
                start = max(delay * 16, ranges[-1]["end_sample"] + 1600 if ranges else 0)
                end = start + len(speech)
                assert end < len(samples)
                samples[start:end] = speech
                ranges.append({"start_sample": start, "end_sample": end, "text": phrase})
            tracks.append(samples)
            references.append({
                "case": name, "track": track, "capture_start_ms": offset,
                "text": "".join(event["text"] for event in ranges),
                "span": [offset + ranges[0]["start_sample"] // 16,
                         offset + (ranges[-1]["end_sample"] + 15) // 16] if ranges else None,
            })
        filename = f"{name}.wav"
        interleaved = array("h", [0]) * (2 * len(tracks[0]))
        interleaved[::2], interleaved[1::2] = tracks
        with wave.open(str(folder / filename), "wb") as wav:
            wav.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
            wav.writeframes(pcm_bytes(interleaved))
        manifest["captures"].append({"start_ms": offset, "wav": filename})
    (folder / "timeline.json").write_text(json.dumps(manifest), encoding="utf-8")
    return references


def evaluate(result, references):
    by_track = {(capture["start_ms"], track["track"]): track
                for capture in result["captures"] for track in capture["tracks"]}
    assert len(by_track) == len(references)
    scored = []
    for ref in references:
        entry = by_track[ref["capture_start_ms"], ref["track"]]
        other = by_track[ref["capture_start_ms"], TRACKS[1 - TRACKS.index(ref["track"])]]
        segments = entry["segments"]
        actual = "".join(s["text"] for s in segments)
        opposite = normalized("".join(s["text"] for s in other["segments"]))
        expected = normalized(ref["text"])
        terms = TERMS.get((ref["case"], ref["track"]), {})
        span = [segments[0]["start_ms"], segments[-1]["end_ms"]] if segments else None
        if not ref["span"]:
            assert not entry["activity"], "silent track falsely activated"
        scored.append({
            **ref, "recognized": actual, "transcript_span": span,
            "span_error_ms": [b - a for a, b in zip(ref["span"], span)] if ref["span"] and span else None,
            "reference_chars": len(expected),
            "terms_preserved": {term: any(normalized(spelling) in normalized(actual) for spelling in variants)
                                for term, variants in terms.items()},
            "terms_on_opposite_track": {term: any(normalized(spelling) in opposite for spelling in variants)
                                        for term, variants in terms.items()},
            "character_edits": edit_distance(expected, normalized(actual)),
            "opposite_track_edits": edit_distance(expected, opposite),
        })
    total = sum(s["reference_chars"] for s in scored)
    return {
        "cer": sum(s["character_edits"] for s in scored) / total,
        "better_match_on_expected_track": sum(s["character_edits"] < s["opposite_track_edits"] for s in scored if s["span"]),
        "non_silent_tracks": sum(bool(s["span"]) for s in scored),
        "tracks": scored,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", default=Path("target/debug"), type=Path)
    parser.add_argument("--weights", required=True, type=Path, action="append")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--whisper", default=shutil.which("whisper-cli"), type=Path)
    parser.add_argument("--initial-prompt", help="also measure Japanese profiles with this STT hint")
    parser.add_argument("--trim-padding-ms", type=int, help="trim exterior silence before recognition")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cpt-ja-voice-") as path:
        folder = Path(path).resolve()
        references = fixture(folder, shutil.which("ffmpeg"))
        config = folder / "config"
        (config / "ext").mkdir(parents=True)
        cpt = args.bin_dir.resolve() / "cpt"
        voice = args.bin_dir.resolve() / "cpt-voice"
        quote = lambda value: json.dumps(str(value), ensure_ascii=False)
        settings = f"folder = {quote(folder)}\n"
        if args.trim_padding_ms is not None:
            settings += f"meeting_trim_padding_ms = {args.trim_padding_ms}\n"
        profiles = []
        for i, weights in enumerate(args.weights):
            weights = weights.resolve()
            digest = hashlib.sha256()
            with weights.open("rb") as file:
                for block in iter(partial(file.read, 1024 * 1024), b""):
                    digest.update(block)
            variants = [("ja", None), ("auto", None)]
            if args.initial_prompt is not None:
                variants.append(("ja", args.initial_prompt))
            for language, prompt in variants:
                profile = f"model-{i}-{language}" + ("-prompt" if prompt is not None else "")
                profiles.append((profile, weights.stem, digest.hexdigest(), language, prompt))
                settings += (
                    f'[providers.{profile}]\nadapter = "whisper-cpp"\n'
                    f'command = {quote(args.whisper.resolve())}\nweights = {quote(weights)}\n'
                    f'model = {quote(weights.stem)}\nlanguage = "{language}"\n'
                )
                if prompt is not None:
                    settings += f"initial_prompt = {quote(prompt)}\n"
        (config / "ext/voice.toml").write_text(settings, encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(folder / "state"))
        report = {"schema": "cpt.voice-japanese-evaluation/1", "source": "macOS synthetic speech", "runs": {}}
        if args.trim_padding_ms is not None:
            report["trim_padding_ms"] = args.trim_padding_ms
        for profile, model, digest, language, prompt in profiles:
            started = time.monotonic()
            result = subprocess.run(
                [voice, "--settings", cpt, "transcribe-timeline", "timeline.json", profile],
                env=env, capture_output=True, timeout=150,
            )
            if result.returncode != 0:
                raise RuntimeError(f"{profile} failed: {result.stderr.decode()}")
            assessment = evaluate(json.loads(result.stdout), references)
            assessment.update(wall_ms=round((time.monotonic() - started) * 1000),
                              model=model, weights_sha256=digest, language=language)
            if prompt is not None:
                assessment["initial_prompt"] = prompt
            report["runs"][profile] = assessment
        with args.out.open("x", encoding="utf-8") as file:
            json.dump(report, file, ensure_ascii=False, indent=2)
            file.write("\n")
        for profile, run in report["runs"].items():
            print(f'{profile} ({run["model"]}): CER {run["cer"]:.1%}, track match '
                  f'{run["better_match_on_expected_track"]}/{run["non_silent_tracks"]}, {run["wall_ms"]} ms')


if __name__ == "__main__":
    main()
