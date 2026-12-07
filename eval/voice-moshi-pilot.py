"""Run CPT's local duplex adapter against a downloaded Moshi or Haru checkpoint."""
import argparse
from array import array
import hashlib
import json
import math
import os
from pathlib import Path
import runpy
import shlex
import shutil
import sys
import tempfile
import wave


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--python", type=Path)
    parser.add_argument("--model", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--audio-dir", type=Path, help="retain output audio for listening review")
    parser.add_argument("--profile-frames", action="store_true")
    parser.add_argument("--backend", default="moshi", choices=("moshi", "haru"))
    parser.add_argument("--haru-card", type=Path, help="local Haru character card JSON")
    parser.add_argument("--cascade-weights", type=Path, help="also replay through a Japanese Whisper cascade")
    parser.add_argument("--cascade-history-turns", type=int, choices=range(17),
                        help="cascade history length (default: 4 with a follow-up, otherwise 0)")
    parser.add_argument("--cascade-reasoning-command", type=Path)
    parser.add_argument("--cascade-reasoning-model")
    parser.add_argument("--cascade-persistent-reasoning", action="store_true")
    parser.add_argument("--cascade-only", action="store_true")
    parser.add_argument("--language", default="en", choices=("en", "ja"))
    parser.add_argument("--duration-seconds", type=int, default=8, choices=range(8, 31))
    parser.add_argument("--correction-at-ms", type=int, default=3000,
                        help="onset of the correction in the input recording")
    parser.add_argument("--follow-up-at-ms", type=int,
                        help="ask for the latest time in a separate turn at this onset")
    args = parser.parse_args()
    if args.cascade_only:
        if not args.cascade_weights or args.haru_card:
            parser.error("--cascade-only requires cascade weights and does not use a Haru card")
    elif not (args.python and args.model):
        parser.error("a duplex run requires --python and --model")
    if not 200 < args.correction_at_ms < args.duration_seconds * 1000:
        parser.error("--correction-at-ms must fall after the opening and inside the recording")
    if (args.follow_up_at_ms is not None
            and not args.correction_at_ms < args.follow_up_at_ms < args.duration_seconds * 1000):
        parser.error("--follow-up-at-ms must fall after the correction and inside the recording")
    if args.haru_card and args.backend != "haru":
        parser.error("--haru-card requires --backend haru")
    whisper = shutil.which("whisper-cli")
    if args.cascade_weights and (args.language != "ja" or not whisper):
        parser.error("--cascade-weights requires Japanese input and whisper-cli")
    if args.cascade_reasoning_command is not None or args.cascade_reasoning_model is not None:
        if not (args.cascade_weights and args.cascade_reasoning_command and args.cascade_reasoning_model):
            parser.error("a custom reasoning worker requires command, model and cascade weights")
    if args.cascade_persistent_reasoning and not args.cascade_reasoning_command:
        parser.error("persistent reasoning requires a custom cascade reasoning worker")
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg or not Path("/usr/bin/say").is_file():
        parser.error("macOS say and FFmpeg are required")
    repo = Path(__file__).resolve().parent.parent
    script = repo / f"projects/voice/adapters/{args.backend}-mlx.py"
    interruption = runpy.run_path(str(repo / "eval/voice-interruption-benchmark.py"))
    audio = interruption["audio"]
    compare = runpy.run_path(str(repo / "eval/voice-model-benchmark.py"))["compare"]
    with tempfile.TemporaryDirectory(prefix="cpt-moshi-") as name:
        root = Path(name).resolve()
        config = root / "config"
        (config / "ext").mkdir(parents=True)
        synthetic = array("h", [0]) * (16000 * args.duration_seconds)
        phrases, voice, expected_terms = {
            "en": (["The meeting is at nine in the morning.",
                    "Actually, it starts at ten. What time?"], "Daniel",
                   ["at ten", "at 10", "10 am", "ten am"]),
            "ja": (["明日の会議は午前九時です。", "訂正です。午前十時です。何時ですか？"], "Kyoko",
                   ["午前十時", "午前10時", "十時", "10時"]),
        }[args.language]
        offsets = [200, args.correction_at_ms]
        if args.follow_up_at_ms is not None:
            phrases[1:] = {
                "en": ["Actually, it starts at ten in the morning.", "What time does the meeting start?"],
                "ja": ["訂正です。明日の会議は午前十時です。", "明日の会議は何時ですか？"],
            }[args.language]
            offsets.append(args.follow_up_at_ms)
        previous_end = 0
        end_times = []
        for index, (offset, text) in enumerate(zip(offsets, phrases)):
            pcm = audio(root, str(index), text, ffmpeg, voice=voice)
            first = offset * 16
            end = first + len(pcm)
            if first < previous_end or end > len(synthetic):
                parser.error("synthesized phrases must fit without overwriting earlier audio")
            synthetic[first:end] = pcm
            previous_end = end
            end_times.append((end + 15) // 16)
        if sys.byteorder != "little":
            synthetic.byteswap()
        with wave.open(str(root / "source.wav"), "wb") as out:
            out.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            out.writeframes(synthetic.tobytes())
        launcher = root / "moshi-worker"
        diagnostics = root / "model.stderr"
        if not args.cascade_only:
            launcher.write_text(f"#!/bin/sh\nexec {shlex.quote(str(args.python.absolute()))} "
                                f'{shlex.quote(str(script))} "$@" 2>{shlex.quote(str(diagnostics))}\n')
            launcher.chmod(0o700)

        def q(value):
            return json.dumps(str(value))

        config_file = config / "ext/voice.toml"
        profiles = [] if args.cascade_only else [{"name": args.backend, "mode": "duplex"}]
        if args.cascade_weights:
            history_turns = args.cascade_history_turns
            if history_turns is None:
                history_turns = 4 if args.follow_up_at_ms is not None else 0
            interruption["configure"](
                root, args.cascade_weights.resolve(strict=True), whisper, ffmpeg,
                history_turns=history_turns,
                reasoning=(args.cascade_reasoning_command.resolve(strict=True),
                           args.cascade_reasoning_model) if args.cascade_reasoning_command else None,
                persistent_reasoning=args.cascade_persistent_reasoning,
            )
            profiles.append({"name": "local", "mode": "cascade"})
        else:
            config_file.write_text(f"folder = {q(root)}\n", encoding="utf-8")
        if not args.cascade_only:
            with config_file.open("a", encoding="utf-8") as file:
                file.write(f"""
[streams.{args.backend}]
command = {q(launcher)}
model = {q(args.model.resolve())}
modes = ["duplex"]
language = {q(args.language)}
await_ready = true
startup_timeout_seconds = 60
""")
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(root / "state"), HF_HUB_OFFLINE="1")
        if args.profile_frames:
            env[f"CPT_{args.backend.upper()}_PROFILE"] = "1"
        if args.haru_card:
            card = root / "haru-card.json"
            card.write_bytes(args.haru_card.read_bytes())
            env["CPT_HARU_CARD"] = str(card)
        report = compare(args.bin_dir.resolve(), root, {
            "schema": "cpt.voice-model-benchmark/1", "source": f"macOS speech synthesis ({args.language})",
            "profiles": profiles,
            "cases": [{"name": "correction", "wav": "source.wav",
                       "terms": {mode: {"corrected_time": expected_terms}
                                 for mode in ("duplex", "cascade")}}],
        }, env=env, audio_dir=args.audio_dir)
        for result in report["runs"]:
            if result["mode"] == "cascade":
                result["history_turns"] = history_turns
                result["reasoning_model"] = args.cascade_reasoning_model or "rule-based"
                result["persistent_reasoning"] = args.cascade_persistent_reasoning
            result["correction_onset_ms"] = args.correction_at_ms
            result["correction_end_ms"] = end_times[1]
            if args.follow_up_at_ms is not None:
                result["follow_up_onset_ms"] = args.follow_up_at_ms
                result["follow_up_end_ms"] = end_times[2]
            first_signal = result.get("first_signal_output_ms")
            if first_signal is not None:
                result["first_signal_before_correction"] = first_signal < args.correction_at_ms
        run = report["runs"][0]
        if args.haru_card:
            run["haru_card_sha256"] = hashlib.sha256(card.read_bytes()).hexdigest()
        if diagnostics.exists():
            frames, errors = [], []
            for line in diagnostics.read_text().splitlines():
                try:
                    event = json.loads(line)
                except ValueError:
                    errors.append(line)
                else:
                    if isinstance(event, dict) and event.get("type") == f"{args.backend}_step":
                        frames.append(event)
            if frames:
                budget_ms = 80 if args.backend == "moshi" else 400 / 3
                run["backend_steps"] = len(frames)
                run["step_audio_ms"] = round(budget_ms, 2)
                run["steps_over_audio_duration"] = sum(frame["total_ms"] > budget_ms for frame in frames)
                if args.backend == "moshi":
                    run["over_80ms"] = run["steps_over_audio_duration"]
                if len(frames) > 1:
                    elapsed_ms = (frames[-1]["completed_ns"] - frames[0]["completed_ns"]) / 1e6
                    run["mean_step_interval_ms"] = round(elapsed_ms / (len(frames) - 1), 2)
                for field in ("encode_ms", "inference_ms", "decode_ms", "final_ms", "total_ms"):
                    if field not in frames[0]:
                        continue
                    values = sorted(frame[field] for frame in frames)
                    run[field] = {
                        f"p{p}": round(values[math.ceil(len(values) * p / 100) - 1], 2)
                        for p in (50, 95, 100)
                    }
            if report["runs"][0]["status"] != "completed" and errors:
                report["runs"][0]["worker_diagnostics"] = "\n".join(errors)[-4000:]
        with args.out.open("x", encoding="utf-8") as file:
            json.dump(report, file, ensure_ascii=False, indent=2)
            file.write("\n")
        for result in report["runs"]:
            print(json.dumps(result, ensure_ascii=False))
        if any(result["status"] != "completed" for result in report["runs"]):
            sys.exit(1)


if __name__ == "__main__":
    main()
