# ほかの拡張を「あれば使う」（設計案）

2026-12-30。設計は決まり、段階ごとに実装します。各節の「（段階 n）」と下の「段階」の表が、その時点で使えるものを示します。今の仕様は [extending.md](extending.md) と [reference/](reference/) にあります。

ある拡張（例：Voice）を、いくつかのプログラム（例：Playground、`cpt-meeting`、Console）が「入っていれば使い、無ければ無しで動く」と言えるようにします。

## 結論

- 相手を**製品名ではなく約束（コントラクト）の名前**で指します。Voice ではなく「`cpt.meeting-transcribe/1` ができるもの」です。
- **提供する側**と**使う側**が、それぞれ自分の登録ファイル `<config>/ext/<名前>.toml` の `[cpt]` に宣言します。
- **使う側の宣言が、人の「使ってよい」です。** 拡張を入れただけでは、どのプログラムもそれを使い始めません。
- cpt は2つの宣言を突き合わせ、使えるか、使えないなら**なぜか**を答えます。「無い」と「壊れている」は別の答えです。
- コアが足すのは、宣言の検査と突き合わせだけです。文字起こしや会議という語はコアに入りません。

## 今どうなっているか

同じ Voice を、使う側がそれぞれのやり方で呼んでいます。

| 使う側 | 呼ぶもの | 相手の指し方 | 固定（sha256） | 無いとき |
|---|---|---|---|---|
| Playground `meeting-tick` | `transcribe-progress`、`meeting-memo`、`transcripts-expire` | `ext/playground.toml` の用途ごとの `command`・`provider` | なし | 設定が無ければしない |
| `cpt-meeting` | `transcribe-progress` | `ext/meeting.toml` の `[voice]` | なし | 同上 |
| Console | `transcribe-utterance` | `ext/console.toml` の `[voice]`、`cpt` の隣を探して提案 | あり | 「登録されていない」と出す |
| Companion | `transcribe-utterance` | 起動引数 `--voice-stt` か設定の `voice_stt` | なし | 501 を返す |

Knowledge も同じです。Voice は設定の絶対パスで、Workflow は設定が無ければ `cpt` の隣の `cpt-knowledge` を使います。

困ることは3つです。

1. **入れ替えと更新のたびに、全員の設定を直します。** Voice の置き場所や使うモデル（`provider`）が、使う側の数だけ書かれています。
2. **使う側が、相手の製品を知っています。** 引数の並びと Voice の設定の名前を知らないと呼べないので、別の文字起こしに替えられません。
3. **「無い」の扱いがばらばらです。** 入れていないのか、許していないのか、壊れたのかを、使う側ごとに違う言葉で伝えます。

すでにある良い形は残します。`cpt-local-ai` は操作と言語で候補に尋ね、`available` のものだけを使います。キットは `[requires]` で、要る定義を `need = "required" | "optional"` と `why` で示します。この設計は、その考え方をプログラム同士に広げるものです。

## 宣言

### 提供する側

```toml
# <config>/ext/voice.toml
[cpt]
scopes = ["company-a"]

[cpt.provides."cpt.meeting-transcribe/1"]
command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "provide", "local"]
sha256 = "…"
```

- `command` は、絶対パスのプログラムと固定の引数です。Voice のどのモデルを使うか（`local`）はここに書き、使う側は知りません。
- `sha256` は必須です。人のいないときに、人の権限で動くプログラムだからです。Voice をビルドし直したら、ここ1か所を直して受け入れます。
- 提供できるコンパートメントは、既存の `scopes` のとおりです。新しい範囲の書き方は作りません。

### 使う側

```toml
# <config>/ext/meeting.toml
[cpt]
scopes = ["company-a"]

[cpt.uses.transcribe]
contract = "cpt.meeting-transcribe/1"
need = "optional"            # required なら、使えないときは始めない（キットの [requires] と同じ言葉）
# provider = "voice"         # 提供する拡張が2つ以上あるときだけ書く
```

- `transcribe` は使う側が決める用途の名前です。プログラムはこの名前で尋ねます。
- `[cpt.uses.*]` が無い用途は、提供する拡張が入っていても使いません。
- 「無いときにどうするか」は設定に書かせません。それはプログラムの振る舞いなので、コードと README に置きます。設定に書けると、書いたとおりに動く保証がないまま約束だけが増えます。

この2つのファイルは、すでに `cpt ext accept` の対象です。どちらを変えても人が受け入れるまで効かず、新しい種類の承認も、新しい人だけの操作も増えません。

## 突き合わせ

```sh
cpt ext resolve meeting transcribe --compartment company-a      # cpt.ext-resolve/1
```

使う側と提供する側の宣言、受け入れの状態、範囲、固定を見て、1つの `state` を返します。上から順に調べ、最初に当たったものを答えます。

| 順 | `state` | 意味 | `optional` の使う側 |
|---|---|---|---|
| 1 | `not-accepted` | 使う側の登録を、人がまだ受け入れていない | 本来の仕事は続け、**不調として伝える** |
| 2 | `not-declared` | 使う側が、この用途を宣言していない | しない。伝えない |
| 3 | `absent` | この約束を提供すると書いた拡張が1つも無い | しない。結果に「無い」とだけ残す |
| 4 | `out-of-scope` | 使う側か、提供する拡張のすべてが、このコンパートメントを含まない | 続け、不調として伝える |
| 5 | `ambiguous` | 範囲の合う提供者が2つ以上あり、`provider`・`provider_for` が無い | 続け、不調として伝える（候補の名前つき） |
| 6 | `not-accepted` | 1つに決まった提供者の登録を、人がまだ受け入れていない | 続け、不調として伝える |
| 7 | `changed` | プログラムが固定と違う、または無い | 続け、不調として伝える |
| 8 | `ready` | 使える。`provider`・`contract`・`command`・`sha256` を返す | 使う |

- **相手を1つに決めてから、使えるかを調べます。** 逆にすると、2つのうち片方が受け入れ待ちになったとき、もう片方に黙って切り替わります。
- **黙ってよいのは「宣言していない」と「無い」だけです。** ほかを「無い」と同じに扱うと、昨日まであった文字起こしが、気づかれずに消えます。
- `need = "required"` なら、`ready` 以外はどれも、仕事を始める前にエラーにします。
- `provider` に書いた拡張が無いときは `absent` です。ほかの提供者には替えません。
- `absent` のとき、受け入れ待ちの登録があれば、その名前を `pending` に入れます。提供の宣言を消した直後の「無い」を見分けるためで、使う側はこれも伝えます。
- 終了コードは、`ready` が 0、ほかの状態が 1（答えはある）、宣言が読めないときは 2 です。
- 受け入れの確認は、人が端末から呼んだときも省きません。

呼んだあとの失敗（時間切れ、答えの形の違い、エラー）は、突き合わせではなく呼び出しの失敗です。ほかの提供者で黙ってやり直しません。同じ録音を別の相手にも渡すことになるためです。

`cpt ext check` は、登録されたすべての `uses` を同じ関数で調べます。`required` が使えなければエラー、`optional` は `absent` なら一覧に出すだけ、それ以外は警告です。定期実行の前に、画面から確かめられます。

## 提供者が2つ以上あるとき

まず、どこの「複数」かを分けます。

- **1つの拡張の中の複数**（Voice の中の whisper-cpp と Apple の認識）は、その拡張が自分の設定で選びます。使う側にも cpt にも見えません。どれを使うかは、提供する側の `command` の引数（`local`）に入っています。
- **拡張どうしの複数**（Voice と、別の文字起こしの拡張）が、ここで扱うものです。

| したいこと | 書き方 | 段階 |
|---|---|---|
| いつも同じ相手 | `provider = "voice"` | 1 |
| コンパートメントごとに違う相手（A 社は手元、B 社はクラウド） | `provider_for = { company-b = "cloud-stt" }`。無いものは `provider` | 1 |
| 1番目が使えなければ2番目 | `provider = ["voice", "cloud-stt"]` | 4 |
| 全部に頼む（読み比べ、複数の通知先） | 用途を分けて2つ宣言する（`transcribe`、`transcribe-second`） | 1 |

**書いていなければ選びません。** 入れた順、名前の順、「速いほう」では決めず、`ambiguous` と候補の名前を返します。どれに頼むかは、録音や文書を**どこに渡すか**と同じ判断だからです。2つ目の拡張を入れた日に、会議の音声の行き先が黙って変わってはいけません。

その代わり、`provider` を書かずに使っている用途は、2つ目の提供者を入れると止まります。`cpt ext check` は、受け入れる前の登録も含めて「これを受け入れると `ambiguous` になる用途」を出し、先に `provider` を書けるようにします。

### 順番の指定（段階4）

順番は、**人が並べたもの**だけに従います。並べたことが、どちらに渡してもよいという意味になります。

- **次に進むのは、情報を渡す前だけです。** 突き合わせで `ready` でないものを飛ばします。渡したあとに失敗したら、そこで終わります。`cpt-local-ai` が、本文を送る前の照会だけで候補を選ぶのと同じです。
- **飛ばしたことは毎回伝えます。** 答えに `skipped`（名前と `state`）を入れます。1番目が壊れたまま、2番目で動き続けるのに気づけるようにするためです。
- **1回で終わる約束にだけ使えます。** 話した一言を文字にする `transcribe-utterance` には向きます。録音のたびに続きを足す `cpt.meeting-transcribe/1` には使えません。Voice は会議ごとに途中の記録を持つので、途中で相手が替わると、半分ずつの記録が2つできます。使う側のプログラムが、並びを受けない用途では並びをエラーにします。

### その場で選ぶ（段階4）

人がその場にいる使い方（Console の音声入力など）では、1回ごとに相手を選べるようにします。AI を `allow` に並べて `cpt run --llm` で選ぶのと同じ考え方です。

```toml
[cpt.uses.dictate]
contract = "cpt.voice-dictate/1"
need = "optional"
provider = "voice"                        # いつもの相手
choices = ["voice", "cloud-stt"]          # その場で選んでよい相手
```

- `cpt ext resolve … --provider cloud-stt` や画面の選択欄で選びます。`choices` に無い相手は断ります。その場の操作で、情報の渡し先は増えません。
- 効くのはその1回だけです。いつもの相手は変わりません。
- 候補の中から選ぶのに、改めての受け入れは要りません。`choices` を変えるときは要ります。
- 選んだ相手が `ready` でなければ、その `state` を返します。いつもの相手には戻しません。

### 途中で相手を変えたとき

途中の記録を持つ約束で人が `provider` を変えたときは、新しい相手が、その会議を最初から文字起こしします。取り込み（`cpt intake put`）は同じ名前を二重に置かないので、議事録が2つできることはありません。

## 呼び出し

提供するプログラムは、どの約束でも同じ形で動きます。`command` の最後に約束の名前を足して起動し、要求の JSON を標準入力に渡し、答えの JSON を1つ標準出力から読みます。

```text
/opt/cpt/cpt-voice --settings /opt/cpt/cpt provide local cpt.meeting-transcribe/1
```

使う側は `cpt_client` の1つの関数を通します。

```rust
match cpt.uses("meeting", "transcribe", compartment).call(CONTRACT, &request, &bounds)? {
    Called::Answer(answer) => …   // 固定した写しが答え、schema と区画が合ったもの
    Called::Without(why) => …     // 無い、または不調。何も渡していない
}
```

`call` は既存のものを組み合わせるだけです。固定は `cpt_client::pinned`、時間と大きさの上限は `run_bounded` が受け持ちます。環境は絞り込み、答えの `schema` が約束と違えば断ります。突き合わせは `call` の中で**呼ぶたびに直前で**行います。相手のコマンドを使う側に渡さないので、古い答えは持ち越せません。取り消しは次の呼び出しから効きます。

### 約束の決め方

- 約束は、要求と答えの両方を1つのスキーマで決めます。今の `cpt.meeting-transcript-progress/1` は答えの形だけなので、そのままでは使えません。
- スキーマは、最初にその約束を提供するプロジェクトに置きます（`projects/voice/schemas/`、`x-owner` もそのまま）。ほかの実装も同じファイルに従います。コアの `schemas/` には置きません。
- 版は名前の一部で、完全一致だけです。`/1` と `/2` を両方提供できるので、移行のあいだは並べて宣言します。
- 要求と答えには、必ずコンパートメントを入れます。使う側は、答えのコンパートメントが頼んだものと同じかを確かめます。

最初の約束 `cpt.meeting-transcribe/1` の要求：

```json
{"schema":"cpt.meeting-transcribe/1","compartment":"company-a","event":"standup-1203","start_unix":1764723600,"end_unix":1764727200,"hint":"standup.txt"}
```

答えは、今の `cpt.meeting-transcript-progress/1` の項目に `compartment` を足したものです。録音のパスは渡しません。今と同じように、提供する側が cpt の証拠から自分で読み、許可もそこで確かめます。

## どの層に置くか

| 置くもの | 場所 | 理由 |
|---|---|---|
| 宣言の読み取り（`provides`・`uses`） | `src/store.rs` の登録の読み取り | `[cpt]` を読む場所はすでにここ1つ |
| 突き合わせ（宣言と事実から `state` を決める） | `crates/cpt-services` の純粋な関数 | どの用途でも同じ。入出力が無いので、モデルと並べて試せる |
| 受け入れ・範囲・ハッシュの事実集め、`cpt ext resolve`・`check` | ホスト（`src/ext/uses.rs`） | ファイルと権限に触れる |
| 起動、上限、答えの検査 | `cpt_client` | 使う側のプログラムがすべて通る |
| 約束の中身、無いときの振る舞い | `projects/*` | 業務の知識。コアは名前としてしか扱わない |

## 使わない場面

似た仕組みがすでにある場合は、そちらを使います。

| したいこと | 使うもの |
|---|---|
| セッションが、箱の中でファイルを変換する（1つ入れて1つ出す） | エンジン（`connections.toml` の `kind = "engine"`） |
| セッションが外部サービスを呼ぶ | コネクタ |
| 拡張が、自分だけの部品を選ぶ（Voice の STT や TTS） | その拡張の設定（`ext/voice.toml` の `providers`） |
| 1台の中の AI を、言語と操作で選ぶ | `cpt-local-ai` |
| **運用者のプログラムが、別の拡張の機能を使う** | **この設計** |

## キットの依存との関係

キットにも「要るもの」を書く欄がありますが、指しているものが違います。今ある2つに、この設計が3つ目として加わります。

| | 何が要るか | 書く場所 | 名前 | 誰が満たすか | 足りないとき（今） |
|---|---|---|---|---|---|
| キットの `[requires]` | **データ**：コンパートメントの定義（議事録の書式、用語集） | `kit.toml`（`cpt.kit/2`） | 定義の型 `cpt.glossary/1` | 人が `cpt def add` | `cpt kit status` が示す。止めはしない |
| 棚の `produces`・`accepts` | **成果物の形式**：議事録 → 課題管理のように渡せる組 | `start.toml` | 形式 `meeting-minutes-md` | 前の仕事の成果物 | 候補を出すだけ |
| この設計の `uses`・`provides` | **動くプログラム**：文字起こしなどの機能 | `ext/<名前>.toml` の `[cpt]` | 約束 `cpt.meeting-transcribe/1` | 人が拡張を登録 | 7つの `state` で答える |

**`[requires]` に約束の名前を書いて兼ねることはしません。** 定義の型と約束は名前の形が同じなので、`"cpt.meeting-transcribe/1"` を書いても `cpt kit check` は通ります。しかし cpt はそれを定義として探すので、Voice が入っていてもずっと「足りない」と答え、`cpt def add` を案内します。

そろえるものは、言葉と実装です。

- `need`（`required`・`optional`）と `why` は、同じ言葉、同じ意味にし、`cpt_services::uses` の `Need` と `MAX_WHY` を `src/kit.rs` と共用します。`[cpt.uses.*]` にも任意の `why` を書けます。
- キットは今と同じく、**示すだけで許可しません**。要る機能を示すのがキット、使ってよいと決めるのが人です。

### キットが機能を要るとき

キットのプログラムにも、キットの外のプログラムを呼ぶものがあります。例えば `knowledge-factory` の `correction-flags.py` は、下の約束（宣言が無ければ `cpt` の隣の `cpt-work-coverage`）を、`meeting-minutes` の `minutes-relay.py` はマシンのアダプター（引数で渡したときだけ）を呼びます。今は、キットを入れた人が README を読むまで、何が要るか分かりません。

キットにも `[uses]` を書けます（`cpt.kit/3`。`cpt.kit/2` に足すだけ。**実装済み**）。

```toml
# kit.toml
[uses.corrections]
contract = "cpt.work-corrections-read/1"
need = "optional"
why = "本人の訂正を旗にする（correction-flags）"
```

1. `cpt kit install` は控えに残すだけです。キットを入れても、何も使い始めません。
2. `cpt kit status --compartment <c>` が、`[requires]` と並べて `[uses]` の `state` を出します。突き合わせの関数は `cpt ext resolve` と同じです。
3. `cpt kit adopt` は、`ext/<キット名>.toml` に書く `[cpt.uses]` を示します。書いて受け入れるのは人です。

[キットの構想](kit-sharing-concept.md) の「キットがキットに依存する仕組みは入れない」は変えません。指すのは約束だけで、相手のキットや拡張の名前は書かず、足りないものを自動で入れることもしないためです。キットは今までどおり1つで入れられます。

「データが無い」と「機能が無い」は直し方が違うので、`cpt kit status` でも1つの「足りない」にまとめません。前者は `cpt def add`、後者は拡張の登録を案内します。

## 安全について

- **これは箱ではありません。** 使う側も提供する側も、今と同じく人の権限で動きます。悪意のある拡張を止める仕組みではなく、人が受け入れたものだけを、受け入れた範囲で、固定したまま使うための仕組みです。
- **権限は増えません。** 提供する側は、録音の証拠を読むときなど、cpt のいつもの許可を自分で通ります。使う側の許可は引き継ぎません。
- **セッションからは使えません。** `cpt ext resolve` は `cpt settings` と同じく運用者のプログラムだけです。
- **セッションの案には書けません。** `cpt ext propose` の案に `provides` か `uses` があれば断ります。案の検査がプログラムのパスを断るときは `[cpt]` の中を見ないので（`src/proposal.rs` の `propose_ext`）、通すとその検査を抜けてしまうためです。
- **記録：** 呼び出しごとの記録は足しません。どちらの登録も受け入れの記録があり、録音・取り込みなど結果のある操作はすでに監査ログに残ります。
- **輪：** A が B を、B が A を使う宣言は、`cpt ext check` が警告します。呼び出しは時間の上限で止まります。

## Voice での移行

Meeting と Playground は `cpt.meeting-transcribe/1`、Console と Companion は `cpt.voice-dictate/1`、Voice と Workflow は `cpt.knowledge-read/1` の要求作成と応答検査を [cpt-client の任意機能](../crates/cpt-client/src/contracts.rs)で共有します。用途名、時間や容量の上限、提供元不在時の扱いは各利用側が決めます。従来の直接起動経路にも必要な検査を残します。Playground の片付けは別の約束 `cpt.meeting-transcripts-expire/1` です。

[重複候補の調べ方とキット一覧の計測](../eval/project-duplicates.md)に再現手順を記載しました。

今の設定は使えるままにします。

| `ext/meeting.toml` | 動き |
|---|---|
| 今の `[voice]` だけ | 今までどおり。移し方は[変更記録](changes/meeting-transcribe-use.md)にある |
| `[cpt.uses.transcribe]` だけ | 新しい道 |
| 両方 | エラー。どちらを使うか推測しない |

Playground の `[meeting_tick.transcribe]` の `command`・`provider` も同じです。`cpt ext check` は移し方を示しません。どの設定が何の用途に当たるかは業務の知識で、コアは知らないためです。

1つだけ、新しい設定から戻れなくなる向きがあります。`[cpt]` は知らない項目を断るので、`provides`・`uses` を書いたファイルは**古い cpt では読めません**。cpt を先に更新し、戻すときは項目を消します。変更記録とエラーにそう書きます。

## 段階

| 段階 | 入れるもの | 済んだと言える条件 |
|---|---|---|
| 1. 突き合わせ（**実装済み**） | 宣言、`cpt.ext-resolve/1`、`cpt ext resolve`・`check`、案の検査 | 下のモデルが通り、7つの `state` を実バイナリで1つずつ試す |
| 2. 呼び出し（**実装済み**） | `cpt_client` の `uses(…).call`、適合テスト用の小さな提供プログラム | 差し替え、時間切れ、大きすぎる答え、違う `schema` を断る |
| 3. Voice（**実装済み**） | `cpt-voice … provide`、`cpt.meeting-transcribe/1`、`cpt.meeting-transcripts-expire/1`、`cpt-meeting` と Playground の移行 | 2つの使う側が同じ関数を呼び、`ext/voice.toml` の1か所を直すだけで両方の相手が替わる |
| 4a. 一言の文字起こし（**実装済み**） | `cpt.voice-dictate/1`（Console・Companion の「押して話す」） | 段階3と同じ通し試験で、`ext/voice.toml` の1か所を直すと両方の相手が替わる |
| 4b. 知識の参照（**実装済み**） | `cpt.knowledge-find/1`、`cpt.knowledge-read/1`（Voice の会議メモ、Workflow の `--knowledge`） | 同じ通し試験で、両方がノートを読める |
| 4c. キットの `[uses]`（**実装済み**） | `cpt.kit/3`、`cpt kit status`・`adopt`、Console の手順 | 示された文面をそのまま書いて受け入れると `ready` になる |
| 4d. Rust でないプログラム（**実装済み**） | `cpt ext call`、Python の `Cpt.use`、`knowledge-factory` の `[uses]` | キットが示した宣言を書いて受け入れると、固定した `cpt-work-coverage` が動く |
| 4. 広げる（残り） | 提供者の順番、その場での選択（`choices`） | 3で使いにくい所が無かったときだけ進む |

段階1のモデル（[capability_use.py](formal/boundaries/capability_use.py)）で確かめたこと。最後の1つは呼び出しの性質なので、段階2の [capability_call.py](formal/projects/capability_call.py) で確かめました：

- `ready` になるのは、両方の登録が受け入れられ、両方の範囲に入り、固定が合い、相手が1つに決まるときだけ。
- 使えない理由が「宣言していない」「無い」と答えられるのは、実際にその宣言が無いときだけ。
- 提供者の状態が変わっても、相手が別の拡張に替わることはない（人が宣言を変えたときを除く）。
- 受け入れを取り消すか登録を変えたあとに始まる呼び出しは、古い答えを使わない。

## 入れないもの

- **自動で入れること。** 足りない拡張は名前で伝えるだけです。
- **版の範囲**（`>=1`）、**人が並べていない提供者への切り替え**、**依存の依存をたどること**。1つの用途に1つの相手と決めるあいだは要りません。
- **提供する側への「今できるか」の問い合わせ。** 言語やモデルの有無は、実際の呼び出しの答えで分かります。必要になれば、`cpt-local-ai` の `capabilities` の形を約束の側に足します。
- **1つの「対応一覧」ファイル。** 登録と別に一覧を作ると、受け入れの対象が2つになり、食い違います。

## 決めたこと

- **固定（`sha256`）は必須。** ビルドし直すたびに1か所を直す手間と引き換えに、人のいないときに動くものが差し替わらないようにします。
- **`uses` は人が書く。** 省くと、Voice を入れただけで会議の文字起こしが始まります。
- **その場での選択は、受け入れた候補の中だけ。** 渡し先は、設定の受け入れでしか増えません。
