# CPT Playground

Kyberion の Actuator Playground にあった、操作の探索、入力チェック、試行の記録、ドラフトの引き継ぎを CPT の公開 CLI で行う Rust プロジェクトです。対応する操作は `read-local`、`show-work`、`engines` です。

`<config>/ext/playground.toml` に、試行場所と記録を許可する範囲を登録します。既存の登録構成から変更すると、無人呼び出しを再開する前に運用者の `cpt ext accept` が必要です。

```toml
folder = "/absolute/tree/company-a"

[cpt]
scopes = ["company-a"]
```

```sh
cargo build --locked -p cpt -p cpt-playground --bins
cpt-playground --settings "$CPT" list document
cpt-playground --settings "$CPT" describe read-local
cpt-playground --settings "$CPT" check read-local work/sample.md
cpt-playground --settings "$CPT" dry-run read-local work/sample.md
cpt-playground --settings "$CPT" record sample read-local work/sample.md
cpt-playground --settings "$CPT" stage sample engines
cpt-playground --settings "$CPT" sessions
cpt-playground --settings "$CPT" emit sample
cpt-playground --settings "$CPT" replay sample "$DRAFT_SHA256"
cpt-playground --settings "$CPT" handoff sample "$DRAFT_SHA256" work/observations.md
```

- `list`、`describe`、`check` は操作を呼び出しません。`check` は引数の形式を検査します。実ファイルの参照可否は `dry-run` で CPT が判断します。
- `dry-run` は読み取り操作を試行し、結果を JSON で返します。文書には CPT のローカル抽出だけを使います。入力ファイルや Work は変更しません。CPT の監査は通常どおり残ります。
- `stage` は引数だけを未試行として記録します。`record` は試行が成功した場合に操作、引数、結果の SHA-256 を保存します。結果本文はセッションに保存しません。同時編集はストアの版照合で検出します。ドラフトの記録は最大32ステップです。
- セッション名は、cpt の人が付ける名前の共通ルールです（小文字の英数字から始まり、英小文字・数字・`-`・`_`、63文字まで。Windows が予約する名前は使えません）。大文字や64文字を使っていた既存のセッション名は指定できません。新しい名前で記録し直してください。
- `emit` はレビュー可能な JSON と SHA-256 を返します。`replay` は一致するドラフトの読み取りを再試行し、記録時の結果ハッシュとの差異を報告します。
- `handoff` はレビューしたドラフトのハッシュを照合して Work を開きます。同じドラフトと成果物パスで再実行すると、既存の Work ID を返します。起動、プロジェクトへの紐付け、承認、受理は通常の Operator と Workflow の手続きで行います。

操作と記録は、CPT が識別した管理ツリーとコンパートメントに結び付きます。ブラウザ操作、書き込みを伴う actuator、Kyberion の ADF 実行形式は、この実装の対応範囲外です。

## コンソールで設定する

`console.form.json` は `ext/media.toml` のフォームです（録音の保存先、区間の長さ、保存の形、スリープ防止、残す日数、規則の録音、画面、カメラ入力・動画解像度／fps・定点スナップショット・その場カメラ上限・複数コンパートメント `compartments`）。`cpt-console project-panel install projects/playground/console.form.json` で入れ、`cpt ext accept` すると、コンソールの「設定 › 音声・機器」で選んで設定できます。会議ごとの許可（`[[grants]]`）と `[cpt]` はフォームでは書かず、そのまま残します。保存は `cpt config put` を通り、承認するまで効きません。

`[[form]]` の `check` に `cpt-playground check-settings` を登録すると、保存前に `ext/media.toml` と `ext/playground.toml` の範囲・混在検査（`cpt.settings-check/1`）を行います。

### 複数コンパートメントとカメラ連携

- `cpt-playground --settings "$CPT" --compartment <name> <command>` で `[compartments.<name>]` 形式の `ext/playground.toml` / `ext/media.toml` を扱えます（単一 `folder` 形式もそのまま動作します）。両方のファイルに対象コンパートメントがある場合は、`folder` の一致を検査します。
- 読み取り専用の試行操作として `camera-devices`、`camera-status`、`camera-evidence <event-id>` を追加しました。
- `handoff <session> <draft_sha256> <artifact> [--from-event <event-id>]` は検証済みのカメラ証跡サマリー（ファイル名・種類・枠・SHA-256・フレーム数）を Work の goal に添付します。
- `cpt-playground --settings "$CPT" panel` は Console のプログラムパネル（`cpt.panel/1`）として動作し、コンパートメントごとのカメラ状態、ロック保持者、撮影・定点スナップショット・録画開始／停止・Work 引き継ぎを `ja` / `en` で提供します。Console の `Permissions-Policy: camera=()` は維持され、カメラは常にホスト側の `cpt capture-camera` が開きます。
- `meeting-tick` に `[meeting_tick.camera] enabled = true` を追加すると、カメラ許可済みのイベントと稼働中のその場カメラセッションに対して `cpt capture-camera snapshot` を実行し、`cpt.meeting-tick/1` の `items[].camera` に結果を返します。

## 会議音声の収集（macOS）

`<config>/ext/media.toml` に、収集先、FFmpeg、事前許可したイベントを登録します。マイクの権限と、会議アプリの出力を録る経路は事前に設定します。macOS は BlackHole などの経路、Linux は PulseAudio（PipeWire）の出力のモニター（`<出力>.monitor`）、Windows は「ステレオ ミキサー」や VB-CABLE などのループバックの機器です（本体 README「OS ごとの会議の録音」）。ほかのアプリの音声が同じ経路に入らないよう、会議専用の出力経路を使ってください。CPT はシステムの既定出力を切り替えません。

```toml
folder = "/absolute/tree/company-a"
ffmpeg = "/opt/homebrew/bin/ffmpeg"
output = "work/capture-audio"
segment_seconds = 60

[[grants]]
event = "approved-meeting-occurrence"
start_unix = 1796601600
end_unix = 1796602500

[cpt]
scopes = ["company-a"]
```

```sh
cpt-playground --settings "$CPT" capture-audio devices
cpt-playground --settings "$CPT" capture-audio select approved-meeting-occurrence
cpt-playground --settings "$CPT" capture-audio capture approved-meeting-occurrence
```

`devices` の列挙には `folder`、`ffmpeg`、`[cpt].scopes` があれば使えます。FFmpeg が UID を報告しない場合は、入力を完全一致の `label` で指定できます。名前が重複すると拒否します。設定を更新したら必要に応じて `cpt ext accept` を実行します。

`select` は一覧を表示し、マイクとスピーカー再生音の入力元を番号で選びます。引数で指定する場合は、イベント ID の後に一覧の `selector` をマイク、再生音の順に渡します。選択は端末で行い、ツリー・コンパートメント・イベントごとに保存します。その後の `capture` は保存した選択を使って無人で実行できます。従来の `microphone` と `loopback` の設定は、イベントごとの選択が無い場合の既定値として使えます。

一覧の対象は、選択した seam が録音可能と報告した入力です。スピーカー側には、会議アプリの再生音が流れている仮想入力やモニター入力を選びます。物理スピーカーへの出力設定はOS側で行います。

`capture` は端末入力なしで指定イベントの現在の区間を1回収集し、左にマイク、右に再生音を入れた16 kHz PCM WAV を保存します。`segment_seconds` は3〜300秒で、区間は許可の終わりで切ります。`tracks = "split"` では、区間ごとにマイク（`-mic.wav`）と再生音（`-loopback.wav`）のモノラル WAV を別々に保存し、応答の `files` にそれぞれのパスと SHA-256 を返します。`keep_awake = "/usr/bin/caffeinate"` を書くと、収集している間だけスリープを止めます（本体 README「録音の区間とトラック」）。出力ディレクトリは事前に作成してください。既存ファイルを上書きしません。応答の `peak_pcm` は両経路の入力レベルを確認するために使えます。

音声バックエンドが予定のサンプル数に達する前に終了した場合は、終了コードが成功でも録音ファイルを確定しません。例外は `cpt capture-audio stop` と `done` です。収集中の区間をその場で閉じ、そこまでの音声を `closed_early` として保存します。画面撮影済みの枠でも、条件を再確認して音声収録を再試行できます。

録音の繰り返しには、このコマンドをイベント ID 付きで呼ぶスケジューラが必要です。現在の実装は区間ごとの録音で、タイマー遅延や機器の準備時間による欠測があり得ます。会議参加、カレンダーの読み取り、対象ウィンドウの確認、音声認識は別の処理です。実行側で、予定と実際の会議が一致することを確認してから呼び出してください。

### 音声デバイスの WASM seam

会議音声は既定で、その OS の組み込みドライバを使います（macOS は AVFoundation、Linux は PulseAudio と Video4Linux2、Windows は DirectShow）。同じ実装を WASM としてビルドし、CPT の設定ディレクトリに置いて差し替えられます。feature は macOS が `meeting-audio`、Linux が `meeting-audio-linux`、Windows が `meeting-audio-windows` です。

```sh
cargo build --locked --manifest-path drivers/builtin-wasm/Cargo.toml --release \
  --target wasm32-unknown-unknown --features meeting-audio
```

```toml
# <config>/devices.toml
[media]
driver = "drivers/capture-audio.wasm"
sha256 = "<WASM ファイルの SHA-256>"
```

WASM ドライバは既存の CPT Driver ABI を使います。機器の列挙結果の読み取りと、FFmpeg コマンドの計画を返します。CPT ホストが機器 ID、実行計画、時間・出力上限、録音許可、保存先を検証します。許可済みのプロファイルは OS ごとに1つ（macOS は AVFoundation、Linux は PulseAudio と Video4Linux2、Windows は DirectShow）で、WASM ドライバはその OS のものと同じ計画を出すときだけ動きます。ほかの OS の WASM は断ります。

### カメラ・OBS Virtual Camera

同じ seam で、物理カメラと仮想カメラを列挙できます（macOS は AVFoundation、Linux は Video4Linux2、Windows は DirectShow）。カメラで撮影する会議には、`media.toml` の該当する `[[grants]]` に `camera = true` を追加します。音声とカメラの選択は別々に保存されます。

```sh
cpt-playground --settings "$CPT" capture-camera devices
cpt-playground --settings "$CPT" capture-camera select approved-meeting-occurrence
cpt-playground --settings "$CPT" capture-camera capture approved-meeting-occurrence
```

`select` では一覧の番号か、引数で `uid:…` / `label:…` を指定します。OBS を使う場合は、仮想カメラを OBS 側で有効にしてから一覧を取得します。`capture` は事前許可の時間内に JPEG を1枚保存します。同じ区間の画像は上書きしません。カメラアクセスの OS 権限は別途必要です。入力が30 fpsを受け付けない場合は、`media.toml` のトップレベルに `camera_fps = 60` のように対応フレームレートを指定します。映像配信、動画の連続録画、OBS のシーン切り替えは別の処理です。


### 収集前に機器を確認する

```sh
cpt-playground --settings "$CPT" capture-audio probe approved-meeting-occurrence
cpt-playground --settings "$CPT" capture-camera probe approved-meeting-occurrence
```

`devices` は OS が列挙した候補を返します。`probe` は事前に許可した会議区間内で選択済みの機器を短時間だけ開き、ファイルを保存せずに結果を返します。音声は最大2秒で、マイクと再生音それぞれの信号の有無を返します。カメラは JPEG を1枚受信できたかを確認します。同じ区間に録音済みのファイルがあってもプローブできます。

`usable` は試験時に両方の音声信号、またはカメラフレームを確認できた場合に `true` です。`no-signal` はデバイスを開けたものの、いずれかの音源に信号がなかったことを示します。再生音を確認するときは会議側で音が出ている状態で試します。`unavailable` は入力が見つからない、設定フレームレートに対応していないなどの理由を返します。音声品質や映像の内容は判定に含みません。

### 連続 PCM の取得

`cpt capture-audio stream <event-id>` は、通常の収録と同じ seam/WASM とイベント別のデバイス選択を使います。イベントの `[[grants]]` に `stream = true` を明記し、端末で両方の音源を選択してから実行します。標準出力をパイプへ接続すると、16 kHz のステレオ PCM16 LE（左マイク、右ループバック）をヘッダーなしで送ります。

`cpt capture-audio stream-mono <event-id> microphone|loopback` は、選択した側のデバイスだけを開き、16 kHz のモノラル PCM16 LE を送ります。イベントの許可、失効、送信先の照合はステレオ収音と共通です。

予定のサンプル数より手前で音源が終了すると、ステレオ・モノラルともにエラーを返します。受信済みの PCM がストリームに流れていても、Voice の応答 WAV は確定しません。

### 予定からの自動収音

`ext/playground.toml` に、自動収音へ進めるイベント ID と、スケジューラが更新するカレンダーのスナップショットを指定します。イベントの時刻とデバイス選択は、事前に `capture-audio` 側で許可・設定します。

```toml
[meeting_tick]
calendar_snapshot = "/absolute/path/to/calendar.json"
events = ["release-weekly"]
max_snapshot_age_seconds = 120
```

スナップショットは `cpt.meeting-calendar/1` の JSON で、`generated_at_unix` と `events` を持ちます。各イベントに `id`、`start_unix`、`end_unix`、`confirmed` を入れます。供給元は取消・延期を反映し、ファイルを原子的に置き換えます。

`cpt-playground --settings "$CPT" meeting-tick` は候補だけを返します。OS タイマーで `meeting-tick --live` を呼ぶと、確定済みで時刻が許可と一致するイベントを収音します。CPT のイベントと区間の重複防止が働き、同じ録音は作り直しません。収録途中にコンパートメントが停止した場合や収録許可が失効した場合は、デバイスを閉じ、途中の音声・カメラ画像を保存しません。

終了後のメモ提出も同じタイマーで実行する場合は、以下を追加します。`playground` の `[cpt].scopes` に対象コンパートメントを含め、Voice 側で録音ディレクトリ、STT プロバイダー、Knowledge を設定します。

```toml
[meeting_tick.memo]
command = "/absolute/path/to/cpt-voice"
provider = "local"
history_query = "会議 日程"
```

スナップショットには提出が確認できるまで、終了済みの確定イベントも残します。終了時刻と許可が一致したイベントを `meeting-tick` は `memo-eligible` と表示し、`--live` は確認用メモを Work へ提出します。提出済みの Work ID はコンパートメントの CPT Store に記録され、次回は `already-submitted` が返ります。エラーはそのイベントの `memo-failed` として返り、次回の実行で再試行できます。OS タイマーの登録と、カレンダーからスナップショットを更新する処理は実行環境で設定します。

録音しながら文字起こしも進める場合は、以下を追加します（Voice 側に `[meeting_transcript]` と、提供の宣言を設定します。`projects/voice/README.md`「録音しながらの文字起こし」「ほかのプログラムに提供する」）。

```toml
[cpt.uses.transcribe]
contract = "cpt.meeting-transcribe/1"
need = "optional"                         # required なら、使えないときは録音も始めない

[cpt.uses.expire-transcripts]             # media.toml に keep_days があるときだけ
contract = "cpt.meeting-transcripts-expire/1"
need = "optional"

[meeting_tick.transcribe]                 # 任意
prompt_file = "hint-release-weekly.txt"   # 録音の folder の .txt（会議のヒント）
```

- どのプログラムがどのモデルで文字起こしするかは、提供する側（`ext/voice.toml`）に書きます。提供する拡張が無ければ `transcript` は `no-provider`、あるのに使えなければ `not-transcribed`（理由つき）です。どちらでも録音は続けます。
- `[cpt.uses]` はファイル全体のもので、`[compartments.<名前>]` を並べたときはどのコンパートメントでも文字起こしを頼みます。相手をコンパートメントごとに変えるには `provider_for` を使います。
- 今までの書き方（`[meeting_tick.transcribe]` に `command` と `provider`）もそのまま使えます。`[cpt.uses.transcribe]` と両方あるとエラーです。

- `--live` で cpt が録音を許した回（`capture` の答えがあった回）ごとに、`cpt capture-audio evidence` の範囲がその回のもの（メモと同じ照合）であることを確かめてから、閉じた区間の文字起こしを頼みます（今までの書き方では `cpt-voice transcribe-progress`）。結果は項目の `transcript` です。失敗は `not-transcribed`（理由つき）で、録音は止めません。音声は残るので、次の回か後で続きから文字起こしします。
- 会議が終わると（`memo-eligible`、メモの設定が無ければ `transcribe-eligible`）、最後の区間までを文字起こししてから、メモを提出します。全部を文字起こしし終えると、コンパートメントの CPT Store に記録し、次からは `already-transcribed` です。その文字起こしのファイルが保存期間（`keep_days`）を過ぎて Voice の folder から消えていれば、`transcript-expired` と答え、ファイル名は示しません。

#### cpt の予定（`cpt agenda`）から読む

スナップショットやアダプターの代わりに、収録するコンパートメントの予定をそのまま使えます。`calendar_snapshot` と `calendar_provider` を削除し、次を設定します。

```toml
[meeting_tick]
calendar_agenda = true
events = ["release-weekly"]
max_snapshot_age_seconds = 120
```

`meeting-tick` は `media.toml` の `folder` で `cpt agenda --here --all` を呼び、そのコンパートメントの予定だけを読みます。対象は、時刻と終わりのある `event` で、`--ref capture:<イベント ID>` を1つ持つ項目です。

```sh
cpt agenda add --compartment company-a --kind event --title "週次定例" \
  --at 2026-12-08T10:00+09:00 --end 2026-12-08T11:00+09:00 --ref capture:release-weekly
```

- 予定が開いている（または済み）なら確定、`cpt agenda cancel` で取りやめると `not-confirmed` になり、収録しません。
- 時刻を変えた予定は、`media.toml` の許可と日時が一致するまで `grant-does-not-match` です。予定を変えても、収録の許可は広がりません。
- 取りやめた項目の代わりに新しい項目を足した場合は、新しい方を使います。取りやめていない項目が同じイベント ID に2つあると、どちらが正しいか決められないので、その回は失敗します。
- 予定を足し、変えられるのは人（端末か、人が許したコンソール）か、`agenda` の規則です。ただし規則は `capture:` の参照を付けた予定を載せられず、そうした予定を変えたり取りやめたりもできません。`meeting-tick` は読むだけです。

#### カレンダーから入った予定を規則で録る（`calendar_sources`）

`calendar_agenda = true` のとき、`calendar_sources` に取り込み源の名前を並べると、その源のカレンダーから入った予定（参照 `intake:<源>/<イベント ID>`）も会議として読みます。`events` に並べる必要も、`media.toml` の会議ごとの許可も要りません。誰が録音を始めてよいかは cpt が決めます（`record` の規則と、人の `rule_record = true`。[予定のリファレンス](../../docs/reference/agenda.md#agenda)の「会議の録音を規則で始める」）。

```toml
[meeting_tick]
calendar_agenda = true
calendar_sources = ["cal"]
events = []
max_snapshot_age_seconds = 120
```

- 予定の開始の10分前から終わりの30分後まで（規則が取れる窓の最大）は `rule-eligible` と表示し、`--live` は `cpt capture-audio capture <イベント ID>` を呼びます。ただし終わりの後は、次の会議の予定の開始までです（cpt は続けて行う会議を1つの録音にしません）。窓、件数、hold、影モード、前の会議の録音が続いているかは cpt が確かめ、断られた回は `not-recorded`（理由つき）です。
- 窓の中でも、人が `cpt capture-audio done <イベント>` で会議が終わったと言えば（証拠に `finished_unix`）、予定の終わりを待たずに `memo-eligible` になります（メモの設定が無ければ `finished`）。許可（`[[grants]]`）のある会議も同じです。`stop`（録音だけを止める）では、予定の終わりまで待ちます。
- その窓を過ぎると `memo-eligible` になり、メモの提出では `cpt capture-audio evidence` の範囲が予定の時刻を含み、規則の前後の幅（最大10分前・30分後）に収まることを確かめます。録音していない会議は `memo-failed` のままです。
- 同じ予定に `capture:` の参照もあれば、そちら（会議ごとの許可）を使います。

#### その場の録音も録る

`meeting-tick` は毎回 `cpt capture-audio recordings` を読み、`cpt capture-audio start` で始めたその場の録音（カレンダーの予定も会議ごとの許可も無い会議。本体 README「その場の会議を録る」）も扱います。設定は要りません（`events` に並べる必要もありません）。

- cpt が録音中（`running`）と言う間は `adhoc-eligible` と表示し、`--live` は `cpt capture-audio capture <イベント ID>` を呼びます。区間ごとに録ってよいかは cpt が決めます。
- 終わり（`until`）を過ぎるか、`cpt capture-audio done` で終われば、`memo-eligible` になります（メモの設定が無ければ `finished`）。メモの提出では、証拠の範囲が開始の行の `from`〜`until` と同じことを確かめます。
- `stop` で止めただけのものは、終わりまで `stopped` と表示します。
- 項目には `"adhoc": true` が付きます。カレンダーの会議と同じ ID のものは、カレンダーの方だけを扱います。
- cpt が一覧を返せなかったときは、その回の答えに `adhoc_error` が付き、カレンダーの会議はいつもどおり扱います。

#### カレンダーに直接接続する

ファイルの代わりに、その都度 `cpt.meeting-calendar/1` を標準出力へ返すコマンドを設定できます。`calendar_snapshot` を削除し、次を設定します。取得失敗、30秒を超えた取得、不正な JSON、古い予定では収録を開始しません。

```toml
[meeting_tick.calendar_provider]
command = "/absolute/path/to/cpt-calendar-eventkit"
args = ["/absolute/path/to/calendar-bindings.json"]
```

macOS 14 以降では [EventKit アダプター](calendar/eventkit.swift) が使えます。ビルド後、常駐実行と同じ場所に置いたバイナリで `--authorize` を一度対話実行します。EventKit では予定の読み取りにもカレンダーへのフルアクセス許可が必要です。アダプターが使用するのは読み取り操作です。 [Apple のアクセス仕様](https://developer.apple.com/documentation/EventKit/accessing-the-event-store)

```sh
swiftc -parse-as-library -target "$(uname -m)-apple-macosx14.0" -framework EventKit \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist \
  -Xlinker projects/playground/calendar/EventKitInfo.plist \
  projects/playground/calendar/eventkit.swift -o target/cpt-calendar-eventkit
```

`cpt-calendar-eventkit --check-permission` は予定を取得せず、`cpt.calendar-permission/1` として現在の権限を返します。`canReadEvents` が `true` の場合は終了コード0、読み取りできない場合は終了コード1です。常駐運用では、対話起動と常駐ジョブの両方で確認します。

`--calendars` でカレンダー ID、`--events <calendar-id> <unix-seconds>` で指定時刻から24時間の予定と外部 ID を確認します。設定ファイルは `[{"id":"release-weekly","calendarIdentifier":"…","externalIdentifier":"…","startUnix":1796570000}]` の形です。通常実行で公開するのは、指定した予定の CPT ID、日時、確定状態だけです。取消・仮予定は対象外で、開始が移動した予定は新しい日時で収録を再承認します。

#### Google カレンダーを読み取り専用で使う

[Google Calendar アダプター](calendar/google.py) は、設定に登録した予定だけを `events.get` で取得します。常駐ジョブで使うアカウントに `https://www.googleapis.com/auth/calendar.events.readonly` を設定し、`tokenCommand` には短命なアクセストークンを標準出力に返すローカルコマンドを指定します。Google Calendar の予定 ID を指定し、定期予定では対象回の ID を使用します。 [Google の API 仕様](https://developers.google.com/workspace/calendar/api/v3/reference/events/get) · [読み取り専用スコープ](https://developers.google.com/workspace/calendar/api/auth)

```json
{
  "tokenCommand": ["/absolute/path/to/calendar-token"],
  "bindings": [
    {"id": "release-weekly", "calendarId": "primary", "eventId": "google-event-id"}
  ]
}
```

たとえば、専用の OAuth クライアントで読み取り専用スコープを付けて用意した ADC を使う場合、`tokenCommand` に `["/absolute/path/to/gcloud", "auth", "application-default", "print-access-token", "--scopes=https://www.googleapis.com/auth/calendar.events.readonly"]` を指定できます。 [Google Cloud の OAuth クライアント設定](https://docs.cloud.google.com/sdk/gcloud/reference/auth/application-default/login) · [アクセストークンの発行](https://docs.cloud.google.com/sdk/gcloud/reference/auth/application-default/print-access-token)

```toml
[meeting_tick.calendar_provider]
command = "/absolute/path/to/python3"
args = ["/absolute/path/to/calendar/google.py", "/absolute/path/to/google-bindings.json"]
```

`google.py` は同じフォルダの `cpt_https.py` を読み込みます。別の場所に写して使うときは、両方を写します。

終了時刻が明確な時刻付きの予定が対象です。自分が参加を承諾した予定、または自分が主催する確定予定が収録候補になります。収録には日時が一致する CPT 側の許可も必要です。アダプターが返す情報は CPT ID、開始・終了時刻、確定状態です。Codex の Google カレンダー連携は対話中の読み取りに使えます。常駐ジョブは別に設定した読み取り専用の認証で動作します。

#### macOS で定期実行する

同じユーザーの GUI セッションで LaunchAgent を起動します。バイナリ、設定、ログ、保管先には、そのジョブから読める絶対パスを指定します。外付けボリューム上の実行ファイルは端末から動いていても LaunchAgent から開けない場合があります。マイクと画面収録の権限は、ジョブと同じ実行経路で確認します。

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>Label</key><string>com.cpt.playground.meeting</string>
    <key>ProgramArguments</key><array>
        <string>/absolute/path/to/cpt-playground</string>
        <string>--settings</string><string>/absolute/path/to/cpt</string>
        <string>meeting-tick</string><string>--live</string>
    </array>
    <key>WorkingDirectory</key><string>/absolute/path/to/compartment</string>
    <key>EnvironmentVariables</key><dict>
        <key>CPT_CONFIG_DIR</key><string>/absolute/path/to/config</string>
        <key>CPT_STATE_DIR</key><string>/absolute/path/to/state</string>
    </dict>
    <key>RunAtLoad</key><true/>
    <key>StartInterval</key><integer>5</integer>
    <key>StandardOutPath</key><string>/absolute/path/to/log/meeting-tick.jsonl</string>
    <key>StandardErrorPath</key><string>/absolute/path/to/log/meeting-tick.err</string>
</dict></plist>
```

例のポーリング周期は5秒です。周期を収録枠の `segment_seconds` より短くし、機器の準備と前面ウィンドウの照合にかかる時間を見込んで設定します。録音済みの枠は重複防止でスキップします。

保存先をユーザーの `~/Library/LaunchAgents/com.cpt.playground.meeting.plist` とした場合は、`launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/com.cpt.playground.meeting.plist"` で登録します。停止は `launchctl bootout "gui/$(id -u)/com.cpt.playground.meeting"` です。

会議ウィンドウも撮影する場合は、録音許可と同じ `[[grants]]` に `window = { app = "Google Chrome", title = "会議ウィンドウの正確なタイトル" }` を追加します。前面ウィンドウのアプリ名とタイトルが両方一致したときだけ撮影し、撮影後にも同じウィンドウであることを確認して PNG を保存します。この指定があるイベントの自動収音には、同じ収録枠・録音設定で保存した PNG と、収音直前の前面ウィンドウの一致が必要です。画像を保存した後で音声収録に失敗した場合は、次の起動で同じ PNG の監査ハッシュと前面ウィンドウを照合し、枠内で録音を再試行できます。対応には CPT のウィンドウ用 seam と OS の画面収録権限が必要です。アプリの自動参加や対象タブの切り替えは行いません。

Chrome では、表示中のタブのタイトルで照合します。保存する PNG はアドレスバーや他のタブの見出しを含むウィンドウ全体です。会議だけを含む専用ウィンドウを使うと、他のタブの見出しが映り込むのを避けられます。

macOS で画面の領域座標から切り出す代わりに、前面アプリのウィンドウ ID を使うには [ウィンドウプローブ](screen/macos-front-window.swift) をビルドし、`devices.toml` に登録します。CPT は撮影前後でウィンドウを照合します。プローブは前面アプリの表示中のウィンドウを対象とし、タイトルや ID を取得できない場合はエラーを返します。 [Apple のウィンドウ順序の仕様](https://developer.apple.com/documentation/coregraphics/cgwindowlistoption/optiononscreenonly)

```sh
swiftc projects/playground/screen/macos-front-window.swift -o target/cpt-macos-front-window
target/cpt-macos-front-window --check-permission
```

権限は起動元によって異なります。常駐実行を構成するときは、端末からの確認に加えて、常駐ジョブと同じ起動元で `--check-permission` を実行します。

`--check-microphone-permission` は音声デバイスを開かず、実行した起動元でのマイク権限を `authorized`、`not-determined`、`denied`、`restricted` のいずれかで表示します。実際に選んだマイク・ループバックが音声を返すかは、既存の `capture-audio probe` で確認できます。 [Apple のマイク権限仕様](https://developer.apple.com/documentation/bundleresources/requesting-authorization-for-media-capture-on-macos)

macOS の許可画面を開くには、対話中に `--request-permission` を明示的に実行します。アプリとして許可を申請する場合は、以下のようにバンドルへまとめます。常駐設定の `probe` と `command` には、同じバンドル内の実行ファイルの絶対パスを設定します。許可後は常駐ジョブ側で再確認します。 [Apple の権限確認と要求](https://developer.apple.com/forums/thread/839069?answerId=898801022)

```sh
bundle_path="/absolute/path/to/CPT Window Capture.app"
mkdir -p "$bundle_path/Contents/MacOS"
cp projects/playground/screen/WindowCaptureInfo.plist "$bundle_path/Contents/Info.plist"
swiftc -target "$(uname -m)-apple-macosx14.0" projects/playground/screen/macos-front-window.swift \
  -o "$bundle_path/Contents/MacOS/cpt-macos-front-window"
open -n "$bundle_path" --args --request-permission
```

同じバンドルでマイク権限を申請するには、対話中に `open -n "$bundle_path" --args --request-microphone-permission` を実行します。許可状態の確認と、FFmpeg を使う常駐ジョブでのデバイスプローブはそれぞれ実行します。

```toml
[backend.macos-window-id]
device = "window"
os = ["darwin"]
probe = ["/absolute/path/to/cpt-macos-front-window"]
command = ["/usr/sbin/screencapture", "-x", "-l", "{window_id}", "-t", "png", "{out}"]
```

macOS 14 以降では、`command` を下記に差し替えると、同じプローブ実行ファイルが ScreenCaptureKit で対象ウィンドウだけを撮影します。前面ウィンドウの ID・アプリ・タイトルを撮影前後に確認し、キャプチャ許可を確認できない場合はエラーを返します。 [Apple のウィンドウフィルター仕様](https://developer.apple.com/documentation/screencapturekit/sccontentfilter/init%28desktopindependentwindow%3A%29?changes=latest_minor)

```toml
command = ["/absolute/path/to/cpt-macos-front-window", "--capture", "{window_id}", "{out}"]
```

ウィンドウ上部を保存前に除外するには、末尾に `"--crop-top-pixels", "100"` のように追加します。値は出力画像上のピクセル数です。ブラウザのツールバーの高さは表示倍率や設定に依存するため、録音に使う画面構成で試験撮影してから値を決めます。上端の指定で画像が空になる場合は保存を拒否します。

### 前面に無い会議ウィンドウを撮る（`app-window`）

人が別のウィンドウで作業している間も会議のウィンドウを撮るには、[macos-app-window.swift](screen/macos-app-window.swift)（macOS 14 以降、ScreenCaptureKit の1ウィンドウだけのフィルター）をビルドし、`devices.toml` に `app-window` の backend として登録します。許可は `media.toml` の `[screen]`（撮ってよいアプリ、間隔、同じ画像の判定、規則の録音で撮るか）です（本体 README「会議の画面を撮る」）。`[screen]` があると、`meeting-tick` は録音のたびに `cpt capture-audio screen <イベント>` も頼み、結果を項目の `screen` に入れます。間隔は cpt が守るので、ポーリング周期は今のままで構いません。

`media.toml` に `keep_days` があると、`meeting-tick --live` は毎回の終わりに `cpt capture-audio expire`（日数より前に cpt が書いた録音と画面を消す）と、文字起こしの片付け（同じ日数より前のものを消す。`[cpt.uses.expire-transcripts]`、今までの書き方では Voice の `transcripts-expire`）を頼み、結果を `expired` と `transcripts_expired` に入れます。消したものは監査ログ（`capture-artifact-expired`）に残ります。

```sh
swiftc -target "$(uname -m)-apple-macosx14.0" projects/playground/screen/macos-app-window.swift -o target/cpt-macos-app-window
```

```toml
[backend.macos-app-window]
device = "app-window"
os = ["darwin"]
command = ["/absolute/path/to/cpt-macos-app-window", "{app}", "{title}", "{out}"]
```

そのアプリの画面に出ているウィンドウのうち、タイトルに `{title}`（空なら何でも）を含む最も大きいものを撮り、`バンドル ID TAB タイトル TAB ウィンドウ ID` を表示します。見つからなければ終了コード3です。

Linux（X11）は [linux-app-window.sh](screen/linux-app-window.sh)（xdotool・xprop・ImageMagick の `import` が要ります）、Windows は [windows-app-window.ps1](screen/windows-app-window.ps1)（PrintWindow。覆われていても、そのウィンドウの絵だけを撮ります。最小化したウィンドウは撮れません）を同じように登録します。アプリは、Linux はウィンドウのクラス（会議のウィンドウで `xprop WM_CLASS` を実行し、2つ目の値）、Windows はプロセス名（`Get-Process` の `ProcessName`。`.exe` は付けません）で、`[screen] apps` にも同じ名前を書きます。X11 は合成（compositor）が無いと覆われた部分を持たないので、前にあるウィンドウも写ります。Wayland はほかのアプリのウィンドウを渡さないので、見本はありません。

```toml
[backend.linux-app-window]
device = "app-window"
os = ["linux"]
command = ["/absolute/path/to/linux-app-window.sh", "{app}", "{title}", "{out}"]

[backend.windows-app-window]
device = "app-window"
os = ["win32"]
command = ["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", "C:\\absolute\\path\\to\\windows-app-window.ps1", "{app}", "{title}", "{out}"]
```画面収録の権限は、上の `--check-permission` と同じく起動元ごとに要ります（前面ウィンドウ用のバンドルに同じ手順で入れられます）。

これらのプログラムは CI では試せません（画面が無いため。cpt 側は `tests/capture_screen.rs` が代わりのスクリプトで確かめます。Linux の見本は Xvfb の上で、クラスとタイトルの絞り込み、見つからないときの終了コード3を確かめました）。入れたときに人が手で確かめます（下の手順の `target/cpt-macos-app-window` を、Linux と Windows ではそれぞれの見本に読み替えます）。

1. Teams か Zoom で会議（または練習用の会議）を開き、別のアプリ（ブラウザなど）を前面にします。
2. `target/cpt-macos-app-window com.microsoft.teams2 "" /tmp/t.png` を実行し、表示されたタイトルが会議のウィンドウで、`/tmp/t.png` に前面のアプリではなく会議のウィンドウだけが写っていることを見ます。
3. 存在しないバンドル ID（`com.example.none`）で終了コード3になること、画面収録の権限を外した起動元でエラーになることを見ます。
4. `devices.toml` に登録し、`[screen]` を書いた `media.toml` を人が受け入れてから、会議中に `cpt capture-audio screen <イベント>` を2回、間隔を空けて実行し、2回目が同じスライドなら `unchanged` になること、`cpt capture-audio evidence <イベント>` に `kind = "screen"` が出ることを見ます。

FFmpeg 経由で単独収音に対応したドライバーでは、ステレオの配信と WAV 保存でも2つのデバイスを別々に開き、CPT がサンプル順に結合します。片側が途中で止まった場合はエラーになり、不足した音声を無音で埋めません。各デバイスの実際の開始時刻やハードウェアクロックの差は、この結合では補正しません。

認識や再生の終了処理に時間を確保する場合は、イベントの `stream_tail_seconds` を指定できます。収音は許可枠の終了より指定秒数ぶん早く終わります。既定は2秒で、再生もイベントに設定された許可時刻までに終了します。

ライブ収音と再生はイベントの許可時間内（最大12時間）で継続します。保存用の `segment_seconds`（最大300秒）をまたいでも接続を維持します。`cpt capture-audio check-stream <event-id>` は機器を開かずに残り時間、入力方式、再生方式、再生許可を返します。`--track auto`、`--track microphone`、`--track loopback` のいずれかを追加すると選択済みの入力と機器一覧を照合します。CPAL は予定サンプル数または収音時間のどちらかに達すると収音を終え、実際に渡したサンプル数を記録します。端末への直接出力は拒否します。コンパートメントの停止、登録ファイルの変更や削除、時間切れ、接続先の切断でデバイスを閉じます。CPT はストリーム開始と終了を監査に記録します。PCM は CPT の収録ファイルには保存されません。終了コードが非ゼロの場合は、途中まで受信した PCM を記録済みと扱わないでください。

`cpt capture-audio play <event-id>` は、登録済みのイベントの `playback = true` で、標準入力からモノラル PCM16 LE（16 kHz）を再生します。外部プレイヤーを使う場合は `ffplay` の絶対パスを指定します。時間切れ、コンパートメントの停止、登録変更で再生バックエンドを終了します。WASM ドライバーを使う場合は再生 verb を含むビルドとその SHA-256 を登録してください。

Voice の `--play` は同じ再生 seam の `play-controlled` を使います。標準入力のパケットは2バイトの LE 長さと、その長さの PCM 本文です。正の偶数長は640バイトまで、長さ0は再生待ち音声の破棄（外部プレイヤーは停止）、65535は正常終了です。終了パケットなしの切断では再生を中止します。

#### CPAL でのライブ入力

macOS と Windows の標準ビルドに CPAL のライブ入出力が含まれます。Linux では `--features cpal-alsa` を付けてビルドしたときだけ使えます（前提パッケージは下の再生手順）。付けない場合は登録した `ffmpeg` と `ffplay` を使います。外部ツールだけで使う場合は `--no-default-features`、入力だけ CPAL を組み込む場合は `--no-default-features --features cpal-input`（Linux は `cpal-input,cpal-alsa`）を指定します。CPAL を扱う実装は中核の外の `crates/cpt-cpal` にあり、cpt はこの機能を指定したときだけ組み込みます。

CPAL を使えるビルドでは、入出力はそれぞれ CPAL が既定です。互換性のため `ffmpeg` の登録があれば外部入力、`ffplay` の登録があれば外部再生を使います。録音用の `ffmpeg` を残してライブを CPAL にする場合は、`ext/media.toml` の先頭で明示します。

```toml
stream_input = "cpal"
playback_output = { backend = "cpal", volume_percent = 22 }
```

1. 対象イベントの許可に `stream = true` を設定します。再生も行う場合は `playback = true` を追加します。設定を確認して `cpt ext accept` を実行します。
2. 登録先の区画で `cpt capture-audio inputs` を実行し、入力の `selector` を確認します。機器を開いて収音する操作は行いません。
3. `cpt capture-audio select <event-id> --stream "<マイクのselector>"` を端末で実行します。Voice は CPAL のマイクを既定で使います。
4. ステレオ収音やループバック入力も必要なら、同じコマンドの末尾に別の入力の `selector` を追加します。ループバックには OS が入力として公開している機器が必要です。2入力では最初の取得時刻を合わせ、その後は取得時刻と累積サンプル数から求めたクロック差を平滑化し、速い側を20ミリ秒あたり最大1サンプル補正します。機器間の完全な同期は保証しません。
5. `cpt capture-audio probe <event-id> --stream` で選んだ入力を1秒だけ確認できます。音声ファイルは作りません。`no-signal` のときは入力先とミュートを確認してください。各入力のピーク、キューの最大観測値、取得からコールバックまでの最大時間、開始時と継続中の補正量は probe 結果と配信終了時の監査記録に残ります。

通常録音の `devices` と `select` は従来どおりです。ライブ用の選択はイベントと設定にひも付き、入力の UID を保存します。入力の切断、キューのあふれ、許可失効時にはストリームを停止します。別のマイクに自動で切り替えることはありません。

#### CPAL での連続再生

`cargo build --locked -p cpt --bin cpt` でホストをビルドします。Linux では ALSA の開発用パッケージ（Ubuntu の `libasound2-dev`）と `pkg-config` を入れ、`--features cpal-alsa` を付けます。このビルドの `cpt` は、`libasound.so.2` の無い機械では起動しません。登録する `ext/media.toml` の先頭付近（最初のテーブルの前）に次の行を追加します。

```toml
playback_output = { backend = "cpal", volume_percent = 22 }
```

- 再生だけなら `ffmpeg` と `ffplay` は不要です。通常録音と `devices` による録音用デバイスの列挙には `ffmpeg` を使います。イベントの `playback = true`、登録、時間枠、停止と失効の確認は共通です。出力を開けない場合は別の出力へ切り替えず失敗します。
- 区画内で `cpt capture-audio outputs` を実行すると、音を出さずに出力名、`device_id`、既定出力（`default: true`）を確認できます。ID の省略時は既定出力を使います。特定の出力に限定するには同じ表に CPAL の `device_id`（ホスト名を含む ID）を指定します。`volume_percent` は 0〜100、既定は100です。システム音量は変更しません。
- 設定を変更したら内容を確認して `cpt ext accept` を実行し、使う入力を再選択してください。
- 最初のデータで出力を開き、待機中は無音を送ります。デバイスのサンプルレートに変換し、最長120 msのキューに入れます。長さ0の指示でキュー内の前の応答を捨て、出力は維持します。OSに渡した分は取り消せません。正常終了時は末尾の再生予定時刻まで待ちます。キューにデータがある状態で400 ms以上出力が進まなければエラーになります。
- 成功時の `frames` は受け付けた16 kHz入力のサンプル数です。CPALが出力を開くと、結果と監査記録の `playback` に出力レート、デバイスに渡したフレーム数、破棄数、キューが空になった回数（正常な発話の切れ目も含む）、リセット回数、キューの最大観測値、コールバックからバッファ末尾の再生までの推定最大時間を記録します。実際の発音はマイクで別途確認してください。

実機での測定には `python3 eval/voice-cpal-pilot.py --bin-dir target/debug --microphone 'label:マイク名' --loopback 'label:仮想入力名'` を使います。登録用に両方を指定します。開く入力はマイクだけです。約40秒のあいだに既定出力から3回音を出し、途中の停止と長い無音後の再開を調べます。録音ファイルは残しません。
