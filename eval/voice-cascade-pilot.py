"""Verify interchangeable stages in offline half-duplex voice replay."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import wave


def pilot(bin_dir, folder):
    config = folder / "config"
    (config / "ext").mkdir(parents=True)
    with wave.open(str(folder / "source.wav"), "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        for marker, samples in [(0, 320), (1000, 640), (0, 3840), (-1000, 640)]:
            wav.writeframes(struct.pack("<h", marker) * samples)

    with wave.open(str(folder / "live.wav"), "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        for marker, milliseconds in [(1000, 40), (0, 380), (2000, 40), (0, 400),
                                     (-1000, 40), (0, 300)]:
            wav.writeframes(struct.pack("<h", marker) * (milliseconds * 16))

    with wave.open(str(folder / "during-synthesis.wav"), "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        for marker, milliseconds in [(1000, 40), (0, 340), (-1000, 40), (0, 480)]:
            wav.writeframes(struct.pack("<h", marker) * (milliseconds * 16))

    for name, marker in [("queued-correction", -1000), ("queued-acknowledgment", 2000)]:
        with wave.open(str(folder / f"{name}.wav"), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            for amplitude, milliseconds in [(1000, 40), (0, 380), (2000, 40), (0, 300),
                                             (marker, 40), (0, 900)]:
                wav.writeframes(struct.pack("<h", amplitude) * (milliseconds * 16))

    worker = folder / "worker"
    worker.write_text(f"#!{sys.executable}\n" + r'''
import json, os, struct, sys, time, wave
abi, model, lang, *args = sys.argv[1:]
assert lang == "ja"
if abi == "cpt.voice-transcribe/1":
    track, infile = args
    assert track == "microphone" and model in ("stt", "stt-live", "stt-queued")
    with wave.open(infile) as wav:
        marker, = struct.unpack("<h", wav.readframes(1))
        assert wav.getnframes() == (640 if model == "stt" else 3840)
    if model == "stt-queued" and marker == 2000:
        time.sleep(0.5)
    print(json.dumps({"schema": "cpt.voice-transcript/1", "segments": [
        {"start_ms": 0, "end_ms": 40, "text": {1000: "田中", 2000: "はい", -1000: "三件"}[marker]}
    ]}))
elif abi == "cpt.voice-reason/1":
    assert not args and model in ("reason-a", "reason-b")
    request = json.load(sys.stdin)
    print(json.dumps({"schema": "cpt.voice-reply/1", "text": model + request["text"]}))
elif abi == "cpt.voice-tts/1":
    outfile, = args
    reply = json.load(sys.stdin)["text"]
    assert reply[:8] in ("reason-a", "reason-b")
    marker = 660 if reply.endswith("田中") else 770
    if model == "slow-voice" and marker == 660:
        time.sleep(0.35)
    assert not os.path.exists(outfile)
    with wave.open(outfile, "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        samples = 16000 if model == "long-voice" and marker == 660 else 320
        wav.writeframes(struct.pack("<h", marker) * samples)
    if model == "failure" and marker == 770:
        sys.exit(7)
else:
    raise AssertionError(abi)
''')
    worker.chmod(0o700)
    executable = json.dumps(str(worker))
    settings = (
        f"folder = {json.dumps(str(folder))}\n[providers.local]\n"
        f'command = {executable}\nmodel = "stt"\nlanguage = "ja"\n'
    )
    for profile, model, voice in [
        ("first", "reason-a", "voice"), ("second", "reason-b", "voice"), ("broken", "reason-b", "failure"),
    ]:
        settings += (
            f'[cascade.{profile}]\nstt = "local"\nvad_peak = 100\n'
            f'[cascade.{profile}.reasoning]\ncommand = {executable}\nmodel = "{model}"\n'
            f'[cascade.{profile}.tts]\ncommand = {executable}\nmodel = "{voice}"\n'
        )
    settings += (
        f'[providers.live]\ncommand = {executable}\nmodel = "stt-live"\nlanguage = "ja"\n'
        '[cascade.live]\nstt = "live"\nvad_peak = 100\nend_silence_ms = 200\n'
        f'[cascade.live.reasoning]\ncommand = {executable}\nmodel = "reason-a"\n'
        f'[cascade.live.tts]\ncommand = {executable}\nmodel = "long-voice"\n'
        '[streams.integrated]\ncascade_profile = "live"\nmodes = ["cascade"]\nlanguage = "ja"\n'
        '[cascade.slow]\nstt = "live"\nend_silence_ms = 200\nvad_peak = 100\n'
        f'[cascade.slow.reasoning]\ncommand = {executable}\nmodel = "reason-a"\n'
        f'[cascade.slow.tts]\ncommand = {executable}\nmodel = "slow-voice"\n'
        '[streams.slow]\ncascade_profile = "slow"\nmodes = ["cascade"]\nlanguage = "ja"\n'
    )
    settings += (
        f'[providers.queued]\ncommand = {executable}\nmodel = "stt-queued"\nlanguage = "ja"\n'
        '[cascade.queued]\nstt = "queued"\nend_silence_ms = 200\nvad_peak = 100\n'
        f'[cascade.queued.reasoning]\ncommand = {executable}\nmodel = "reason-a"\n'
        f'[cascade.queued.tts]\ncommand = {executable}\nmodel = "long-voice"\n'
        '[streams.queued]\ncascade_profile = "queued"\nmodes = ["cascade"]\nlanguage = "ja"\n'
    )
    (config / "ext/voice.toml").write_text(settings)
    env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(folder / "state"))

    def run(profile):
        return subprocess.run(
            [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-half-duplex",
             "source.wav", profile, "--output", f"{profile}.wav"],
            env=env, capture_output=True, text=True, timeout=15,
        )

    for profile, model in [("first", "reason-a"), ("second", "reason-b")]:
        result = run(profile)
        assert result.returncode == 0, result.stderr
        report = json.loads(result.stdout)
        assert report["models"] == {"stt": "stt", "reasoning": model, "tts": "voice"}
        assert [(t["start_ms"], t["end_ms"], t["reply"]) for t in report["turns"]] == [
            (20, 60, model + "田中"), (300, 340, model + "三件"),
        ]
        with wave.open(str(folder / f"{profile}.wav")) as wav:
            assert wav.readframes(640) == b"".join(struct.pack("<h", i) * 320 for i in [660, 770])

    result = run("broken")
    assert result.returncode != 0 and not result.stdout and "cpt.voice-tts/1 worker failed" in result.stderr
    assert not (folder / "broken.wav").exists()

    live = subprocess.run(
        [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-cascade",
         "live.wav", "integrated", "--output", "integrated.wav"],
        env=env, capture_output=True, text=True, timeout=15,
    )
    assert live.returncode == 0, live.stderr
    report = json.loads(live.stdout)
    assert report["interruptions"] == 1 and report["resumptions"] == 1, report
    assert [item["decision"] for item in report["interruption_timings"]] == ["resume", "cancel"]
    assert all(item["candidate_to_decision_ms"] >= 200 for item in report["interruption_timings"])
    for item in report["interruption_timings"]:
        elapsed = item["decision_at_ms"] - item["candidate_at_ms"]
        assert abs(elapsed - item["candidate_to_decision_ms"]) <= 1
    assert all(item["decision_to_playback_pipe_ms"] is None for item in report["interruption_timings"])
    assert len(report["response_timings"]) == 2
    assert all(item["last_voice_to_response_ms"] >= 200 for item in report["response_timings"])
    first, second = report["response_timings"]
    assert 0 < first["input_end_sample"] < second["input_end_sample"] <= report["input_samples"]
    assert first["first_signal_at_ms"] < second["first_signal_at_ms"]
    assert all(item["last_voice_to_signal_ms"] >= item["last_voice_to_response_ms"]
               for item in report["response_timings"])
    assert [c["text"] for c in report["captions"]] == ["reason-a田中", "reason-a三件"]
    with wave.open(str(folder / "integrated.wav")) as wav:
        assert 0 == first["output_start_sample"] < first["output_end_sample"] == second["output_start_sample"]
        assert second["output_end_sample"] == wav.getnframes()
        for timing in (first, second):
            assert timing["output_start_sample"] <= timing["first_signal_sample"] < timing["output_end_sample"]
        pcm = wav.readframes(wav.getnframes())
        assert pcm[:640] == struct.pack("<h", 660) * 320  # first reply was audible before cancellation
        assert 320 < wav.getnframes() < 16320  # first reply was cut short
        assert pcm[-640:] == struct.pack("<h", 770) * 320

    delayed = subprocess.run(
        [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-cascade",
         "during-synthesis.wav", "slow", "--output", "after-correction.wav"],
        env=env, capture_output=True, text=True, timeout=15,
    )
    assert delayed.returncode == 0, delayed.stderr
    assert json.loads(delayed.stdout)["interruptions"] == 1
    with wave.open(str(folder / "after-correction.wav")) as wav:
        assert wav.readframes(wav.getnframes()) == struct.pack("<h", 770) * 320


    for name, decision, captions in [
        ("queued-correction", "cancel", ["reason-a田中", "reason-a三件"]),
        ("queued-acknowledgment", "resume", ["reason-a田中"]),
    ]:
        queued = subprocess.run(
            [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-cascade",
             f"{name}.wav", "queued", "--output", f"{name}-response.wav"],
            env=env, capture_output=True, text=True, timeout=15,
        )
        assert queued.returncode == 0, queued.stderr
        report = json.loads(queued.stdout)
        assert [item["decision"] for item in report["interruption_timings"]] == [decision], report
        assert [item["text"] for item in report["captions"]] == captions
        timing, = report["interruption_timings"]
        after_candidate = (timing["candidate_at_ms"] // 100 + 1) * 100
        before_decision = (timing["decision_at_ms"] // 100) * 100
        assert after_candidate < before_decision
        assert not any(after_candidate <= ms < before_decision
                       for ms, _ in report["output_clock"]["points"]), report


if __name__ == "__main__":
    bin_dir = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug").resolve()
    with tempfile.TemporaryDirectory(prefix="cpt-voice-cascade-") as tmp:
        pilot(bin_dir, Path(tmp).resolve())
    print("Voice cascade pilot passed (synthetic PCM and fixture workers)")
