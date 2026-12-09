"""Session handles for continuous I/O, verified end to end with a real speech model.

macOS only. Real speech is synthesized with `say`, captured as continuous device PCM
through `cpt meeting-audio stream --session <handle>` (the fixture backend substitutes a
looped file for the AVFoundation input), and transcribed with a real whisper.cpp model.
The same capture is then interrupted by revoking its session: the host stops the device
backend without the consumer's cooperation.

    python3 eval/session-handle-pilot.py target/debug --model /path/to/ggml-small-q5_1.bin
"""
import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import wave

TEXT = "会議は午前十時に始まります"
# The words whisper.cpp should hear back. Punctuation, spacing and digit forms differ,
# so compare a distinctive fragment in either form.
NEEDLES = ["午前十時", "午前10時"]


def pilot(bin_dir, model, ffmpeg):
    if sys.platform != "darwin":
        return {"skipped": "macOS only"}
    if shutil.which("say") is None or shutil.which("whisper-cli") is None:
        return {"skipped": "say and whisper-cli must be available"}
    with tempfile.TemporaryDirectory(prefix="cpt-session-handle-") as tmp:
        base = Path(tmp).resolve()
        compartment = base / "tree" / "compartment"
        config = base / "config"
        (compartment / "work" / "clips").mkdir(parents=True)
        (compartment.parent / ".cpt-root.toml").touch()
        (compartment / ".label.toml").write_text('compartment = "compartment"\n')
        (config / "ext").mkdir(parents=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
        cpt = bin_dir / "cpt"

        # Real speech, padded so the capture holds a full sentence inside silence.
        aiff = base / "speech.aiff"
        voice = subprocess.run(["say", "-v", "?"], capture_output=True, text=True).stdout
        name = "Kyoko" if any(line.startswith("Kyoko") for line in voice.splitlines()) else None
        subprocess.run(
            ["say", *(["-v", name] if name else []), "-o", aiff, TEXT], check=True)
        speech = base / "speech.wav"
        subprocess.run(
            [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", aiff,
             "-af", "aresample=16000,adelay=1500|1500,apad=pad_dur=8",
             "-t", "12", "-ac", "1", "-f", "wav", speech],
            check=True, capture_output=True)

        # The fixture backend answers the inventory and swaps the AVFoundation inputs for
        # the looped speech file (microphone) and silence (loopback), like the synthetic
        # fixtures of the meeting-audio pilot, but with real speech as the content.
        backend = base / "fixture-ffmpeg"
        backend.write_text(f"""#!{sys.executable}
import os, sys
args = sys.argv[1:]
if '-list_devices' in args:
    print('[av] AVFoundation audio devices:\\n[av] [1] Synthetic microphone  [uid:mic]\\n[av] [2] Synthetic Studio Monitor  [uid:loop]', file=sys.stderr)
    sys.exit(1)
out = []
at = 0
while at < len(args):
    if args[at:at + 3] == ['-f', 'avfoundation', '-i'] and args[at + 3] == ':1':
        out += ['-stream_loop', '-1', '-f', 'wav', '-i', {str(speech)!r}]
        at += 4
    elif args[at:at + 3] == ['-f', 'avfoundation', '-i'] and args[at + 3] == ':2':
        out += ['-f', 'lavfi', '-i', 'anullsrc=r=16000:cl=mono']
        at += 4
    else:
        out.append(args[at])
        at += 1
os.execv({str(ffmpeg)!r}, [{str(ffmpeg)!r}] + out)
""")
        backend.chmod(0o700)
        now = int(time.time())
        (config / "ext" / "meeting-audio.toml").write_text(
            f'folder = {json.dumps(str(compartment))}\nffmpeg = {json.dumps(str(backend))}\n'
            'output = "work/clips"\nsegment_seconds = 20\n'
            f'[[grants]]\nevent = "pilot"\nstart_unix = {now - 1}\nend_unix = {now + 120}\nstream = true\n'
            '[cpt]\nscopes = ["compartment"]\n'
        )
        terminal = runpy.run_path(str(Path(__file__).with_name("project-pilot.py")))["terminal"]
        terminal([cpt, "ext", "accept"], compartment, env)
        terminal([cpt, "meeting-audio", "select", "pilot", "uid:mic", "uid:loop"], compartment, env)

        def open_handle():
            opened = subprocess.run(
                [cpt, "handle", "open", "--kind", "meeting-audio", "--seconds", "120",
                 "--purpose", "pilot"],
                cwd=compartment, env=env, capture_output=True, timeout=5)
            assert opened.returncode == 0, opened.stderr
            answer = json.loads(opened.stdout)
            assert answer["schema"] == "cpt.handle-open/1"
            return answer["session"], answer["handle"]

        # 1. A bounded handle carries a real continuous capture; a real model hears the sentence.
        session_id, handle = open_handle()
        capture = subprocess.run(
            [cpt, "meeting-audio", "stream", "pilot", "--session", handle],
            cwd=compartment, env=env, capture_output=True, timeout=30)
        assert capture.returncode == 0, capture.stderr
        pcm = capture.stdout
        assert len(pcm) >= 16000 * 2 * 2 * 8, len(pcm)  # at least 8 stereo seconds
        mono = b"".join(pcm[i:i + 2] for i in range(0, len(pcm) - 3, 4))
        heard = base / "heard.wav"
        with wave.open(str(heard), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(mono)
        transcript = subprocess.run(
            ["whisper-cli", "-m", str(model), "-l", "ja", "-nt", "-np", heard],
            capture_output=True, text=True, timeout=300)
        assert transcript.returncode == 0, transcript.stderr
        text = transcript.stdout.replace(" ", "").replace("、", "").replace("。", "")
        assert any(n in text for n in NEEDLES), f"transcription: {transcript.stdout}"
        # The handle was closed or is closable, and what the audit kept has no secret.
        audit = (compartment.parent / ".cpt" / "audit.jsonl").read_text()
        assert "meeting-audio-stream-start" in audit and session_id in audit
        assert handle.split("-", 1)[1] not in audit

        # 2. Revoking the handle ends a running capture from the host's side.
        session_id, handle = open_handle()
        with subprocess.Popen([cpt, "meeting-audio", "stream", "pilot", "--session", handle],
                              cwd=compartment, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as active:
            assert len(active.stdout.read(1280)) == 1280
            # Stop draining: the backend stays up against the backpressure until revoked.
            terminal([cpt, "handle", "revoke", session_id], compartment, env)
            assert active.wait(timeout=5) != 0
            assert b"session is closed, revoked or expired" in active.stderr.read()
        assert not subprocess.run([cpt, "handle", "check", handle], cwd=compartment,
                                  env=env, capture_output=True).returncode == 0

        return {"transcription": transcript.stdout.strip()[:80],
                "captured_seconds": len(pcm) / (16000 * 2 * 2),
                "revocation": "mid-stream capture stopped by the host",
                "audit": "stream start/end carry the session id, never the secret"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("--model", type=Path, required=True, help="whisper.cpp ggml model")
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    args = parser.parse_args()
    print(json.dumps(pilot(args.bin_dir.resolve(), args.model.resolve(),
                           Path(args.ffmpeg).resolve()), indent=2, ensure_ascii=False))
