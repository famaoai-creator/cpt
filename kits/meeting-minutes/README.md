# キット `meeting-minutes`：会議の議事録

会議の録音から議事録を作る一式です（`cpt.kit/2`）。会議の前・最中・後の流れと、議事録を書く・確かめる skill、議事録を HTML にするプログラム、録音の区間を見張るプログラムを入れます。

コンパートメントごとに違うもの（議事録の書き方、デザイン、用語集、版の規則、資料の台帳）はキットに入れません。各コンパートメントが型付きの定義（`cpt def add`）で入れます。型の中身は [`types/`](types/) に、架空のコンパートメント `example-co` の例は [`examples/`](examples/) にあります。

## プログラムの約束

`bin/` のプログラムは cpt と同じ約束で答えます。終了コードは 0 が済んだ、1 が見つけた（`minutes-lint` の指摘、`segment-monitor --strict` の警告）、2 がエラー（入力が読めない、UTF-8 でない、定義の形が違う、資料を取れなかった源がある）です。思わぬ失敗も 2 のエラーで、1（見つけた）にはなりません。エラーは標準エラーに `cpt.error/1` の1行で出し、標準出力には答えの JSON だけを出します。cpt の約束（終了コード、エラーの出し方、cpt の呼び方）は Python のクライアント `bin/cpt_client.py` に従います。これは `crates/cpt-client/python/cpt_client.py` の写しで（試験が同じ内容であることを確かめます）、cpt の答えの `schema` を確かめ、cpt のエラーを `cpt.error/1` の `kind` と文言のまま受け取ります。デザインと HTML のページは、同じく写しの `bin/cpt_page.py` が作ります。どれもキットと一緒に置かれます。

定義は必ず cpt から渡します。プログラムの `--format`・`--glossary`・`--design`・`--edition` には、`cpt def show <c> <型> <名前>` の答え（`cpt.def-show/1` の JSON）を保存したファイルを渡します。定義の TOML ファイルをそのまま渡すと、エラーで断ります（cpt が確かめて見せた内容だけを使うため）。

## 入れる

[管理ルート](../../docs/getting-started.md#kits) で、共通区画がなければ先に `cpt new common` を実行します。以下の `kits/meeting-minutes` はリポジトリ内のキットの絶対パスに置き換えてください。導入後の `cpt guide --compartment <c> --kit meeting-minutes` で承認、ラベル、定義、AI 設定を確認できます。

```sh
cpt kit check kits/meeting-minutes
cpt kit install kits/meeting-minutes          # skill を common/knowledge/skills/ へ、プログラムを <config>/kits/meeting-minutes/bin/ へ
cpt ext accept                                # 人：入れたプログラムを受け入れる
cpt kit status meeting-minutes --compartment <c>   # ラベルに採る表と、足りない定義
cpt def add <c> minutes-format.toml           # 必須：cpt.minutes-format/1
```

| 型 | 要否 | 使うもの | 中身 |
|---|---|---|---|
| `cpt.minutes-format/1` | 必須 | minutes-writer、minutes-check | [types/minutes-format.md](types/minutes-format.md) |
| `cpt.design/1` | 任意 | render-minutes（無ければ素の HTML） | [types/design.md](types/design.md) |
| `cpt.glossary/1` | 任意 | minutes-writer、minutes-check | [types/glossary.md](types/glossary.md) |
| `cpt.edition/1` | 任意 | render-minutes `--edition`（社内版・公式版） | [types/edition.md](types/edition.md) |
| `cpt.source-ledger/1` | 任意 | materials-prep | [types/source-ledger.md](types/source-ledger.md) |

`cpt kit status` は必須の型が無い間、終了コード1で `missing_required` に `cpt.minutes-format/1` を出します。

### ラベルに採る表（要求）

キットはラベルを書きません。`cpt kit status` が示す次の表を、人がそのコンパートメントの `.label.toml` に採ります。

- `[intake.transcripts]`（`drop`）：文字起こしを置く場所 `inbox/transcripts/`。
- `[intake.materials]`（`drop`）：`materials-prep.py` が会議の資料を置く場所 `inbox/materials/`。レシピは無く、Work は開きません。
- `[intake.reviews]`（`drop`）：人のレビューの回（cpt-console が保存1回ごとに書く `<sid>--<work>--review-NNN.json`）を置く場所 `inbox/reviews/`。レシピは無く、Work は開きません。レビューは同じ議事録の Work を差し戻します（議事録1つに Work 1つ）。
- `[recipe.minutes]`：置いた文字起こし1つにつき、議事録の **Work を1つ** 開きます。成果物は `work/minutes/<sid>.md`（Markdown）だけです。HTML や版はこの成果物から作る派生物で、別の Work は作りません（開発ポリシー §4）。
- `[role.minutes-writer]`：`work/minutes` だけに書く。シェルなし、接続なし、skill `minutes-writer`。
- `[role.minutes-check]`：何も書かない確認役。skill `minutes-check`。

## 流れ

### 会議の前

1. **予定**：会議はカレンダーから予定に入れます（`[intake.<源>.agenda]` の候補を人か `agenda` の規則が受け入れる）。**会議1つに予定1つ、録音1つ**です。続けて行う会議も予定を分け、それぞれのイベント ID で録ります（1つの録音に2つの会議を入れない）。予定の無い急な会議は、予定に入れずに「その場の録音」で録れます（会議の最中の1）。その場合、予定を手がかりにする資料の取得（2）は使えません。
2. **資料**：コンパートメントの `cpt.source-ledger/1`（どの情報を、どのサービス・方法で取り出せるかの台帳。[types/source-ledger.md](types/source-ledger.md)）に書いた方法だけで、会議の資料を取ります。台帳に無い場所からは取りません。台帳が無ければ何も取りません。

   ```sh
   python3 <config>/kits/meeting-minutes/bin/materials-prep.py --cpt "$(command -v cpt)" \
     --compartment <c> --event <イベント>          # 管理ツリーの中で、セッションの外から
   ```

   - **会議**：予定（`cpt agenda`）の `capture:<イベント>` か `intake:<源>/<イベント>` の項目です。台帳の `args` の `{title}`、`{date}`、`{event}` にその値が入ります。
   - **取り方**：`connector:<接続>:<道具>` は `cpt act read` で、そのコンパートメントとして、接続の `reads` の道具だけを呼びます（ラベルの `allow` が許す接続だけ。サインインはコンパートメントの秘密）。見つけた1件ずつを `fetch` の道具で取ります。Box は読み取り専用の [`cpt-box`](../../projects/box/README.md)（許したフォルダの中だけ）で読みます。`file` はコンパートメントの中のファイルをハッシュだけ記録し、`person` は人に頼む一覧に出すだけです。
   - **人が確かめる**：`confirm = true` の資料は、探す前に人の質問キューに確認が入り（`cpt dialog`。`<config>/ext/materials-prep.toml` に `[cpt] scopes = ["<c>"]` の登録が要ります。`cpt ext propose` で案を出せます）、人が `cpt queue` で yes と答えるまで何もしません。答えたらもう一度実行します。no なら取りません。
   - **置き場所**：取ったファイルは、そのコンパートメントの `inbox/materials/<イベント>--<種類>--<名前>` に、記録は `inbox/materials/<イベント>--materials.json`（`cpt.materials/1`：何を、どの接続と道具で、元の ID、sha256、大きさ）に置きます。ほかの場所には書きません。`cpt intake poll` が取り込み（ハッシュを監査ログに残す）、`[intake.materials]` にはレシピが無いので Work は開きません。資料は議事録の Work の材料です（書き手は `inbox/materials/` を読んで出典を書けます）。
   - **古いもの**：`fresh` より古いもの（会議の開始から数えて）は `stale` に出し、取りません。

   `materials-prep` の skill は、セッションの中で台帳を読み、資料のメモを書くときに使います。
3. **同意**：録音することを参加者に伝え、同意を得るのは人です。キットは同意を代わりに取りません。

### 会議の最中

1. **録音**：人が `cpt capture-audio capture <イベント>` で始めるか、`record` の規則が始めます（本体 README「会議の録音を規則で始める」）。規則で録る場合は、人が受け入れた `media.toml` に `rule_record = true` を書き、`autonomy.toml` に規則を足します（最初は影モード）。

   ```toml
   [[rule]]
   decision = "record"
   compartment = "example-co"
   source = "example-co/cal"     # このカレンダーから入った予定だけ
   daily = 3
   lead_minutes = 2
   overrun_minutes = 10
   ```

   Playground の `meeting-tick` に `calendar_agenda = true` と `calendar_sources = ["cal"]` を書くと、OS のタイマーから区間ごとに録ります（`projects/playground/README.md`）。オンライン会議は相手の声が再生音（右トラック、loopback）に入るように出力先を確かめてから始めます。

   **予定の無い会議（その場の録音）**：人が受け入れた `media.toml` に `adhoc_minutes = 120` のように書いておくと、カレンダーの予定も会議ごとの許可も無しに、今から録れます（本体 README「その場の会議を録る」）。

   ```sh
   cpt capture-audio start standup-1203 --minutes 30   # イベント ID は自分で付ける（1つの会議に1つ）
   cpt capture-audio done standup-1203                 # 終わったら：証拠が確定し、議事録へ回る
   ```

   Playground の `meeting-tick` は、カレンダーの設定にかかわらず `cpt capture-audio recordings` を読み、その場の録音も区間ごとに録り、終われば同じようにメモと文字起こしへ回します。プログラムに始めさせるときは、`autonomy.toml` に `adhoc_minutes` のある `record` の規則を足します（`source` は書きません）。

   区間は `segment_seconds` で300秒まで長くでき、`tracks = "split"` でマイクと再生音を別々のモノラル WAV に残せます（本体 README「録音の区間とトラック」）。会議が予定より早く終わったら `cpt capture-audio done <イベント>` を実行します。録音中の区間を閉じて残し、証拠をその時点で確定するので、`meeting-tick` は予定の終わりを待たずにメモへ回します。録音だけを止めたいとき（会議は続く）は `cpt capture-audio stop <イベント>` です（規則が始めた録音を人が `stop` するとブレーカーが働き、`done` では働きません）。
2. **画面**：会議のウィンドウ（Teams、Zoom など）を、前面に無くても一定の間隔で撮れます（`cpt capture-audio screen`、本体 README「会議の画面を撮る」）。撮ってよいアプリと間隔は、人が受け入れた `media.toml` の `[screen]` が決め、同じスライドが映っている間は新しい画像を残しません。規則が始めた録音で撮るのは、人が `rule_screenshots = true` と書いたときだけです。Playground の `meeting-tick` は `[screen]` があれば録音と一緒に頼みます。
3. **区間の見張り**：閉じた区間ごとに、無音と欠けを早く見つけます。タイマーで録音の後に続けて呼びます。

   ```sh
   cpt capture-audio evidence <イベント> \
     | python3 <config>/kits/meeting-minutes/bin/segment-monitor.py --last 3
   ```

   cpt が監査ログで確かめた区間（`verified`）だけを、ハッシュを確かめ直してから読み、トラックごとのピークと RMS（dBFS）を返します（`cpt.segment-monitor/1`）。ステレオの区間も、トラック別（`split`）の区間も読みます。長さ（`seconds`）はファイルのサンプリング周波数で計ります。トラック別では、同じ枠の2つのファイルを1つの区間として見て（`layout = "split"`）、片方しか無ければ `incomplete` とします。両トラックとも `--silence-dbfs`（既定 -50）より小さい区間は `silent`、片方だけなら `one-track-silent`（マイクの消音や、再生音が録れていない）、もう過ぎたのに録れていない枠は `missing_slots` として `warnings` に出します。見張るだけで、録音を始めたり止めたりはしません。`--strict` を付けると、警告があるとき終了コード1です（タイマーから知らせに回すとき）。
4. **録音しながら文字起こし**：閉じた区間を、会議の終わりを待たずに文字起こしします（Voice の `transcribe-progress`、`projects/voice/README.md`「録音しながらの文字起こし」）。Playground の `meeting-tick` に `[meeting_tick.transcribe]` を書けば、録音のたびに続けて呼びます。区間ごとにハッシュで覚えて一度だけ、言語ごとに（`languages = ["ja", "en"]`。英語は Whisper が日本語の音声から訳したもの）、原本 `<イベント>-<開始>-transcript.<言語>.md` と整形版 `….<言語>.clean.md` を録音と同じ場所に書き足します。行は `[HH:MM:SS] mic|loopback: …`（その日の時刻と、マイク・再生音のトラック）です。整形版は、言いよどみ（えー、あのー、まあ、um など。コンパートメントの `cpt.glossary/1` か `cpt.minutes-format/1` の `fillers` で足せます）、続けて繰り返した句、同じ行の繰り返し、無音で出る定型文（「ご視聴ありがとうございました」）を機械的に除いたもので、返事の「はい」は残します。原本は記録としてそのまま残ります。
5. **スリープ防止**：キットではなく、会議音声のドライバーがします（機器と OS は seam を通すため）。人が受け入れた `media.toml` に `keep_awake = "/usr/bin/caffeinate"` を書くと、区間を録っている間だけ Mac のアイドルスリープを止め、区間が終われば戻します。始めと終わりは監査ログに `capture-audio-keep-awake` として残ります（本体 README「録音の区間とトラック」）。蓋を閉じたときのスリープは止めません。

### 会議の後

1. **認識のヒント**（任意）：用語集の正しい表記と、資料から取った固有名詞（会議の件名、資料のファイル名）を、Voice の whisper.cpp のプロンプトにします。

   ```sh
   cpt def show <c> cpt.glossary/1 staff > glossary.json
   python3 <config>/kits/meeting-minutes/bin/meeting-hint.py --glossary glossary.json \
     --materials <c>/inbox/materials/<イベント>--materials.json --out "$VOICE_FOLDER/hint-<イベント>.txt"
   cpt-voice --settings "$CPT" transcribe-event <イベント> <プロバイダー> --prompt-file hint-<イベント>.txt
   ```

   入れるのは正しい表記（`means`）だけで、聞き違いの形（`say`）は入れません（認識が間違った語を覚えるため）。1024バイトまでで、語の途中では切りません（Voice も1024バイトで切ります）。
2. **文字起こし**：録音しながら文字起こしした場合は、`meeting-tick` の結果が `complete`（または `already-transcribed`）になってから、整形版 `<イベント>-<開始>-transcript.ja.clean.md` を、そのコンパートメントの `inbox/transcripts/<イベント>.md` に置きます。これが議事録の **Work を1つ** 開きます。原本（`.ja.md`）と英語（`.en.md`、`.en.clean.md`）は `inbox/materials/<イベント>--transcript.<言語>.md` のように置きます（レシピが無いので Work は開きません）。置くのは人か、セッションの外のプログラムです。

   タイマーに任せるときは `bin/minutes-relay.py handoff` を `meeting-tick --live` の後ろにつなぎます。最後まで文字起こしした会議だけを、`cpt intake put`（監査ログに残り、置いてあるものは置き換えず、hold 中は断られる）で、資料を先に、文字起こしを最後に置きます。一度渡した会議は `--state`（運用者のファイル、ツリーの外）に記録し、受信箱の項目が先へ進んだ後も渡し直しません。録音中・文字起こし中の会議は `waiting` として次の回を待ちます。文字起こしは終わったが区間が1つも無い会議（録音が失敗したもの）は `empty` として受信箱に置きません。

   ```sh
   cpt-playground --settings "$CPT" meeting-tick --live \
     | python3 <config>/kits/meeting-minutes/bin/minutes-relay.py handoff "$CPT" \
         --folder <コンパートメントのフォルダ> --compartment <c> \
         --transcripts <Voice の folder> --state <運用者のファイル> [--language ja]
   ```

   録音中の様子は `minutes-relay.py health "$CPT" --folder <コンパートメントのフォルダ> --event <イベント> [--strict]` で見ます。最新の閉じた区間の `segment-monitor` の結果に、録音を書く場所の空き容量（`--min-free-gb`、既定 5）と、--machine に adapters/machine/cpt-machine.py の絶対パスを指定し、機械が対応していれば電池（`--min-battery`、既定 20%。電源につないでいれば警告しません）を足して返します（`cpt.minutes-relay-health/1`）。見るだけで、録音を始めたり止めたりはしません。最初の確認は最初の区間が閉じた後です（`segment_seconds` が長いほど遅くなります）。

   録音しながら文字起こししていない場合は、`cpt-voice --settings "$CPT" transcribe-event <イベント> <プロバイダー>` の結果（`cpt.meeting-transcript` 系の JSON。欠測区間つき）を `inbox/transcripts/<イベント>.json` に置きます。どちらも、文字起こしは記録の原本で、議事録とは別のファイルのまま残します。
3. **画面の一覧**（撮った場合）：`cpt capture-audio evidence <イベント> > <c>/inbox/materials/<イベント>--screens.json` を、人かセッションの外のプログラムが置きます（`inbox/materials` にはレシピが無いので Work は開きません）。書き手はこれを読み、映っていたスライドを時刻つきで引けます。
4. **minutes-writer**：`[recipe.minutes]` が Work を開き、書き手が `cpt.minutes-format/1` と `cpt.glossary/1` に沿って `work/minutes/<sid>.md` を書きます。
5. **minutes-check**：確認役が文字起こしと突き合わせ、受理か懸念を返します（`rounds = 2`）。受理は人か、人が書いた規則です。
   受理の前に、機械で決められる点を `minutes-lint.py` で確かめます（セッションの外で。確認役にはシェルを渡していません）。

   ```sh
   cpt def show <c> cpt.minutes-format/1 default > format.json
   cpt def show <c> cpt.glossary/1 staff > glossary.json            # 任意（いくつでも）
   python3 <config>/kits/meeting-minutes/bin/minutes-lint.py \
     work/minutes/<sid>.md --format format.json --glossary glossary.json
   ```

   見つけるもの（`cpt.minutes-lint/1`、見つけたら終了コード1）：書式の節が無い・順番が違う（`section-missing`、`section-order`）、冒頭の項目が無い（`header-missing`）、決定事項・宿題・未決事項の行に時刻が無い（`no-time`）、「反対なし」のような沈黙を決定にした行（`unstated-approval`）、承認した人も発言（「…」）も書いていない決定（`no-approver`）、出席者にも用語集にも無い名前で印の無いもの（`unknown-name`）、用語集の聞き違いの形が残っているもの（`glossary-spelling`）。引用した時刻が本当にそう言っているかは、文字起こしを読む確認役が確かめます。
6. **HTML にする**：受理した議事録を1つの HTML にします。

   ```sh
   cpt def show <c> cpt.design/1 <名前> > design.json      # 任意
   python3 <config>/kits/meeting-minutes/bin/render-minutes.py \
     work/minutes/<sid>.md out/minutes-<sid>.html --design design.json
   ```

   デザインが無ければ素の HTML です。議事録の中のリンクは文字として出し、Content-Security-Policy で外部リソースをブロックします。ピン留めしたロゴがある場合は、`--assets` に画像の基準ディレクトリを渡すと HTML 内に埋め込みます。外部参照を含むデザインの値は使わず、`ignored_tokens` に出します。結果は `cpt.minutes-render/1`（出力のパスと SHA-256）です。
7. **版**：`--edition <cpt.edition/1 の定義>` で、社内版・公式版を作ります。`drop_sections` の節、`<!-- internal -->`〜`<!-- /internal -->` のように印を付けた部分を外し、`redact_terms` を伏せ（強調やコードで語が分かれていても、読める文字の上で伏せます。例：`プロジェクト**青葉**`）、`banner` を上に出します。版も同じ成果物からの派生で、版ごとの Work はありません。社外へ出すのは、今までどおり `cpt release` などの判断を通します。

### 会議の後：レビューと更新

人が議事録を読み、直してほしいところを残し、書き手がそれを反映する流れです。回ごとの記録（何をレビューしたか、どのコメントか、それに何をしたか）が残ります。Work は議事録の1つのままで、レビューはその Work の差し戻しになります。

1. **描く**：届いた（`delivered`）議事録を、議事録の横に HTML で描きます（レビューの画面が横の `<sid>.html` を見た目として出します）。

   ```sh
   python3 <config>/kits/meeting-minutes/bin/render-minutes.py \
     work/minutes/<sid>.md work/minutes/<sid>.html --design design.json
   ```

2. **レビューする**：端末から `cpt-console gui` を起動し（人の許可のあるコンソール）、作業パネルの Work で「レビューする」を押します。「見た目を見る」で描いた HTML を枠の中に出し（スクリプトは動かず、何も読み込みません）、議事録の行をクリックして書き直し、行の中の文を選んで「選んだ文にコメント」。「レビューを保存」で **新しい回** が1つ、`inbox/reviews/<sid>--<work>--review-NNN.json`（`cpt.artifact-review/1`：回、いつ、議事録と HTML の sha256、コメント `{line, quote, note, context}`、修正 `{line, before, after}`、`reviewer = "person"`）にできます。前の回は上書きしません。画面を開いた後で議事録が変わっていたら保存しません。
3. **取り込む**：`cpt intake poll` が回のファイルを取り込み、ハッシュを監査ログに残します。`[intake.reviews]` にはレシピが無いので、新しい Work は開きません。
4. **差し戻す**：人が同じ Work を差し戻します。理由の文は回から作ってあり、コンソールの「判定する」の欄に入っています（端末で書くなら次のとおり）。

   ```sh
   cpt-console review <c> <work> --reason          # 最新の回の理由を1行で
   cd <c> && cpt work review <work> --verdict rework --note "$(cpt-console review <c> <work> --reason)"
   ```

5. **書き直す（minutes-writer）**：書き手は理由が指す回（無ければいちばん新しい回）を読み、全部のコメントと修正を `work/minutes/<sid>.md` に反映し、回ごとの対応を `work/minutes/<sid>.review-log.md` に追記します（`## Round N` の下に、コメント `C1…`・修正 `E1…` を回のファイルの順に1行ずつ：何を変えたか、変えないなら「変えない」と理由）。議事録の決まり（時刻の引用、言われていない承認を決定にしない、話者）はレビューでも外しません。文字起こしに無いことを求められたら書かず、ログに理由を書きます。
6. **確かめる（minutes-check と minutes-lint）**：確認役は、ログに回の見出しと全部の指摘の行があるか、反映したと書いたものが議事録にあるか、反映しない理由が成り立つかを確かめます。機械で決められる部分は lint です。

   ```sh
   python3 <config>/kits/meeting-minutes/bin/minutes-lint.py work/minutes/<sid>.md --format format.json \
     --review inbox/reviews/<sid>--<work>--review-NNN.json --log work/minutes/<sid>.review-log.md
   ```

   見つけるもの：ログに `## Round N` が無い（`review-round-missing`）、答えていないコメント・修正（`review-unanswered`）、「変えない」と書かずに議事録に入っていない修正（`review-edit-not-applied`）。`--format` を省くと、この3つだけを確かめます。
7. **受理して描き直す**：人が受理したら（`cpt work review <work> --verdict accept`）、もう一度描きます。`--history` で、ページの上に「レビュー：第N回（いつ）まで・対応済み M/N 回」を出せます（文字だけ。外部のものは読み込みません）。

   ```sh
   cpt-console review <c> <work> > history.json     # cpt.artifact-review-history/1
   python3 <config>/kits/meeting-minutes/bin/render-minutes.py \
     work/minutes/<sid>.md out/minutes-<sid>.html --design design.json --history history.json
   ```

   履歴（回・いつ・レビューした版の sha256・コメント数・修正数・対応済みか）は、コンソールの「これまでのレビュー」と `cpt-console review <c> <work>` で見られます。

## 決定事項を台帳に提案する

`cpt.minutes-format/1` に `decision_case = "<案件>"` を書いたコンパートメントでは、書き手（minutes-writer）が議事録を書いた後、`決定事項` の各行を決定台帳（`cpt decisions`）のその案件へ **提案** します。書かなければ何もしません。

- 台帳に対応する課題があれば MCP の `propose_decision`、無ければ `raise_issue`（`ref` は `minutes:<sid>#<行番号>`）で挙げてから `propose_decision` です。理由には議事録のパスと時刻の引用を書きます。同じ `ref` の課題は cpt が二度作らないので、差し戻しで書き直しても課題は増えません。同じ値の提案が最後の提案か立っている決定なら、もう一度は提案しません。
- 提案は何も決めません。決定にするのは人か `decisions` の規則です。議事録が受理された後、その議事録を証拠に記録します。

  ```sh
  cd <c>
  cpt decisions decide <案件> I-0003 --value '<値>' --by customer:example-co/tanaka --at 2026-01-15T10:12+09:00 \
    --via meeting --evidence work/minutes/<sid>.md=minutes-approved
  ```

- 承認済みの議事録を確認の証拠にするには、`<config>/ledger.toml` の `confirm_kinds` に `minutes-approved` を足します（証拠のある決定が `confirmed` になります）。
- この記録を規則に任せるときは、`autonomy.toml` に `decisions` の規則を足します。最初は影モードで、人の判断と照らしてから live にします。統制の厳しい組織では、Cedar で `decision == "decisions"` の規則を forbid すれば、決定は常に人が記録します。

  ```toml
  [[rule]]
  decision = "decisions"
  compartment = "example-co"
  what = ["decided"]       # 決定の記録だけ（確認・再開・取り下げ・訂正は任せない）
  mode = "shadow"
  ```

決定が実装（コード・デザイン定義・設定・文書）に入ったかは、[`kits/decision-conformance`](../decision-conformance/README.md) で照らします。

## Workflow から議事録を点検する

運用者は `cpt def show` の出力を管理ツリーの外にある運用者管理のファイルへ保存します。以下の例では、コンパートメント `example-co` の定義 `default` を使います。

```sh
cpt def show example-co cpt.minutes-format/1 default > /path/to/operator/minutes-format.json
```

[設定例](examples/workflow-check.toml) の `program` と `dependencies` をインストール済みキットのパスに、`definition` を上で保存したファイルに合わせて `<config>/ext/workflow.toml` に追記します。議事録が Work の最初の条件であれば `criterion = 0` を使います。設定を受け入れた後、Workflow で点検を実行します。

```sh
cpt ext accept
cpt-workflow "$CPT" "$COMPARTMENT_DIR" check w1 minutes
cpt-workflow "$CPT" "$COMPARTMENT_DIR" review-check w1 minutes
```

`minutes-lint.py` が必須の見出しや時刻の記載などを点検します。指摘を直したら `check` を再実行します。人は `review-check` の問いに沿って録音や文字起こしを読み合わせ、`cpt work review` で判定します。[Workflow の成果物点検](../../projects/workflow/README.md#成果物の自動点検と人によるレビュー)

## 議事録の決まり（skill に書いたこと）

- **時刻を引用する**：決定・宿題・未決事項には、それが言われた時刻を `[HH:MM]` で付けます。引用できないものは書きません。
- **言われていない承認を決定にしない**：反対が出なかった、話が先へ進んだ、だけのものは決定ではなく未決事項です。
- **話者が確かでなければ印を付ける**：推測で名前を当てず `（話者不明）`。用語集に無い名前は `（表記未確認）`。
- **文字起こしと議事録を分ける**：文字起こしは原本として残し、議事録は要約です。文字起こしに無いことは書きません。書き手は整形版を読み、その行の時刻を引用します（時刻は原本と同じ）。確認役は、言葉が整形で消えていないか疑わしいとき原本を読みます。
- **会議1つに録音1つ**：続けて行う会議は予定ごとに分けて録り、議事録も分けます。
- **無音を早く見つける**：区間ごとの音量を見張り、無音や欠けはすぐ人に知らせます（録り直しはできないため）。

`minutes-lint.py` は、このうち機械で決められるもの（時刻の有無、沈黙の言い回し、名前、節）を確かめます。

## 入っているもの

| パス | 種類 | 内容 |
|---|---|---|
| `kit.toml` | 宣言 | `cpt.kit/2`、`[requires]`、ラベルの要求 |
| `skills/minutes-writer/` | skill | 文字起こしから議事録を書く |
| `skills/minutes-check/` | skill | 議事録を文字起こしと書き方に照らして確かめる |
| `skills/materials-prep/` | skill | 資料の台帳に沿って会議の資料を集める |
| `bin/render-minutes.py` | プログラム | Markdown の議事録 → 1つの HTML（デザイン・版・`--history` でレビューの回） |
| `bin/segment-monitor.py` | プログラム | 閉じた区間の無音・欠けの報告（見るだけ） |
| `bin/minutes-lint.py` | プログラム | 議事録を書式・用語集に照らす機械的な確認（時刻の引用、沈黙を決定にしない、名前、節）。`--review` / `--log` でレビューの回に全部答えたか |
| `bin/materials-prep.py` | プログラム | 会議の資料を台帳（`cpt.source-ledger/1`）の方法だけで取り、`inbox/materials/` に記録と一緒に置く（`cpt act read`、確認は `cpt dialog`） |
| `bin/meeting-hint.py` | プログラム | 用語集と資料の語から、Voice の `--prompt-file`（whisper のプロンプト）を作る |
| `bin/minutes-relay.py` | プログラム | 最後まで文字起こしした会議を `meeting-tick` の結果から `inbox/transcripts/`・`inbox/materials/` へ一度だけ渡す（`cpt intake put`）。`health` で区間・空き容量・電池を見る（見るだけ） |
| `bin/cpt_client.py` | ライブラリ | Python の `cpt_client`（`crates/cpt-client/python/cpt_client.py` の写し）：cpt の呼び方、終了コード、`cpt.error/1`、渡されたファイルと `cpt def show` の定義の読み方 |
| `bin/cpt_page.py` | ライブラリ | `cpt_page`（`crates/cpt-client/python/cpt_page.py` の写し）：デザイン、固定したロゴの照合、Markdown から HTML へ |
| `bin/brand.py` | ライブラリ | デザインのうち、このキットだけが使う指針と作例 |
| `bin/kitlib.py` | ライブラリ | 定義の中の一覧の読み方 |
| `eval/` | 評価 | minutes-writer の評価の手順と架空の文字起こし、各プログラムの試験用の議事録（[eval/README.md](eval/README.md)） |
| `types/*.md` | 文書 | 定義の型の中身（cpt は解釈しない） |
| `examples/*` | 例 | 架空の `example-co` の定義と議事録の例 |

プログラムは Python 3 の標準ライブラリだけを使い、cpt の JSON の答えと渡されたファイルだけを読みます。cpt の状態や監査ログのファイルを直接読みません。

## デザイン定義から議事録・PowerPoint 表紙・参照ノートを生成する

3つの出力は同じ [`cpt.design/1` 定義](types/design.md) を読みます。ロゴ、文体の指針、承認済み作例の参照は任意です。`DESIGN.md` は YAML 1.2 のフロントマターに色と書体を出し、本文に指針と参照を記載します。変更は元の定義に入れて再生成してください。

旧版をインストール済みの環境では、運用者が既存の `bin/render-minutes.py` を退避してからキットを再インストールし、`cpt ext accept` で更新を受け入れます。

次は架空データの例です。定義を登録し、 `cpt def show <compartment> cpt.design/1 <name>` の JSON を渡します。

```sh
KIT="$PWD/kits/meeting-minutes"
"$CPT" def add "$OWNER" "$KIT/examples/branded-design.toml"
DESIGN="$PWD/brand-definition.json"
"$CPT" def show "$OWNER" cpt.design/1 aoba-brand > "$DESIGN"
ASSETS="$KIT/examples/assets"
mkdir -p out

python3 "$KIT/bin/render-design-note.py" "$DESIGN" out/DESIGN.md --assets "$ASSETS"
python3 "$KIT/bin/render-minutes.py" "$KIT/examples/minutes.md" out/minutes.html \
  --design "$DESIGN" --assets "$ASSETS"
python3 "$KIT/bin/render-cover.py" "$CPT" "$DESIGN" out/cover.pptx \
  --assets "$ASSETS" --title '業務改善のご提案' --subtitle 'プロジェクト青葉'
"$CPT" document check out/cover.pptx
```

`$CPT` は絶対パスで指定します。表紙のテキストは PowerPoint で編集できます。デザインにロゴがある場合は `--assets` を渡します。表紙の基になる `cpt document render` は60秒で時間切れにします。3つのコマンドはそれぞれ、使用したロゴの SHA-256 を結果に含めます。

ノートを担当エージェントに渡す場合は、運用者が生成した `DESIGN.md` を対象コンパートメントの `knowledge/` に置き、Knowledge の検索結果から所有者・ノート名・SHA-256 を選びます。Workflow の `--knowledge` で明示的に渡します。スケジュールやレシピへの自動注入はありません。

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" search 'DESIGN.md'
cpt-workflow "$CPT" "$COMPARTMENT_DIR" \
  run w1 writer --knowledge "$OWNER" DESIGN.md "$NOTE_SHA256"
```

この引き渡しは、サンドボックス付き Claude Code シェルを使える Workflow 役割が対象です。版を指定したノートは、その版の内容を担当セッションから照合して読めます。作例の参照先も読みたい場合は、各参照先を別に確認してください。実際に利用したことは受理後に確認できます。

開発時の検証は `CPT_TEST_BIN="$PWD/target/debug/cpt" python3 -B -m unittest discover -s tests/kit_cli/meeting-minutes -v` で実行できます。

引き渡しの状態ファイル（--state）はコンパートメントごとに分けます。1会議の言語は最大32件です。再試行で同名の資料や文字起こしが既にある場合は、内容が一致したときだけ引き渡し済みとします。
