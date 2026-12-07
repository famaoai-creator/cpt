"""Compare configured CPT Voice profiles on identical PCM, with per-case evidence."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import resource
import shutil
import signal
import subprocess
import sys
import time
import unicodedata
import uuid
import wave


def normalized(text):
    return "".join(c for c in unicodedata.normalize("NFKC", text).casefold()
                   if unicodedata.category(c)[0] in "LNM")


def checked_pcm(folder, name):
    folder = folder.resolve(strict=True)
    if Path(name).is_absolute():
        raise ValueError(f"expected a recording relative to the configured folder: {name}")
    path = (folder / name).resolve(strict=True)
    path.relative_to(folder)
    with wave.open(str(path)) as wav:
        if (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) != (1, 2, 16000):
            raise ValueError(f"expected mono PCM16 at 16 kHz: {name}")
        digest = hashlib.sha256()
        while True:
            block = wav.readframes(16000)
            if not block:
                break
            digest.update(block)
        return digest.hexdigest(), round(wav.getnframes() / 16, 3)


def child_cpu_ms():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return (usage.ru_utime + usage.ru_stime) * 1000


def run_profile(invocation, env, timeout):
    measure = sys.platform == "darwin" and Path("/usr/bin/time").is_file()
    if measure:
        invocation = ["/usr/bin/time", "-l", *invocation]
    with subprocess.Popen(invocation, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=True, env=env, start_new_session=True) as process:
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.communicate()
            raise
        memory = {}
        if measure:
            matches = re.findall(r"^\s*(\d+)\s+maximum resident set size\s*$", stderr, re.MULTILINE)
            if matches:
                memory["max_rss_bytes"] = int(matches[-1])
        return process.returncode, stdout, stderr, memory


def estimate_cost(result, pricing):
    rate = pricing["usd_per_minute"]
    if pricing["basis"] == "audio":
        seconds = result["provider_audio_seconds"]
        basis = "provider_audio_seconds"
        if seconds is None:
            seconds, basis = result["input_ms"] / 1000, "input_pcm_seconds"
    else:
        elapsed = result["wall_ms"] - (result["worker_ready_ms"] or 0)
        seconds, basis = max(0, elapsed) / 1000, "local_elapsed_after_ready_seconds"
    return {"usd": round(seconds * rate / 60, 6), "usd_per_minute": rate,
            "seconds": seconds, "basis": basis}


def compare(bin_dir, folder, suite, env=None, timeout=150, audio_dir=None):
    if suite.get("schema") != "cpt.voice-model-benchmark/1":
        raise ValueError("unsupported voice benchmark schema")
    candidates, cases = suite["profiles"], suite["cases"]
    if not candidates or not cases:
        raise ValueError("benchmark requires profiles and cases")
    supported_modes = ("cascade", "duplex", "translation")
    for candidate in candidates:
        if candidate["mode"] not in supported_modes:
            raise ValueError(f"unsupported benchmark mode: {candidate['mode']}")
        if "pricing" in candidate:
            pricing = candidate["pricing"]
            if not isinstance(pricing, dict):
                raise ValueError("pricing must be an object")
            rate = pricing.get("usd_per_minute")
            if (not isinstance(rate, (float, int)) or isinstance(rate, bool)
                    or not math.isfinite(rate) or rate < 0
                    or pricing.get("basis") not in ("audio", "active_session")):
                raise ValueError("pricing requires a nonnegative usd_per_minute and an audio or active_session basis")
    inputs = [(case, *checked_pcm(folder, case["wav"])) for case in cases]
    if audio_dir is not None:
        audio_dir.mkdir(parents=True, exist_ok=True)
    results = []
    for case, digest, duration_ms in inputs:
        for candidate in candidates:
            profile, mode = candidate["name"], candidate["mode"]
            invocation = [
                bin_dir / "cpt-voice", "--settings", bin_dir / "cpt",
                f"replay-{mode}", case["wav"], profile,
            ]
            if candidate.get("event"):
                invocation.extend(["--event", candidate["event"]])
            recording = None
            if audio_dir is not None:
                recording = folder / f"voice-benchmark-{uuid.uuid4().hex}.wav"
                invocation.extend(["--output", recording.name])
            started = time.monotonic()
            cpu = child_cpu_ms()
            result = {"case": case["name"], "profile": profile, "mode": mode,
                      "input_pcm_sha256": digest, "input_ms": duration_ms}
            try:
                code, stdout, stderr, memory = run_profile(invocation, env, timeout)
            except subprocess.TimeoutExpired:
                result.update(status="timeout")
            else:
                result.update(memory)
                if code:
                    result.update(status="failed", exit_code=code, error=stderr.strip())
                else:
                    output = json.loads(stdout)
                    if (output.get("schema") != "cpt.voice-stream-report/1"
                        or output.get("input_pcm_sha256") != digest
                        or output.get("provider") != profile
                        or output.get("mode") != mode):
                        raise RuntimeError(f"voice report does not match benchmark input or profile: {profile}")
                    text = "".join(caption["text"] for caption in output["captions"])
                    assessed_text = "".join(caption["text"] for caption in output["captions"]
                                            if caption.get("response_status") != "cancelled")
                    terms = case.get("terms", {}).get(mode, {})
                    observed = normalized(assessed_text)
                    result.update(
                        status="completed" if output["output_frames"] else "no-audio",
                        model=output["model"], stage_models=output.get("stage_models"),
                        destination=output["destination"],
                        first_output_ms=output["first_output_ms"], worker_ready_ms=output["worker_ready_ms"],
                        provider_audio_seconds=output["provider_audio_seconds"],
                        first_signal_output_ms=output["first_signal_output_ms"],
                        input_end_ms=output["input_end_ms"],
                        signal_before_input_end=output["signal_before_input_end"],
                        output_frames=output["output_frames"], output_pcm_sha256=output["output_pcm_sha256"],
                        output_clock=output.get("output_clock"),
                        response_timings=output.get("response_timings", []),
                        source_windows=[{**caption["source_window"], "received_at_ms": caption["received_at_ms"],
                                         "caption_seq": caption["seq"], "text": caption["text"],
                                         **({"source_text": caption["source_text"]} if "source_text" in caption else {})}
                                        for caption in output["captions"] if "source_window" in caption],
                        cancellations=output["interruptions"], resumptions=output["resumptions"],
                        terms={label: any(normalized(option) in observed for option in alternatives
                                          if normalized(option))
                               for label, alternatives in terms.items()},
                        transcript=text,
                        assessed_transcript=assessed_text,
                    )
                    if recording is not None and output["output_frames"]:
                        recorded_hash, _ = checked_pcm(folder, recording.name)
                        if recorded_hash != output["output_pcm_sha256"]:
                            raise RuntimeError(f"recording does not match voice report: {profile}")
                        saved = audio_dir / recording.name
                        with recording.open("rb") as source, saved.open("xb") as target:
                            shutil.copyfileobj(source, target)
                        result["output_wav"] = str(saved.resolve())
            finally:
                if recording is not None:
                    recording.unlink(missing_ok=True)
            result.update(wall_ms=round((time.monotonic() - started) * 1000),
                          child_cpu_ms=round(child_cpu_ms() - cpu))
            if result["status"] == "completed" and "pricing" in candidate:
                result["estimated_cost"] = estimate_cost(result, candidate["pricing"])
            results.append(result)
    return {"schema": "cpt.voice-model-evaluation/1", "source": suite.get("source"), "runs": results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", default=Path("target/debug"), type=Path)
    parser.add_argument("--recordings", required=True, type=Path)
    parser.add_argument("--suite", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--audio-dir", type=Path, help="retain output audio for listening review")
    args = parser.parse_args()
    with args.suite.open(encoding="utf-8") as file:
        suite = json.load(file)
    with args.out.open("x", encoding="utf-8") as output:
        report = compare(args.bin_dir.resolve(), args.recordings.resolve(), suite, audio_dir=args.audio_dir)
        json.dump(report, output, ensure_ascii=False, indent=2)
        output.write("\n")
    for result in report["runs"]:
        print(f'{result["case"]} / {result["profile"]}: {result["status"]}')


if __name__ == "__main__":
    main()
