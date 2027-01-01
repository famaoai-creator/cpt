# 予定・会議・定義・機器

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [画像・連続録画・音声連携](visual-capture.md)

- [予定（`cpt agenda`）](#agenda)
- [定義：コンパートメントごとに入れる型付きのデータ（`cpt def`）](#def)
  - [議事録キット（`kits/meeting-minutes`）](#議事録キットkitsmeeting-minutes)
- [人のコンソール（`cpt-console`）](#console)
- [本人の機器：self に集めてコンパートメントへ振り分ける（`cpt device`、`cpt focus`）](#device)

<a id="agenda"></a>

## 予定（`cpt agenda`）

期限・予定・リマインダーをコンパートメントごとに持ち、まとめて見ます。cpt は時刻を記録して見せるだけで、時刻が来ても何も動かしません（外のカレンダーの取り込みや、時刻での自動実行は別に、方針で足します）。

- **足すのは人か、`agenda` の規則。** `cpt agenda add --compartment <c> --title … --at 2026-12-24[T10:00+09:00] [--end …] [--kind due|event|reminder] [--ref work:w1|case:x …] [--note …]`。時刻にはゾーンが要ります（日付だけなら、その日まる1日）。`--ref work:<id>` の作業は実在が要り、一覧にその作業の状態が付きます。
- **変更は足すだけ。** `cpt agenda change <id> …`、`done`、`reopen`、`cancel <id> --reason …`（理由が要ります）は監査ログに `agenda-*` を足し、項目ごとに畳み込みます。履歴は `history` に残ります。
- **見る。** `cpt agenda [--compartment c] [--from …] [--to …] [--all]`（`cpt.agenda/1`）。既定は7日前から90日先まで、期限切れ（終わった期限で、作業が受理も却下もされていないもの）は範囲外でも出ます。合意の `until` も `expires` として、持ち主と読み手の両方のコンパートメントに出ます。コンパートメントの `until`（[期限と猶予](lifecycle.md#expiry)）も `expires`（`compartment:<名前>`）として出ます。
- **セッションは自分のコンパートメントの予定だけを読めます。** 人（とコンソール）はすべてのコンパートメントを見ます。コンパートメントのフォルダで動くプログラムは `cpt agenda --here` でそのコンパートメントの予定を読みます。
- **外のカレンダーは候補として入ります。** 取り込みの源（`cpt intake`）に `[intake.<名前>.agenda]` を書くと、その源の項目をカレンダーの予定として読み、そのコンパートメントの予定への**候補**を作ります。予定に入れるのは、人か `agenda` の規則が受け入れたときだけです。
  - JSON と iCalendar の終日予定では、終了日に最終日の翌日を指定します。例えば 2 月 28 日から 29 日までの予定は、開始を `2024-02-28`、終了を `2024-03-01` とします。1 日だけなら終了を省略できます。
  - 存在しない日付、開始日以前の終日予定の終了日、日付と時刻の混在は候補にできません。時刻付きの予定は時差を考慮して終了が開始以降になるようにします。ゾーンは `Z` または `+09:00` のような時差（時は 00〜23、分は 00〜59）を指定してください。
  - JSON の日時は前後の空白を除いて 64 バイト以内です。時・分・秒は各 2 桁で書きます（例 `2026-12-08T09:00:00.250+09:00`）。秒の小数部は数字だけを指定します。開始と終了の順序は小数部まで比較し、予定の一覧では従来どおり秒単位で扱います。
  - iCalendar で `event 2: DTSTART` と出た場合は、UID がある予定のうち 2 件目の開始日時を確認してください。UTC なら `20261208T000000Z`、現地時刻なら `20261208T090000` と書いて取り込み元に `zone` を設定します。日時に誤りがある場合、そのファイルからは候補を作りません。

  ```toml
  # company-a/.label.toml
  [intake.cal]                # 人が inbox/cal/ に .ics（Apple・Google・Outlook の書き出し）を置く
  kind = "drop"
  [intake.cal.agenda]
  zone = "+09:00"             # ゾーンの無い時刻（TZID 付き・floating）をどこの時刻とみなすか。無ければ読みません

  [intake.gcal]               # Google カレンダーをコネクタで読む（pull）
  kind = "pull"
  from = "chatgpt:google_calendar"
  tool = "search_events"
  items = "/events"
  id = "/id"
  [intake.gcal.agenda]        # 既定は Google の形（/summary、/start/dateTime か /start/date、/status = cancelled）
  # title = "/subject"; start = ["/begin"]; end = "/finish"; cancelled = { field = "/state", is = ["void"] }; kind = "event"
  ```

  - **候補の種類**：新しい予定は「追加」、時刻や件名が変わった予定は「変更」（今の予定との差を見せます）、カレンダーで取りやめられた予定は「取りやめ」です。どの予定から来たかは参照 `intake:<源>/<予定>` で結びます。
  - **人（または `agenda` の規則）が決めます**：`cpt agenda accept <候補> [--title …] [--at …]`（直してから入れられます）、`cpt agenda decline <候補> [--reason …]`。`cpt queue` にも「agenda」の判断として並び、コンソールの予定では点線で出ます。見送った候補は、カレンダーがまた変わるまで出し直しません。1つの候補を受け入れるのは1回だけです。人と規則（またはキューと端末）が同時に受け入れても、予定は1つです（候補の確かめ・予定への書き込み・決定の記録を、コンパートメントごとのロックの中で行います。取り込みが候補を書くときも同じロックを使うので、受け入れが上書きで消えることはありません）。
  - **記録**：候補は `<state>/agenda/<コンパートメント>.json`（ツリーの外）に置き、監査ログには候補を作ったこと・決めたこととハッシュだけを残します。見送りの理由もハッシュだけです。読めない予定（日時の形が違う、ゾーンが無い）は `agenda-unreadable` として残り、項目自体は取り込まれます。
  - **予定として読める大きさ**は JSON 1 項目または `.ics` 1 ファイルにつき 4 MiB までです。`.ics` は 500 件まで読みます。どちらかの上限を超えると、その入力からは候補を作らず `agenda-unreadable` を記録します。書き出す期間を短くするか、ファイルを分けてください。
  - **繰り返しの予定は広げません**：`.ics` の RRULE は最初の回だけ、動かした回は別の予定として読みます。決まった回だけ要るときは、カレンダー側で書き出す範囲を選んでください。
- **予定の取り込み（`cpt capture-audio`・`capture-camera`・`capture-window`）は中核の汎用の仕組みです。** 中核が受け持つのは、許可された機器から、許可か規則（`record`）が決めた予定の時間、またはその場の録音（`cpt capture-audio start`）の時間の中だけ録る・撮ることと、その安全装置（人か規則の開始、hold・Cedar の forbid・ブレーカーで止まる、監査ログ）です。それを何に使うか（会議の tick、文字起こし、議事録）は `projects/playground`、`projects/voice`、`kits/meeting-minutes` が持ちます。中核のコードに業務の語（`meeting`）が無いことは `tests/boundaries.rs` が確かめます。
  - **以前の名前からの移行（2026-12-10）：** `cpt meeting-audio`・`meeting-camera`・`meeting-window` は `cpt capture-audio`・`capture-camera`・`capture-window` に、出力のスキーマは `cpt.capture-audio/1` などに、許可のファイル `<config>/ext/meeting-audio.toml` は `<config>/ext/media.toml` に（拡張の名前は `media`。名前を変えたら `cpt ext accept` で受け入れ直します）、`devices.toml` の `[meeting_audio]` は `[media]` に、予定の参照 `meeting:<イベント>` は `capture:<イベント>` に、監査ログの `meeting-*` の行は `capture-*`（予定の ID は `event_id`）に変わりました。古い名前は受け付けません。変える前に録ったものは、`cpt capture-audio evidence` と `expire` には出ません（監査ログには残っています）。
- **会議の録音とつながります。** `--ref capture:<イベント ID>` を付けた予定は、Playground の `meeting-tick`（`calendar_agenda = true`）が会議の予定として読みます。取りやめれば収録しません。その収録の許可は `media.toml` の事前許可（`[[grants]]`）が決めます（`projects/playground/README.md`）。
- **会議の録音を規則で始める（`record`）。** 会議ごとの許可が無くても、カレンダーから入った予定なら、`record` の規則が録音を始められます。`cpt capture-audio capture <イベント>` の `<イベント>` は、予定の参照 `intake:<源>/<イベント>` の後ろの部分です。規則が始めるのは、次をすべて満たすときだけです。

  ```toml
  # <config>/ext/media.toml（人が受け入れたもの。cpt ext propose でも出せます）
  rule_record = true          # このコンパートメントの予定された会議を、規則が録音してよい（音声だけ）
  [cpt]
  scopes = ["company-a"]

  # <config>/autonomy.toml
  [[rule]]
  decision = "record"
  compartment = "company-a"   # 1つだけ（"*" は不可）
  source = "company-a/cal"    # この取り込み源のカレンダーから入った予定だけ
  daily = 3                   # 1日に始める会議の数（20まで）
  lead_minutes = 2            # 予定の開始の何分前から始めてよいか（10まで、既定0）
  grace_minutes = 5           # 開始の何分後まで始めてよいか（15まで、既定5）
  overrun_minutes = 10        # 予定の終わりの何分後に止めるか（30まで、既定0）
  # rule_accepted = true      # agenda の規則が受け入れた予定からも始める（既定 false：人が受け入れた予定だけ）
  mode = "live"               # 既定は影モード：始めたであろうことを記録するだけ
  ```

  - **予定から：** カレンダーの候補を受け入れた予定で、時刻がカレンダーの言うままのものだけです。受け入れたのは、既定では人（`person:…`）でなければなりません。`agenda` の規則が受け入れた予定からも始めてよいときは、人が `autonomy.toml` の `record` の規則に `rule_accepted = true` と書きます（書かなければ、規則が受け入れた予定からは始めず、`accept it yourself (cpt agenda accept), or write rule_accepted = true …` で断ります。判断はしないので `daily` も使いません）。誰が受け入れたかは、候補の記録（`decided_by`）と監査ログの `agenda-proposal-accepted` の `by` に残ります。手で時刻を動かした予定、カレンダーから来ていない予定、取りやめた予定からは始めません。`capture:` を予定に付けるのは人だけです。カレンダーが入れた予定（`intake:` の参照があるもの）を、`agenda` の規則は取りやめられますが、戻したり（`reopen`）変えたり（`change`）はできません。`intake:` の参照を付けることもできません（人が取りやめた会議を、規則が戻して録ることはありません）。
  - **許可は広げません：** 人が受け入れた `media.toml` の `rule_record = true` が無ければ始めません。規則の録音は音声だけで、カメラ、配信、再生はしません。画面は、人が `[screen]` に `rule_screenshots = true` と書いたときだけ撮ります（下の「会議の画面を撮る」）。区間の長さ（`segment_seconds`）や保存先も同じです。
  - **時間：** 始められるのは開始の前後の窓の中だけで、予定の終わりと `overrun_minutes` を過ぎた区間は録りません。いちど始めた会議の続きの区間は、規則が live のままで hold も Cedar の forbid も無い間だけ録ります（新しい判断はせず、`daily` は会議の数を数えます）。録音中の区間も、区間の始めと同じ確かめ（規則・`decision:record`・取り込み源・コンパートメントの hold、Cedar の forbid）を1秒ごとに行い、当てはまればその区間を止めて捨てます（次の区間を待ちません）。日付をまたいだ会議の続きでは、Cedar の `context.decided_today` はその日に始めた会議の数をそのまま数えます（前の日に始めたこの会議は含みません）。2つのプロセスが同じ会議を同時に始めても、判断は1つで、`capture-record-start` も1行です。規則が始めた会議を人が `capture` すると、規則の録音の続きになります（前後の幅と `capture-record-start` はそのままで、規則のブレーカーには数えません）。終わりが開始より前の予定や、長すぎる予定（11時間20分を超えるもの）は、判断の前に断ります（`daily` を使いません）。
  - **続けて行う会議を1つにしません：** 前後の幅は、同じコンパートメントの予定の隣の会議に入り込みません。`overrun_minutes` は次の予定の開始で止まり、`lead_minutes` は前の予定の終わり（前の会議を録っていれば、その録音の `until`）より前には戻りません。前の会議の録音が続いている間は、次の会議の開始を判断の前に断ります（`the meeting before it is scheduled or recorded until …`）。たとえば 10:10〜10:45 と 11:00〜12:00 を `overrun_minutes = 30` で録ると、前の会議は 11:00 で止まり、次の会議はそこから録ります。幅を付けない（既定の0）なら、間の 10:45〜11:00 の会話はどちらの録音にも入りません。幅を付けると、その幅の分は入ります。
  - **止める：** `cpt capture-audio stop <イベント>` で、その会議の録音を止めます（セッションの外なら誰でも。録音中の区間も次の確認（0.1秒ごと）で閉じ、そこまでに録れた音声は残します）。規則が始めた録音を、人が予定の終わりより前に止めると、ブレーカーがその規則を hold します（`rule:<id>`、解除は人の `cpt unhold`）。そのときは返事に `held` と `next` を付け、標準エラーにも hold したことと解除のしかたを出します。どの規則が始めたかは、その会議の最後の `capture-record-start` で決めます（カレンダーで時刻が動く前に別の規則が録った会議でも、いまの録音を始めていない規則は hold しません）。続けて失敗したとき（`[breaker] failures`）も同じです。`cpt hold` と Cedar の `forbid (principal, action == Cpt::Action::"record", resource == Cpt::Compartment::"company-a")` でも止まります。録音を始めたあとに足した forbid（や規則を影に戻すパック）も、次の区間と画面から止めます。`record` の規則は `autonomy.cedar` の permit では書けません（窓と件数を cpt が確かめるため）。
  - **会議が終わった（`done`）：** `cpt capture-audio done <イベント>` は「会議が終わった」です。録音を止めること（`stop` と同じ。録音中の区間は閉じて残します）に加えて、その会議の証拠をその時点で確定します（`evidence` の `ended = true` と `finished_unix`。それより後の区間は欠けに数えません）。Playground の `meeting-tick` は、予定の終わりを待たずにその会議をメモへ回します（`memo-eligible`）。会議が早く終わったのは規則の誤りではないので、人が `done` してもブレーカーは働きません。ブレーカーが働くのは「録音を止めて」（`stop`）のときだけです。`done` も `stop` と同じく、セッションの外なら誰でも実行できます（狭める方向だけで、録ったものをメモへ早く回すだけです）。止める向きなので、運用者のファイルが受け入れ待ちの間も `stop` と `done` は動きます。まだ始まっていない会議（カレンダーの開始か許可の開始より前）や、カレンダーにも許可にも無いイベントには断ります（録らないなら `stop`）。監査ログには `capture-audio-done`（`finished_unix`、規則、`early`）が残ります。
  - **記録：** 始めたとき、監査ログに `capture-record-start`（規則、会議、予定の項目、予定の時刻、録る範囲 `from`〜`until`、方針と `media.toml` の SHA-256）を残し、各区間は人の録音と同じ `capture-audio-start` に `by` と `rule` を付けて残します。判断は `decided` 行です。
  - **録音の証拠：** 会議ごとの許可が無い会議でも、`cpt capture-audio evidence <イベント>` は、検証できる監査ログにその会議の `capture-record-start` があり、人の `rule_record = true` が今も残っているときだけ、そこに書いた範囲（`from`〜`until`）で区間を確かめて返します。録音を始めていない会議や、人が `rule_record` を外した後は断ります。同じイベント ID で何度も始めた場合は、最後の回です。Playground の `meeting-tick` は `calendar_sources` で、カレンダーから入った予定もこの経路で録り、メモへ回します（`projects/playground/README.md`）。
- **その場の会議を録る（`cpt capture-audio start`）。** カレンダーの予定も会議ごとの許可（`[[grants]]`）も無い会議を、今から録れます。人が `media.toml` に `adhoc_minutes` を書いて受け入れておくと、その長さまでの録音を、人か `record` の規則が始められます。

  ```toml
  # <config>/ext/media.toml（人が受け入れたもの）
  adhoc_minutes = 120         # その場の録音を許す。1回の長さの上限（1〜720分）。音声だけ

  # <config>/autonomy.toml（プログラムに始めさせるときだけ）
  [[rule]]
  decision = "record"
  compartment = "company-a"   # 1つだけ
  adhoc_minutes = 60          # この規則が始めるその場の録音の長さの上限（1〜720分）
  daily = 3                   # 1日に始める数（20まで）
  mode = "live"               # 既定は影モード
  ```

  ```sh
  cpt capture-audio start standup-1203 --minutes 30   # 今から30分まで（省略すると adhoc_minutes まで）
  cpt capture-audio capture standup-1203              # 区間を1つ録る（Playground の meeting-tick が繰り返し呼びます）
  cpt capture-audio done standup-1203                 # 会議が終わった：録音を止め、証拠を確定する
  cpt capture-audio recordings                        # その場の録音の一覧（録音中か、止めたか）
  ```

  - **イベント ID は自分で付けます**（英数字と `-`・`_`、128文字まで）。1つの ID は1つの会議です。許可やカレンダーの予定にある ID、いちど録った ID では始めません（`recorded already`）。
  - **一度に1つ：** そのコンパートメントで、ほかの録音（その場の録音、カレンダーの会議の録音、許可の時間の中の会議）が動いている間は始めません。その場の録音が動いている間は、カレンダーの会議の録音も始めません。どちらも、開始の確かめから開始の行までを1つのロックで囲みます。
  - **誰が始めるか：** 人（端末か、人が許したコンソール）、またはセッションの外のプログラムで `adhoc_minutes` のある live の `record` の規則です。規則の上限より長い録音は頼めません（`--minutes` を規則の上限以下にします）。カレンダーの `record` の規則（`source` のあるもの）はその場の録音を始めず、その場の規則（`adhoc_minutes` のあるもの）はカレンダーの予定を始めません。その場の規則には `source`・`lead_minutes`・`grace_minutes`・`overrun_minutes`・`rule_accepted` を書けません。セッションは始められません。
  - **続きの区間：** `cpt capture-audio capture <イベント>` が、開始の行の `from`〜`until` の中だけ区間を録ります。人の `adhoc_minutes` を外した後、`stop` か `done` の後は録りません。規則が始めた録音は、規則が live で、hold も Cedar の forbid も無い間だけ録り、録音中も毎秒確かめます（カレンダーの会議と同じ）。入力機器は、始めた後に `cpt capture-audio select <イベント>` で選べます。
  - **終わる：** 予定の終わりが無いので、会議が終わったら `done` を使います（`until` まで待たずに証拠が確定し、`meeting-tick` がメモに回します）。`stop` は録音を止めるだけで、証拠は `until` で確定します。人がその場の録音を止めても、規則のブレーカーは働きません（予定より早く止めたことにはならないため）。
  - **記録と証拠：** 始めたとき、監査ログに `capture-record-start`（`adhoc = true`、`from`、`until`、`minutes`、規則、判定者、方針と `media.toml` の SHA-256）を残します。規則の判断は `decided` 行（`what = "adhoc"`）です。`cpt capture-audio evidence <イベント>` は、人の `adhoc_minutes` が残っている間、その範囲で区間を確かめて返します。カメラ、配信、再生、画面の撮影はしません（音声だけ）。
  - **一覧：** `cpt capture-audio recordings` は、録音中か、終わって7日以内のその場の録音を返します（`event`、`from`、`until`、`running`、`stopped`、`rule`、`by`）。
- **録音の区間とトラック。** `media.toml` で、区間の長さ、保存の形、録音中のスリープ防止を決めます（人が受け入れたもの。規則の録音も同じ設定です）。

  ```toml
  segment_seconds = 300       # 1回の録音の長さ（3〜300秒）
  tracks = "split"            # "stereo"（既定。1つの WAV、左マイク・右ループバック）か、"split"（トラックごとのモノラル WAV）
  keep_awake = "/usr/bin/caffeinate"   # 録音している間だけ、アイドルスリープを止める（任意。Linux は /usr/bin/systemd-inhibit、Windows は powershell.exe の絶対パス）
  ```

  - **区間は許可の終わりを越えません：** 区間の終わりは、許可（または規則の `until`、次の会議の開始）までに切ります。`stop` と `done` では、録音中の区間をその場で閉じ、そこまでに録れた分を残します（監査ログと証拠に `closed_early`）。hold、登録の変更、時間切れのときは、途中の音声を残しません。
  - **60秒を超える区間はドライバーが宣言したときだけ：** 組み込みのドライバー（と、この版からビルドした WASM ドライバー）は `meeting-audio-segments-300` を宣言します。宣言の無い古い WASM ドライバーでは、60秒を超える区間を録る前に断ります（作り直すか、`segment_seconds` を60以下にします）。ステレオ・トラック別のどちらも、cpt がドライバーの収音を分けて書くので、古いドライバーでも使えます。
  - **トラック別（`split`）：** 区間ごとに `<イベント>-<枠>-mic.wav` と `<イベント>-<枠>-loopback.wav` を書き、それぞれの SHA-256 を監査ログ（`capture-audio-recorded` に `track`）に残します。`cpt capture-audio evidence` の `artifacts` には `track = "mic" | "loopback"` 付きで1つずつ並び、両方そろって確かめられた枠だけが録れた枠です（片方が欠ければ `missing_audio_slots` に入ります）。Voice と `segment-monitor` はどちらの形も読みます。
  - **スリープ防止：** `keep_awake` を書くと、区間を録っている間だけ、ドライバーの `meeting-audio-keep-awake` の手順を動かし、区間が終われば止めます。macOS は `caffeinate -i -w <cpt のプロセス ID>`、Linux は `systemd-inhibit --what=idle:sleep … tail --pid=<cpt のプロセス ID> -f /dev/null`（systemd-logind が要ります）、Windows は PowerShell で `SetThreadExecutionState` を立てて `Wait-Process -Id <cpt のプロセス ID>` で待ちます。cpt が落ちても、そのプロセスを待つのでそのプログラムも終わります。始めたときと止めたときを監査ログに `capture-audio-keep-awake`（`on`、`status`）として残します。ドライバーが宣言していなければ `unavailable` と残して録音は続けます。書かなければ何もしません。
  - **プログラムは絶対パスで：** `keep_awake`、`ffmpeg`、`ffplay` は絶対パスで書きます。`cpt ext propose` で名前だけ（`ffmpeg = "ffmpeg"`）を書いた案は断り、PATH で見つかった絶対パスをエラーに出します。受け入れ済みの `media.toml` に名前だけの設定があれば、`cpt ext check` の `warnings` が書き直すパスを出します（[拡張の許可](../extending.md)）。
- **外部への継続音声 I/O の invocation。** 外部の音声モデルへライブ音声を送るプログラムは、まず `cpt capture-audio begin-stream <イベント> --to <ホスト>`、ファイルのリプレイは `begin-replay <イベント> --to <ホスト> --file <パス>` を呼びます。返事は従来の `slot`・`expires`・`registration_sha256` に `invocation` を添えます。`invocation` は秘密ではなく、それだけでは何も許さない公開 ID です。実際の許可はこれまでどおりイベントの `stream`・`playback`・`destinations`・`replay_files`、コンパートメントの `allow`、登録版、時間です。リプレイの invocation はその1つのファイルに結び付き、録音区間ではなくイベントの許可時間全体で終わります（最長12時間の grant と同じです）。
  - 継続コマンド（`stream`・`stream-mono`・`play-controlled`）は、`--authorization <slot> <expires> <registration_sha256> <invocation>` の4つ目で invocation を受け付けます（3つだけの従来形も読みます）。cpt はデバイスを開く前と開いている間、invocation が同じイベント・送信先・枠・登録版のもので、まだ終わっていないことを確かめます。違っていれば開かず、終わっていればホスト側でデバイスの backend を止めます。
  - 再確認は `check-stream ... --invocation <id>` または `check-replay ... --invocation <id>` です。末尾の `--watch` は同じプロセスで照合を繰り返します。標準入力に1バイトの `0x01` を渡すたびに最新の許可を照合し、許可時だけ標準出力に `0x01` を返します。拒否や不正入力で異常終了し、入力終了で監視を終えます。`cpt capture-audio end-io <invocation>` はその invocation だけを終わらせます。権限を狭めるだけなので人専用にはせず、同じコンパートメントから運用者プログラムも使えます。繰り返し呼んでも `ended` です。会議全体を止める従来の `stop`・`done` とは別で、録音そのものは続きます。
  - 記録は `<state>/capture-io/`（管理ツリーの外）に置き、ライブは録音区間の終わり、リプレイはイベントの許可時間の終わりで無効になります。監査ログにはライブ開始が `capture-io-begin`、リプレイ開始が `capture-replay-start`、終了が `capture-io-end` として、invocation、イベント、送信先、リプレイのファイル、枠、登録版だけ残ります。ファイルのリプレイはデバイスを開かないので、失効そのものは cpt が行い、送信停止は Voice など利用側の再確認で効きます。ライブの収音・再生デバイスは cpt が再確認するので、クライアントの協力が無くても backend は止まります。
- **残す日数（`keep_days`）。** `media.toml` に `keep_days = 30`（1〜3650）と書くと、`cpt capture-audio expire` が、監査ログの `capture-*-recorded` に cpt が書いたと残っているファイル（音声と画面）のうち、枠がその日数より前のものを、保存先の中にあるときだけ消し、`capture-artifact-expired` を残します（`{"status":"expired","removed":[...]}`）。人が置いたほかのファイルは消しません。書かなければ何も消しません（`"status":"kept"`）。Playground の `meeting-tick` は、live のとき毎回これを呼び、Voice の文字起こしも同じ日数で消します（`projects/voice/README.md`）。
- **会議の画面を撮る（`cpt capture-audio screen`）。** 会議のウィンドウ（Teams、Zoom など）を、前面に無くても撮ります。人が別のウィンドウで作業していても、撮るのは会議のウィンドウだけです。

  ```toml
  # <config>/ext/media.toml（人が受け入れたもの）
  [screen]
  apps = ["com.microsoft.teams2", "us.zoom.xos"]   # 撮ってよいアプリ（macOS はバンドル ID、Linux はウィンドウのクラス、Windows はプロセス名）。最初のものが既定
  interval_seconds = 60       # 何秒に1枚か（10〜600、既定60）。音声の segment_seconds とは別
  dedupe_distance = 4         # 直前に残した画像との差がこのビット数以下なら残さない（0〜16、既定4。64ビットの指紋）
  rule_screenshots = false    # record の規則が始めた録音でも撮るか（既定 false）
  title = "Weekly sync"       # --title が無いときに探すタイトルの一部（任意）
  ```

  - **撮る：** `cpt capture-audio screen <イベント> [--app <アプリ>] [--title <タイトルの一部>]`（`cpt.capture-audio/1`）。`--app` は `apps` にあるものだけで、無いものは撮る前に断ります。`--title` は、同じアプリの中から選ぶための絞り込みです。`--title` が無いときは `[screen] title` を使います。どちらも無ければアプリのどのウィンドウでも撮るので（チャットの窓かもしれません）、返事と監査ログの `capture-screen-start` に `any_window = true` と出します。会議とチャットが同じアプリなら `title` を書いてください。撮るのは `devices.toml` の `app-window` の backend です（組み込みはありません。見本は `projects/playground/screen/` に、macOS は `macos-app-window.swift`（ScreenCaptureKit の1ウィンドウだけのフィルター）、Linux（X11）は `linux-app-window.sh`（xdotool・xprop・ImageMagick の import）、Windows は `windows-app-window.ps1`（PrintWindow）。Wayland はほかのアプリのウィンドウを渡さないので、見本はありません）。backend が撮ったと言うウィンドウのアプリやタイトルが違えば、何も残しません（`window-mismatch`）。backend に与える時間は最長15秒で、許可の終わりまでです（終わりを過ぎて画面を読まないよう、そこで止めます）。
  - **いつ撮れるか：** 会議ごとの許可（`[[grants]]`）のある会議はその時間の中だけ。許可の無い会議は、人の `rule_record = true` のもとで録音を始めた範囲（監査ログの `capture-record-start` の `from`〜`until`）の中だけです。規則が始めた録音は、さらに `rule_screenshots = true` が要り、規則が live で hold も Cedar の forbid も無い間だけです（新しい判断はしません）。`cpt hold`、`cpt capture-audio stop` でも止まります。
  - **間隔：** 許可の範囲を `interval_seconds` ごとの枠に分け、枠に1回だけ撮ります（同じ枠で2回目は `already-taken`）。Playground の `meeting-tick` は、`[screen]` があると録音のたびに頼み、間隔は cpt が守ります。
  - **同じ画像は残しません：** 撮った画像の指紋（灰色にして 9×8 に縮めた差分ハッシュ）を、直前に残した画像の指紋と比べ、`dedupe_distance` 以下なら残さず `unchanged` を返します。同じスライドが映っている間は増えません。
  - **記録：** 残した画像は録音と同じ `output` に `<イベント>-<枠>-screen.png` で置きます。監査ログには `capture-screen-start`、`capture-screen-recorded`、`capture-screen-skipped` を残し、画像の SHA-256 と指紋、アプリ、ウィンドウのタイトルのハッシュ、規則だけを書きます。画像そのものとタイトルの文字は残しません。
  - **証拠：** `cpt capture-audio evidence <イベント>` の `artifacts` に `kind = "screen"` として、枠（`slot`）、撮った時刻（`captured_unix`）、ファイル、確かめた状態が並びます。`screens` に残した数（`kept`）と、同じ画像として残さなかった数（`skipped`）が出ます。議事録の書き手は、これで「いつ何のスライドが映っていたか」を書けます（`kits/meeting-minutes`）。文字の読み取り（OCR）はしません。

<a id="def"></a>

## 定義：コンパートメントごとに入れる型付きのデータ（`cpt def`）

デザイン、用語集、議事録の書式など、コンパートメントごとに違うデータは、キットに入れずに、コンパートメントが必要なものだけを1つずつ入れます。キットや `projects/` のプログラムは、要るデータを型で探します。

```toml
# glossary-staff.toml（人の手元のファイル）
schema = "cpt.glossary/1"     # cpt.<型>/<版>
name = "staff"                # 小文字・数字・- と _。同じ型をいくつ入れてもよい
description = "会議に出てくる人の名前"   # 任意
[[term]]                      # ここから先は型の持ち主（キットなど）が決める。cpt は読まない
say = "やまだ"
means = "山田"
```

- **入れる・変える・外す。** `cpt def add <コンパートメント> <ファイル>`、`cpt def change <コンパートメント> <ファイル> [--was <sha256>]`、`cpt def remove <コンパートメント> <型> <名前>`（`cpt.def/1`）。人の判断ですが、`decision = "define"` の規則でコンパートメントごとに任せられます（新しい規則は影モードから）。セッションからは、規則があってもできません。入れる文面は、取り込みと同じくフィルター（段階 `intake`）に通します（ツリーの外のファイルも中のファイルも）。どのセッションも定義を読むので、印（flag）でも入れません。人が中身を確かめて `cpt filter pass <c> <sha256> --reason "…"` で通してから、もう一度入れます。refuse になった文面は入れられません（直して入れます）。
- **変更を提案する。** `cpt def propose <コンパートメント> <ファイル> --why "<1行>" [--was <sha256>]`（セッションは自分のコンパートメントの定義だけ。ほかのコンパートメントの情報を読んだセッションは、MCP ツール `propose_definition` でも提案できません）。案は `cpt queue` に判断 `define` として並び、人が一語（apply）で適用します。規則に任せるときは、セッションの外のプログラムが `cpt def apply <案>` を流し、そのコンパートメントの live の `define` 規則が決めます。どちらも `cpt def change --was <案の base>` と同じ書き込みで、フィルターを通し、案の後に定義が変わっていれば断ります。
- **cpt が確かめるのは頭だけです。** `schema` が `cpt.<型>/<版>` の形か、`name` の形、大きさ（256 KiB まで）、TOML として読めるか。型の意味は解釈せず、型の名前で振る舞いを変えません。中身はそのまま置きます。
- **置き場所はコンパートメントの中です。** `<コンパートメント>/defs/<型>/<名前>.toml`。`defs/` は `inbox/`・`out/`・`share/` と同じく、セッションが書けない領域です。セッションは自分のコンパートメントの定義と common の定義を読めます（ファイルとして、または `cpt def list` / `show`、MCP の `definitions`）。他のコンパートメントの定義は読めません。common に入れた定義は、すべてのコンパートメントから読めます。
- **他のコンパートメントのファイルからは入れません。** 他のコンパートメントのフォルダにあるファイルや、他のコンパートメントの情報の印が付いたファイルは断ります（先に `cpt share` や `cpt release`）。
- **記録。** 入れる・変える・外すたびに、監査ログに `def-added`・`def-changed`・`def-removed` を、型・名前・sha256・決めた人と一緒に残します。中身は残しません。
- **見る。** `cpt def list [<コンパートメント>] [--type <型>]`（`cpt.def-list/1`）、`cpt def show <コンパートメント> <型> <名前>`（`cpt.def-show/1`：本文と、中身を JSON にしたもの）。
- **型は慣例で、持ち主はキットとプロジェクトです。** 議事録キット（`kits/meeting-minutes`）は次の型を使います。型の中身はキットの `types/` に書いてあり、cpt はどれも特別扱いしません。

  | 型 | 中身（キット側の慣例） |
  |---|---|
  | `cpt.design/1` | HTML のデザイン（色、書体、テンプレート） |
  | `cpt.glossary/1` | 人の名前や用語の表記 |
  | `cpt.minutes-format/1` | 議事録の書き方の規則 |
  | `cpt.edition/1` | 社内版と公式版の作り分けの規則 |
  | `cpt.source-ledger/1` | そのコンパートメントで、どの情報をどのサービス・方法で取れるか |

### 議事録キット（`kits/meeting-minutes`）

会議の録音から議事録を作る一式です（`cpt.kit/2`）。`cpt kit install kits/meeting-minutes` で、skill（`minutes-writer`、`minutes-check`、`materials-prep`）を `common/knowledge/skills/` に、プログラム（`render-minutes.py`、`segment-monitor.py`、`minutes-lint.py`、`materials-prep.py`、`meeting-hint.py`。cpt は Python のクライアント `cpt_client.py` の写しを通して呼びます）を `<config>/kits/meeting-minutes/bin/` に入れます。プログラムに渡す定義は `cpt def show` の答え（`cpt.def-show/1`）だけで、定義の TOML ファイルは読みません。

- **必要な定義：** `cpt.minutes-format/1` が必須、`cpt.design/1`・`cpt.glossary/1`・`cpt.edition/1`・`cpt.source-ledger/1` は任意です。`cpt kit status meeting-minutes --compartment <c>` が、足りない必須の型を示します。
- **Work は1つ：** ラベルに採る要求は、文字起こしを置く `[intake.transcripts]` と、議事録の Work を開く `[recipe.minutes]`（成果物 `work/minutes/<sid>.md`、書き手 `minutes-writer`、確認役 `minutes-check`）だけです。HTML や社内版・公式版は、受理した議事録から `render-minutes` で作る派生物で、別の Work は作りません。
- **プログラム：** `render-minutes` は Markdown の議事録を、外部のものを何も読み込まない1つの HTML にします（デザインがあれば色と書体、版の規則があれば節を外す・伏せる）。`segment-monitor` は `cpt capture-audio evidence` の答えを読み、閉じた区間の無音・片方のトラックの無音・欠けを報告します（録音には触れません）。
- **資料の台帳：** `materials-prep.py` は、会議（予定の `capture:<イベント>`）ごとに、コンパートメントの `cpt.source-ledger/1`（どの情報を、どのサービス・方法で取り出せるか）に書いた方法だけで資料を取り、そのコンパートメントの `inbox/materials/`（`[intake.materials]`、`drop`）に、取ったものの記録（接続、道具、元の ID、sha256）と一緒に置きます。接続の道具は `cpt act read` で呼び、`confirm = true` の資料は人が質問キューで yes と答えるまで探しもしません。台帳が無ければ何も取りません。Box は読み取り専用のコネクタ [`cpt-box`](../../projects/box/README.md) で読みます。資料の取り込み元にはレシピが無いので、Work は議事録の1つだけです。
- **認識のヒント：** `meeting-hint.py` が用語集の正しい表記と資料の固有名詞を、Voice の `--prompt-file`（whisper.cpp のプロンプト、1024バイトまで）にします。
- **録音しながらの文字起こし：** Voice の `transcribe-progress`（Playground の `meeting-tick` の `[meeting_tick.transcribe]` から録音のたびに）が、cpt が確かめた閉じた区間を、ハッシュで覚えて一度だけ、言語ごとに（日本語と、Whisper の英訳）文字起こしし、`[HH:MM:SS] mic|loopback: …` の原本と、言いよどみや認識の繰り返しを機械的に除いた整形版を書き足します。原本は記録として残し、書き手は整形版を読みます。中核には何も足していません（証拠は `cpt capture-audio evidence`、言いよどみの一覧は `cpt def` の `fillers` で読みます）。
- **レビューと更新：** 人は `cpt-console gui` の作業パネルの「レビューする」で、届いた議事録（と、横に描いた HTML を、スクリプトの動かない枠で）を読み、行を直し、選んだ文にコメントして保存します。保存1回が **新しいレビューの回** 1つで、`inbox/reviews/<sid>--<work>--review-NNN.json`（`[intake.reviews]`、`drop`、レシピなし。`cpt.artifact-review/1`）に番号順に置き、前の回を上書きしません。レビューは新しい Work を開かず、人が同じ Work を `cpt work review <id> --verdict rework` で差し戻します（理由は回から作った文が判定の欄に入っています）。書き手は全部の指摘を議事録に反映し、回ごとの対応を `work/minutes/<sid>.review-log.md` に書きます。`minutes-lint.py --review <回> --log <ログ>` が答えていない指摘を見つけ、`cpt-console review <c> <work>` が回の履歴（`cpt.artifact-review-history/1`）を出します。
- **スリープ防止：** `media.toml` の `keep_awake` を書くと、区間を録っている間だけドライバーの手順でスリープを防ぎます（蓋を閉じたときのスリープは防ぎません）。流れと議事録の決まりは `kits/meeting-minutes/README.md` に書きました。

<a id="console"></a>

## 人のコンソール（`cpt-console`）

待っていること・作業・セッション・コンテクスト・決定・監査ログを1つの画面で見ます（`projects/console`）。`cpt-console gui` はこの機械のブラウザで開く GUI、`cpt-console show` は同じものをテキストで出します。見た目とレイアウトは `<config>/console.toml`（GUI と TUI で共通、GUI から編集可）、パネルを書くプログラムや表示スクリプトは承認制の `<config>/ext/console.toml` です。cpt の判断はコンソールでは答えず、そのコンパートメントのフォルダで端末を開きます。届いた Work の成果物（Markdown）は「レビューする」で、行を直し・選んだ文にコメントして、レビューの回（`cpt.artifact-review/1`）としてそのコンパートメントの `inbox/reviews/` に新しいファイルで残せます（人の許可のあるコンソールだけ。判定は `cpt work review`）。詳しくは `projects/console/README.md`。

<a id="device"></a>

## 本人の機器：self に集めてコンパートメントへ振り分ける（`cpt device`、`cpt focus`）

管理ルートで初めて作る場合は `cpt new self --personal` を使います。名前は任意です。`cpt new self` だけなら通常の区画です。既存の区画は自動で変更しません。本人用がほかにないことと既存データの用途を確認し、必要な場合だけラベルの先頭に `personal = true` を置きます。本人用の作成だけで機器や AI が有効になることはありません。

1. `cpt guide` の `input_flow` または Console の設定ホームで本人用の区画を確認し、`cpt device list` で利用候補を調べます。OS の許可は実際に使う機器ごとに確認します。
2. 下の例から必要な入力元と受け手だけを設定します。受け手で仕事を開く場合は受信側の入力元をレシピの `on` に指定します。`cpt intake status` の `armed` は入力の準備状況です。`manual_recipes` の仕事は手動で進め、AI に渡す場合は `cpt work run --compartment company-b --role <役割> <id>` とします。
3. `cpt device status` で作業先を確認します。設定ホームの「経路を再確認」または `cpt guide` で、作業先の受け取り設定と期限も確認します。作業先を参照する機器で `focus_receiver` が空なら、その作業先には届きません。受け取り設定があっても振り分け規則との不一致や期限切れで本人用に残る場合があります。撮影できるテスト用の内容で1件試し、保存先と `cpt work list --compartment company-b` を確認します。終わったら `cpt focus --clear` で作業先を解除します。提出後は `cpt work review --compartment company-b <id>` で内容を確認し、`cpt audit verify` で履歴の整合性を検証します。

画面・マイク・カメラは、本人のものです。どのコンパートメントの情報も映るので、コンパートメントのセッションには直接触らせません。cpt が撮って、本人のコンパートメント（ラベルに `personal = true`）にいったん集め、人が書いた規則と「今の作業先」でコンパートメントに振り分けます。混ざった受信箱と同じ形です。

```toml
# self/.label.toml
personal = true                 # 本人のコンパートメント（ツリーに1つだけ）

[intake.screen]
kind   = "device"
device = "screen"               # 画面全体：どのコンパートメントのウィンドウも映るので、振り分けず self に残す

[intake.win]
kind   = "device"
device = "window"               # 前面のウィンドウ：cpt focus のコンパートメントへ（受け取ると書いていれば）
every  = "10m"                  # 書いたときだけ、poll や定期実行のたびに撮る（書かなければ人が撮るときだけ）

[[intake.win.route]]            # アプリ名やタイトルでも振り分けられる（OS が返す事実だけ）
to    = "company-a"
field = "/app"
any   = ["Figma"]

# company-b/.label.toml（受け取る側）
[intake.screen-in]
kind = "routed"
from = "self/win"
```

- **今の作業先（`cpt focus company-b`）：** 人が決めます。セッションの中からは変えられません。
  - 作業先は2時間で切れます（`--for 30m` などで変えられ、最長12時間）。忘れたままの作業先に、翌日の画面が送られないようにするためです。
  - 人が `cpt device capture` で撮ったものは、作業先のコンパートメントに送ります（規則があれば、作業先と一致するとき）。
  - `every` で定期的に撮ったウィンドウは、作業先だけでは送りません。そのときの前面がどのコンパートメントのものか分からないからです。アプリ名やタイトルの規則が作業先と一致したときだけ送ります。
  - 撮った後にもう一度前面のウィンドウを調べ、撮る前と変わっていたら、その画像は捨てます。
- **送らないとき：**
  - 規則と作業先が違うコンパートメントを指すとき（例：作業先は B社だが、Figma の規則は A社）
  - どちらも無いとき
  - 相手のラベルに受け取る取り込み口が無いとき

  どの場合も self に残します。画面全体は、作業先があっても self に残します。
- **置き場：** 画像は `inbox/<源>/<id>.png` に置き、そのとなりに、OS が答えたこと（アプリ名、ウィンドウのタイトル、撮った時刻、作業先）を `<id>.json` として置きます。振り分けたものは self には残しません。受け取ったコンパートメントのレシピが、作業を開きます。
- **記録：** 監査ログには、置いた場所とハッシュだけを残します。ウィンドウのタイトルは残しません（メールの件名などが入るため）。
- **OS ごとの撮り方：**
  - macOS：`screencapture`。前面のウィンドウの位置は `osascript` で調べます。
  - Linux（X11）：`import` と `xdotool`。前面のウィンドウのアプリ（WM_CLASS のクラス）は `xprop` で調べます（Ubuntu 24.04 の xdotool には `getwindowclassname` が無いため）。
  - Windows：PowerShell で撮ります。前面のウィンドウ（`windows-window`）は、user32 でプロセス名・タイトル・位置を調べ、その範囲を撮ります。

  どれも、実行するコマンドを組み立てるのは `cpt-adapter` の組み込みのドライバ（`driver::devices`）です。どの OS の分も、組み立てる命令をユニットテストで確かめています。
  - **変わったこと（Linux の前面ウィンドウ）：** `x11-window` は `xprop`（x11-utils）も要るようになりました。無い機械では `cpt device list` がそう言い、前面のウィンドウを撮りません。入れてください（`apt install x11-utils`）。
- **人が許すこと：** macOS では、cpt を動かす端末（またはアプリ）に「画面収録」と「アクセシビリティ」の許可が要ります。cpt からは付けられません。許可がないと、デスクトップの背景だけが撮れることがあります。

```sh
cpt device list                # この機械で撮れる機器と、要るもの
cpt focus company-b            # 今は B社の作業（2時間。--for 4h、cpt focus --clear で解除）
cpt device status              # 本人のコンパートメント、作業先、機器の取り込み口
cpt device doctor              # 人か capture の規則：各機器を1回撮って、すぐ消す（撮れるかの確認）
cpt device capture win         # 人か capture の規則：今すぐ1枚撮って、振り分ける
```

- **マイクとカメラ：** 画面と同じく、self に集めて、今の作業先のコンパートメントへ振り分けます。どちらも、`cpt device capture` で頼んだときだけ動きます（`every` は書けず、`cpt intake poll --now` でも動きません）。頼めるのは人か、その源を名指しした live の `capture` の規則です（例：`[[rule]] decision = "capture"`、`compartment = "self"`、`source = "self/mic"`）。影モード、hold、Cedar の forbid、ブレーカーで止まり、決めたことは監査ログに残ります。振り分けの規則（route）は書けず、作業先だけで決めます。
  - マイクは `seconds`（1〜60秒、既定10秒）の WAV です。
  - カメラは写真1枚（JPEG）です。
  - どちらも ffmpeg で撮ります。`input` で使う機器を選べます。Windows では、機器の名前の指定が要ります。
  - macOS では、端末に「マイク」「カメラ」の許可が要ります。Windows では「設定 > プライバシーとセキュリティ」の「マイク」「カメラ」で、デスクトップアプリに許可します。

```toml
# self/.label.toml
[intake.mic]
kind    = "device"
device  = "microphone"
seconds = 15
[intake.cam]
kind   = "device"
device = "camera"
```

- **スピーカーを貸す：** 出力の機器は、本人がコンパートメントに貸します。
  - 本人のラベルに `[lend] speaker = ["company-b"]`、コンパートメントのラベルに `devices = ["speaker"]` と書き、両方がそろったときだけ、そのコンパートメントのセッションに `device_speak` の道具が出ます。役割の `devices = []` で使えなくもできます。
  - 同時に話すのは1社だけです。ほかのコンパートメントが使っている間は断り、`cpt device status` に、今どのコンパートメントが使っているかが出ます。
  - 1回に読み上げるのは 2000 文字までです。
  - 使うたびに、断ったときも、監査ログに文字数とハッシュを残します。本文は残しません。
  - 読み上げには、macOS は `say`、Linux は `espeak-ng`、Windows は SpeechSynthesizer を使います。Windows では、ファイルの場所に引用符（`'` と、PowerShell が同じに扱う `‘` `’` `‚` `‛`）があれば断ります。
- **機器の実装の差し替え（seam）：** 機器をどう動かすかは、seam（差し込み口）に分けています。Kyberion の `screen.capture-backend` や音声の seam と同じ考え方です。
  - Windows の [メディアワーカー](../../adapters/windows-media/README.md#マイクスピーカーカメラ) は `devices.toml` に登録できます。WASAPI でマイク・スピーカー出力を録音し、MediaCapture でカメラの静止画を撮れます。
  - **backend：** 機器ごとに、backend が複数あります。backend は、名前、動く OS、要るプログラム、人が付ける許可、優先度、そして実行する命令の組み立てを持ちます。
  - **組み込み：** macOS は `screencapture`・`osascript`・ffmpeg（avfoundation）・`say`、Linux は X11 の `import`・`xdotool`、Wayland の `grim`、ffmpeg（alsa・v4l2）・`espeak-ng`、Windows は PowerShell・ffmpeg（dshow）・SAPI です。画面とウィンドウの撮り方、マイクとカメラの録り方、読み上げ方（どのプログラムを、どの引数で動かすか）は、中核ではなく `cpt-adapter` の組み込みのドライバ（`driver::devices`）が決めます。要る環境変数（X11 は `DISPLAY`、Wayland は `WAYLAND_DISPLAY`）と優先度も、ドライバが持ちます。seam が頼むのは、画面全体かウィンドウか（ウィンドウなら位置か ID）、機器・入力・秒数、書き出すファイル、読み上げるファイルだけです。
  - **会議の録音の機器：** `cpt capture-audio` が動かす命令も、OS ごとに承認されたドライバ（`driver::media::approved`）の計画だけです。macOS は AVFoundation、Linux は PulseAudio（PipeWire の pipewire-pulse でも）と Video4Linux2、Windows は DirectShow です（下の「OS ごとの会議の録音」）。WASM のドライバを登録しても、同じツールを名乗り、同じ計画を出すものしか動きません。`media.toml` のプログラムの絶対パスは、そのドライバのツールの名前で書きます（`ffmpeg = "..."`、再生は `ffplay = "..."`）。
  - **OS ごとの会議の録音：** 入力は、一覧（`cpt capture-audio devices`）の `uid` で選びます（`microphone = { uid = "..." }`）。Linux と Windows は、その名前で機器を開きます。
    - **macOS：** AVFoundation。相手の声（ループバック）は BlackHole などの経路を入力として選びます。
    - **Linux：** PulseAudio の源（`ffmpeg -sources pulse`）。`uid` は源の名前です。相手の声は、出力の「モニター」（`<出力>.monitor`）を選びます。カメラは Video4Linux2（`uid` は `/dev/video0` など）。PipeWire の機械は pipewire-pulse があれば同じです。
    - **Windows：** DirectShow（`ffmpeg -list_devices true -f dshow -i dummy`）。`uid` は機器の別名（`@device_cm_…`）、無ければ名前です。名前に `:` や `"` があれば開きません（別の機器を名指しできるため）。相手の声は、ループバックの機器（サウンドの設定で有効にした「ステレオ ミキサー」、または VB-CABLE などの仮想ケーブル）を選びます。ffmpeg の DirectShow は、出力そのものは録れません。
    - **長さ：** PulseAudio と DirectShow の時刻は壁時計なので、区間の長さは時刻（`-t`）ではなくサンプルの数（`atrim=end_sample`）で決めます。AVFoundation は今までどおりです。
    - **配信（`stream`・`stream-mono`）** は、macOS と Windows では [CPAL](../../projects/playground/README.md#cpal-でのライブ入力) が標準です。Linux の標準ビルドは登録した `ffmpeg`・`ffplay` を使い、CPAL は `--features cpal-alsa` を付けたビルドで使えます。外部プログラム経由の入力は Unix 用です。配信は保存用の区間をまたいで許可時間内で継続します。録音用の選択とは別に `inputs` で一覧を取得し、`select <event-id> --stream` で機器を指定します。
  - **選び方：** `<config>/devices.toml` の `[use]` に書いたものを使います。書いていなければ、その機械で動くもののうち、運用者が足した backend を優先し、その次に優先度の高い組み込みを使います。Wayland では `grim` が X11 の `import` より先です。
  - **運用者が足す：** `devices.toml` に、機器ごとに決まった置き換えだけを使う命令として書きます。命令の各語は、そのまま1つの引数になります（シェルを通しません）。

  ```toml
  # <config>/devices.toml（運用者のもの。connections.toml と同じ扱い）
  [use]
  camera = "imagesnap"
  [backend.imagesnap]
  device  = "camera"
  os      = ["darwin"]
  command = ["imagesnap", "-q", "-d", "{input}", "{out}"]
  ```

  | 機器 | 使える置き換え |
  |---|---|
  | screen | `{out}` |
  | window | `{out}`、`{x}`、`{y}`、`{w}`、`{h}`、`{window_id}`（ほかに `probe` が要ります。前面のウィンドウの「アプリ名 TAB タイトル TAB 位置」を表示する命令です） |
  | app-window | `{out}`、`{app}`、`{title}`（前面に無くてもよい、そのアプリのウィンドウ。撮ったウィンドウの「アプリ TAB タイトル TAB ID」を表示します。組み込みはありません。`cpt capture-audio screen` が使います） |
  | microphone | `{out}`、`{seconds}`、`{input}` |
  | camera | `{out}`、`{input}` |
  | speaker | `{file}`（読み上げる文章のファイル） |

  - **機器のクラスを足す：** 同じファイルの `[class.<名前>]` で、組み込み以外の機器を宣言できます。入力は `kind = "input"` と `ext = "png"`、`"jpg"`、`"wav"` のいずれかを書きます。backend は `{out}` に保存し、必要なら `{input}` と、WAV の場合だけ `{seconds}` を受け取れます。本人のラベルの `[intake.<名前>]` に `kind = "device"` と `device = "<クラス名>"` を書き、本人が `cpt device capture <名前>` を実行します。既定では本人に残り、`focus = true` を指定したときだけ、フォーカス先に対応する `routed` 取り込み元があればそこへ届きます。
  - 出力は `kind = "output"` と書き、backend の絶対パスと、UTF-8 テキストを受け取る `{file}` を指定します。セッションで使うには `cpt ext accept` で設定を受け入れ、本人の `[lend]` と利用側の `devices` にクラス名を書きます。役割で許された出力だけが MCP の `device_output` に表示されます。1回2000文字までで、受け入れた設定が変われば次の利用を断ります。
  - **seam の外に残すもの：** 誰が使えるか、どこへ振り分けるか、貸し出し、ロック、監査は、seam の外の cpt 本体が受け持ちます。backend には、コンパートメントの名前も作業先も渡しません。backend を差し替えても、隔離の規則は変わりません。
  - **入れないもの：** 実行時のプラグイン登録は入れません。backend が来るのは、組み込みの表と `devices.toml` の2か所だけです。
  - **表示：** `cpt device list` に、機器ごとに選ばれた backend と、ほかの候補（足りないもの）が出ます。
- **`cpt device doctor [<機器>...]`：** 何も指定しなければ、画面と前面のウィンドウだけを試します。マイク・カメラ・スピーカーは、名前を書いたときだけ試します（音が出たり、カメラのランプが付いたりするため）。人のほか `capture` の規則でも試せますが、マイクとカメラは、本人のコンパートメントにあるその機器の取り込み源を名指しした規則だけです。
- **まだのもの：** キーボードやマウスの入力（人が時間を区切って許す形）、スマートフォン（adb、iOS シミュレータ）、常駐して聞き続ける音声（voice-hub に当たるもの）、録った音声の文字起こし（今ある `listen` の道具で、受け取ったコンパートメントが行えます）。
