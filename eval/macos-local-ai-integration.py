"""Exercise portable dispatch and the real Voice host on synthetic audio."""
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import wave

from local_ai_fixture import red_square

target = Path(__file__).resolve().parents[1] / "target"
client = target / "debug/cpt-local-ai"
worker = target / "cpt-apple-ai"


def run(args, data=b"", env=None, fail=False):
    proc = subprocess.run(args, input=data, capture_output=True, timeout=75, env=env)
    assert (proc.returncode != 0) == fail, (args[:2], proc.stderr[:500])
    return proc.stdout


def request(op, data):
    rows = [json.loads(line) for line in run([client, op, "ja", worker], data).splitlines()]
    assert rows and all(r["schema"] == "cpt.ai-result/1" and r["operation"] == op for r in rows)
    print(op, len(rows), "rows")
    return [r["result"] for r in rows]


caps = json.loads(run([client, "capabilities", "ja", worker]))["capabilities"]
print(caps)
query = json.dumps({"query": "次の会議はいつですか？", "documents": [
    {"id": "team/a:1", "text": "会議予定\n明日の午後3時です。"},
    {"id": "other", "text": "旅費精算には領収書が必要です。"}]}, ensure_ascii=False).encode()
for op in ("search", "rerank"):
    assert request(op, query)[0]["matches"][0]["id"] == "team/a:1"
assert "team/a:1" in request("ask", query)[0]["retrieved"]
assert len(request("embed", "会議".encode())[0]["vector"]) > 0
assert request("describe", red_square(128))[0]["text"]
assert "labels" in request("inspect", red_square(128))[0]
assert request("stream", "東京の名所は？".encode())[-1]["final"]
for op in ("generate", "summarize", "entities"):
    request(op, "田中太郎は東京都で働いています。".encode())
data = json.dumps({"text": json.dumps({"excerpts": [{"id": 14, "text": "田中さんが金曜日までに見積書を送ります。"}]})}).encode()
reply = json.loads(run([client, "cpt.meeting-summary/1", "auto", "ja", worker], data))
assert reply["schema"] == "cpt.meeting-summary/1" and reply["items"][0]["id"] == 14
reason = json.loads(run([worker, "cpt.voice-reason/1", "system", "ja"],
                        json.dumps({"text": "日本の首都は？"}).encode()))
assert reason["schema"] == "cpt.voice-reply/1" and reason["text"]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    wav = root / "speech.wav"
    run(["say", "-v", "Kyoko", "-o", wav, "--file-format=WAVE", "--data-format=LEI16@16000",
         "明日の会議は午後三時です。資料を準備してください。"])
    with wave.open(io.BytesIO(wav.read_bytes())) as source:
        pcm = source.readframes(source.getnframes())
    with wave.open(str(wav), "wb") as out:
        out.setparams((1, 2, 16000, 0, "NONE", ""))
        out.writeframes(pcm)
    assert request("sound", pcm)[0]["windows"]
    captions = request("listen", pcm)
    assert captions[-1] == {"end": True} and captions[-2]["final"]
    long_pcm = pcm + bytes(27 * 32000) + pcm
    extended = request("listen", long_pcm)
    assert extended[-1] == {"end": True} and any(row.get("endMs", 0) > 30000 for row in extended)
    cfg = root / "config"
    (cfg / "ext").mkdir(parents=True)
    (cfg / "ext/voice.toml").write_text(f'''folder = {json.dumps(str(root))}
[providers.local]
adapter = "command"
command = {json.dumps(str(worker))}
model = "speech"
language = "ja"
[streams.local]
command = {json.dumps(str(worker))}
model = "speech"
language = "ja"
modes = ["duplex"]
await_ready = true
''')
    env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(cfg), CPT_STATE_DIR=str(root / "state"))
    voice = [target / "debug/cpt-voice", "--settings", target / "debug/cpt"]
    transcript = json.loads(run(voice + ["transcribe-utterance", "local"], wav.read_bytes(), env))
    print("Voice STT", transcript)
    replay = json.loads(run(voice + ["replay-duplex", "speech.wav", "local"], env=env))
    print("Voice captions", replay["captions"])
    assert "会議" in "".join(item["text"] for item in replay["captions"])
    framed = [worker, "cpt.voice-stream/1", "session", "duplex", "speech", "ja", ""]
    for invalid in [b"", struct.pack("<BIQQh", 1, 18, 2, 0, 1), struct.pack("<BI",2,14)+b'{"type":"end"}x']:
        run(framed, invalid, fail=True)
    prompt = root / "in.txt"
    prompt.write_text("Green apple")
    manifest = root / "image.json"
    manifest.write_bytes(run(["python3", "-B", target.parent / "adapters/apple-intelligence/image-manifest.py"]))
    checked = json.loads(run([target / "debug/cpt", "ext", "generation", "check", manifest], env=env))
    assert checked["network"] is False and checked["capability"] == "image"
    image = root / "out.png"
    args = [worker, "image-file", prompt, image]
    if caps["illustrate"] == "available":
        run(args)
        assert image.read_bytes().startswith(b"\x89PNG")
    else:
        run(args, fail=True)
        assert not image.exists()
    image.write_bytes(b"keep")
    run(args, fail=True)
    assert image.read_bytes() == b"keep"
print("local AI integrations passed")
