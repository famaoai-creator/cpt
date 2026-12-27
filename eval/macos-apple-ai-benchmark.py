"""Small on-device Japanese evaluation, synthetic inputs only. No microphone or network."""
import io
import json
import statistics
import subprocess
import tempfile
import threading
import time
import wave
from pathlib import Path

binary = Path(__file__).resolve().parents[1] / "target/cpt-apple-ai"
notes = [
    "新しい端末を注文する", "解約手続きの方法", "京都の観光案内",
    "売掛金の未回収一覧", "前回の定例会議の合意事項", "パスワード再設定の手順",
    "旅費の精算には領収書が必要です。", "次の会議は明日の午後3時です。",
]
cases = [
    ("契約をやめたい", 1), ("お金が振り込まれていない", 3), ("前回決めたこと", 4),
    ("ログイン情報を忘れた", 5), ("出張費を請求したい", 6), ("京都で見物できる場所", 2),
    ("新しい端末が欲しい", 0), ("次の会議はいつですか？", 7),
]


def run(mode, data):
    start = time.monotonic()
    result = subprocess.run([binary, mode], input=data, capture_output=True, timeout=65)
    elapsed = time.monotonic() - start
    if result.returncode:
        raise RuntimeError(mode, result.stderr.decode())
    return json.loads(result.stdout), elapsed


def ranking(notes, cases):
    for mode in ("search", "rerank"):
        ranks, times = [], []
        for query, expected in cases:
            result, elapsed = run(mode, "\n".join([query, *notes]).encode())
            ids = [item["id"] for item in result["matches"]]
            assert sorted(ids) == list(range(len(notes)))
            ranks.append(ids.index(expected) + 1)
            times.append(elapsed)
        print(mode, ranks, "top1", ranks.count(1), "top3", sum(r <= 3 for r in ranks),
              "median ms", round(statistics.median(times) * 1000))


def questions():
    for query, expected in cases:
        answer, elapsed = run("ask", "\n".join([query, *notes]).encode())
        print("ask", round(elapsed * 1000), "ms", answer, "expected retrieved", expected in answer["retrieved"])


def replay(mode, data, realtime=False):
    start = time.monotonic()
    ended = []
    with subprocess.Popen([binary, mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as proc:
        def send():
            try:
                for offset in range(0, len(data), 3200):
                    if realtime:
                        time.sleep(max(0, start + min(offset + 3200, len(data)) / 32000 - time.monotonic()))
                    proc.stdin.write(data[offset:offset + 3200])
                    proc.stdin.flush()
            finally:
                ended.append(time.monotonic() - start)
                proc.stdin.close()

        thread = threading.Thread(target=send)
        thread.start()
        results = [(time.monotonic() - start, json.loads(line)) for line in proc.stdout]
        thread.join(timeout=60)
        assert not thread.is_alive()
        assert proc.wait(timeout=60) == 0, proc.stderr.read()
    assert results and results[-1][1]["final"]
    print(mode, "first/last ms", round(results[0][0] * 1000), round(results[-1][0] * 1000),
          "frames", len(results), "final", [r["text"] for _, r in results if r["final"]])
    return results, ended[0]


def media():
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "speech.wav"
        subprocess.run(["say", "-v", "Kyoko", "-o", path, "--file-format=WAVE", "--data-format=LEI16@16000",
                        "明日の会議は午後三時です。資料を準備してください。"], check=True, timeout=20)
        with wave.open(io.BytesIO(path.read_bytes())) as audio:
            assert (audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) == (16000, 1, 2)
            pcm = audio.readframes(audio.getnframes())
    print("audio ms", len(pcm) / 32)
    speech, eof = replay("listen", pcm, True)
    transcript = "".join(r["text"] for _, r in speech if r["final"])
    print("before EOF", speech[0][0] < eof, "EOF ms", round(eof * 1000),
          "normalized match", transcript.replace(" ", "").replace("3", "三") ==
          "明日の会議は午後三時です。資料を準備してください。")
    assert speech[0][0] < eof and not speech[0][1]["final"]
    result, elapsed = run("sound", pcm)
    print("sound", result, round(elapsed * 1000), "ms")
    assert any(w["name"] == "speech" for w in result["windows"])
    qr = subprocess.run(["swift", "-e", """
import Foundation
import CoreImage
import AppKit
let filter = CIFilter(name: "CIQRCodeGenerator")!
filter.setValue(Data("CPT-test".utf8), forKey: "inputMessage")
let image = filter.outputImage!.transformed(by: .init(scaleX: 12, y: 12))
let bitmap = NSBitmapImageRep(ciImage: image)
FileHandle.standardOutput.write(bitmap.representation(using: .png, properties: [:])!)
"""], capture_output=True, check=True, timeout=30).stdout
    result, elapsed = run("inspect", qr)
    print("inspect", result, round(elapsed * 1000), "ms")
    assert any("qr" in s.lower() for s in result["barcodes"])


if __name__ == "__main__":
    ranking(notes, cases)
    print("Additional set with more notes than the reranking window")
    ranking([
        "健康診断は来月の第二水曜日に行います。", "社内ネットワークの障害復旧情報",
        "在宅勤務は週二回まで認められます。", "有給休暇の申請は勤怠システムから行います。",
        "貸与されたパソコンの返却窓口", "本社へのアクセスと最寄り駅",
        "新入社員向け研修の日程", "社外秘の書類は鍵付きの棚で保管します。",
        "従業員食堂は正午に営業を開始します。", "会議室は予約ページで空き状況を確認できます。",
        "製品の返品と返金の条件", "年末年始の営業日のお知らせ",
    ], [
        ("冬休み中に会社が開いている日", 11), ("昼食は何時から買えますか", 8),
        ("自宅で仕事をしていい日数", 2), ("会社に電車で行く方法", 5),
        ("購入した商品を送り返したい", 10), ("入社したばかりの人の勉強会", 6),
        ("社内の通信がつながらない", 1), ("休みを取りたい", 3),
        ("借りていたPCをどこに戻せばいいですか", 4), ("打ち合わせに使える部屋を探す", 9),
        ("身体検査はいつですか", 0), ("機密文書をどこにしまうか", 7),
    ])
    questions()
    replay("stream", "東京の観光名所を3つ挙げてください。".encode())
    media()
