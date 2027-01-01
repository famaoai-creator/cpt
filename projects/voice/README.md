# CPT Voice

会議録音のマイク音声（左）と再生音（右）を別々に文字起こしする Rust プログラムです。[Playground の会議音声収集](../playground/README.md) と同じ 16 kHz ステレオ PCM16 WAV を入力とし、元の録音と同じ時間軸のトラック別 JSON を標準出力に返します。

## 設定と実行

運用者が CPT の設定ディレクトリの `ext/voice.toml` に、処理を許可した録音フォルダーとプロバイダーを設定します。コマンドで選んだプロバイダーを両トラックに適用します。

```toml
folder = "/absolute/path/to/meeting-recordings"

[providers.local]
adapter = "whisper-cpp"
command = "/absolute/path/to/whisper-cli"
model = "whisper-small"
weights = "/absolute/path/to/ggml-small.bin"
language = "ja"
timeout_seconds = 600

[providers.other]
adapter = "command"
command = "/absolute/path/to/stt-worker"
model = "provider-model-id"
language = "ja"
```

```sh
cargo build --locked -p cpt -p cpt-voice
target/debug/cpt-voice --settings "$PWD/target/debug/cpt" transcribe-meeting meeting.wav local
python3 eval/voice-pilot.py
```

ワーカー（`command`）は、`PATH`、`HOME`、`USER`、ロケール（`LANG`、`LC_*`）、`TMPDIR`、`TZ` だけの環境で動きます。ほかに要る変数（クラウドの API キーなど）は、そのプロバイダーやストリームの設定に `env = ["名前"]` と書きます（16個まで）。

`whisper-cpp` では `weights` を差し替えてモデルを変更します。`command` は運用者が信頼するローカル実行ファイルです。設定で選んだワーカーは運用者権限で動きます。外部のモデルへ音声を送る場合は、送信先をイベントとラベルの両方で許可します（[外部モデルの送信先](#外部モデルの送信先)）。

会議の語彙をヒントとして与える場合は、`whisper-cpp` のプロバイダー設定に `initial_prompt` を指定できます。会議記録、段階型対話、段階型通訳の認識に適用します。人名や用語を指定した場合も、文字起こし結果は該当する音声と照合できます。

文字起こし（`<イベント>-<開始>-transcript.*`）は、`cpt-voice --settings <cpt> transcripts-expire <日数>` で、その日数より前に書いたものを消します。文字起こしの途中の回が持っているロック（`.lock`）は消しません。Playground の `meeting-tick` は、`media.toml` に `keep_days` があると、録音（`cpt capture-audio expire`）と一緒にこれを毎回呼びます（`cpt.meeting-transcripts-expired/1`）。

会議ごとの語彙は、`transcribe-meeting` と `transcribe-event` に `--prompt-file <名前>.txt` で渡します。ファイルは Voice の `folder` の中の `.txt`（名前だけ。`..` やフォルダは断ります）です。空白をまとめ、先頭から1024バイトまで（文字の途中では切りません）を、プロバイダーの `initial_prompt` の後ろに足して whisper.cpp の `--prompt` にします（全体で4096バイトまで）。Whisper はプロンプトの後ろの数百トークンしか読まず、長すぎると語を聞く代わりに繰り返すため、上限を設けています。`whisper-cpp` 以外のプロバイダー（ワーカー契約）では断ります。議事録キットの `meeting-hint.py` が、コンパートメントの `cpt.glossary/1` と会議の資料からこのファイルを作ります（`kits/meeting-minutes/README.md`）。

```sh
python3 <config>/kits/meeting-minutes/bin/meeting-hint.py --glossary glossary.json \
  --materials <c>/inbox/materials/<イベント>--materials.json --out "$VOICE_FOLDER/hint-<イベント>.txt"
cpt-voice --settings "$CPT" transcribe-event <イベント> local --prompt-file hint-<イベント>.txt
```

## 短い指示の文字起こし（コンソールの「押して話す」）

```sh
cpt-voice --settings "$CPT" transcribe-utterance local < instruction.wav
```

標準入力の 16 kHz モノラル PCM16 WAV（60秒まで）を、`voice.toml` のプロバイダーで文字起こしし、`cpt.voice-utterance/1`（`text`、プロバイダー・モデル・言語、長さ、標本の SHA-256）を返します。音声は権限 700 の一時フォルダーに置き、終わると消します。音声そのものは返しも残しもしません。会議と同じプロバイダー設定を使うので、コンソールに別の文字起こしの設定はありません。コンソールで使う設定は [projects/console/README.md](../console/README.md) の「声で入力する」にあります。

## 設定の検査（コンソールのフォーム）

`cpt-voice check-settings` は、標準入力の `cpt.settings-check-request/1` の `settings`（`voice.toml` の新しい値）を、各コマンドが読むときと同じに確かめ、`cpt.settings-check/1` を返します（`folder` は絶対パス、`meeting_trim_padding_ms` は 0〜2000、プロバイダーごとに `command`・`model`・`language`、whisper-cpp なら `weights`、`timeout_seconds` は 1〜3600、段階型対話と通訳の STT 参照・推論/TTS ワーカー・VAD・窓・タイムアウトなど）。何も動かさず、何も読み書きしません。コンソールの `[[form]]` の `check` に登録すると、フォームの保存の前に尋ねられます（[projects/console/README.md](../console/README.md)）。

## ワーカー契約

`command` の引数は順に `cpt.voice-transcribe/1`、モデル ID、言語、トラック名（`microphone` または `playback`）、一時モノラル WAV の絶対パスです。ワーカーは成功時に標準出力へ JSON オブジェクトを一つ返します。

```json
{
  "schema": "cpt.voice-transcript/1",
  "segments": [{"start_ms": 120, "end_ms": 950, "text": "おはようございます"}]
}
```

時刻は録音先頭からのミリ秒です。区間はトラック内で時刻順、重複なしとし、発話がなければ空配列を返します。成功した両トラックだけを `cpt.meeting-transcript/1` にまとめ、設定上のプロバイダー名・モデル名・言語、ステレオ PCM の SHA-256、元の録音の長さを添えます。ワーカー失敗・タイムアウト・範囲外の時刻がある場合は全体を失敗として返します。

## 複数区間の会議記録

`transcribe-timeline` は録音フォルダー相対の JSON とプロバイダー名を受け取ります。

```json
{
  "schema": "cpt.voice-timeline/1",
  "vad_peak": 100,
  "captures": [
    {"start_ms": 0, "wav": "first.wav"},
    {"start_ms": 300000, "wav": "second.wav"}
  ]
}
```

PCM16 のピーク値を20ミリ秒ごとに測定し、設定値以上の区間を `activity` に記録します。200ミリ秒以下の無音を挟む活動区間は結合します。活動のないトラックは STT を省略します。既定では活動のあるトラック全体を STT に渡します。`ext/voice.toml` のトップレベルで `meeting_trim_padding_ms = 300` のように指定すると、最初と最後の活動の外側を指定ミリ秒だけ残して切り詰め、文字起こし時刻を元の録音に戻します。指定範囲は0〜2000ミリ秒です。`transcribe-timeline`、`transcribe-event`、`meeting-memo` に適用されます。ピーク値は発話の目安であり、環境音にも反応します。

収録区間は時刻順で重複なし、最大256区間・会議開始から2時間以内です。出力の `cpt.meeting-timeline/1` では各収録の開始時刻と原本PCMのハッシュを保持し、文字起こし・活動区間の時刻を会議開始基準にそろえます。欠測区間は収録間の時間差として残ります。

### 終了した録音イベントの文字起こし

`cpt-voice --settings "$CPT" transcribe-event <event-id> <provider>` は、終了した録音イベントの監査記録を照合します。録音ディレクトリが Voice の `folder` と一致し、監査上のハッシュと一致する WAV を、会議開始からの収録要求時刻に沿って文字起こしします。従来の WAV に時刻が記録されていない場合は収録枠の開始時刻を使います。cpt の `tracks = "split"` で区間がトラックごとのモノラル WAV（証拠の `track = "mic" | "loopback"`）なら、同じ枠の2つのファイルを1つの区間として、それぞれのハッシュを確かめてからトラックごとに文字起こしします（`source_wav` はマイク、`source_loopback_wav` は再生音のファイル。`source_pcm_sha256` はステレオで録った場合と同じ値です）。片方のトラックしか無い枠は文字起こしせず、欠測区間に入ります。`cpt capture-audio done` で早く終わった会議は、その時点で `ended` になるので、予定の終わりを待たずに文字起こしできます。

結果の `meeting_evidence` に、録音の欠測枠と画像を含む保存済み証拠の照合結果を残します。`unrecorded_audio_ranges_ms` には、会議開始を0とした録音のない概算区間を `[開始, 終了]` の対で返します。収録要求時刻を基準にするため、デバイスの起動遅延とハードウェアクロックの差は含みません。VAD のしきい値は Voice の `meeting_vad_peak` で指定できます。既定値は120です。

### 録音しながらの文字起こし（`transcribe-progress`）

`cpt-voice --settings "$CPT" transcribe-progress <event-id> <provider> [--prompt-file <txt>] [--window <開始> <終了>]` は、録音中の会議でも、cpt が監査ログで確かめた閉じた区間（`verified`）を文字起こしし、会議ごとの文字起こしに足します。証拠は `cpt capture-audio evidence` が答えたもの（会議の許可か、規則の録音が始まった常設の許可で cpt が認めたもの）だけを読み、録音ディレクトリが Voice の `folder` と一致し、`--window` を付けたときはその回の開始・終了と一致しなければ断ります（`meeting-memo` と同じ）。会議の終わりは待ちません。

```toml
[meeting_transcript]
utc_offset_minutes = 540        # 行の時刻（その日の時刻）の UTC からのずれ。日本は540
languages = ["ja", "en"]        # 省略時はプロバイダーの language だけ
```

- **一度だけ**：区間はハッシュ（ステレオはその WAV、トラック別は `<マイク>+<再生音>`）で覚え、言語ごとに一度だけ文字起こしします。記録 `<イベント>-<開始>-transcript.json`（`cpt.meeting-transcript-progress-state/1`）は区間ごとに書き足し、途中で止まっても（失敗、クラッシュ）、もう一度実行すれば残りから続けます。同じ会議を2つ同時に処理しないよう、`<イベント>-<開始>-transcript.lock` をロックします（使用中なら `busy`。ロックはプロセスが終われば OS が外します）。ロックを取った後、そのファイルがまだ `.lock` の名前で置かれているかを確かめます。`transcripts-expire` が開いた後に消したファイルなら `busy` にし、expire の側も、名前が別のファイルに変わっていれば消しません（[モデル検査](../../docs/formal/README.md) の M1）。
- **ファイル**（Voice の `folder`、録音と同じ場所）：言語ごとに原本 `<イベント>-<開始>-transcript.<言語>.md` と整形版 `….<言語>.clean.md`。原本は1発言1行の `[HH:MM:SS] mic: …`（その日の時刻。区間の収録要求時刻に発言の位置を足したもの）で、トラックは `mic`（マイク、左）と `loopback`（再生音、右）です。区間ごとに `<!-- segment HH:MM:SS sha256:… -->` の行が付きます。原本は記録から作り直すだけで、整形の結果で書き換えることはありません。
- **英語**：2つ目の言語は `en` だけで、`whisper-cpp` のプロバイダーに限ります。Whisper は英語へしか訳さないため、元の言語の音声を `-l <元の言語> -tr` で訳したもの（英語の文字起こしではなく英訳）です。`--prompt-file` のヒント（用語集の表記）は元の言語の文字起こしにだけ渡し、訳には渡しません（訳文に日本語の語を引き込まないため）。
- **整形版**：原本の行から機械的に作ります。消すのは、句読点で区切られた句がまるごと言いよどみのもの（えー、えーと、えっと、あのー、まあ、なんか、うーん、んー、あー など。英語の um、uh、erm、hmm は語ごと、you know は句がまるごとのとき）、続けて繰り返した同じ句（「はい、はい、はい」は「はい」）、2文字以上の同じ語を3回以上続けたもの（「はいはいはい」は「はい」。「いろいろ」は残す）、英語の同じ語の3回以上の繰り返し、同じトラックで3行以上続いた同じ行（2行目から）、無音で Whisper が書く定型文（「ご視聴ありがとうございました」など）と、括弧だけの行（`[音楽]`）です。「はい、承知しました」や1つだけの「はい」（返事）は残し、「あの件」のように句の一部のものは消しません。コンパートメントの `cpt.glossary/1` と `cpt.minutes-format/1` の定義に `fillers = ["…"]` を書くと、既定の一覧に足します（`cpt def list` / `show` で読みます。1語32文字まで、合わせて256まで）。
- 結果は `cpt.meeting-transcript-progress/1`（`added`：今回足した区間×言語の数、`complete`：会議が終わり、閉じた区間をすべての言語で文字起こしした、`files`：言語ごとのファイル名と SHA-256）。

`cpt-meeting` と Playground の `meeting-tick` が、録音のたびに呼びます。次の「ほかのプログラムに提供する」の形で呼ぶのが新しい道です。

### ほかのプログラムに提供する（`provide`）

`cpt-meeting`・Playground・Console・Companion は、Voice の場所もプロバイダーも知らずに、約束の名前で頼めます（[ほかの拡張の機能を使う](../../docs/extending.md)）。`ext/voice.toml` に、提供するものを書きます。

```toml
[cpt]
scopes = ["company-a"]

[cpt.provides."cpt.meeting-transcribe/1"]
command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "provide", "local"]   # 最後の local がプロバイダー
sha256 = "…"                    # shasum -a 256 /opt/cpt/cpt-voice

[cpt.provides."cpt.meeting-transcripts-expire/1"]   # 保存期間（keep_days）で片付けさせるときだけ
command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "provide", "local"]
sha256 = "…"

[cpt.provides."cpt.voice-dictate/1"]                # Console・Companion の「押して話す」
command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "provide", "local"]
sha256 = "…"
```

- `cpt.meeting-transcribe/1` は `transcribe-progress` と同じ処理です。コンパートメント、イベント、その回の開始と終了、任意のヒント（`folder` の `.txt` の名前）を受け取り、cpt の証拠がどれか1つでも違えば断ります。
- `cpt.meeting-transcripts-expire/1` は `transcripts-expire` と同じ処理です。`folder` が、頼まれたコンパートメントの中でなければ断ります。
- `cpt.voice-dictate/1` は `transcribe-utterance` と同じ処理です。60秒までの WAV を base64 で受け取り、文字を返します。
- プロバイダーを替えるのも、Voice をビルドし直したときに `sha256` を直すのも、このファイルだけです。直したら `cpt ext accept` で受け入れます。
- 失敗は `cpt.error/1` で標準エラーに出し、cpt の `kind` をそのまま伝えます。

### 過去の記録を参照して会議メモを提出

過去の記録を探して読むプログラムを、`ext/voice.toml` で許します。提供する側の設定は [projects/knowledge](../knowledge/README.md) の「ほかのプログラムに提供する」にあります。

```toml
[cpt.uses.find-notes]
contract = "cpt.knowledge-find/1"
need = "optional"

[cpt.uses.read-note]
contract = "cpt.knowledge-read/1"
need = "optional"
```

会議メモには両方が要ります。使えないときはメモを作らず、理由を出します（過去の記録を見ていないメモを、見たものと取り違えないためです）。ほかのコマンドには影響しません。今までの書き方（トップレベルの `knowledge = "/absolute/path/to/cpt-knowledge"`）もそのまま使えますが、両方あるとエラーです。

```sh
cpt-voice --settings "$CPT" meeting-memo <event-id> <provider> '会議 日程'
```

同じコンパートメントの過去メモを最大3件、版のハッシュを照合して参照します。確認用の下書きには、今回の自動文字起こしを録音名・時刻・トラック付きで載せ、過去の記録と収録の欠測枠を別々に記載します。収録要求時刻があるイベントでは、録音のない概算区間も載せます。実行結果は `cpt.meeting-memo/1` で、`work` が提出済みの Work ID です。受理はレビュー後に行います。同一の内容で再実行すると同じ Work が返ります。

決定事項、担当・期限、未決事項の候補も抽出する場合は、Voice の同じ設定に以下を追加します。

```toml
[meeting_summary]
command = "/absolute/path/to/meeting-summary-worker"
model = "/absolute/path/to/local-mlx-checkpoint"
language = "ja"
```

ワーカーには `cpt.meeting-summary/1` とモデル・言語を引数で渡します。標準入力の `text` には今回の文字起こしの `excerpts`（`id` と `text`）が入ります。ワーカーは `schema` と `items` を持つ JSON を返します。各候補には `kind`（`decision`・`action`・`open_question`）、引用先の `id`、逐語引用 `quote` を指定し、担当と期限が明記されていれば `assignee` と `due` を引用の部分文字列で返します。Voice は引用、担当、期限を検証し、録音名・時刻・トラックを付けます。分類と文字起こしはレビュー対象です。検証に失敗した応答で Work は提出されません。

Apple Intelligence を使う場合は [端末内ワーカー](../../adapters/apple-intelligence/README.md) をビルドし、上の `command` に実行ファイルの絶対パス、`model` に `"system"` を指定します。

[OS 共通クライアント](../local-ai/README.md) で複数の信頼済みローカル候補から選ぶ場合は、同じテーブルを次のように設定します。モデル名 `auto`、言語 `ja` または `en`、候補は優先順に 1～4 件の絶対パスです。各バッチの本文を送る前に機能を照会します。

```toml
[meeting_summary]
command = "/absolute/path/to/target/debug/cpt-local-ai"
model = "auto"
language = "ja"
local_providers = ["/absolute/path/to/target/cpt-apple-ai"]
```

Apple ワーカーは単体の STT・推論と同じ `cpt.voice-transcribe/1`（モデル `speech` または `dictation`）、`cpt.voice-reason/1`（モデル `system`）にも対応します。既存ワーカー設定も有効です。確定字幕のみを受け取る場合は次のプロファイルを設定し、`replay-duplex` または `live-duplex` を使います。音声の再生はありません。デバイスの許可と入力制御は Voice が担当します。

```toml
[streams.apple-captions]
command = "/absolute/path/to/target/cpt-apple-ai"
model = "speech"
language = "ja"
modes = ["duplex"]
await_ready = true
```

[MLX アダプター](adapters/meeting-summary-mlx.py) を使う場合は、`mlx_lm` を利用できる Python 環境でこのファイルを実行するラッパーを `command` に指定します。モデルはローカルの既存ディレクトリを指定します。日本語の未決事項は「未定です」「回答待ちで、」など、状態を明示する表現から抽出します。言外の保留や文脈をまたぐ訂正は、元の文字起こしで確認します。

共有画面の文字を確認資料に含める場合は、収録設定で前面ウィンドウの撮影を許可し、Voice に OCR ワーカーを設定します。

```toml
[meeting_screen_ocr]
command = "/absolute/path/to/cpt-meeting-screen-vision"
language = "ja"
```

Voice は監査で照合できた会議ウィンドウの PNG だけを読み、渡すバイト列の SHA-256 を確認します。ワーカーには `cpt.meeting-screen-ocr/1 <language>` を引数に渡し、標準入力には PNG、標準出力には `{"schema":"cpt.meeting-screen-ocr/1","lines":[...]}` を使います。読み取った文字は録画枠と画像名を添え、発言に基づく決定候補とは別に記載します。OCR 設定が有効なときにワーカーが失敗した場合は、メモを提出せずにエラーを返します。

macOS では、端末内で Vision を使う [OCR アダプター](adapters/meeting-screen-vision.swift) を使えます。 [Apple のテキスト認識仕様](https://developer.apple.com/documentation/vision/recognizing-text-in-images)

```sh
swiftc projects/voice/adapters/meeting-screen-vision.swift -framework Vision -o target/cpt-meeting-screen-vision
```

## 双方向ストリームのリプレイ

`replay-cascade`、`replay-duplex`、`replay-translation` は、16 kHz モノラル PCM16 WAV を20ミリ秒ずつ実時間相当で読み、一つのワーカーと入出力を並行します。レポートに最初の音声到着時間、出力 PCM のハッシュ、字幕を記録します。

```toml
[streams.realtime]
command = "/absolute/path/to/voice-stream-worker"
model = "provider-model-id"
language = "ja"
target_language = "en"
modes = ["cascade", "duplex", "translation"]
```

```sh
target/debug/cpt-voice --settings "$PWD/target/debug/cpt" replay-translation input.wav realtime
python3 eval/voice-stream-pilot.py
```

ワーカー引数は `cpt.voice-stream/1`, セッション ID, モード（`cascade` / `duplex` / `translation`）, モデル ID, 入力言語, 出力言語（対話では空文字）です。標準入出力のパケットは、種別1バイト、本文長4バイト（LE）、本文の順です。

| 種別 | 本文 |
|---|---|
| 1 | 連番とストリーム開始からの時刻（各8バイト、LE、0開始、時刻は20ms刻み）、最大320サンプルの PCM16 LE |
| 2 | 最大8192バイトの UTF-8 JSON。両方向で `{"type":"end"}`、ワーカー出力では `{"type":"caption","seq":0,"text":"字幕"}` も使用可能。字幕連番は単調増加。 |

入力の end 後にワーカーは出力を確定し、end を送って正常終了します。終了イベントなしの切断、終了イベント後の追加データ、非ゼロ終了、連番の不整合は失敗になります。運用者が設定したローカル試験用ワーカーで検証しています。実デバイスと外部サービスでの確認は、これからです。

`--output result.wav` を加えると、受理した PCM を収録フォルダーに WAV として保存します。正常終了後に確定し、既存ファイルがあればエラーにします。

### 段階型ワーカーのターン制御

`cascade` のワーカー出力は、種別3の音声パケットを使います。本文は種別1の連番・時刻の後に応答 ID（8バイト LE）を置き、続けて PCM を送ります。種別2の制御イベントはすべて `id` に応答 ID を指定します。

| `type` | 動作 |
|---|---|
| `response_begin` | 新しい応答を開始。ID は正の整数で、セッション内で増加。 |
| `speech_candidate` | 出力を保留。応答あたり最大25フレーム（500ミリ秒）。 |
| `speech_decision` | `verdict: "resume"` で保留した音声を出力、`verdict: "cancel"` で応答を破棄。遅着した旧応答の音声も破棄。 |
| `response_end` | 応答を確定。保留中なら先に判定が必要。 |

`caption` に `response_id` を付けると、現在の応答に属する字幕だけをレポートに残します。取り消し済みの応答から遅れて届いた字幕は、音声と同様に破棄します。ID を省略した既存ワーカーの字幕は従来の連番で処理します。

先に受理した ID 付きの字幕には、応答終了後に `response_status` が付きます。`cancelled` は途中で取り消した応答、`completed` はワーカーが終了を通知した応答です。実際に出力した範囲は `response_timings` と保存 WAV で確認できます。

試験ワーカーが発話兆候と確定判定を発行します。実 STT・推論・TTS をつなぐ段階型ワーカーでは、これらのイベントを VAD と部分 STT に結びつけます。 相づちの認識中に次の発話が入った場合は、次の発話の判定が済むまで旧応答の保留を続けます。

## 半二重の STT → 推論 → TTS

`replay-half-duplex` はモノラル WAV の発話を簡易 VAD で切り出し、別々のワーカーに順番に渡します。STT プロファイルは会議のものを再利用できます。各発話は30秒以内、入力は10分・64発話以内です。レポートの `processing_ms` は区間切り出しから合成検証までの時間です。

```toml
[cascade.local]
stt = "local"
vad_peak = 100

[cascade.local.reasoning]
command = "/absolute/path/to/reasoning-worker"
model = "reasoning-model-id"

[cascade.local.tts]
command = "/absolute/path/to/tts-worker"
model = "voice-model-id"
```

```sh
target/debug/cpt-voice --settings "$PWD/target/debug/cpt" replay-half-duplex input.wav local --output answer.wav
python3 eval/voice-cascade-pilot.py
```

推論の引数は `cpt.voice-reason/1 <model> <language>`、TTS の引数は `cpt.voice-tts/1 <model> <language> <output-wav>` です。両方とも標準入力で `{"text":"…"}` を読みます。推論は `{"schema":"cpt.voice-reply/1","text":"…"}` を標準出力へ、TTS は16 kHz モノラル PCM16 WAV を指定先に出します。各ターンの合成音声を連結し、全ターンの成功後に WAV を確定します。終了時のレポートは `cpt.voice-cascade-report/1` で、プロファイル、言語、各段階のモデル、ターンごとの結果を残します。

`[cascade.<プロファイル>.reasoning]` に `history_turns = 4` を指定すると、推論リクエストに `"history": ["先の発話", "直前の発話"]` が加わります。古い順に並ぶ過去のユーザー発話で、現在の発話は `text` に入ります。0〜16ターンを指定でき、既定の0では `history` を送りません。履歴は合計32 KiBまでをセッション内のメモリに保持し、TTSには渡しません。ライブ対話で相づちや再生音として除外した発話は履歴に入りません。

Apple Silicon でローカル推論を使う場合は、`mlx-lm` が入った Python で [MLX 推論ワーカー](adapters/reason-mlx.py) を起動し、引数をそのまま渡す実行ファイルを推論の `command` に設定します。`model` にはローカルのチャットモデルディレクトリの絶対パスを指定します。

推論設定に `persistent = true` を加えると、セッションの開始時にモデルを一度だけ読み込みます。対応ワーカーは `cpt.voice-reason-stream/1 <model> <language>` で起動し、準備後に `{"type":"ready"}` を1行で返します。その後は既存の要求と応答をそれぞれ JSON 1行でやり取りし、入力が閉じたら終了します。既定では従来の `cpt.voice-reason/1` を使い、リクエストごとにプロセスを起動します。

TTS設定にも `persistent = true` を指定できます。対応ワーカーは `cpt.voice-tts-stream/1 <model> <language>` で起動し、準備後に `{"type":"ready"}` を1行で返します。その後は `{"text":"…","output":"/absolute/path.wav"}` を1行ずつ読み、指定先に従来と同じ16 kHzモノラルPCM16 WAVを書いてから `{"schema":"cpt.voice-tts-done/1"}` を1行で返します。入力が閉じたら終了します。これはプロセスとモデルの再利用であり、合成途中の音声ストリーミングではありません。既定では従来の `cpt.voice-tts/1` を使い、リクエストごとにプロセスを起動します。

持続ワーカーの起動上限は、推論、テキスト翻訳、TTSの各表に `startup_timeout_seconds` を指定して調整できます。既定は30秒、指定範囲は1〜300秒です。大きなモデルの読み込みで打ち切られる場合だけ増やしてください。

ローカルの段階型対話と通訳では、各ワーカーを並行して起動します。ストリームは、持続ワーカーの最長の起動上限に準備通知用の2秒を加えた時間と、ストリーム側の起動上限のうち長い方まで待ちます。収音の制限は変わりません。入力終了後も処理中と待機中の2件分の処理上限に終了処理用の10秒を加えた時間を確保し、音声や字幕などのパケットを受け取ると待ち時間を更新します。各発話や翻訳窓の処理上限は引き続き適用されます。

従来の1回契約でも、失敗時は応答の代わりに `{"type":"error","message":"…"}` を1行で返せます。持続ワーカーでは、準備または各応答の代わりに同じ行を返せます。Voice はそのメッセージをセッションの失敗理由として返します。制御文字を含まない1024バイト以内にしてください。

推論と音声合成を合わせた1応答の上限は `[cascade.<profile>]` の `response_timeout_seconds` で調整できます。既定は30秒、指定範囲は1〜300秒です。ローカルモデルの初回生成や長文応答で打ち切られる場合だけ増やしてください。上限を超えた応答はセッションの失敗になります。

### Irodori-TTS v5 Small（Apple Silicon）

[Irodori-TTS v5 Small の MLX 8-bit版](https://huggingface.co/mlx-community/Irodori-TTS-v5-Small-8bit) を、日本語の段階型対話と通訳のTTSに使えます。Python 3.11の仮想環境とモデルはチェックアウトの外に置けます。以下のリビジョンで導入を確認しています。

```sh
uv venv --python 3.11 /absolute/path/to/irodori-venv
uv pip install --python /absolute/path/to/irodori-venv/bin/python \
  'mlx-audio @ git+https://github.com/Blaizzy/mlx-audio.git@60d9b4a8707ce03233988fc9fd15f08107b8b669'
/absolute/path/to/irodori-venv/bin/hf download mlx-community/Irodori-TTS-v5-Small-8bit \
  --revision c8e0136652c970e9426f37dc6444bbfce0372f5e \
  --local-dir /absolute/path/to/irodori-tts-v5-small-8bit
```

次のラッパーを実行可能にし、`ext/voice.toml` の `command` にその絶対パスを指定します。声の説明と話し方を指定しない場合は、この例と同じ既定値を使います。応答ごとに声が変わるのを防ぐため、参照音声を使わない Rectified Flow モデルでは既定の声の説明を必ず付けます。参照音声を使う場合は、声の説明の代わりに `CPT_IRODORI_REF_AUDIO` へ既存音声ファイルの絶対パスを指定します。

```sh
#!/bin/sh
export CPT_IRODORI_VOICE_CAPTION='自然で明瞭な日本語の声。落ち着いた話し手。'
export CPT_IRODORI_STYLE_CAPTION='落ち着いた丁寧な話し方。一定のペースで、明瞭に語る。'
exec /absolute/path/to/irodori-venv/bin/python \
  /absolute/path/to/cpt/projects/voice/adapters/irodori-tts-mlx.py "$@"
```

```toml
[cascade.local.tts]
command = "/absolute/path/to/irodori-tts"
model = "/absolute/path/to/irodori-tts-v5-small-8bit"
persistent = true
```

`model` はダウンロード済みモデルディレクトリの絶対パスです。アダプターは `HF_HUB_OFFLINE` と `TRANSFORMERS_OFFLINE` を立て、同梱の `dacvae/` と `tokenizer/` だけを使います。`language` は `ja` に限ります。48 kHzの出力は16 kHzモノラルPCM16に変換し、30秒を超える音声と無音は失敗にします。参照音声は起動時に一度だけ符号化し、各ターンで再利用します。合成後には MLX の再利用バッファーを返し、待機中のメモリを抑えます（合成中のピークは数GiBです）。モデルの読み込みには数秒かかるため、`persistent = true` を指定してください。指定しない従来契約でも動きますが、リクエストごとの読み込み時間が応答に加わります。

ラッパーで `CPT_IRODORI_NUM_STEPS` に1〜100の整数を指定すると、Rectified Flow モデルの推論ステップ数を変えられます。小さくすると応答は速くなりますが音質が下がります。未指定時はチェックポイントの既定（v5 Small 8-bitでは40）です。MeanFlow（`-MF`）チェックポイントは声の説明を受け付けないため、このアダプターでは `CPT_IRODORI_REF_AUDIO` を必須にして声を固定します。

アダプターの仮想環境で `python eval/voice-irodori-pilot.py` を実行すると、モデルを読み込まずにPCM16変換後の無音判定を確認できます。

確認環境では、モデル準備が約3.5秒、短い応答の合成が1回3秒前後、2ターン目以降の待機中メモリが約2 GiBでした。合成時間はテキスト長とステップ数で増えます。最初の応答までの時間には推論モデルの時間も加わります。

### TLS を検査するプロキシの下でモデルを入れる

会社の端末などで通信の TLS をプロキシが検査している場合、`uv pip install`、`hf download`、GitHub からのダウンロードは証明書の検証エラーで止まります。macOS では、会社のルート証明書を含む CA バンドルをキーチェーンから書き出し、導入のコマンドにだけ渡します。

```sh
security find-certificate -a -p /Library/Keychains/System.keychain \
  /System/Library/Keychains/SystemRootCertificates.keychain > /absolute/path/to/ca-bundle.pem
SSL_CERT_FILE=/absolute/path/to/ca-bundle.pem REQUESTS_CA_BUNDLE=/absolute/path/to/ca-bundle.pem \
  /absolute/path/to/irodori-venv/bin/hf download …
```

Python 3.13 以降は証明書を厳しく検査するので、会社のルート証明書に key usage 拡張が無いと、このバンドルを渡しても `CA cert does not include key usage extension` で止まります。その場合は、上の Irodori の手順のように Python 3.11 の仮想環境で導入します（この端末では 3.11 で通り、3.15 では止まることを確かめました）。

導入した後のワーカーはモデルをローカルから読むので（Irodori のアダプターは `HF_HUB_OFFLINE` を立てます）、ラッパーにこの変数は要りません。初回の実行で追加のファイル（言語モデルや辞書）を自動で取りにいくワーカーは、導入のときに同じ変数を付けて先に入れておきます。取得に失敗しても警告だけで動き続け、別の声や既定の設定で合成するワーカーもあります。

### 日本語の読みを確かめる

日本語の TTS は、台本の書き方によって読みを誤ります。Kyberion の運用では、Kokoro の日本語 G2P で次の誤りを確認しました。

| 台本 | 誤った読み | 直し方の例 |
|---|---|---|
| 18件は | じゅうわっけん（「は」を取り違える） | 「18件で」のように言い換える |
| 月平均 | がつへいきん | 「1か月あたり」と書く |
| 3つ | さんつ | 「みっつ」とかなで書く |

人に聞かせる前に、台本を句読点で句に分け、すべての句の読みを確かめてください。エンジンに読み（G2P）だけを返す機能があれば、それを使うと速く確かめられます。

## デバイスからのライブ入力

`live-cascade`、`live-duplex`、`live-translation` は、WAV の代わりに CPT のイベント ID を受け取ります。ワーカーの `[streams.<profile>]` に `live = true` を追加し、CPT 側でイベントのストリームを許可して音源を選択します。登録コンパートメントから実行してください。 [CPT のイベント別収音](../playground/README.md#連続-pcm-の取得)

```sh
cpt-voice --settings /absolute/path/to/cpt live-duplex event-id realtime --output answer.wav
```

`[streams.<profile>]` に `input_track = "microphone"` または `input_track = "loopback"` を指定すると、登録した対応デバイスだけをモノラルで開き、20ミリ秒ずつワーカーに渡します。WASM ドライバーには単独収音を含むビルドが必要です。未指定時は CPAL ならマイクだけを開きます。外部入力では従来どおりステレオの左チャンネルを使います。収音が正常終了した場合に限りワーカーへ終了イベントを渡します。許可失効やデバイス障害はセッション失敗になり、途中の応答 WAV は確定しません。出力は `cpt.voice-stream-report/1` のレポートと任意の WAV です。

macOS と Windows の標準ビルドには [CPAL のライブ入出力](../playground/README.md#cpal-でのライブ入力) が含まれます。Linux では `--features cpal-alsa` を付けてビルドします。CPAL の入出力を両方使うライブ会話に FFmpeg と ffplay は不要です。

ライブは保存用の300秒区切りをまたいで、イベントの許可時間（最大12時間）内で継続します。収音は終了の `stream_tail_seconds` 秒前（既定2秒）に止まります。接続先サービスやワーカーの独自の制限は別途適用されます。端末では起動や収音の状態を標準エラーに表示します。リダイレクト時も `--status` で有効になります。ローカルの会話では認識、応答生成、合成の所要時間も表示します。発話内容は進捗表示に含めません。

- モデルを起動する前に、選択した入力が現在の登録と機器一覧に一致するか確認します。進捗表示では入力と再生の方式、収音と許可の残り時間を確認できます。収音終了の5分、1分、10秒前に予告します。起動時にすでに過ぎた予告は省きます。
- 入力が15秒間ずっとゼロなら、入力先やミュートの確認を促します。音声が戻ると再開を表示します。信号の有無だけで機器故障の判定はしません。
- ローカル会話の処理中に次の発話が重なった場合、待機音声を時系列で最大30秒分まとめます。追加で30秒を超える場合は最新の発話を優先して、それ以前の待機音声を破棄します。処理中の発話と待機中の発話は別に扱います。

応答時間、割り込み時間、字幕はそれぞれ最新4,096件までをレポートに残します。字幕はさらに受信パケット本文の合計4 MiB以内に収めます。各項目の総数は `history` の `total`、省略した件数は `omitted` で確認できます。すべての字幕を保存する用途ではこのレポートだけでは不足する場合があります。WAVの `output_clock` は100ミリ秒間隔から始め、最大8,192点に収まるように間隔を倍にして全期間をカバーします。最終的な間隔は `resolution_ms` です。

ライブコマンドに `--play` を付けると、応答 PCM を CPT の再生 seam へ送ります。イベントの `playback = true` が必要です。標準の [CPAL 再生](../playground/README.md#cpal-での連続再生) と、絶対パスで登録した `ffplay` に対応しています。CPAL は応答の間も出力を維持します。発話の兆候で新規フレームを保留し、割り込み確定時は旧応答の再生待ち音声を破棄します。再生中にデバイスのバックエンドが終了した場合や、CPT が再生許可を取り消した場合は、応答の生成待ちも中断してセッションを失敗として終了します。OS とデバイスに渡った音声の実停止時間は実機での計測対象です。

会話レポートの `played` は再生指定の有無を表します。CPAL が出力を開いた場合は `playback` に統計が入ります。統計がない場合は `null` です。

- `volume_percent` が 0 ならアプリ側で消音しています。
- `rendered_frames` は出力に渡したフレーム数、`nonzero_frames` はそのうち音量適用後、デバイス形式への変換前に値がゼロでなかった数です。どちらも出力側の `sample_rate` で数えます。実際に音が聞こえたかは別途確認が必要です。
- `resets` と `discarded_frames` はリセット回数と破棄したフレーム数です。`queue_empty_transitions` には通常の応答間の休止も含みます。

ライブでは `--play --output response.wav` を併用できます。再生経路に渡した応答 PCM を WAV に保存し、訳文の `source_window` から該当するサンプル範囲を確認できます。収音・生成・再生が正常終了した場合にだけ WAV が確定します。保存されるのは再生へ渡した PCM で、スピーカーから出た音をマイクで録ったものとは区別します。

### 外部モデルの送信先

運用者が信頼するストリームワーカーを外部モデルにつなぐ場合、`[streams.<profile>]` に `destination = "audio.example"` を指定します。同じ完全一致のホスト名を会議設定の該当イベントの `destinations` と、コンパートメントラベルの `allow` の両方に追加します。Voice は送信前に `begin-stream`（ライブ）または `begin-replay`（ファイル）で bounded invocation を開き、送信先を `CPT_VOICE_DESTINATION` として渡します。外部接続では、ワーカーの起動待ちから収音終了後の応答待ちまで、1つの監視プロセスに250ミリ秒おきに再照合を要求します。1秒以内に承認応答が届かなければ停止します。ワーカーの起動失敗や処理エラーでも `end-io` を試み、正常終了時は最終照合と終了処理に成功してから WAV を確定します。ライブでは開始時と同じ登録版・イベント許可枠・有効期限・invocation が必要です。`cpt capture-audio end-io <invocation>` で invocation が終わった場合や、許可が取り消された場合、枠が終了した場合はワーカーを停止し、途中の応答 WAV を確定しません。

ライブ収音に加え、下記の対象ファイルを許可したイベントでリプレイできます。送信先照合は CPT からワーカーへ音声を引き渡す条件です。ワーカーのネットワークプロセスは運用者権限で実行されるため、ワーカー側でも指定先に接続先を固定してください。

### OpenAI Realtime Translation アダプター

`cpt-voice-openai-translate` は、CPT の 16 kHz PCM と翻訳 WebSocket の 24 kHz PCM を双方向に変換し、訳音声と字幕を返します。音声はプロバイダーが設定を受理した後に送り、終了時は残りの訳出を受け取ってから閉じます。TLS の接続先は `api.openai.com` です。

```toml
[streams.openai-translate]
command = "/absolute/path/to/cpt-voice-openai-translate"
modes = ["translation"]
model = "gpt-realtime-translate"
language = "ja"
target_language = "en"
destination = "api.openai.com"
live = true
await_ready = true
env = ["OPENAI_API_KEY"]    # ワーカーに渡す環境変数
```

イベントの `destinations` とラベルの `allow` に `api.openai.com` が必要です。API キーは運用者の環境変数 `OPENAI_API_KEY` から読みます。ワーカーには、`PATH`、`HOME`、ロケール、`TMPDIR` などのほかは、設定の `env` に書いた変数だけを渡します（cpt の変数や、ほかの秘密は渡しません）。`env` を書かないと、キーが届かず `missing_credentials` になります。翻訳元言語はモデルが音声から判定します。PCM の変換は線形補間です。

API 仕様を再現した WebSocket で、設定・音声の送信・終了時の訳音声と字幕の回収を検証できます。 [Realtime Translation API](https://developers.openai.com/api/docs/guides/realtime-translation)

### GPT-Live の全二重対話

同じ OpenAI アダプターは `duplex` モードで GPT-Live のプライマリ WebSocket を使用します。モデルと応答言語はプロファイルで指定します。

```toml
[streams.openai-live]
command = "/absolute/path/to/cpt-voice-openai-translate"
env = ["OPENAI_API_KEY"]
modes = ["duplex"]
model = "gpt-live-1.1"
language = "ja"
destination = "api.openai.com"
live = true
await_ready = true
```

```sh
cpt-voice --settings /absolute/path/to/cpt live-duplex event-id openai-live --play
```

`session.started` を確認してから収音し、20ミリ秒単位で音声を送りながら応答を受信します。CPT が終了を要求した後は、プロバイダーが終了を確定するまで応答を回収します。モデルからクライアントへの処理委譲要求はエラーとして扱います。 [GPT-Live プライマリ WebSocket](https://developers.openai.com/api/reference/resources/live/primary-websocket)

### 内蔵の段階型ストリーミング

`cascade_profile` を指定すると、`replay-cascade` / `live-cascade` で、半二重リプレイと同じ STT・推論・TTS の設定を使います。

```toml
[streams.local-conversation]
cascade_profile = "local"
modes = ["cascade"]
language = "ja"
live = true
```

`live-cascade` と `replay-cascade` は、音声検知前の最大240ミリ秒を発話の先頭に加えます。`[cascade.<profile>]` の `pre_roll_ms` に0〜1000の20ミリ秒単位の値を指定できます。0で無効になります。待機中の音声はこの範囲だけメモリで保持し、無音だけでは発話を作りません。割り込みの相づちは STT の言語設定に合わせて日本語と英語で判定します。

マイク入力を20ミリ秒ずつ処理し、既定で500ミリ秒の無音で発話を区切ります。`[cascade.<profile>]` の `end_silence_ms`（100〜1500）で調整できます。1発話の STT 上限は `transcription_timeout_seconds`（既定6秒、1〜120）で調整できます。応答音声の送出は、発話の兆候があれば保留します。確定した STT が空、所定の相づち、または応答テキストの一部なら再開し、別の発話を認識したら旧応答を取り消して次の応答へ進みます。この判定はテキスト照合による簡易方式です。音響エコーキャンセルと、環境別の誤停止率や実再生の停止時間は別途計測します。

半二重リプレイ、段階型のストリーム対話、通訳では、`vad_peak` に代えて `vad_rms` を指定できます。20ミリ秒フレーム全体の RMS を PCM16 の振幅（1〜32768）で評価するため、短いクリックがピークしきい値を超える環境で比較できます。

段階型ストリームのレポートには `response_timings` と `interruption_timings` が含まれます。応答ごとに最後の音声検知フレームの終端（`input_end_sample`）、応答生成完了までの時間（`last_voice_to_response_ms`）、応答開始から最初の PCM までの時間、最初の有信号 PCM をホストが受け取った時刻（`first_signal_at_ms`）を記録します。`last_voice_to_signal_ms` は最後の検知フレームから最初の有信号 PCM までの概算です。割り込みでは候補から判定までと、再生使用時は停止要求をパイプに書くまでの時間を記録します。ヘッドセットやスピーカーで音が出る、または止まる時刻は、機材を含む別の計測値です。

`output_start_sample` から `output_end_sample` の手前までが、保存 WAV に含まれる応答の範囲です。`first_signal_sample` はその範囲における最初の有信号フレームの先頭で、範囲と同じく出力全体を基準とします。途中で取り消した場合は、その時点までに出力したサンプルを記録します。

### 同一音源での外部モデル比較

録音済みのテスト WAV をコンパートメントの `work/` 配下に置き、CPT の会議設定のイベントに時刻、送信先、対象ファイルを登録します。コンパートメントの `allow` にも接続先が必要です。Voice の録音フォルダーから見た相対パスをコマンドに指定します。

```toml
[[grants]]
event = "voice-benchmark"
start_unix = 1796560000
end_unix = 1796560300
destinations = ["api.openai.com"]
replay_files = ["work/voice/japanese.wav"]
```

```sh
cpt-voice --settings /absolute/path/to/cpt replay-duplex japanese.wav openai-live   --event voice-benchmark --output duplex.wav
cpt-voice --settings /absolute/path/to/cpt replay-translation japanese.wav openai-translate   --event voice-benchmark --output translated.wav
```

CPT は送信開始を監査に記録します。別のコンパートメントに属するファイルや許可リストにないファイルを拒否し、実行中も許可を定期確認します。イベントの時刻は上の例を置き換えてください。

### ローカルの日本語→英語ストリーミング通訳

`translation_profile` を指定すると、`replay-translation` / `live-translation` はローカルの Whisper 翻訳と TTS を使います。Whisper の重みは `[providers.<name>]` で、訳音声のモデルは TTS 設定で選びます。

```toml
[translation.local]
stt = "whisper-ja"
window_ms = 6000
window_extension_ms = 1500
vad_peak = 120

[translation.local.tts]
command = "/absolute/path/to/tts-worker"
model = "english-voice"

[streams.local-translate]
translation_profile = "local"
modes = ["translation"]
language = "ja"
target_language = "en"
live = true
```

音声窓（基準は1〜8秒、20ミリ秒単位）を翻訳し、次の窓の収音中にも訳音声と字幕を出します。完全に無音と判定した窓は処理を省略します。Whisper のローカル経路では英語出力を使用します。窓をまたぐ話の文脈は引き継がないため、固有名詞や途中で分割された発話は品質評価の対象です。

入力が翻訳窓の境界まで続く場合、`window_extension_ms` を指定すると、240ミリ秒の無音が続くか延長上限に達するまで待ちます。指定範囲は0〜4000ミリ秒の20ミリ秒刻みで、既定値は0です。発話を長く保てる分、最初の訳出が遅くなる場合があります。

短い発話を基準窓の終わりまで待たずに訳出する場合は、`early_commit_silence_ms = 500` を指定できます。発話を検知したあと、指定時間の無音が続いた時点で処理を始めます。設定範囲は300〜2000ミリ秒の20ミリ秒刻みです。省略時は基準窓の途中では確定しません。話し手が文の途中で間を置く場合は、その位置で分かれることがあります。

1窓の認識・翻訳・音声合成を合わせた上限は `processing_timeout_seconds` で調整できます。既定は12秒、指定範囲は1〜300秒です。ローカルの翻訳モデルや Irodori-TTS を使う構成で打ち切られる場合だけ増やしてください。

ローカル通訳の字幕には `source_window` が付きます。入力 PCM と出力 WAV の範囲は、どちらも16 kHz のサンプル番号で終了位置は範囲外です。`processing_ms` は入力窓の確定から訳音声の生成完了まで、`output_queue_ms` は生成完了から送出開始までの待ち時間です。`received_at_ms` はホストが字幕を受信した時刻で、スピーカーから音が出た時刻とは異なります。

ローカルワーカーの `source_window.stages` には最後に音声を検知したフレームの終了サンプル、認識、テキスト翻訳、音声合成の処理時間が入ります。Whisper の直接翻訳では、認識と翻訳を合わせた時間が `recognition_ms` に入り、`text_translation_ms` は空欄です。

翻訳テキストに別のモデルを使う場合は、`[translation.<profile>.translator]` に `command` と `model` を指定します。この経路では STT が認識した原文を翻訳ワーカーに渡し、訳文を TTS で読み上げます。ワーカーの引数は `cpt.voice-text-translate/1 <model> <source-language> <target-language>` です。標準入力で `{"text":"…"}` を読み、標準出力へ `{"schema":"cpt.voice-text-translation/1","text":"…"}` を返します。送信先を指定しないローカル用プロファイルで使用します。

モデルの初期化が重い翻訳ワーカーは、同じ設定に `persistent = true` を指定するとセッション中に再利用できます。引数の版名は `cpt.voice-text-translate-stream/1` になり、ワーカーは初期化後に `{"type":"ready"}` を1行で出力します。その後は同じリクエスト形式と結果形式で1行ずつ入出力し、標準入力の EOF で正常終了します。

Apple Silicon では、`mlx_lm` を利用できる Python で [ローカル MLX 翻訳ワーカー](adapters/translate-mlx.py) を起動できます。ローカルに用意した翻訳モデルの絶対パスを `model` に指定し、`persistent = true` を設定します。段階型で `include_source_text = true` を指定すると、翻訳モデルに渡した認識原文を字幕の `source_text` に記録します。既定では記録しません。2048バイトを超える原文は字幕から省略します。

名前や用語の読みを指定する場合、MLX 翻訳ワーカーのラッパーで `--glossary /absolute/path/glossary.json` を ABI 引数の前に渡せます。用語集は `{"鈴木先生":"Professor Suzuki","田中さん":"Tanaka"}` のように、認識原文の表記を使う JSON オブジェクトです。長く一致する用語を先に置き換え、訳文で指定表記が必要な回数だけ確認できない場合は再試行します。再試行でも一致しないと翻訳セッションは失敗になります。音声認識で別の名前になった場合や、登録していない表記には適用されません。

Apple Silicon でのローカル全二重対話には、英語の Moshiko 4-bit MLX を接続できます。`moshi-mlx` が入った Python で `adapters/moshi-mlx.py` を起動するラッパーを `command` に指定し、`model` にダウンロード済みモデルディレクトリの絶対パス、`modes = ["duplex"]`、`language = "en"`、`await_ready = true` を設定します。 [英語パイロット](../../eval/README.md#オフライン全二重対話の-moshi-パイロット)

日本語の候補は LLM-jp-Moshi と Haru-4B です。LLM-jp-Moshi は MLX 4-bit に変換したチェックポイントを同じ `moshi-mlx.py` に渡します。Haru-4B は `haru-speech-mlx` を入れた Python から `adapters/haru-mlx.py` を起動し、公式チェックポイントのローカルディレクトリを渡します。どちらも `language = "ja"` を指定します。Haru ワーカーは起動時に8-bit量子化し、24 kHz のモデル音声を CPT の16 kHz PCM に変換します。 [日本語パイロット](../../eval/README.md#日本語全二重対話のパイロット)

Haru の対話カードを指定する場合は、ラッパーで `CPT_HARU_CARD` にローカル JSON ファイルの絶対パスを設定します。JSON には `name`、`persona`、`relationship`、`situation` など、Haru のカード項目を指定します。未指定時は、指定言語に対応する公式の雑談カードを使用します。

## Windows 標準音声を文字起こし・会話に使う

[Windows メディアワーカー](../../adapters/windows-media/README.md) を、`command` の STT プロバイダーや会話・通訳の TTS に指定できます。インストール済みの Windows デスクトップ音声と言語資産を使ってローカルで処理します。

## macOS標準音声を会話と通訳に使う

付属の [macOS TTSワーカー](adapters/macos/tts.py) は入力を `say` で合成し、
`afconvert` で16 kHzモノラルPCM16 WAVに変換します。Python 3と、
`say -v '?'` で列挙されるインストール済み音声を使用します。

```toml
[cascade.local.tts]
command = "/absolute/path/to/cpt/projects/voice/adapters/macos/tts.py"
model = "Kyoko"
```

通訳では同じ `command` を `[translation.<profile>.tts]` に指定し、
訳出先の言語に合う音声を `model` に設定します。たとえば英語には
インストール済みの `Samantha` を指定できます。

### AVSpeechSynthesizerで合成する

[Swift版のTTSワーカー](adapters/macos/tts-avspeech.swift) も同じVoice契約で使えます。
AVSpeechSynthesizerが返す音声を保存し、合成完了の通知を受けてから
`afconvert` で16 kHzモノラルPCM16 WAVに変換します。

```sh
swiftc -swift-version 5 projects/voice/adapters/macos/tts-avspeech.swift -o target/cpt-macos-avspeech
```

```toml
[cascade.local.tts]
command = "/absolute/path/to/cpt-macos-avspeech"
model = "system"
```

`system` は指定言語のシステム音声です。特定の音声を使う場合は
AVSpeechSynthesisVoiceの識別子を `model` に指定します。

### macOS標準のテキスト翻訳

macOS 26以降では、事前にインストールした言語資産を使う
[Translationワーカー](adapters/macos/translate.swift) を選べます。

```sh
swiftc -parse-as-library projects/voice/adapters/macos/translate.swift -o target/cpt-macos-translate
```

```toml
[translation.local.translator]
command = "/absolute/path/to/cpt-macos-translate"
model = "system"
```

同じ通訳プロファイルにSTTとTTSを設定します。言語ペアは
`[streams.<profile>]` の `language` と `target_language` で指定します。
ワーカー起動時に翻訳資産のインストール状態を確認します。

### Cohere Transcribe 2（Apple Silicon）

[Cohere Transcribe 2 の 2B MLX 6-bit 版](https://huggingface.co/mlx-community/cohere-transcribe-2.0-6bit) を、ローカルの `command` プロバイダーとして使えます。Python 3.12 の仮想環境とモデルは、チェックアウトの外に置けます。以下のリビジョンで動作を確認しています。

```sh
uv venv --python 3.12 /absolute/path/to/cohere-venv
uv pip install --python /absolute/path/to/cohere-venv/bin/python \
  'mlx-audio @ git+https://github.com/Blaizzy/mlx-audio.git@41fef3e98702bf59c75f2994a6227afdffefa62d'
/absolute/path/to/cohere-venv/bin/hf download mlx-community/cohere-transcribe-2.0-6bit \
  --revision 5084d9c8cb806833dbd92568fb333dfb12a4c49a \
  --local-dir /absolute/path/to/cohere-transcribe-2.0-6bit
```

次のラッパーを実行可能にし、`ext/voice.toml` の `command` にその絶対パスを指定します。

```sh
#!/bin/sh
exec /absolute/path/to/cohere-venv/bin/python \
  /absolute/path/to/cpt/projects/voice/adapters/cohere-transcribe-mlx.py "$@"
```

```toml
[providers.cohere-2b]
adapter = "command"
command = "/absolute/path/to/cohere-transcribe"
model = "/absolute/path/to/cohere-transcribe-2.0-6bit"
language = "ja"
```

設定を `cpt ext accept` で承認し、録音フォルダー内の WAV を `transcribe-meeting meeting.wav cohere-2b` で処理します。モデルは指定したローカルディレクトリから読み込みます。CPT Voice には区間ごとの開始・終了時刻と整形済みのテキストを返します。

#### Nano を追加する

[Cohere Transcribe 2 Nano の MLX 6-bit 版](https://huggingface.co/mlx-community/cohere-transcribe-2.0-nano-6bit) も同じ仮想環境とラッパーを使えます。

```sh
/absolute/path/to/cohere-venv/bin/hf download mlx-community/cohere-transcribe-2.0-nano-6bit \
  --revision bcfe9cf6e6e81ee292267957db51aca8709ed5f6 \
  --local-dir /absolute/path/to/cohere-transcribe-2.0-nano-6bit
```

```toml
[providers.cohere-nano]
adapter = "command"
command = "/absolute/path/to/cohere-transcribe"
model = "/absolute/path/to/cohere-transcribe-2.0-nano-6bit"
language = "ja"
```

設定の承認後、同じ録音を `transcribe-meeting meeting.wav cohere-nano` で処理できます。通常版は `cohere-2b` で選べます。

### macOS標準の文字起こし

macOS 26以降の [Speechワーカー](adapters/macos/transcribe.swift) は、
インストール済みの言語資産を使い、WAVから時刻付きの文字起こしを返します。
`model` には `speech`（SpeechTranscriber）または `dictation`
（DictationTranscriber）を指定できます。

```sh
swiftc -parse-as-library projects/voice/adapters/macos/transcribe.swift -o target/cpt-macos-transcribe
target/cpt-macos-transcribe --prepare speech ja
```

`--prepare` はOS管理の言語資産を必要に応じて取得します。
文字起こしでは選択したモデルと言語の資産を起動時に照合します。

```toml
[providers.apple-ja]
adapter = "command"
command = "/absolute/path/to/cpt-macos-transcribe"
model = "speech"
language = "ja"
```

会議録音や、文字起こしとテキスト翻訳を別に設定する通訳プロファイルで
`apple-ja` を使用できます。

### Apple Intelligenceの端末内モデルで応答する

macOS 26以降でApple Intelligenceのシステムモデルが利用可能な場合は、
[Foundation Modelsワーカー](adapters/macos/reason.swift) を半二重対話の推論に使えます。
設定した言語の利用可否を照合し、一回の呼び出しで短い応答を返します。

```sh
swiftc -parse-as-library projects/voice/adapters/macos/reason.swift -o target/cpt-macos-reason
```

```toml
[cascade.local.reasoning]
command = "/absolute/path/to/cpt-macos-reason"
model = "system"
history_turns = 4
```

## 提示イベント

`--events` を付けると、通常の最終レポートに代えて [cpt.voice-presentation/1](schemas/cpt.voice-presentation-1.schema.json) を標準出力に1行ずつ出します。音声、会話本文、機器名は含みません。進捗は標準エラーに分かれます。ライブとストリーミング形式のリプレイで使えます。

```sh
cpt-voice --settings /absolute/path/to/cpt live-cascade demo local --play --events
```

- 1回の起動が1セッションです。`seq` は発行順、`pts_us` は開始から表示までのマイクロ秒です。遅い表示先には古い音量イベントから省くので欠番を許容してください。終了時に標準出力への書き出しが1秒以内に完了しなければエラーで終了します。
- `clock=cpal` の発話は再生コールバックで機器に渡した信号のピークと推定再生時刻を使います。実際に耳に届いた時刻は測っていません。`clock=worker` は再生なし、リプレイや外部再生のときの PCM 到着時刻です。早送りリプレイでは音声の再生速度と異なります。
- ローカル cascade は認識・応答処理を `thinking`、応答開始を `responding`、出力音声を `speaking`、割り込み判定を `checking` として通知します。処理状態を提供しない外部ワーカーの思考中を推測しません。
- `mouth` は 0〜1000 の口の開きの目安です。発音の種類は識別しません。無音なら閉じます。割り込み確定で `generation` を進め、前の世代から遅れて到着した値を無効にします。終了時には `ended`、異常終了時には EOF を受けて表示を閉じます。
- [表示側の実装例](adapters/presentation.mjs) はブラウザでも Node でも使えます。受け取った JSON を `accept` に渡し、描画時に `sample()` を呼びます。口の開き（0〜1）と聞き取り・思考などの状態をともに `pts_us` に合わせて返します。割り込みと終了は即座に反映します。100 ms 更新がなければ口が閉じます。切断時に `close()` を呼び、新しいセッションではインスタンスを作り直してください。

```js
import { Presentation } from './adapters/presentation.mjs'
const display = new Presentation()
const onLine = line => display.accept(JSON.parse(line))
const onRender = () => display.sample()
const onDisconnect = () => display.close()
```

`node eval/voice-presentation.mjs` で予約、割り込み、遅延到着、無音と切断を検査できます。[録画・外部技術の評価](../../docs/reference/visual-capture.md) も参照してください。
