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
        for marker, milliseconds in [(1000, 40), (0, 340), (30, 40), (2000, 40), (0, 400),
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
assert lang == ("en" if abi in ("cpt.voice-tts/1", "cpt.voice-tts-stream/1") and model == "voice-en-persistent" else "ja")
if abi == "cpt.voice-transcribe/1":
    track, infile = args
    assert track == "microphone" and model in ("stt", "stt-live", "stt-queued", "stt-translate")
    with wave.open(infile) as wav:
        n = wav.getnframes()
        samples = struct.unpack(f"<{n}h", wav.readframes(n))
        marker = next(value for value in samples if abs(value) >= 100)
        if model == "stt-live" and marker == 2000:
            assert samples[:2880] == (0,) * 2240 + (30,) * 640
        if model in ("stt-translate", "stt"):
            assert n == (5440 if model == "stt-translate" else 640)
        else:
            assert samples[-3840:] == (marker,) * 640 + (0,) * 3200
            assert 0 <= n - 3840 <= 3840
    if model == "stt-queued" and marker == 2000:
        time.sleep(0.5)
    text = "田中" if model == "stt-translate" else {1000: "田中", 2000: "はい", -1000: "三件"}[marker]
    print(json.dumps({"schema": "cpt.voice-transcript/1", "segments": [
        {"start_ms": 0, "end_ms": 40, "text": text}
    ]}))
elif abi == "cpt.voice-reason/1":
    assert not args and model in ("reason-a", "reason-b")
    request = json.load(sys.stdin)
    print(json.dumps({"schema": "cpt.voice-reply/1", "text": model + request["text"]}))
elif abi == "cpt.voice-tts/1":
    outfile, = args
    if model == "early-structured-failure":
        print(json.dumps({"type": "error", "message": "voice model is unavailable before reading"}), flush=True)
        sys.exit(7)
    reply = json.load(sys.stdin)["text"]
    assert reply[:8] in ("reason-a", "reason-b") or reply.startswith("translated ")
    marker = 660 if reply.endswith("田中") else 770
    if model == "slow-voice" and marker == 660:
        time.sleep(12)  # Exceeds the recording duration plus the old ten-second grace period.
    if model == "timeout-voice":
        time.sleep(1.2)
    assert not os.path.exists(outfile)
    with wave.open(outfile, "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        samples = 16000 if model == "long-voice" and marker == 660 else 320
        wav.writeframes(struct.pack("<h", marker) * samples)
    if model in ("failure", "structured-failure") and marker == 770:
        if model == "structured-failure":
            print(json.dumps({"type": "error", "message": "voice model is unavailable"}), flush=True)
        sys.exit(7)
elif abi == "cpt.voice-text-translate-stream/1":
    assert args == ["en"] and model == "translator-persistent"
    with open(sys.argv[0] + ".translator-pids", "a") as pids:
        print(os.getpid(), file=pids)
    print(json.dumps({"type": "ready"}), flush=True)
    for line in sys.stdin:
        request = json.loads(line)
        print(json.dumps({"schema": "cpt.voice-text-translation/1", "text": "translated " + request["text"]}), flush=True)
elif abi == "cpt.voice-tts-stream/1":
    assert not args and model in ("voice-persistent", "voice-startup-slow", "voice-en-persistent")
    if model in ("voice-startup-slow", "voice-en-persistent"):
        time.sleep(2)
    with open(sys.argv[0] + ".tts-pids", "a") as pids:
        print(os.getpid(), file=pids)
    print(json.dumps({"type": "ready"}), flush=True)
    for line in sys.stdin:
        request = json.loads(line)
        reply = request["text"]
        assert reply[:8] == "reason-a" or reply.startswith("translated ")
        marker = 660 if reply.endswith("田中") else 770
        assert not os.path.exists(request["output"])
        with wave.open(request["output"], "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(struct.pack("<h", marker) * 320)
        print(json.dumps({"schema": "cpt.voice-tts-done/1"}), flush=True)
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
        ("first", "reason-a", "voice"), ("second", "reason-b", "voice"),
        ("persistent", "reason-a", "voice-persistent"), ("startup-timeout", "reason-a", "voice-startup-slow"),
        ("broken", "reason-b", "failure"), ("structured-broken", "reason-b", "structured-failure"),
        ("early-structured-broken", "reason-b", "early-structured-failure"), ("timeout", "reason-a", "timeout-voice"),
    ]:
        detector = "vad_rms" if profile == "second" else "vad_peak"
        settings += f'[cascade.{profile}]\nstt = "local"\n{detector} = 100\n'
        if profile == "timeout":
            settings += "response_timeout_seconds = 1\n"
        settings += (
            f'[cascade.{profile}.reasoning]\ncommand = {executable}\nmodel = "{model}"\n'
            f'[cascade.{profile}.tts]\ncommand = {executable}\nmodel = "{voice}"\n'
        )
        if profile in ("persistent", "startup-timeout"):
            settings += "persistent = true\n"
        if profile == "startup-timeout":
            settings += "startup_timeout_seconds = 1\n"
    settings += (
        f'[providers.live]\ncommand = {executable}\nmodel = "stt-live"\nlanguage = "ja"\n'
        '[cascade.live]\nstt = "live"\nvad_peak = 100\nend_silence_ms = 200\n'
        f'[cascade.live.reasoning]\ncommand = {executable}\nmodel = "reason-a"\n'
        f'[cascade.live.tts]\ncommand = {executable}\nmodel = "long-voice"\n'
        '[streams.integrated]\ncascade_profile = "live"\nmodes = ["cascade"]\nlanguage = "ja"\n'
        '[cascade.slow]\nresponse_timeout_seconds = 60\nstt = "live"\nend_silence_ms = 200\nvad_peak = 100\n'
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
    settings += (
        f'[providers.translate]\ncommand = {executable}\nmodel = "stt-translate"\nlanguage = "ja"\n'
        '[translation.persistent]\nstt = "translate"\nvad_peak = 100\nwindow_ms = 1000\ninclude_source_text = true\n'
        f'[translation.persistent.translator]\ncommand = {executable}\nmodel = "translator-persistent"\npersistent = true\n'
        f'[translation.persistent.tts]\ncommand = {executable}\nmodel = "voice-en-persistent"\nstartup_timeout_seconds = 5\npersistent = true\n'
        '[streams.translation-persistent]\nstartup_timeout_seconds = 1\ntranslation_profile = "persistent"\nmodes = ["translation"]\nlanguage = "ja"\ntarget_language = "en"\n'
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

    for profile, model, voice in [
        ("first", "reason-a", "voice"), ("second", "reason-b", "voice"),
        ("persistent", "reason-a", "voice-persistent"),
    ]:
        result = run(profile)
        assert result.returncode == 0, result.stderr
        report = json.loads(result.stdout)
        assert report["models"] == {"stt": "stt", "reasoning": model, "tts": voice}
        assert [(t["start_ms"], t["end_ms"], t["reply"]) for t in report["turns"]] == [
            (20, 60, model + "田中"), (300, 340, model + "三件"),
        ]
        with wave.open(str(folder / f"{profile}.wav")) as wav:
            assert wav.readframes(640) == b"".join(struct.pack("<h", i) * 320 for i in [660, 770])

    pids = (worker.parent / "worker.tts-pids").read_text().splitlines()
    assert len(pids) == 1, pids

    result = run("startup-timeout")
    assert result.returncode != 0 and not result.stdout and "persistent TTS startup timed out after 1 second" in result.stderr, result.stderr
    assert not (folder / "startup-timeout.wav").exists()

    result = run("broken")
    assert result.returncode != 0 and not result.stdout and "cpt.voice-tts/1 worker failed" in result.stderr
    assert not (folder / "broken.wav").exists()

    result = run("structured-broken")
    assert result.returncode != 0 and not result.stdout and "voice model is unavailable" in result.stderr, result.stderr
    assert not (folder / "structured-broken.wav").exists()

    result = run("early-structured-broken")
    assert result.returncode != 0 and not result.stdout and "unavailable before reading" in result.stderr, result.stderr
    assert not (folder / "early-structured-broken.wav").exists()

    result = run("timeout")
    assert result.returncode != 0 and not result.stdout and "timed out after 1 second" in result.stderr, result.stderr
    assert not (folder / "timeout.wav").exists()

    translated = subprocess.run(
        [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-translation",
         "source.wav", "translation-persistent", "--output", "translated.wav"],
        env=env, capture_output=True, text=True, timeout=15,
    )
    assert translated.returncode == 0, translated.stderr
    translation_report = json.loads(translated.stdout)
    assert [caption["text"] for caption in translation_report["captions"]] == ["translated 田中"]
    assert translation_report["captions"][0]["source_text"] == "田中"
    assert len((worker.parent / "worker.translator-pids").read_text().splitlines()) == 1
    with wave.open(str(folder / "translated.wav"), "rb") as wav:
        assert wav.readframes(320) == struct.pack("<h", 660) * 320

    presentation = subprocess.run(
        [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt", "replay-cascade",
         "live.wav", "integrated", "--events"],
        env=env, capture_output=True, text=True, timeout=15,
    )
    assert presentation.returncode == 0, presentation.stderr
    cues = [json.loads(line) for line in presentation.stdout.splitlines()]
    states = [cue["state"] for cue in cues]
    assert states[0] == "starting" and states[-1] == "ended"
    assert {"listening", "thinking", "speaking", "checking", "interrupted"} <= set(states), states
    assert any(c["mouth"] > 0 for c in cues)
    assert all(set(c) == {"schema", "seq", "generation", "pts_us", "state", "mouth", "clock"} for c in cues)
    assert all(c["generation"] == 1 for c in cues[states.index("interrupted"):])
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
        env=env, capture_output=True, text=True, timeout=25,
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
