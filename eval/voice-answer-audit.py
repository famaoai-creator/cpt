"""Independently transcribe hash-verified benchmark responses and check the last time mentioned."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import wave


benchmark = runpy.run_path(str(Path(__file__).with_name("voice-model-benchmark.py")))
checked_pcm, normalized = benchmark["checked_pcm"], benchmark["normalized"]
TIME_DIGITS = "0123456789〇零一二三四五六七八九十百千"


def find_mentions(segments, aliases):
    matches = []
    for segment in segments:
        text = normalized(segment["text"])
        offsets = segment["offsets"]
        for kind, terms in aliases.items():
            for term in terms:
                needle = normalized(term)
                if not needle:
                    raise ValueError("answer aliases must contain letters or numbers")
                for match in re.finditer(re.escape(needle), text):
                    pos = match.start()
                    if pos and needle[0] in TIME_DIGITS and text[pos - 1] in TIME_DIGITS:
                        continue
                    if needle.endswith("時") and re.match(
                        rf"(?:半|間|限|[{TIME_DIGITS}]+分)", text[match.end():]
                    ):
                        continue
                    matches.append({
                        "class": kind,
                        "alias": term,
                        "wav_start_ms": offsets["from"],
                        "wav_end_ms": offsets["to"],
                        "normalized_start": pos,
                        "text": segment["text"],
                    })
    return sorted(matches, key=lambda entry: (entry["wav_start_ms"], entry["normalized_start"]))


def sample_after(clock, end_ms, samples):
    if not isinstance(clock, dict) or clock.get("truncated") or type(end_ms) is not int or end_ms < 0:
        return None
    points = clock["points"]
    if not points or clock["samples"] != samples:
        raise ValueError("response clock does not match the WAV sample count")
    previous_ms, previous_sample = -1, -1
    selected = samples
    for elapsed_ms, sample in points:
        if (type(elapsed_ms) is not int or elapsed_ms % 100 or elapsed_ms <= previous_ms
                or type(sample) is not int or not previous_sample < sample < samples):
            raise ValueError("invalid response clock point")
        if previous_sample == -1 and sample != 0:
            raise ValueError("response clock is missing the first WAV sample")
        if elapsed_ms >= end_ms and selected == samples:
            selected = sample
        previous_ms, previous_sample = elapsed_ms, sample
    return selected


def matching_response(run, utterance, total_samples):
    onset = run.get(f"{utterance}_onset_ms")
    end = run.get(f"{utterance}_end_ms")
    if type(onset) is not int or type(end) is not int or not 0 <= onset < end:
        return None
    matches = [
        response for response in run.get("response_timings", [])
        if type(response.get("input_end_sample")) is int
        and onset * 16 < response["input_end_sample"] <= (end + 20) * 16
        and response.get("first_signal_sample") is not None
    ]
    if len(matches) != 1:
        return None
    response, = matches
    first, last = response.get("output_start_sample"), response.get("output_end_sample")
    signal = response["first_signal_sample"]
    if (type(first) is not int or type(last) is not int or type(signal) is not int
            or not 0 <= first <= signal < last <= total_samples):
        raise ValueError("response sample range does not match the WAV")
    return response["response"], first, last


def audit(runs, command, weights, language, aliases, after_correction=False,
          after_follow_up=False, match_response=False):
    results = []
    with tempfile.TemporaryDirectory(prefix="cpt-voice-answer-") as directory:
        for run in runs:
            row = {key: run[key] for key in ("case", "profile", "mode", "input_pcm_sha256")}
            if run["status"] != "completed" or not run.get("output_wav"):
                results.append({**row, "status": "unavailable", "benchmark_status": run["status"]})
                continue
            wav = Path(run["output_wav"]).resolve(strict=True)
            digest, length_ms = checked_pcm(wav.parent, wav.name)
            if digest != run["output_pcm_sha256"]:
                raise ValueError(f"response WAV does not match the benchmark hash: {wav}")
            prefix = Path(directory) / str(len(results))
            source = wav
            offset_ms = 0
            if after_correction or after_follow_up:
                with wave.open(str(wav)) as original:
                    boundary = "follow_up_end_ms" if after_follow_up else "correction_end_ms"
                    end_ms = run.get(boundary)
                    row[boundary] = end_ms
                    stop = original.getnframes()
                    if match_response:
                        utterance = "follow_up" if after_follow_up else "correction"
                        match = matching_response(run, utterance, stop)
                        if match is None:
                            results.append({**row, "status": "matching-response-unavailable"})
                            continue
                        row["response"], start, stop = match
                    else:
                        start = sample_after(run.get("output_clock"), end_ms, stop)
                    if start is None:
                        results.append({**row, "status": "timing-unavailable"})
                        continue
                    if start == original.getnframes():
                        status = "no-post-follow-up-audio" if after_follow_up else "no-post-correction-audio"
                        results.append({**row, "status": status})
                        continue
                    source = prefix.with_suffix(".wav")
                    original.setpos(start)
                    with wave.open(str(source), "wb") as excerpt:
                        excerpt.setparams(original.getparams())
                        excerpt.writeframes(original.readframes(stop - start))
                    offset_ms = start // 16
                    row["wav_start_sample"] = start
            subprocess.run(
                [command, "-m", weights, "-l", language, "-oj", "-of", prefix, "-f", source],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                check=True, timeout=120,
            )
            data = json.loads(prefix.with_suffix(".json").read_text(encoding="utf-8"))
            segments = data["transcription"]
            for segment in segments:
                segment["offsets"]["from"] += offset_ms
                segment["offsets"]["to"] += offset_ms
            mentions = find_mentions(segments, aliases)
            last = mentions[-1] if mentions else None
            status = "not-observed"
            if last:
                at = (last["wav_start_ms"], last["normalized_start"])
                labels = {mention["class"] for mention in mentions
                          if (mention["wav_start_ms"], mention["normalized_start"]) == at}
                status = last["class"] if len(labels) == 1 else "ambiguous"
            results.append({
                **row, "status": status, "output_wav": str(wav),
                "output_pcm_sha256": digest, "output_ms": length_ms,
                "response_text": "".join(segment["text"] for segment in segments),
                "provider_caption_text": run.get("transcript"), "mentions": mentions,
            })
    weights_digest = hashlib.sha256()
    with weights.open("rb") as file:
        for block in iter(lambda: file.read(1024 * 1024), b""):
            weights_digest.update(block)
    return {
        "schema": "cpt.voice-answer-audit/1",
        "assessment": "last matching time in independently transcribed response audio",
        "after_correction_only": after_correction and not match_response,
        "after_follow_up_only": after_follow_up and not match_response,
        "match_response_by_input_sample": match_response,
        "matched_utterance": ("follow_up" if after_follow_up else "correction") if match_response else None,
        "whisper_command": str(command), "whisper_weights": str(weights),
        "whisper_weights_sha256": weights_digest.hexdigest(),
        "language": language, "aliases": aliases, "runs": results,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, action="append", required=True)
    parser.add_argument("--whisper", type=Path, required=True)
    parser.add_argument("--weights", type=Path, required=True)
    parser.add_argument("--language", required=True)
    parser.add_argument("--corrected", action="append", required=True)
    parser.add_argument("--stale", action="append", required=True)
    cutoff = parser.add_mutually_exclusive_group()
    cutoff.add_argument("--after-correction", action="store_true", help="use only audio received after correction ended")
    cutoff.add_argument("--after-follow-up", action="store_true", help="use only audio received after the follow-up question ended")
    parser.add_argument("--match-response", action="store_true",
                        help="use the exact cascade response for the selected utterance")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.match_response and not (args.after_correction or args.after_follow_up):
        parser.error("--match-response requires --after-correction or --after-follow-up")
    runs = []
    for path in args.report:
        report = json.loads(path.read_text(encoding="utf-8"))
        if report.get("schema") != "cpt.voice-model-evaluation/1":
            raise ValueError(f"invalid benchmark report: {path}")
        runs.extend(report["runs"])
    report = audit(runs, args.whisper.resolve(strict=True), args.weights.resolve(strict=True),
                   args.language, {"corrected": args.corrected, "stale": args.stale},
                   args.after_correction, args.after_follow_up, args.match_response)
    with args.out.open("x", encoding="utf-8") as output:
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")


if __name__ == "__main__":
    main()
