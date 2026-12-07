"""Measure local STT-driven interruption decisions on a paced Japanese fixture."""
import argparse
from array import array
import json
import hashlib
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import wave


ECHO_LEAD_SAMPLES = 4000  # 250 ms at 16 kHz.


SCENARIOS = {
    "acknowledgment": ("はい。", "resume"),
    "echo": ("明日の会議は午前九時です。", "resume"),
    "correction": ("訂正です。午前十時です。", "cancel"),
}


def audio(directory, name, text, ffmpeg, voice="Kyoko"):
    path = directory / f"{name}.aiff"
    subprocess.run(["/usr/bin/say", "-v", voice, "-o", path, text], check=True, timeout=20)
    pcm = array("h")
    pcm.frombytes(subprocess.check_output(
        [ffmpeg, "-v", "error", "-i", path, "-ac", "1", "-ar", "16000", "-f", "s16le", "-"],
        timeout=15,
    ))
    if sys.byteorder != "little":
        pcm.byteswap()
    return pcm


def read_echo(path, max_samples):
    with wave.open(str(path), "rb") as recorded:
        if (recorded.getnchannels(), recorded.getsampwidth(), recorded.getframerate()) != (1, 2, 16000):
            raise ValueError("recorded echo must be mono PCM16 at 16 kHz")
        if not 1 <= recorded.getnframes() <= max_samples:
            raise ValueError("recorded echo does not fit the interruption interval")
        raw = recorded.readframes(recorded.getnframes())
    samples = array("h")
    samples.frombytes(raw)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def overlap(correction, echo, echo_db):
    lead = ECHO_LEAD_SAMPLES
    shared = min(len(correction), len(echo) - lead)
    if shared <= 0:
        raise ValueError("echo and correction do not overlap")
    correction_energy = sum(sample * sample for sample in correction[:shared])
    echo_energy = sum(sample * sample for sample in echo[lead:lead + shared])
    if not correction_energy or not echo_energy:
        raise ValueError("overlap must contain both audio sources")
    gain = 10 ** (echo_db / 20) * math.sqrt(correction_energy / echo_energy)
    mixed = [sample * gain for sample in echo]
    mixed.extend([0] * max(0, lead + len(correction) - len(mixed)))
    for index, sample in enumerate(correction, lead):
        mixed[index] += sample
    peak = max(map(abs, mixed))
    scale = min(1.0, 32760 / peak) if peak else 1.0
    return array("h", (round(value * scale) for value in mixed))


def subtract_aligned_echo(mixed, reference):
    """Upper-bound replay: estimate gain before speech, using the aligned mic reference."""
    lead = ECHO_LEAD_SAMPLES
    if min(len(mixed), len(reference)) <= lead:
        return mixed
    reference_power = sum(sample * sample for sample in reference[:lead])
    mixed_power = sum(sample * sample for sample in mixed[:lead])
    projection = sum(signal * echo for signal, echo in zip(mixed[:lead], reference[:lead]))
    if projection <= 0 or projection * projection < 0.9 ** 2 * reference_power * mixed_power:
        return mixed
    gain = projection / reference_power
    output = array("h", mixed)
    for index, echo in enumerate(reference[:len(output)]):
        output[index] = max(-32768, min(32767, round(output[index] - gain * echo)))
    return output


def setup(directory, weights, whisper, ffmpeg, correction_ms=4500, duration_seconds=8,
          vad_rms=None, echo_wav=None, echo_overlap_db=(), aligned_echo_reference=False):
    first = audio(directory, "first", "明日の会議は午前九時です。", ffmpeg)
    interval = duration_seconds * 16000 - correction_ms * 16
    recorded = read_echo(echo_wav, interval) if echo_wav is not None else None
    signals = {}
    for name, (text, _) in SCENARIOS.items():
        signals[name] = recorded if name == "echo" and recorded is not None else audio(directory, name, text, ffmpeg)
    for index, level in enumerate(echo_overlap_db):
        name = f"correction-with-echo-{index}"
        signals[name] = overlap(signals["correction"], recorded, level)
        if aligned_echo_reference:
            signals[name] = subtract_aligned_echo(signals[name], recorded)
    for name, spoken in signals.items():
        pcm = array("h", [0]) * (16000 * duration_seconds)
        pcm[:len(first)] = first
        offset = correction_ms * 16
        if len(spoken) > interval:
            raise ValueError(f"{name} does not fit the interruption interval")
        pcm[offset:offset + len(spoken)] = spoken
        if sys.byteorder != "little":
            pcm.byteswap()
        with wave.open(str(directory / f"{name}.wav"), "wb") as out:
            out.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            out.writeframes(pcm.tobytes())

    return configure(directory, weights, whisper, ffmpeg, vad_rms)


def configure(directory, weights, whisper, ffmpeg, vad_rms=None, history_turns=0,
              reasoning=None, persistent_reasoning=False):
    worker = directory / "speak"
    worker.write_text(f"#!{sys.executable}\n" + f"""
import json, re, sys, subprocess, tempfile
from pathlib import Path
abi, model, lang, *args = sys.argv[1:]
request = json.load(sys.stdin)
text = request["text"]
if abi == "cpt.voice-reason/1":
    pattern = r"(午前|午後) *([0-9０-９零一二三四五六七八九十]+) *時"
    times = re.findall(pattern, text)
    if not times and "何時" in text and "会議" in text:
        for earlier in reversed(request.get("history", [])):
            times = re.findall(pattern, earlier)
            if times:
                break
    clock = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二"]
    if len(times) == 1:
        period, numeral = times[0]
        hour = int(numeral) if numeral.isdecimal() else clock.index(numeral) if numeral in clock else -1
    else:
        hour = -1
    if not 0 <= hour <= 12:
        reply = "会議の時刻をもう一度お願いします。"
    else:
        time = period + numeral + "時"
        reply = "明日の会議は" + time + "です。"
        if not any(token in text for token in ["訂正", "十時", "10時"]):
            reply += "開始までに資料をご確認ください。"
    print(json.dumps({{"schema":"cpt.voice-reply/1","text":reply}}))
else:
    with tempfile.TemporaryDirectory() as tmp:
        output = Path(tmp) / "sound.aiff"
        subprocess.run(["/usr/bin/say", "-v", model, "-o", output, text], check=True)
        subprocess.run([{ffmpeg!r}, "-v", "error", "-i", output, "-ac", "1", "-ar", "16000", args[0]], check=True)
""", encoding="utf-8")
    worker.chmod(0o700)
    config = directory / "config"
    (config / "ext").mkdir(parents=True, exist_ok=True)

    def quote(value):
        return json.dumps(str(value))

    reason_command, reason_model = reasoning or (worker, "rule-based")
    (config / "ext/voice.toml").write_text(f"""
folder = {quote(directory)}
[providers.local]
adapter = "whisper-cpp"
command = {quote(whisper)}
weights = {quote(weights)}
model = {quote(weights.stem)}
language = "ja"
[cascade.local]
stt = "local"
{f"vad_rms = {vad_rms}" if vad_rms is not None else "vad_peak = 120"}
[cascade.local.reasoning]
command = {quote(reason_command)}
model = {quote(reason_model)}
{f"history_turns = {history_turns}" if history_turns else ""}
{"persistent = true" if persistent_reasoning else ""}
[cascade.local.tts]
command = {quote(worker)}
model = "Kyoko"
[streams.local]
cascade_profile = "local"
modes = ["cascade"]
language = "ja"
""", encoding="utf-8")
    return config


def percentiles(values):
    if not values:
        return None
    values = sorted(values)
    return {f"p{p}": values[math.ceil(len(values) * p / 100) - 1] for p in (50, 95)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--weights", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--echo-wav", type=Path, help="use a microphone recording for the echo scenario")
    parser.add_argument("--echo-overlap-db", type=float, action="append", default=[],
                        help="also mix echo with the correction at this relative RMS level (dB)")
    parser.add_argument("--aligned-echo-reference", action="store_true",
                        help="subtract the aligned microphone echo in mixed replay cases only")
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--vad-rms", type=int, help="use an RMS threshold in PCM16 units")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if args.vad_rms is not None and not 1 <= args.vad_rms <= 32768:
        parser.error("--vad-rms must be between 1 and 32768")
    if args.aligned_echo_reference and not args.echo_overlap_db:
        parser.error("--aligned-echo-reference requires --echo-overlap-db")
    if args.echo_overlap_db and args.echo_wav is None:
        parser.error("--echo-overlap-db requires --echo-wav")
    if any(not math.isfinite(level) or not -30 <= level <= 20 for level in args.echo_overlap_db):
        parser.error("--echo-overlap-db must be between -30 and 20")
    whisper, ffmpeg = shutil.which("whisper-cli"), shutil.which("ffmpeg")
    if not whisper or not ffmpeg or not Path("/usr/bin/say").is_file():
        parser.error("whisper-cli, FFmpeg and macOS say are required")
    with tempfile.TemporaryDirectory(prefix="cpt-live-turn-ja-") as path:
        directory = Path(path).resolve()
        config = setup(directory, args.weights.resolve(), whisper, ffmpeg, vad_rms=args.vad_rms,
                       echo_wav=args.echo_wav, echo_overlap_db=args.echo_overlap_db,
                       aligned_echo_reference=args.aligned_echo_reference)
        scenarios = {name: expected for name, (_, expected) in SCENARIOS.items()}
        overlap_levels = {f"correction-with-echo-{i}": level for i, level in enumerate(args.echo_overlap_db)}
        scenarios.update((name, "cancel") for name in overlap_levels)
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(directory / "state"))
        results = []
        for _ in range(args.runs):
            for name, expected in scenarios.items():
                run = subprocess.run(
                    [args.bin_dir.resolve() / "cpt-voice", "--settings",
                     args.bin_dir.resolve() / "cpt", "replay-cascade", f"{name}.wav", "local"],
                    env=env, capture_output=True, text=True, timeout=25,
                )
                if run.returncode:
                    results.append({"scenario": name, "expected": expected, "error": run.stderr.strip()})
                    continue
                report = json.loads(run.stdout)
                results.append({"scenario": name, "expected": expected,
                                "decisions": [event["decision"] for event in report["interruption_timings"]],
                                "response_timings": report["response_timings"],
                                "interruption_timings": report["interruption_timings"],
                                "replies": [entry["text"] for entry in report["captions"]]})
        for entry in results:
            if entry["scenario"] in overlap_levels:
                entry["echo_relative_rms_db"] = overlap_levels[entry["scenario"]]
        completed = [entry for entry in results if "decisions" in entry]
        classified = [entry for entry in completed if entry["decisions"]]
        report = {
            "schema": "cpt.voice-interruption-evaluation/1", "source": "paced synthetic Japanese PCM",
            "stt_model": args.weights.stem,
            "aligned_echo_reference": args.aligned_echo_reference,
            "voice_activity": {"rms": args.vad_rms} if args.vad_rms is not None else {"peak": 120},
            "runs": results, "completed": len(completed), "classified": len(classified),
            "false_interruptions": sum("cancel" in entry["decisions"] and entry["expected"] == "resume"
                                       for entry in completed),
            "missed_interruptions": sum("cancel" not in entry["decisions"] and entry["expected"] == "cancel"
                                        for entry in completed),
            "missed_resumptions": sum("resume" not in entry["decisions"] and entry["expected"] == "resume"
                                      for entry in completed),
            "candidate_to_decision_ms": percentiles([
                timing["candidate_to_decision_ms"] for entry in classified for timing in entry["interruption_timings"]
            ]),
            "last_voice_to_response_ms": percentiles([
                timing["last_voice_to_response_ms"] for entry in completed for timing in entry["response_timings"]
            ]),
        }
        if args.echo_wav:
            report["source"] = "paced Japanese PCM, with microphone recording for echo"
            report["echo_wav_sha256"] = hashlib.sha256(args.echo_wav.read_bytes()).hexdigest()
        with args.out.open("x", encoding="utf-8") as file:
            json.dump(report, file, ensure_ascii=False, indent=2)
            file.write("\n")
        print(json.dumps({k: v for k, v in report.items() if k != "runs"}, ensure_ascii=False))


if __name__ == "__main__":
    main()
