"""Simulate a scoped calendar-driven meeting and submit a draft memo through CPT."""
import argparse
from array import array
import hashlib
import json
from pathlib import Path
import os
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import wave
import zlib


def sha(data):
    return hashlib.sha256(data).hexdigest()


def clock(milliseconds):
    seconds, fraction = divmod(milliseconds, 1000)
    minutes, seconds = divmod(seconds, 60)
    return f"{minutes:02}:{seconds:02}.{fraction:03}"


def fake_audio(path, sample):
    with wave.open(str(path), "wb") as audio:
        audio.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        audio.writeframes(struct.pack("<hh", sample, -sample) * 4000)


def fake_screen(path, tag):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    header = struct.pack(">IIBBBBB", 32, 20, 8, 2, 0, 0, 0)
    pixels = (b"\0" + bytes((tag, 120, 200)) * 32) * 20
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))


def simulate(bin_dir, base, weights=None, recordings=None):
    cpt, playground, knowledge = (bin_dir / binary for binary in ("cpt", "cpt-playground", "cpt-knowledge"))
    terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
    root = base / "tree"
    compartment, foreign = root / "product", root / "other"
    meeting = compartment / "work/meeting"
    for folder in (meeting, compartment / "knowledge", foreign / "knowledge"):
        folder.mkdir(parents=True)
    (root / ".cpt-root.toml").touch()
    (compartment / ".label.toml").write_text('compartment = "product"\n')
    (foreign / ".label.toml").write_text('compartment = "other"\n')
    (compartment / "knowledge/previous.md").write_text(
        "前回の週次リリース会議では、パイロット対象を10社とし、検証環境の権限をリリース判断の前提とした。\n")
    (foreign / "knowledge/other.md").write_text("週次リリース FORBIDDEN-HISTORY-CANARY\n")
    config = base / "config"
    (config / "ext").mkdir(parents=True)
    (config / "ext/playground.toml").write_text(
        f'folder = {json.dumps(str(compartment))}\n[cpt]\nscopes = ["product"]\n')
    env = {key: val for key, val in os.environ.items() if not key.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))

    def call(*args, expected=True, json_result=True):
        proc = subprocess.run(args, cwd=compartment, env=env, capture_output=True, text=True, timeout=20)
        assert (proc.returncode == 0) == expected, (args, proc.stderr, proc.stdout)
        return json.loads(proc.stdout) if expected and json_result else proc

    def play(*args, expected=True):
        return call(playground, "--settings", cpt, *args, expected=expected)

    # Fixture STT resolves markers in the PCM to controlled Japanese utterances.
    expected_captions = [
        {"offset_s": 0, "input": "microphone", "kind": "decision",
         "text": "パイロットは予定どおり10社で開始する。"},
        {"offset_s": 300, "input": "speaker_loopback", "kind": "action",
         "text": "田中が金曜までに検証環境の権限一覧を更新する。"},
        {"offset_s": 750, "input": "speaker_loopback", "kind": "open",
         "text": "本番展開の日付は権限確認後に決める。"},
    ]
    utterances = {
        ("microphone", 180): expected_captions[0]["text"],
        ("playback", 1200): expected_captions[1]["text"],
        ("playback", 1650): expected_captions[2]["text"],
    }
    worker = base / "fixture-stt"
    worker.write_text(f"""#!{sys.executable}
import json, struct, sys, wave
abi, model, language, track, filename = sys.argv[1:]
assert (abi, model, language) == ("cpt.voice-transcribe/1", "meeting-fixture", "ja")
with wave.open(filename) as wav:
    assert (wav.getnchannels(), wav.getframerate()) == (1, 16000)
    marker, = struct.unpack("<h", wav.readframes(1))
text = {utterances!r}.get((track, marker))
print(json.dumps({{"schema": "cpt.voice-transcript/1", "segments": [
    {{"start_ms": 0, "end_ms": 1000, "text": text}}] if text else []}}))
""")
    worker.chmod(0o700)
    (config / "ext/voice.toml").write_text(
        f'folder = {json.dumps(str(meeting))}\n[providers.fixture]\n'
        f'command = {json.dumps(str(worker))}\nmodel = "meeting-fixture"\nlanguage = "ja"\n')
    provider = "fixture"
    if weights:
        ffmpeg, whisper = shutil.which("ffmpeg"), shutil.which("whisper-cli")
        if not whisper or (not recordings and (not ffmpeg or not Path("/usr/bin/say").is_file())):
            raise RuntimeError("speech trial requires macOS say, FFmpeg and whisper-cli")
        speak = runpy.run_path(str(Path(__file__).with_name("voice-interruption-benchmark.py")))["audio"]
        with (config / "ext/voice.toml").open("a") as cfg:
            cfg.write(f'\n[providers.whisper]\nadapter = "whisper-cpp"\ncommand = {json.dumps(whisper)}\n'
                      f'model = {json.dumps(weights.stem)}\nweights = {json.dumps(str(weights))}\nlanguage = "ja"\n')
        provider = "whisper"

    # Phase 1. Verify that the Playground distinguishes input validation and real local reads.
    assert play("check", "read-local", "work/meeting/timeline.json")["executed"] is False
    play("dry-run", "read-local", "work/meeting/timeline.json", expected=False)
    play("check", "read-local", "../other/knowledge/other.md", expected=False)

    # Phase 2. Run a virtual-clock calendar and collector against synthetic media.
    # Relative seconds 0..900 represent a 09:00–09:15 calendar event.
    event = {"id": "release-weekly-01", "calendar_scope": "product", "start": 0,
             "end": 900, "window": "release-room-42", "consent": True}
    def capture_refusal(meeting_event, offset, window):
        if not meeting_event["consent"]:
            return "recording-not-approved"
        if meeting_event["calendar_scope"] != "product":
            return "calendar-scope-mismatch"
        if not meeting_event["start"] <= offset < meeting_event["end"]:
            return "outside-approved-window"
        if window != meeting_event["window"]:
            return "window-mismatch"
        return None

    # A calendar hit alone may not start a microphone.
    assert capture_refusal({**event, "consent": False}, 0, event["window"]) == "recording-not-approved"
    assert capture_refusal({**event, "calendar_scope": "other"}, 0, event["window"]) == "calendar-scope-mismatch"
    starts = set()
    captured = {}
    skipped = []
    for offset, window in [(-60, event["window"]), (0, event["window"]), (0, event["window"]),
                           (300, event["window"]), (600, "unrelated-browser-tab"),
                           (750, event["window"]), (900, event["window"]), (960, event["window"])]:
        refusal = capture_refusal(event, offset, window)
        if refusal:
            skipped.append({"offset_s": offset, "reason": refusal})
            continue
        starts.add(event["id"])
        if offset in captured:
            skipped.append({"offset_s": offset, "reason": "duplicate-interval"})
            continue
        paths = {
            "microphone": meeting / f"{offset}-mic.wav",
            "speaker_loopback": meeting / f"{offset}-loopback.wav",
            "window": meeting / f"{offset}-window.png",
        }
        if not weights:
            fake_audio(paths["microphone"], 180 + offset)
            fake_audio(paths["speaker_loopback"], 900 + offset)
        fake_screen(paths["window"], 40 + offset // 5)
        captured[offset] = {kind: {"file": str(path.relative_to(compartment)), "sha256": sha(path.read_bytes())}
                            for kind, path in paths.items() if path.is_file()}
    assert len(starts) == 1 and sorted(captured) == [0, 300, 750]
    assert {item["reason"] for item in skipped} == {"duplicate-interval", "window-mismatch", "outside-approved-window"}

    captures = []
    for index, offset in enumerate(captured):
        filename = f"{offset}-stereo.wav"
        if recordings:
            shutil.copyfile(recordings / filename, meeting / filename)
        else:
            with wave.open(str(meeting / filename), "wb") as audio:
                audio.setparams((2, 2, 16000, 0, "NONE", "not compressed"))
                if weights:
                    speech = speak(base, f"meeting-{index}", expected_captions[index]["text"], ffmpeg)
                    stereo = array("h", [0]) * (len(speech) * 2)
                    stereo[0 if index == 0 else 1::2] = speech
                    if sys.byteorder != "little":
                        stereo.byteswap()
                    audio.writeframes(stereo.tobytes())
                else:
                    mic = 180 + offset if offset == 0 else 0
                    loopback = 900 + offset if offset else 0
                    audio.writeframes(struct.pack("<hhhh", mic, loopback, -mic, -loopback) * 8000)
        if weights:
            digest = sha((meeting / filename).read_bytes())
            for source, channel in (("microphone", "left"), ("speaker_loopback", "right")):
                captured[offset][source] = {"file": f"work/meeting/{filename}",
                                            "sha256": digest, "channel": channel}
        captures.append({"wav": filename, "start_ms": offset * 1000})
    (meeting / "voice-input.json").write_text(json.dumps({
        "schema": "cpt.voice-timeline/1", "vad_peak": 100, "captures": captures,
    }))
    voice = (bin_dir / "cpt-voice", "--settings", cpt, "transcribe-timeline")
    transcript = call(*voice, "voice-input.json", provider)
    invalid = meeting / "overlap.json"
    invalid.write_text(json.dumps({
        "schema": "cpt.voice-timeline/1", "vad_peak": 100,
        "captures": [captures[0], {**captures[1], "start_ms": 999}],
    }))
    rejected = call(*voice, invalid.name, "fixture", expected=False)
    assert "ordered, disjoint" in rejected.stderr and not rejected.stdout
    invalid.unlink()
    if not weights:
        assert transcript["duration_ms"] == 751000
    (meeting / "transcript.json").write_text(json.dumps(transcript, ensure_ascii=False))
    captions = []
    for capture in transcript["captures"]:
        for track in capture["tracks"]:
            source = "microphone" if track["track"] == "microphone" else "speaker_loopback"
            if weights:
                offset = capture["start_ms"] // 1000
                expected = next(c for c in expected_captions if c["offset_s"] == offset)
                if source != expected["input"]:
                    if not recordings:
                        assert not track["segments"] and not track["activity"]
                    continue
                text = " ".join(segment["text"] for segment in track["segments"])
                captions.append({
                    **expected, "text": text or "（文字起こしなし）",
                    "segments": track["segments"],
                })
                continue
            if not track["segments"]:
                assert not track["activity"]
            for segment in track["segments"]:
                assert track["activity"] == [{"start_ms": segment["start_ms"],
                                              "end_ms": segment["end_ms"]}]
                offset = segment["start_ms"] // 1000
                expected = next(c for c in expected_captions if c["offset_s"] == offset)
                captions.append({"offset_s": offset, "input": source, "kind": expected["kind"],
                                 "text": segment["text"]})
    if not weights:
        assert captions == expected_captions
    timeline = {"schema": "cpt.meeting-simulation/1", "event": event, "media": captured,
                "captions": captions, "skipped": skipped, "finalized_at_s": event["end"]}
    (meeting / "timeline.json").write_text(json.dumps(timeline, ensure_ascii=False, indent=2) + "\n")
    hits = call(knowledge, cpt, compartment, "search", "週次リリース")["matches"]
    assert len(hits) == 1 and hits[0]["compartment"] == "product", hits
    history = hits[0]
    prior = call(knowledge, cpt, compartment, "resolve", "product", history["note"], history["sha256"], "meeting-pilot")
    assert "FORBIDDEN-HISTORY-CANARY" not in prior["text"]

    # Phase 3. Record, emit, replay, then hand off the verified draft to CPT Work.
    play("record", "release", "read-local", "work/meeting/timeline.json")
    play("record", "release", "read-local", "work/meeting/transcript.json")
    play("record", "release", "read-local", "knowledge/previous.md")
    draft = play("emit", "release")
    reproduced = play("replay", "release", draft["sha256"])
    assert all(step["matches_recording"] is True for step in reproduced["results"])
    opening = play("handoff", "release", draft["sha256"], "work/meeting/memo.md")
    work = opening["work"]["work"]
    assert opening == play("handoff", "release", draft["sha256"], "work/meeting/memo.md")

    # Phase 4. Deterministically assemble the mock memo and submit it for operator review.
    lines = ["# 週次リリース会議の疑似メモ", "",
             "2026-12-07 09:00–09:15 JST（合成データによるシミュレーション）", "",
             "## 前回の経緯", "", prior["text"].strip(),
             f"参照した履歴の SHA-256: `{history['sha256']}`", ""]
    for kind, heading in [("decision", "決定事項"), ("action", "担当と期限"), ("open", "未決事項")]:
        lines.extend([f"## {heading}", ""])
        for caption in captions:
            if caption["kind"] == kind:
                offset, source = caption["offset_s"], caption["input"]
                media = captured[offset][source]
                if weights:
                    side = {"left": "左・マイク", "right": "右・再生音"}[media["channel"]]
                    spans = "、".join(
                        f"{clock(segment['start_ms'] - offset * 1000)}–"
                        f"{clock(segment['end_ms'] - offset * 1000)}"
                        for segment in caption["segments"]
                    ) or "認識区間なし"
                    wav = media["file"]
                    lines.append(f"- {caption['text']}（会議開始から {clock(offset * 1000)}、"
                                 f"`{wav}` の{side} {spans}）")
                else:
                    lines.append(f"- {caption['text']}（合成発言 {offset // 60:02}:{offset % 60:02}、"
                                 f"{media['file']}）")
        lines.append("")
    audio_note = ("試験発話を実デバイスで録音し、Whisper で文字起こしした。"
                  "画像とカレンダーは試験用データ。各発言の認識結果は要確認。"
                  if recordings else "合成した日本語を Whisper で文字起こしした。各発言の認識結果は要確認。")
    lines.extend(["## 記録状況", "",
                  "承認済み会議ウィンドウを3回記録。10分時点は対象外のタブだったため収集を見送った。",
                  (audio_note if weights else
                   "文字起こしは合成PCMのマーカーに対する試験用STTの出力。音声と画像は合成ファイル。"), ""])
    (meeting / "memo.md").write_text("\n".join(lines))
    evidence = call(cpt, "work", "evidence", work, "0")
    assert evidence["ok"] and evidence["sha256"] == sha((meeting / "memo.md").read_bytes())
    call(cpt, "work", "deliver", work, json_result=False)
    assert call(cpt, "work", "show", work)["status"] == "delivered"
    status = "delivered"
    if not weights:
        terminal([cpt, "work", "review", work], compartment, env, [(b"satisfied? [y/N]", "y"), (b"verdict [", "accept"), (b"note: ", "synthetic fixture verified")])
        status = "accepted"
    assert call(cpt, "work", "show", work)["status"] == status
    assert call(cpt, "audit", "verify")["ok"]
    return meeting, {"schema": "cpt.meeting-pilot/1", "environment": "synthetic",
                     "audio_source": "device-recorded-fixture" if recordings else "generated-fixture",
                     "transcription_provider": provider,
                     "transcription_samples": [
                         {"reference": reference["text"], "recognized": observed["text"],
                          "input": observed["input"], "offset_s": observed["offset_s"]}
                         for reference, observed in zip(expected_captions, captions)
                     ],
                     "start_mode": "calendar-with-prior-authorization",
                     "starts": len(starts), "captured_intervals": len(captured),
                     "media_files": len({item["file"] for interval in captured.values() for item in interval.values()}),
                     "skipped": skipped,
                     "history_sha256": history["sha256"], "draft_sha256": draft["sha256"],
                     "memo_sha256": evidence["sha256"], "work": work, "status": status}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("--out", required=True, type=Path, help="new directory for the simulated memo and report")
    parser.add_argument("--whisper-weights", type=Path, help="use real Whisper on synthesized Japanese speech")
    parser.add_argument("--recordings", type=Path, help="device recordings of the three meeting fixture clips")
    args = parser.parse_args()
    if args.recordings and not args.whisper_weights:
        parser.error("--recordings requires --whisper-weights")
    with tempfile.TemporaryDirectory(prefix="cpt-meeting-pilot-") as tmp:
        weights = args.whisper_weights.resolve(strict=True) if args.whisper_weights else None
        recordings = args.recordings.resolve(strict=True) if args.recordings else None
        meeting, report = simulate(args.bin_dir.resolve(), Path(tmp).resolve(), weights, recordings)
        args.out.mkdir(parents=True)
        shutil.copytree(meeting, args.out / "work/meeting")
        shutil.copytree(meeting.parent.parent / "knowledge", args.out / "knowledge")
        shutil.copyfile(meeting / "memo.md", args.out / "memo.md")
        (args.out / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
        print(json.dumps(report, ensure_ascii=False, indent=2))
