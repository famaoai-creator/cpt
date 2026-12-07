"""Verify real duplex piping and failure handling with synthetic PCM."""
import hashlib
import json
import os
import runpy
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import wave


def pilot(bin_dir, root):
    config = root / "config"
    (config / "ext").mkdir(parents=True)
    sample = struct.pack("<h", -1234)
    with wave.open(str(root / "input.wav"), "wb") as wav:
        wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        wav.writeframes(sample * 8000)

    worker = root / "stream-worker"
    worker.write_text(f"#!{sys.executable}\n" + r'''
import json, struct, sys
abi, session, mode, model, language, target = sys.argv[1:]
assert abi == "cpt.voice-stream/1" and session.startswith("voice-")
assert (mode, language, target) in [("translation", "ja", "en"), ("duplex", "ja", ""), ("cascade", "ja", "")]

def packet(kind, body):
    sys.stdout.buffer.write(struct.pack("<BI", kind, len(body)) + body)
    sys.stdout.buffer.flush()

def control(message):
    packet(2, json.dumps(message, ensure_ascii=False).encode())

def response(kind, id, **fields):
    control({"type": kind, "id": id, **fields})

def audio(seq, id, sample):
    packet(3, struct.pack("<QQQ", seq, seq * 20, id) + struct.pack("<h", sample) * 320)

for seq in range(25):
    assert sys.stdin.buffer.read(5) == struct.pack("<BI", 1, 656)
    assert sys.stdin.buffer.read(656) == struct.pack("<QQ", seq, seq * 20) + struct.pack("<h", -1234) * 320
    if mode == "cascade":
        if seq == 0:
            response("response_begin", 1)
            control({"type": "caption", "seq": 1, "response_id": 1, "text": "initial response"})
            audio(0, 1, 100)
        if seq == 1:
            response("speech_candidate", 1)
            if model == "overflow":
                for i in range(1, 27):
                    audio(i, 1, 999)
            audio(1, 1, 200)
            response("speech_decision", 1, verdict="resume")
        if seq == 2:
            response("speech_candidate", 1)
            audio(2, 1, 999)
            response("speech_decision", 1, verdict="cancel")
            response("response_begin", 2)
            audio(3, 1, 999)
            control({"type": "caption", "seq": 2, "response_id": 2, "text": "current output"})
            control({"type": "caption", "seq": 1, "response_id": 1, "text": "cancelled output"})
            audio(4, 2, 300)
            response("response_end", 2)
        continue
    if seq == (24 if model in ("timed", "bad-window", "bad-input-window") else 0):
        caption = {"type": "caption", "seq": 0, "text": model + " 田中は3件とも承認しない"}
        if model in ("timed", "bad-window", "bad-input-window"):
            caption["source_window"] = {
                "input_start_sample": 0, "input_end_sample": 8000 + (model == "bad-input-window"),
                "output_start_sample": 0, "output_end_sample": 48000 + (model == "bad-window"),
                "processing_ms": 25, "output_queue_ms": 5,
            }
        if model == "timed":
            caption["source_text"] = "会議は午前九時です"
        control(caption)
        for output in range(150):  # exceeds pipe capacity while input is still open
            num = output + 1 if model == "bad-sequence" else output
            packet(1, struct.pack("<QQ", num, num * 20) + struct.pack("<h", 0 if model == "quiet" else 2345) * 320)
        if model == "disconnect":
            sys.exit(9)

kind, length = struct.unpack("<BI", sys.stdin.buffer.read(5))
assert kind == 2 and json.loads(sys.stdin.buffer.read(length)) == {"type": "end"}
assert not sys.stdin.buffer.read(1)
if model != "missing-end":
    control({"type": "end"})
if model == "late":
    control({"type": "caption", "seq": 1, "text": "late"})
if model == "failure":
    sys.exit(9)
''')
    worker.chmod(0o700)
    settings = f"folder = {json.dumps(str(root))}\n"
    for name, model in [
        ("first", "model-a"), ("second", "model-b"), ("broken", "bad-sequence"),
        ("timed", "timed"), ("bad-window", "bad-window"), ("bad-input-window", "bad-input-window"),
        ("failure", "failure"), ("disconnect", "disconnect"), ("missing", "missing-end"), ("late", "late"), ("overflow", "overflow"), ("quiet", "quiet"),
    ]:
        settings += (
            f'[streams.{name}]\ncommand = {json.dumps(str(worker))}\n'
            f'model = "{model}"\nlanguage = "ja"\ntarget_language = "en"\n'
            'modes = ["duplex", "translation", "cascade"]\n'
        )
    (config / "ext/voice.toml").write_text(settings)
    env = {key: val for key, val in os.environ.items() if not key.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(root / "state"))

    def run(mode, provider, *args):
        return subprocess.run(
            [bin_dir / "cpt-voice", "--settings", bin_dir / "cpt",
             f"replay-{mode}", "input.wav", provider, *args],
            env=env, capture_output=True, text=True, timeout=15,
        )

    for mode, name, model in [("duplex", "first", "model-a"), ("translation", "second", "model-b")]:
        result = run(mode, name)
        assert result.returncode == 0, result.stderr
        report = json.loads(result.stdout)
        assert (report["mode"], report["provider"], report["model"]) == (mode, name, model)
        assert report["input_frames"] == 25 and report["output_frames"] == 150
        assert report["output_pcm_sha256"] == hashlib.sha256(struct.pack("<h", 2345) * 320 * 150).hexdigest()
        assert report["first_output_ms"] < 480, report
        assert report["signal_before_input_end"] is True
        assert report["captions"] == [{"seq": 0, "text": f"{model} 田中は3件とも承認しない"}]
        assert report["target_language"] == ("en" if mode == "translation" else "")

    timed = run("translation", "timed", "--output", "timed.wav")
    assert timed.returncode == 0, timed.stderr
    caption, = json.loads(timed.stdout)["captions"]
    assert caption["source_text"] == "会議は午前九時です"
    assert caption["source_window"]["input_end_sample"] == 8000
    assert caption["source_window"]["output_end_sample"] == 48000
    assert caption["received_at_ms"] >= 400
    invalid_window = run("translation", "bad-window", "--output", "bad-window.wav")
    assert invalid_window.returncode != 0 and "does not match the emitted audio" in invalid_window.stderr
    assert not (root / "bad-window.wav").exists()

    invalid_input = run("translation", "bad-input-window", "--output", "bad-input.wav")
    assert invalid_input.returncode != 0 and "exceeds the received input" in invalid_input.stderr
    assert not (root / "bad-input.wav").exists()

    quiet = run("duplex", "quiet")
    assert quiet.returncode == 0, quiet.stderr
    quiet_report = json.loads(quiet.stdout)
    assert quiet_report["first_output_ms"] is not None
    assert quiet_report["first_signal_output_ms"] is None
    assert quiet_report["signal_before_input_end"] is None

    result = run("cascade", "first", "--output", "cascade.wav")
    assert result.returncode == 0, result.stderr
    report = json.loads(result.stdout)
    expected_pcm = b"".join(struct.pack("<h", sample) * 320 for sample in (100, 200, 300))
    with wave.open(str(root / "cascade.wav"), "rb") as wav:
        assert wav.readframes(wav.getnframes()) == expected_pcm
    assert report["output_frames"] == 3
    assert report["output_pcm_sha256"] == hashlib.sha256(expected_pcm).hexdigest()
    assert (report["interruptions"], report["resumptions"], report["dropped_frames"]) == (1, 1, 2)
    assert report["captions"] == [
        {"seq": 1, "response_id": 1, "text": "initial response", "response_status": "cancelled"},
        {"seq": 2, "response_id": 2, "text": "current output", "response_status": "completed"},
    ]
    clock = report["output_clock"]
    assert clock["samples"] == 960 and not clock["truncated"]
    assert clock["points"][0][1] == 0 and all(
        (ms % 100 == 0 and sample in (0, 320, 640)) for ms, sample in clock["points"]
    )
    sample_after = runpy.run_path(str(Path(__file__).with_name("voice-answer-audit.py")))["sample_after"]
    example = {"points": [[100, 0], [200, 320], [300, 640]], "samples": 960, "truncated": False}
    assert sample_after(example, 201, 960) == 640
    assert sample_after(example, 301, 960) == 960
    assert sample_after({**example, "truncated": True}, 201, 960) is None
    result = run("cascade", "overflow", "--output", "overflow.wav")
    assert not (root / "overflow.wav").exists()
    assert result.returncode != 0 and not result.stdout and "pending audio" in result.stderr

    result = run("cascade", "first", "--output", "input.wav")
    assert result.returncode != 0 and not result.stdout
    with wave.open(str(root / "input.wav"), "rb") as wav:
        assert wav.readframes(8000) == sample * 8000

    for provider, error in [
        ("broken", "invalid output sequence"), ("failure", "exited unsuccessfully"),
        ("missing", "closed without end"), ("late", "sent data after end"),
    ]:
        result = run("duplex", provider)
        assert result.returncode != 0 and not result.stdout and error in result.stderr, result

    for mode in ("duplex", "translation"):
        filename = f"disconnected-{mode}.wav"
        result = run(mode, "disconnect", "--output", filename)
        assert result.returncode != 0 and not result.stdout, result
        assert "closed without end" in result.stderr or "Broken pipe" in result.stderr, result.stderr
        assert not (root / filename).exists()

    compare = runpy.run_path(str(Path(__file__).with_name("voice-model-benchmark.py")))["compare"]
    report = compare(bin_dir, root, {
        "schema": "cpt.voice-model-benchmark/1",
        "source": "fixture",
        "cases": [{"name": "overlap", "wav": "input.wav", "terms": {
            "translation": {"name": ["田中"], "negation": ["承認しない"]},
        }}],
        "profiles": [
            {"name": "first", "mode": "duplex"},
            {"name": "second", "mode": "translation"},
            {"name": "failure", "mode": "duplex"},
        ],
    }, env=env)
    assert [run["status"] for run in report["runs"]] == ["completed", "completed", "failed"]
    assert len({run["input_pcm_sha256"] for run in report["runs"]}) == 1
    assert report["runs"][1]["terms"] == {"name": True, "negation": True}
    assert "provider_audio_seconds" not in report["runs"][2]


if __name__ == "__main__":
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug").resolve()
    with tempfile.TemporaryDirectory(prefix="cpt-voice-stream-") as temp:
        pilot(binary, Path(temp).resolve())
    print("Voice stream pilot passed (paced PCM and fixture workers)")
