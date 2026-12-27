"""Offline protocol checks. Pass --live to exercise the installed system model."""
import json
import os
import struct
import subprocess
import sys
import zlib
from pathlib import Path

binary = Path(__file__).resolve().parents[1] / "target/cpt-apple-ai"
worker = ["cpt.meeting-summary/1", "system", "ja"]


def call(args, data=b"", reject=False):
    keys = "PATH HOME USER LOGNAME LANG LC_ALL LC_CTYPE LC_MESSAGES TMPDIR TZ".split()
    env = {key: os.environ[key] for key in keys if key in os.environ} if args == worker else None
    result = subprocess.run([binary, *args], input=data, capture_output=True, timeout=65, env=env)
    if reject:
        assert b"PRIVATE" not in result.stdout + result.stderr
        if args == worker:
            assert result.returncode == 1 and json.loads(result.stdout)["type"] == "error"
        else:
            assert result.returncode == 2 and not result.stdout
            assert json.loads(result.stderr)["kind"] == "usage"
        return
    assert result.returncode == 0, (args, result.stderr)
    assert len(result.stdout) <= 32768
    return json.loads(result.stdout)


def request(excerpts):
    return json.dumps({"text": json.dumps({"excerpts": excerpts}, ensure_ascii=False)}).encode()


def red_square(side):
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    header = struct.pack(">IIBBBBB", side, 128, 8, 2, 0, 0, 0)
    pixels = (b"\0" + b"\xff\0\0" * side) * 128
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))


for args, data in [
    ([], b""), (["generate", "PRIVATE"], b""), (["generate"], b"PRIVATE\x00"),
    (["generate"], b"X" * 32769), (["summarize"], b"  "), (["extract"], b"a\n" * 9),
    (["extract"], b"x" * 513), (["describe"], b"PRIVATE"), (["describe"], red_square(4097)),
    (["ask"], b"\nPRIVATE\nanswer"), (["search"], b"\nPRIVATE\nanswer"),
    (["ask"], b"PRIVATE"), (["search"], b"x\n" * 34), (["rerank"], b"Q\n" + b"x" * 513),
    (["entities"], b"x" * 4097), (["illustrate"], b"x" * 513), (["inspect"], b"PRIVATE"),
    (["stream"], b"\xff"), (["sound"], b"x"),
    (worker, b"PRIVATE"), (worker, request([])), (worker, request([{"id": -1, "text": "PRIVATE"}])),
    (worker, request([{"id": 1, "text": "PRIVATE"}] * 2)),
]:
    call(args, data, reject=True)
print("Invalid inputs rejected")

if "--live" in sys.argv:
    status = call(["doctor"])
    print(status)
    assert status["schema"] == "cpt.apple-ai-status/1" and status["model"] == "available"
    for args, data in [(["generate"], "日本の首都を一言で答えて。".encode()),
                       (["summarize"], "来週の会議は延期されました。日程は未定です。".encode()),
                       (["describe"], red_square(128))]:
        if args == ["describe"] and not status["vision"]:
            print("SKIP vision unavailable")
            continue
        reply = call(args, data)
        print(reply)
        assert reply["schema"] == "cpt.apple-ai-text/1" and reply["text"].strip()
    sample = "田中さんが金曜日までに見積書を送ります。"
    for args, data, index in [(["extract"], sample.encode(), 0),
                              (worker, request([{"id": 18, "text": sample}]), 18)]:
        reply = call(args, data)
        print(reply)
        assert reply["schema"] == worker[0] and reply["items"]
        for row in reply["items"]:
            assert row["kind"] == "action" and row["id"] == index and row["quote"] == sample
            assert all(row.get(key, "") in sample for key in ("assignee", "due"))
    lines = ["発売日は4月1日に決定しました。", sample, "会場はまだ未定です。"]
    items = call(["extract"], "\n".join(lines).encode())["items"]
    assert sorted((row["id"], row["kind"]) for row in items) == [
        (0, "decision"), (1, "action"), (2, "open_question")]
    assert all(row["quote"] == lines[row["id"]] for row in items)
    assert call(["extract"], "おはようございます。".encode())["items"] == []
    for lang, sample, expected in [
        ("ja", "田中太郎は東京都で株式会社青空に入社しました。", ("田中太郎", "東京都", "株式会社青空")),
        ("en", "Apple opened an office in London with Tim Cook.", ("Tim Cook", "London", "Apple")),
    ]:
        names = call(["entities", lang], sample.encode())
        print(names)
        for key, name in zip(("people", "places", "organizations"), expected):
            assert name in names[key]
            assert all(value in sample for value in names[key])
    if status["speechInstalled"]:
        call(["listen"], b"x", reject=True)
    call(["sound"], bytes(960002), reject=True)
    prompt = "次の会議はいつですか？\n明日の会議は午後3時です。\n予算は100万円です。".encode()
    for mode in ["search", "rerank"]:
        result = call([mode], prompt)
        assert result["reranked"] == (mode == "rerank")
        assert [r["id"] for r in result["matches"]] == [0, 1]
    answer = call(["ask"], prompt)
    print(answer)
    assert 0 in answer["retrieved"] and answer["text"].strip()
