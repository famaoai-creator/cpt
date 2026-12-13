"""Test the recording command with real FFmpeg DSP and synthetic audio inputs."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import runpy
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import wave


def pilot(bin_dir, actual_ffmpeg, wasm=None):
    with tempfile.TemporaryDirectory(prefix="cpt-capture-audio-") as tmp:
        base = Path(tmp).resolve()
        compartment = base / "tree" / "compartment"
        config = base / "config"

        (compartment / "work" / "clips").mkdir(parents=True)
        (compartment.parent / ".cpt-root.toml").touch()
        label_path = compartment / ".label.toml"
        label_text = 'compartment = "compartment"\nallow = ["audio.example", "not-granted.example", "api.openai.com"]\n'
        label_path.write_text(label_text)
        (config / "ext").mkdir(parents=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
        cpt, playground = bin_dir / "cpt", bin_dir / "cpt-playground"
        backend = base / "fixture-ffmpeg"
        backend.write_text(f"""#!{sys.executable}
import os, sys
from pathlib import Path
args = sys.argv[1:]
if '-list_devices' in args:
    print('[av] AVFoundation video devices:\\n[av] [0] Fake camera  [uid:physical]\\n[av] [1] OBS Virtual Camera  [uid:obs]\\n[av] [2] Capture screen 0\\n[av] AVFoundation audio devices:\\n[av] [1] Synthetic microphone  [uid:mic]\\n[av] [2] Synthetic Studio Monitor  [uid:loop]\\n[av] [3] BlackHole 2ch  [uid:blackhole]', file=sys.stderr)
    sys.exit(1)
if Path({str(base / "fail-capture")!r}).exists() and ':2' in args:
    sys.stdout.buffer.write(bytes(1280))
    sys.exit(7)
if Path({str(base / "short-capture")!r}).exists() and '-t' in args:
    args[args.index('-t') + 1] = '0.10'
if '1:none' in args:
    at = args.index('1:none')
    assert args[at-5:at] == ['-f','avfoundation','-framerate','60','-i']
    args[at-5:at+1] = ['-f','lavfi','-i','testsrc=size=64x64:rate=60']
else:
    fixtures = {{':1': 'sine=frequency=440:sample_rate=16000',
                 ':2': 'sine=frequency=880:sample_rate=16000',
                 ':3': 'anullsrc=r=16000:cl=mono'}}
    for at in [index + 1 for index, arg in enumerate(args) if arg == '-i']:
        assert args[at-3:at] == ['-f','avfoundation','-i']
        args[at-2] = 'lavfi'
        args[at] = fixtures[args[at]]
os.execv({str(actual_ffmpeg)!r}, [{str(actual_ffmpeg)!r}] + args)
""")
        backend.chmod(0o700)
        player = base / "fixture-ffplay"
        player.write_text(f"""#!{sys.executable}
import os, pathlib, sys
assert sys.argv[1:] == ["-hide_banner", "-loglevel", "error", "-nodisp", "-autoexit",
                        "-f", "s16le", "-ar", "16000", "-ch_layout", "mono", "-probesize", "32", "-analyzeduration", "1", "-i", "pipe:0"]
first = sys.stdin.buffer.read(640)
pathlib.Path({str(base / "player-started")!r}).write_text(str(os.getpid()))
if pathlib.Path({str(base / "drop-player")!r}).exists():
    sys.exit(7)
pathlib.Path({str(base / "played.pcm")!r}).write_bytes(first + sys.stdin.buffer.read())
""")
        player.chmod(0o700)
        now = int(time.time())
        calendar = base / "calendar.json"
        (config / "ext/playground.toml").write_text(
            f'folder = {json.dumps(str(compartment))}\n[meeting_tick]\n'
            f'calendar_snapshot = {json.dumps(str(calendar))}\n'
            'events = ["pilot"]\nmax_snapshot_age_seconds = 60\n[cpt]\nscopes = ["compartment"]\n'
        )
        (config / "ext" / "media.toml").write_text(
            f'folder = {json.dumps(str(compartment))}\nffmpeg = {json.dumps(str(backend))}\n'
            f'ffplay = {json.dumps(str(player))}\n'
            'output = "work/clips"\nsegment_seconds = 60\ncamera_fps = 60\n'
            f'[[grants]]\nevent = "pilot"\nstart_unix = {now - 1}\nend_unix = {now + 40}\ncamera = true\nstream = true\nplayback = true\ndestinations = ["audio.example", "not-allowed.example"]\n'
            'window = { app = "Test Browser", title = "Release Meeting" }\n'
            f'[[grants]]\nevent = "long"\nstart_unix = {now - 1}\nend_unix = {now + 420}\nstream = true\nstream_tail_seconds = 65\n'
            f'[[grants]]\nevent = "audio-only"\nstart_unix = {now - 1}\nend_unix = {now + 25}\n'
            f'[[grants]]\nevent = "expired"\nstart_unix = {now - 30}\nend_unix = {now - 10}\nstream = true\n'
            f'[[grants]]\nevent = "replay"\nstart_unix = {now - 1}\nend_unix = {now + 40}\n'
            'destinations = ["audio.example", "api.openai.com"]\nreplay_files = ["work/clips/replay.wav"]\n'
            '[cpt]\nscopes = ["compartment"]\n'
        )

        worker = base / "voice-worker"
        worker.write_text(f"#!{sys.executable}\n" + r"""
import json, os, pathlib, struct, sys, time
abi, session, mode, model, language, target = sys.argv[1:]
assert (abi, language, target) == ("cpt.voice-stream/1", "ja", "")
assert model in ("fixture", "destination-fixture")
assert os.environ.get("CPT_VOICE_DESTINATION") == ("audio.example" if model == "destination-fixture" else None)
assert mode in ("duplex", "cascade")
source, sink = sys.stdin.buffer, sys.stdout.buffer
def packet(kind, body):
    sink.write(struct.pack("<BI", kind, len(body)) + body)
    sink.flush()
first = True
while header := source.read(5):
    kind, size = struct.unpack("<BI", header)
    payload = source.read(size)
    if kind == 2:
        assert json.loads(payload) == {"type": "end"}
        marker = pathlib.Path(__file__).with_name("delay-provider-end")
        if model == "destination-fixture" and marker.exists():
            marker.write_text("input ended")
            time.sleep(5)
        if mode == "cascade" and pathlib.Path(__file__).with_name("long-history").exists():
            for i in range(4097):
                rid = i + 3
                event("response_begin", rid)
                packet(2, json.dumps(dict(type="caption", seq=i, response_id=rid, text="x" * 1100)).encode())
                packet(3, struct.pack("<QQQ", rid, rid * 20, rid) + bytes(640))
                event("speech_candidate", rid)
                event("speech_decision", rid, verdict="resume")
                event("response_end", rid)
        packet(2, b'{"type":"end"}')
        assert not source.read(1)
        break
    if first:
        if mode == "duplex":
            packet(1, payload)
        else:
            def event(kind, id, **fields):
                packet(2, json.dumps({"type": kind, "id": id, **fields}).encode())
            event("response_begin", 1)
            packet(3, struct.pack("<QQQ", 0, 0, 1) + bytes(640))
            time.sleep(0.05)
            event("speech_candidate", 1)
            event("speech_decision", 1, verdict="cancel")
            event("response_begin", 2)
            packet(3, struct.pack("<QQQ", 1, 20, 1) + bytes(640))
            packet(3, struct.pack("<QQQ", 2, 40, 2) + payload[16:])
            event("response_end", 2)
        first = False
        if pathlib.Path(__file__).with_name("drop-player").exists():
            time.sleep(5)
""")
        worker.chmod(0o700)
        (config / "ext" / "voice.toml").write_text(
            f'folder = {json.dumps(str(compartment / "work" / "clips"))}\n'
            f'[streams.local]\ncommand = {json.dumps(str(worker))}\n'
            'modes = ["duplex", "cascade"]\nmodel = "fixture"\nlanguage = "ja"\nlive = true\n'
            f'[streams.loopback]\ncommand = {json.dumps(str(worker))}\n'
            'modes = ["duplex"]\nmodel = "fixture"\nlanguage = "ja"\nlive = true\ninput_track = "loopback"\n'
            f'[streams.destination]\ncommand = {json.dumps(str(worker))}\n'
            'modes = ["duplex"]\nmodel = "destination-fixture"\nlanguage = "ja"\nlive = true\n'
            'destination = "audio.example"\n'
            f'[streams.denied]\ncommand = {json.dumps(str(base / "unavailable"))}\n'
            'modes = ["duplex"]\nmodel = "denied"\nlanguage = "ja"\nlive = true\n'
            'destination = "not-allowed.example"\n'
            f'[streams.openai_duplex]\ncommand = {json.dumps(str(bin_dir / "cpt-voice-openai-translate"))}\n'
            'modes = ["duplex"]\nmodel = "gpt-live-1.1"\nlanguage = "ja"\n'
            'destination = "api.openai.com"\nawait_ready = true\n'
            f'[streams.openai_translation]\ncommand = {json.dumps(str(bin_dir / "cpt-voice-openai-translate"))}\n'
            'modes = ["translation"]\nmodel = "gpt-realtime-translate"\nlanguage = "ja"\ntarget_language = "en"\n'
            'destination = "api.openai.com"\nawait_ready = true\n'
        )

        foreground = base / "foreground"
        unrelated = "Test Browser\tUnrelated Page\t0,0,64,48\n"
        foreground.write_text(unrelated)
        window_marker = base / "window-shot"
        window_tool = base / "window-tool"
        window_tool.write_text(f"""#!{sys.executable}
import base64, pathlib, sys
if len(sys.argv) == 1:
    print(pathlib.Path({str(foreground)!r}).read_text(), end='')
else:
    pathlib.Path({str(window_marker)!r}).touch()
    pathlib.Path(sys.argv[1]).write_bytes(base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII="))
    if pathlib.Path({str(base / "change-window")!r}).exists():
        pathlib.Path({str(foreground)!r}).write_text({unrelated!r})
""")
        window_tool.chmod(0o700)
        device_config = config / "devices.toml"
        device_config.write_text(
            '[backend.fixture-window]\ndevice = "window"\nos = ["darwin"]\n'
            f'probe = [{json.dumps(str(window_tool))}]\n'
            f'command = [{json.dumps(str(window_tool))}, "{{out}}"]\n'
        )
        if wasm is not None:
            driver = config / "capture-audio.wasm"
            shutil.copyfile(wasm, driver)
            pin = hashlib.sha256(driver.read_bytes()).hexdigest()
            with device_config.open("a") as output:
                output.write(f'[media]\ndriver = "capture-audio.wasm"\nsha256 = "{pin}"\n')

        def call(*words, expected=True, session=None, kind="capture-audio"):
            child_env = {**env, **({"CPT_SESSION": session} if session else {})}
            out = subprocess.run([playground, "--settings", cpt, kind, *words],
                                 cwd=compartment, env=child_env, capture_output=True, text=True, timeout=35)
            assert (out.returncode == 0) == expected, (out.stderr, out.stdout)
            return json.loads(out.stdout) if expected else out.stderr

        inventory = call("devices")["items"]
        assert [entry["selector"] for entry in inventory] == ["uid:mic", "uid:loop", "uid:blackhole"]
        assert all(entry["selectable"] for entry in inventory)
        assert "no recording grant" in call("capture", "other", expected=False)
        assert "outside its approved time window" in call("capture", "expired", expected=False)
        call("capture", "pilot", expected=False, session="compartment")
        assert "select the microphone" in call("capture", "pilot", expected=False)
        assert "outside its approved time window" in call("probe", "expired", expected=False)
        unavailable = call("probe", "pilot")
        assert unavailable["status"] == "unavailable" and not unavailable["usable"]
        assert "requires a terminal" in call("select", "pilot", "uid:mic", "uid:loop", expected=False)
        terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
        select = [playground, "--settings", cpt, "capture-audio", "select", "pilot"]
        terminal([*select, "uid:mic", "uid:mic"], compartment, env, expected=False)
        terminal(select, compartment, env, [(b"Microphone number:", "1"),
                                       (b"Speaker/loopback input number:", "2")])
        terminal([*select, "uid:mic", "uid:blackhole"], compartment, env)
        silent = call("probe", "pilot")
        assert silent["status"] == "no-signal" and not silent["usable"]
        assert silent["signal_detected"] == {"microphone": True, "loopback": False}
        terminal([*select, "uid:mic", "label:Synthetic Studio Monitor"], compartment, env)
        audio_probe = call("probe", "pilot")
        assert audio_probe["status"] == "ready" and audio_probe["usable"]
        assert audio_probe["signal_detected"] == {"microphone": True, "loopback": True}
        assert audio_probe["frames"] <= 32000 and "path" not in audio_probe
        assert list((compartment / "work" / "clips").iterdir()) == []
        def stream(event):
            return subprocess.run([cpt, "capture-audio", "stream", event],
                                  cwd=compartment, env=env, capture_output=True, timeout=10)

        for event, reason in [("audio-only", b"does not have an audio stream grant"),
                              ("expired", b"outside its approved time window")]:
            refused = stream(event)
            assert refused.returncode != 0 and not refused.stdout and reason in refused.stderr
            refused_mono = subprocess.run([cpt, "capture-audio", "stream-mono", event, "loopback"],
                                          cwd=compartment, env=env, capture_output=True, timeout=10)
            assert refused_mono.returncode != 0 and not refused_mono.stdout and reason in refused_mono.stderr
        pcm = stream("pilot")
        assert pcm.returncode == 0, pcm.stderr
        assert len(pcm.stdout) >= 64000 and len(pcm.stdout) % 4 == 0
        assert pcm.stdout[:64000:4] != pcm.stdout[2:64000:4]
        assert list((compartment / "work" / "clips").iterdir()) == []
        registration = config / "ext" / "media.toml"
        saved = registration.read_bytes()
        try:
            registration.write_bytes(saved.replace(b"stream = true", b"stream = true\nstream_tail_seconds = 60", 1))
            terminal([cpt, "ext", "accept"], compartment, env)
            invalid_tail = stream("pilot")
            assert invalid_tail.returncode != 0 and not invalid_tail.stdout
            assert b"stream_tail_seconds" in invalid_tail.stderr, invalid_tail.stderr
        finally:
            registration.write_bytes(saved)
            terminal([cpt, "ext", "accept"], compartment, env)
        with subprocess.Popen([cpt, "capture-audio", "stream", "pilot"], cwd=compartment,
                              env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as active:
            assert len(active.stdout.read(1280)) == 1280
            try:
                # Stop draining the consumer, then revoke while FFmpeg is backpressured.
                registration.write_bytes(saved.replace(b"stream = true", b"stream = false"))
                assert active.wait(timeout=5) != 0
                assert b"authorization expired or was revoked" in active.stderr.read()
            finally:
                registration.write_bytes(saved)
        for host in ("not-granted.example", "not-allowed.example", "https://audio.example", "*.example"):
            denied = subprocess.run([cpt, "capture-audio", "check-stream", "pilot", "--to", host],
                                    cwd=compartment, env=env, capture_output=True, timeout=5)
            assert denied.returncode != 0 and b"exact host" in denied.stderr
        permit = call("begin-stream", "pilot", "--to", "audio.example")
        assert permit["invocation"]
        checked = call("check-stream", "pilot", "--to", "audio.example", "--invocation", permit["invocation"])
        assert checked["invocation"] == permit["invocation"]
        bound_commands = [
            ["stream", "pilot", "--to", "audio.example"],
            ["stream-mono", "pilot", "loopback", "--to", "audio.example"],
            ["play-controlled", "pilot"],
        ]
        for command in bound_commands:
            for slot, expires, revision in [
                (permit["slot"] - 60, permit["expires"], permit["registration_sha256"]),
                (permit["slot"], permit["expires"] - 1, permit["registration_sha256"]),
                (permit["slot"], permit["expires"], "0" * 64),
            ]:
                rejected = subprocess.run(
                    [cpt, "capture-audio", *command, "--authorization",
                     str(slot), str(expires), revision],
                    cwd=compartment, env=env, input=b"", capture_output=True, timeout=3,
                )
                assert rejected.returncode != 0 and not rejected.stdout
                assert b"authorization changed before the device opened" in rejected.stderr
        ended = call("end-io", permit["invocation"])
        assert ended["status"] == "ended"
        for command in bound_commands:
            rejected = subprocess.run(
                [cpt, "capture-audio", *command, "--authorization",
                 str(permit["slot"]), str(permit["expires"]), permit["registration_sha256"], permit["invocation"]],
                cwd=compartment, env=env, input=b"", capture_output=True, timeout=3,
            )
            assert rejected.returncode != 0 and not rejected.stdout
            assert b"capture invocation ended or expired" in rejected.stderr, rejected.stderr
        denied = subprocess.run(
            [cpt, "capture-audio", "check-stream", "pilot", "--to", "audio.example", "--invocation", permit["invocation"]],
            cwd=compartment, env=env, capture_output=True, timeout=3,
        )
        assert denied.returncode != 0 and b"capture invocation ended or expired" in denied.stderr
        with subprocess.Popen([cpt, "capture-audio", "stream", "pilot", "--to", "audio.example"],
                              cwd=compartment, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as active:
            assert len(active.stdout.read(1280)) == 1280
            try:
                label_path.write_text('compartment = "compartment"\n')
                assert active.wait(timeout=5) != 0
                assert b"authorization expired or was revoked" in active.stderr.read()
            finally:
                label_path.write_text(label_text)

        def voice(event, *output, mode="duplex", provider="local"):
            return subprocess.run(
                [bin_dir / "cpt-voice", "--settings", cpt, f"live-{mode}",
                 event, provider, *output],
                cwd=compartment, env=env, capture_output=True, timeout=12,
            )

        # The fixture generates PCM faster than wall time. Cross the 300 s
        # recording boundary without making CI wait five minutes.
        missing = voice("long", "--status")
        assert missing.returncode and b"starting worker" not in missing.stderr, missing.stderr
        terminal([cpt, "capture-audio", "select", "long", "uid:mic", "uid:loop"], compartment, env)
        grant = call("check-stream", "long")
        assert grant["expires"] == now + 420 and grant["remaining_seconds"] > 365
        assert grant["stream_input"] == "ffmpeg" and not grant["playback_granted"]
        history_marker = base / "long-history"
        history_marker.touch()
        continuous = voice("long", "--status", "--output", "long.wav", mode="cascade")
        history_marker.unlink()
        assert continuous.returncode == 0 and b"[voice] listening" in continuous.stderr, continuous.stderr
        summary = json.loads(continuous.stdout)
        assert summary["input_samples"] > 300 * 16000
        assert b"input ffmpeg" in continuous.stderr and b"playback off" in continuous.stderr
        assert summary["history"]["response_timings"] == {"total": 4099, "omitted": 3}
        assert summary["history"]["interruption_timings"] == {"total": 4098, "omitted": 2}
        assert summary["history"]["captions"]["omitted"] > 1
        assert summary["captions"][-1]["response_status"] == "completed"
        assert summary["response_timings"][-1]["response"] == 4099
        long_clip = compartment / "work/clips/long.wav"
        with wave.open(str(long_clip)) as wav:
            assert wav.getnframes() == 4099 * 320
        long_clip.unlink()
        live = voice("pilot", "--output", "voice.wav")
        assert live.returncode == 0, live.stderr
        report = json.loads(live.stdout)
        assert report["input_source"] == "cpt-capture-audio"
        assert report["input_stream_id"] == "microphone"
        assert report["output_frames"] == 1 and report["input_frames"] > 1
        clip = compartment / "work/clips/voice.wav"
        with wave.open(str(clip)) as wav:
            assert wav.readframes(320) == b"".join(pcm.stdout[i:i+2] for i in range(0, 1280, 4))
        loopback = voice("pilot", "--output", "loopback.wav", provider="loopback")
        assert loopback.returncode == 0, loopback.stderr
        assert json.loads(loopback.stdout)["input_stream_id"] == "loopback"
        loopback_clip = clip.with_name("loopback.wav")
        with wave.open(str(loopback_clip)) as wav:
            assert wav.readframes(320) == b"".join(pcm.stdout[i:i+2] for i in range(2, 1280, 4))
        loopback_clip.unlink()
        denied = voice("pilot", provider="denied")
        assert denied.returncode != 0 and b"CPT refused the audio destination" in denied.stderr
        # A failing spawn still closes its invocation before returning.
        directory = base / "state/capture-io"
        before = set(directory.glob("*.json"))
        offline = worker.with_suffix(".offline")
        worker.rename(offline)
        try:
            failure = voice("pilot", provider="destination")
            assert failure.returncode and not failure.stdout
            record, = set(directory.glob("*.json")) - before
            invocation = json.loads(record.read_text())
            assert invocation["status"] == "ended", invocation
            assert "ended or expired" in call("check-stream", "pilot", "--to", "audio.example",
                                              "--invocation", invocation["id"], expected=False)
        finally:
            offline.rename(worker)
        destination = voice("pilot", provider="destination")
        assert destination.returncode == 0, destination.stderr
        assert json.loads(destination.stdout)["destination"] == "audio.example"
        destination_play = voice("pilot", "--play", provider="destination")
        assert destination_play.returncode == 0 and json.loads(destination_play.stdout)["played"], destination_play.stderr
        clips = compartment / "work/clips"
        provider_end = base / "delay-provider-end"
        provider_end.touch()
        remote_drain = [bin_dir / "cpt-voice", "--settings", cpt, "live-duplex", "pilot",
                        "destination", "--output", "revoked-live.wav"]
        try:
            with subprocess.Popen(remote_drain, cwd=compartment, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
                for _ in range(200):
                    if provider_end.read_text() == "input ended":
                        break
                    time.sleep(0.01)
                assert provider_end.read_text() == "input ended"
                label_path.write_text('compartment = "compartment"\n')
                out, err = process.communicate(timeout=3)
                assert process.returncode != 0 and not out and b"revoked live authorization" in err, err
                assert not (clips / "revoked-live.wav").exists()
        finally:
            label_path.write_text(label_text)
            provider_end.unlink()
        with wave.open(str(clips / "replay.wav"), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(struct.pack("<h", 123) * 24000)
        shutil.copyfile(clips / "replay.wav", clips / "unapproved.wav")
        replay_cmd = [bin_dir / "cpt-voice", "--settings", cpt, "replay-duplex"]

        def replay(filename, *opts):
            return subprocess.run([*replay_cmd, filename, "destination", *opts],
                                  cwd=compartment, env=env, capture_output=True, timeout=10)

        assert b"requires --event" in replay("replay.wav").stderr
        assert b"refused or revoked" in replay("unapproved.wav", "--event", "replay").stderr
        external = replay("replay.wav", "--event", "replay")
        assert external.returncode == 0, external.stderr
        assert json.loads(external.stdout)["input_frames"] == 75
        no_credentials = {key: value for key, value in env.items() if key != "OPENAI_API_KEY"}
        for mode in ("duplex", "translation"):
            target = f"missing-credentials-{mode}.wav"
            failed = subprocess.run(
                [bin_dir / "cpt-voice", "--settings", cpt, f"replay-{mode}", "replay.wav",
                 f"openai_{mode}", "--event", "replay", "--output", target],
                cwd=compartment, env=no_credentials, capture_output=True, timeout=5,
            )
            assert failed.returncode and not failed.stdout, failed
            assert b"provider credentials unavailable" in failed.stderr, failed.stderr
            assert not (clips / target).exists()
        with subprocess.Popen([*replay_cmd, "replay.wav", "destination", "--event", "replay",
                               "--output", "revoked.wav"], cwd=compartment, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
            time.sleep(0.6)
            assert process.poll() is None
            try:
                label_path.write_text('compartment = "compartment"\n')
                out, err = process.communicate(timeout=5)
                assert process.returncode != 0 and not out and b"refused or revoked" in err
                assert not (clips / "revoked.wav").exists()
            finally:
                label_path.write_text(label_text)
        (clips / "unapproved.wav").unlink()
        (clips / "replay.wav").unlink()
        played = voice("pilot", "--play", "--output", "played.wav")
        assert played.returncode == 0, played.stderr
        assert json.loads(played.stdout)["played"]
        assert (base / "played.pcm").read_bytes() == b"".join(
            pcm.stdout[i:i+2] for i in range(0, 1280, 4))
        played_clip = clips / "played.wav"
        with wave.open(str(played_clip), "rb") as wav:
            samples = wav.readframes(wav.getnframes())
        assert samples == (base / "played.pcm").read_bytes()
        assert hashlib.sha256(samples).hexdigest() == json.loads(played.stdout)["output_pcm_sha256"]
        played_clip.unlink()
        refused = subprocess.run([cpt, "capture-audio", "play", "audio-only"],
                                 cwd=compartment, env=env, input=bytes(640), capture_output=True)
        assert refused.returncode != 0 and b"playback grant" in refused.stderr
        cascaded = voice("pilot", "--play", mode="cascade")
        assert cascaded.returncode == 0, cascaded.stderr
        cascade_report = json.loads(cascaded.stdout)
        assert cascade_report["interruptions"] == 1 and cascade_report["dropped_frames"] == 1
        assert (base / "played.pcm").read_bytes() == b"".join(
            pcm.stdout[i:i+2] for i in range(0, 1280, 4))
        drop_player = base / "drop-player"
        drop_player.touch()
        try:
            failing_playback = [bin_dir / "cpt-voice", "--settings", cpt, "live-cascade",
                                "pilot", "local", "--output", "failed-playback.wav", "--play"]
            failed = subprocess.run(failing_playback, cwd=compartment, env=env,
                                    capture_output=True, timeout=3)
            assert failed.returncode != 0 and not failed.stdout, failed
            assert b"audio playback backend exited before input finished" in failed.stderr, failed.stderr
            assert b"CPT playback exited before the voice session finished" in failed.stderr, failed.stderr
            assert not (clips / "failed-playback.wav").exists()
        finally:
            drop_player.unlink()
        marker = base / "player-started"
        marker.unlink()
        (base / "played.pcm").unlink()
        command = [cpt, "capture-audio", "play-controlled", "pilot"]
        with subprocess.Popen(command, cwd=compartment, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as controlled:
            controlled.stdin.write(struct.pack("<H", 640) + bytes(640))
            controlled.stdin.flush()
            for _ in range(200):
                if marker.exists() and marker.stat().st_size:
                    break
                time.sleep(0.01)
            original_pid = int(marker.read_text())
            second = struct.pack("<h", 1200) * 320
            out, err = controlled.communicate(struct.pack("<HH", 0, 640) + second + b"\xff\xff", timeout=5)
            assert controlled.returncode == 0, (out, err)
            assert (base / "played.pcm").read_bytes() == second
            assert int(marker.read_text()) != original_pid
            try:
                os.kill(original_pid, 0)
            except ProcessLookupError:
                pass
            else:
                raise AssertionError("discarded playback process still exists")
        marker.unlink()
        with subprocess.Popen(command, cwd=compartment, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as controlled:
            controlled.stdin.write(struct.pack("<H", 640) + bytes(640))
            controlled.stdin.flush()
            for _ in range(200):
                if marker.exists() and marker.stat().st_size:
                    break
                time.sleep(0.01)
            active_pid = int(marker.read_text())
            try:
                registration.write_bytes(saved.replace(b"playback = true", b"playback = false"))
                assert controlled.wait(timeout=3) != 0
                assert b"authorization expired or was revoked" in controlled.stderr.read()
                try:
                    os.kill(active_pid, 0)
                except ProcessLookupError:
                    pass
                else:
                    raise AssertionError("revoked playback process still exists")
            finally:
                registration.write_bytes(saved)
        aborted = subprocess.run(command, cwd=compartment, env=env,
                                 input=struct.pack("<H", 640) + bytes(640), timeout=5,
                                 capture_output=True)
        assert aborted.returncode != 0 and b"without a finish packet" in aborted.stderr
        clip.unlink()
        (base / "fail-capture").touch()
        failed = voice("pilot", "--output", "partial.wav")
        assert failed.returncode != 0 and not failed.stdout
        assert b"CPT device stream failed" in failed.stderr
        assert not (compartment / "work/clips/partial.wav").exists()
        (base / "fail-capture").unlink()
        (base / "short-capture").touch()
        try:
            incomplete = voice("pilot", "--output", "short-stream.wav")
            assert incomplete.returncode != 0, incomplete
            assert b"CPT device stream failed: audio input ended early" in incomplete.stderr
            assert not (compartment / "work/clips/short-stream.wav").exists()
        finally:
            (base / "short-capture").unlink()
        cameras = call("devices", kind="capture-camera")["items"]
        assert [item["selector"] for item in cameras] == ["uid:physical", "uid:obs"]
        assert "does not have a camera grant" in call("capture", "audio-only", kind="capture-camera", expected=False)
        assert "select the camera" in call("capture", "pilot", kind="capture-camera", expected=False)
        camera_select = [playground, "--settings", cpt, "capture-camera", "select", "pilot"]
        terminal([*camera_select, "label:Capture screen 0"], compartment, env, expected=False)
        terminal(camera_select, compartment, env, [(b"Camera number:", "2")])
        camera_probe = call("probe", "pilot", kind="capture-camera")
        assert camera_probe["status"] == "ready" and camera_probe["frame_received"]
        assert camera_probe["usable"] and "path" not in camera_probe
        assert list((compartment / "work" / "clips").iterdir()) == []
        def snapshot(confirmed, start=now - 1, age=0):
            calendar.write_text(json.dumps({
                "schema": "cpt.meeting-calendar/1", "generated_at_unix": int(time.time()) - age,
                "events": [{"id": "pilot", "confirmed": confirmed, "start_unix": start, "end_unix": now + 40}],
            }))

        def tick(*args):
            return call(*args, kind="meeting-tick")["items"][0]

        snapshot(True, age=61)
        assert "freshness" in call("--live", kind="meeting-tick", expected=False)
        snapshot(False)
        assert tick("--live")["status"] == "not-confirmed"
        snapshot(True, start=now - 2)
        assert tick("--live")["status"] == "grant-does-not-match"
        assert "calendar window does not match" in call(
            "capture", "pilot", "--window", str(now - 2), str(now + 40), expected=False)
        snapshot(True)
        assert tick()["status"] == "eligible"
        assert list((compartment / "work" / "clips").iterdir()) == []
        assert call("capture", "pilot", kind="capture-window")["status"] == "window-mismatch"
        assert not window_marker.exists()
        change_window = base / "change-window"
        change_window.touch()
        foreground.write_text("Test Browser\tRelease Meeting\t0,0,64,48\n")
        assert "changed during the capture" in call("capture", "pilot", kind="capture-window", expected=False)
        assert list((compartment / "work" / "clips").iterdir()) == []
        change_window.unlink()
        window_marker.unlink()
        foreground.write_text("Test Browser\tRelease Meeting\t0,0,64,48\n")
        (base / "fail-capture").touch()
        failed = tick("--live")
        (base / "fail-capture").unlink()
        assert failed["status"] == "capture-failed", failed
        saved_window = failed["window"]
        assert saved_window["status"] == "recorded"
        png = Path(saved_window["path"])
        image = png.read_bytes()
        picture_time = window_marker.stat().st_mtime_ns
        assert not list(png.parent.glob("*.wav"))
        (base / "short-capture").touch()
        shortened = tick("--live")
        (base / "short-capture").unlink()
        assert shortened["status"] == "capture-failed", shortened
        assert "before the planned PCM length" in shortened["error"]
        assert not list(png.parent.glob("*.wav"))
        wrong_slot = call("capture", "pilot", "--window", str(now - 1), str(now + 40),
                          "--after-window", str(saved_window["slot"] - 1))
        assert wrong_slot["status"] == "window-not-confirmed"
        foreground.write_text("Test Browser\tUnrelated Meeting\t0,0,64,48\n")
        assert tick("--live")["status"] == "window-not-confirmed"
        foreground.write_text("Test Browser\tRelease Meeting\t0,0,64,48\n")
        png.write_bytes(image + b"tampered")
        assert tick("--live")["status"] == "window-not-confirmed"
        png.write_bytes(image)
        with ThreadPoolExecutor(max_workers=2) as workers:
            audio_capture = workers.submit(tick, "--live")
            camera_capture = workers.submit(call, "capture", "pilot", kind="capture-camera")
            entry = audio_capture.result()
            report = entry["capture"]
            frame = camera_capture.result()
        assert window_marker.is_file()
        shot = entry["window"]
        assert shot["status"] == "already-present"
        assert window_marker.stat().st_mtime_ns == picture_time
        assert hashlib.sha256(png.read_bytes()).hexdigest() == saved_window["sha256"]
        assert report["status"] == "recorded" and report["channels"] == {"left": "microphone", "right": "loopback"}
        assert report["inputs"] == {"microphone": "Synthetic microphone", "loopback": "Synthetic Studio Monitor"}
        path = Path(report["path"])
        with wave.open(str(path), "rb") as wav:
            assert wav.getnchannels() == 2 and wav.getframerate() == 16000 and wav.getsampwidth() == 2
            data = wav.readframes(16000)
        assert hashlib.sha256(path.read_bytes()).hexdigest() == report["sha256"]
        assert data[0::4] != data[2::4], "tracks should retain different inputs"
        assert all(peak > 0 for peak in report["peak_pcm"].values())
        repeated = tick("--live")
        assert repeated["status"] == "already-present"
        assert repeated["window"]["status"] == "already-present"
        evidence = call("evidence", "pilot")
        assert not evidence["ended"]
        assert {item["kind"] for item in evidence["artifacts"]} == {"audio", "window", "camera"}
        assert all(item["status"] == "verified" for item in evidence["artifacts"])
        audio_evidence = next(item for item in evidence["artifacts"] if item["kind"] == "audio")
        requested_ms = report["capture_requested_unix_ms"]
        assert report["slot"] * 1000 <= requested_ms < (now + 40) * 1000
        assert audio_evidence["capture_requested_unix_ms"] == requested_ms
        original = path.read_bytes()
        try:
            path.write_bytes(original + b"changed")
            changed = call("evidence", "pilot")
            assert next(item for item in changed["artifacts"] if item["kind"] == "audio")["status"] == "changed"
            assert report["slot"] in changed["missing_audio_slots"]
        finally:
            path.write_bytes(original)
        frame_bytes = Path(frame["path"]).read_bytes()
        assert frame["input"] == "OBS Virtual Camera" and frame_bytes[:3] == b"\xff\xd8\xff"
        assert frame_bytes[-2:] == b"\xff\xd9"
        assert hashlib.sha256(frame_bytes).hexdigest() == frame["sha256"]
        assert call("capture", "pilot", kind="capture-camera")["status"] == "already-present"
        assert len(list(path.parent.iterdir())) == 3
        audit = subprocess.check_output([cpt, "audit", "verify"], cwd=compartment, env=env, text=True, timeout=10)
        assert json.loads(audit)["ok"]
        # Reading state and using the approved external player require no
        # inventory executable. No physical devices are involved.
        mixed = "\n".join(line for line in saved.decode().splitlines() if not line.startswith("ffmpeg ="))
        registration.write_text('stream_input = "cpal"\n' + mixed)
        terminal([cpt, "ext", "accept"], compartment, env)
        call("recordings")
        mixed_grant = call("check-stream", "pilot")
        assert mixed_grant["stream_input"] == "cpal" and mixed_grant["playback_backend"] == "ffplay"
        mixed_play = subprocess.run([cpt, "capture-audio", "play", "pilot"], cwd=compartment,
                                    input=bytes(640), env=env, capture_output=True, timeout=5)
        assert mixed_play.returncode == 0, mixed_play.stderr
        registration.write_bytes(saved)
        terminal([cpt, "ext", "accept"], compartment, env)
        if wasm is not None:
            with driver.open("ab") as file:
                file.write(b"changed")
            assert "sha256" in call("devices", expected=False)
        return {"recorded": True, "channels": report["channels"], "duplicate": "skipped", "selected_from_inventory": True,
                "unauthorized": "refused", "expired": "refused", "real_microphone": False,
                "driver": "wasm" if wasm else "native", "camera": "synthetic OBS frame",
                "probe": "sound, silence, unavailable and frame verified without artifacts",
                "pcm_stream": "stereo output and mid-stream revocation verified",
                "playback_disconnect": "detected while the response worker was still running",
                "playback_revocation": "terminated and reaped the active playback backend",
                "live_egress_revocation": "cancelled provider drain after input ended and left no WAV",
                "live_authorization_binding": "rejected stale slot, expiry, and registration before opening capture or playback"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--wasm", type=Path)
    args = parser.parse_args()
    print(json.dumps(pilot(args.bin_dir.resolve(), Path(args.ffmpeg).resolve(), args.wasm), indent=2))
