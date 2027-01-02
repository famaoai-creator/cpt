# 判断の委任と統制

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [任せる判断と統制（human on the loop）](#policy)
  - [方針のひな形（`cpt autonomy init`）](#init)
  - [会社や役割ごとに統制のひな形を追加する](#external-templates)
  - [規則の書き方](#rules)
  - [ラベルの枠（任せてよい設定の上限）](#frame)
    - [規則の枠](#rule-frame)
  - [Cedar で書く（統制パックと gate）](#cedar)

<a id="policy"></a>

## 任せる判断と統制（human on the loop）

cpt は、人が介在しなくても日々の仕事が進むことを前提にしています。人は見張り役で、記録と抜き取りを後から見て、必要なときに止めます（human on the loop）。何をどこまで任せるかは、人が `<config>/autonomy.toml` に書きます（セッションからは書けません）。

<a id="init"></a>

### 方針のひな形（`cpt autonomy init`）

```sh
cpt autonomy templates                               # ひな形の一覧
cpt autonomy init --owner "山田太郎"                 # 既定：autonomous
cpt autonomy init --owner "山田太郎" --template fsa  # 金融機関向け
cpt autonomy init --owner "山田太郎" --tz America/New_York   # 時刻帯：地域の名前か時差（既定 +00:00。既存の明示設定は維持）
```

時差の符号は先頭の1つだけです。`+-01:30` や `+01:-30` などを使っていた場合は意図した時差を確認し、`-01:30` や `+00:30` のように直してください。時刻帯（`tz`）は、規則の `hours` と `daily` の「1日」を決めます。地域の名前（`Asia/Tokyo`、`America/New_York`）を書くと、夏時間の切り替えにも従います。時差は判断のたびにその時点で求めるので、切り替えの前から動いているプロセスでもずれません（[形式モデル A7](../../docs/formal/autonomy/a7_named_zone.py)）。地域のデータは cpt に組み込んだものを使い、OS によって変わりません。

| ひな形 | 中身 | 向いている使い方 |
|---|---|---|
| `autonomous`（既定） | 日々の判断を live の規則で任せます：レビュー役が ok と言った作業の受理、差し戻し、振り分け、送信、OS への登録、予定、契約終了後の破棄、監査ログの整理、外部 AI の規則案を影モードで保存すること。決めたうち一部を抜き取り、失敗や不同意が続けばブレーカーが止めます | ふつうの使い方 |
| `by-hand` | 規則なし。すべて人が決めます。影の規則を一つずつ足し、一致したものから `cpt autonomy mode` で任せます | 少しずつ任せたいとき。console の「任せる」タブの既定 |
| `fsa` | `autonomous` の規則に、統制パック `fsa` を重ねます：規則は影モードで人と20件続けて一致してから live、営業時間内だけ、開示は鍵2つ、抜き取り10%、1日30件、ログは長く残す | 金融庁の文書（AI ディスカッションペーパー、サイバーセキュリティガイドライン）に沿った統制が要る組織 |
| `nist` | `autonomous` の規則に、統制パック `nist` を重ねます：影モードから live、抜き取り10%、厳しいブレーカー、ログの保存期間 | NIST AI RMF と SP 800-53 に沿った統制が要る組織 |

- `init` は人の操作です（端末から）。同梱のひな形で既存ファイルを更新するときは、`--replace` を付けたときだけ置き換え、元のファイルは `.bak` として残します。書く前に cpt 自身が読み込んで確かめます。
- 統制パックは運用者のファイルなので、`cpt ext accept` で受け入れてから効きます。
- ひな形は出発点です。規則を足す・外す、パックの値を組織の決まりに合わせる、Cedar で forbid を足す、はどれも `autonomy.toml` とパックを書き換えてできます。法令や統制との対応は、使う側で確かめてください。
- 規則のない判断は、人が決めます。権限を広げる操作（ラベルを広げる、`cpt unhold`、フィルターを通す、秘密の値の設定など）は、どのひな形にも規則を入れていません。任せるときは、人が規則を書き足します。一括の `cpt ext accept` と方針の承認は本人が行います。制限や権限を宣言しない個別ファイルは、ハッシュを指定して `config` 規則に任せられます。`filters.toml` と `generation-extensions/` 配下の変更は本人が受け入れます。

<a id="external-templates"></a>

### 会社や役割ごとに統制のひな形を追加する

`<config>` は `CPT_CONFIG_DIR`、未指定なら `~/.config/cpt` です。例として、送信を人に残し、判断の抜き取りを最低 25% にするひな形を登録します。`<config>/templates/autonomy/board/` に次の2ファイルを置きます。

**template.toml**

```toml
title = "取締役会向け"
description = "送信は人が判断し、自動判断の少なくとも25%を確認する"
packs = ["board-review"]
```

**board-review.toml**

```toml
forbid = ["send"]
sample_min = 0.25
```

一覧に載せるだけでは有効になりません。新しい設定で使う場合は、内容を確認してから端末で初期化します。

```sh
cpt autonomy templates
cpt autonomy init --template board --owner "山田太郎" --tz Asia/Tokyo
cpt autonomy show
cpt ext files
```

`autonomous` の規則に指定したパックが重なります。出力先は `<config>/autonomy.toml` と `<config>/controls/board-review.toml` です。ほかの拡張の変更も含めて確認し、`cpt ext accept` で受け入れます。登録元を変更・削除しても、導入済みのファイルは変わりません。

- 既存の `autonomy.toml`、`autonomy.cedar`、同名パック（TOML・Cedar）がある場合、外部ひな形での初期化は中止します。既存環境では必要なパックを別名で `controls/` に置き、既存の `packs` に追記して確認してください。
- ひな形とパックの名前は英小文字・数字・ハイフン・下線で63文字まで、先頭は英小文字か数字です。Windows の予約名、同梱の同種の名前は使えません。パックには `template` と `autonomy` も使えません。
- 登録先は最大128項目です。各フォルダには `template.toml`（16 KiB まで）と指定した1〜8個の TOML パック（各128 KiB まで）だけを置きます。リンク、独自の委任規則、重複パックは使えません。表題は160文字以内、説明は1024文字以内で、いずれも空でない1行です。
- 一覧でも初期化時でも各パックを検査します。`cpt autonomy templates` の `items` は使用できる候補です。不備があるときは `invalid` にひな形名と理由を表示します。他の候補は利用できます。登録先自体を読めない場合や件数上限を超えた場合は一覧の取得が失敗します。
- 外部パックの `forbid` は判断名または `判断名:操作`、`keys_min` は委任できる判断名を使います。例えば `sned` は `send` に直してください。判断名の一覧は `cpt autonomy show` の `delegable` で確認できます。操作名が実際の業務に合うかは別途確認してください。
- 初期化では書き込みと必要なバックアップをすべて準備してから、パック、方針の順でファイル単位に公開します。公開の途中で失敗した場合は一部のパックだけが残ることがあります。再実行前に `controls/` の内容を確認してください。

<a id="rules"></a>

### 規則の書き方

```toml
owner = "山田太郎"         # 規則が決めたことに責任を持つ人（規則があるなら必須）
tz = "Asia/Tokyo"          # hours の時間帯と daily の「1日」。地域の名前（夏時間に従う）か、時差（"+09:00"）
packs = ["fsa"]            # 統制パック（<config>/controls/<名前>.toml）。締める方向にだけ働く

[[rule]]
decision = "accept"        # accept | rework | dispatch | share | handover | backup | restore | release | send | dispose | prune
                           # | tools | schedule | new | close | secret-remove | capture | act | answer
                           # | agenda | knowledge | label | define | record | config
                           # | unhold | secret-set | filter | move | decisions | console | external | update
                           # | publish | memory | rule（影モードだけ）
compartment = "company-b"  # または "*"
recipe = "reply"           # accept/rework はこのレシピの作業だけ（dispatch は source = "<c>/<source>"）
mode = "live"              # shadow（既定）| live
advice = "ok"              # accept：レビュー役が ok と言ったものだけ（既定）。any なら問わない
hours = "09:00-19:00"
daily = 20
sample = 0.05              # live で決めたうちこの割合を、後から人が確かめる

[breaker]
failures = 3               # 同じレシピの受け渡しが続けて失敗したら、そのレシピを hold
disagreements = 1          # 抜き取りで人が不同意なら、その規則を hold
```

#### `autonomy.toml` の規則を shadow で試してから live にする

`autonomy.toml` で `mode` を省略した規則や、`cpt autonomy allow` で `--live` を付けずに追加した規則は、影モード（`shadow`）で始まります。cpt は「規則ならこう決めた」と記録するだけで、決めるのは人です。人の判定と合っていたかを数えるので、`cpt autonomy digest` で一致率を見てから `mode = "live"` にします。書き換えは `cpt autonomy mode <規則の番号> live`（影に戻すのは `shadow`）でできます。人だけの操作で、端末か、許可のある console（「任せる」タブ）から行います。`mode` だけを書き換え、ほかの行とコメントは残します。規則の番号は内容から決まるので変わります。「続けて一致」の数は、`mode` を変えるたびに 0 から数え直します。前と同じ番号に戻ったときも同じです（前の判断の記録は残ります。[形式モデル](../formal/autonomy/rule_mode.py)）。`rule:<番号>` で保留中の規則は live にできません（番号が変わると保留が外れてしまうためです）。`autonomy.cedar` の規則と組み込みの規則は対象外です。

#### 判断を記憶する場合と規則を追加する場合

ファイルを編集するほかに、2つの方法があります。

- `cpt queue answer <質問> <答え> --remember once|task|connection|always`：判断待ちに答えるとき、同じ種類の判断はこれから規則に任せる `[[rule]]` を、その判断から派生して書きます。スコープは狭い順に `task`（work はそのレシピ、act はその接続先のその道具、dispatch はその取り込み元のその行き先）、`connection`（そのチャネル・接続先・取り込み元なら）、`always`（その種類ならいつでも）で、`once`（既定）は何も書きません。成果物の受理を記憶しても、今後の自動受理にはレビュー結果 `ok` が必要です。派生した規則は live で書かれますが、`sample = 0.05` の抜き取りが付き、ブレーカー・保留・統制パックは通常どおり効きます。不可逆の書き込み、レビューアの懸念を押し切った受理、否定の答え、filter・promote・agenda などの判断からは派生せず、答える前に断ります。すでに同じ規則があれば `already_there` となり、二重には書きません。
- `cpt autonomy allow <decision> [--compartment <c>] [--recipe|--source|--to|--tool|--what|--key|--advice …] [--live] [--irreversible]`：規則一つを対話なしに書きます。`--live` がなければ shadow です。どちらも人だけの操作で、許可のある console からも呼べます。書き込みは提案の適用と同じ検査（ポリシーとして読めること、まったく同じ規則は二度書かないこと）とロックの内側で行い、監査ログに `policy-changed` として残ります。

#### 金額を限って任せる（`spend`）

`connections.toml` で `spend` を宣言した道具（[書き込みの判断](process.md)）は、上限のある `act` の規則だけが決めます。

```toml
[[rule]]
decision = "act"
compartment = "demo"
to = ["pay-fregi"]
tools = ["execute"]
irreversible = true
mode = "shadow"
spend = { currency = "JPY", each = 50000, day = 50000, month = 200000, payees = ["jp-tax:00000"] }
```

- **必須は `currency`、`each`、`month`、`payees` です。** `day` は省けます。`each` ≦ `day` ≦ `month` でなければ読み込みで断ります。金額は通貨の最小単位（円は1円、米ドルは1セント）です。
- **`each`** は1回の書き込みの額です。まとめ払いでも、1件ずつではなく全体で比べます。
- **`payees`** は相手先の名前を全部書きます（`*` は使えません）。1件でも外れた相手がいれば、その規則は書き込み全体を決めません。
- **`day` と `month`** は、同じコンパートメントと通貨で、どの規則が決めた分も合わせて数えます。規則を書き直しても、分けても、0には戻りません。日と月の境は `tz` です。人が決めた額と影モードの分は数えません。
- **決めた時点で数え、戻しません。** 失敗した書き込みも、結果の分からない書き込みも、使った額のままです。
- **`spend` の無い規則は、宣言した道具を決めません。** Cedar の規則（permit）も同じです。逆に `spend` のある規則は、宣言した道具だけを決めます。
- 上限を超えた分は人に回ります。人は上限に関係なく決められます。
- `cpt autonomy verify --prove` は、1回の上限・通貨・相手先まで証明します（`day` と `month` の累計は実行時に数えるので、証明の外です）。相手先の一覧は z3 では判定できないので、cvc5 を使ってください。
- `--remember` と `cpt autonomy allow` では `spend` を書けません。`autonomy.toml` に手で書きます。

#### 規則の記録と統制

- **決めたことの記録：** 規則が決めたことは、監査ログに `decided` として残ります。判定者は `policy:<規則id> (owner <責任者>)`、方針ファイルのハッシュも付きます。規則を書き換えると id が変わり、数え直しになります。
- **cpt の組み込みの規則：** 記録を残すだけの判断は、毎回人に尋ねても手間なだけなので、cpt が最初から live の規則を持っています。今は1つです。
  - `default-knowledge-used`：作業がどの知識メモを使ったかの記録（`cpt knowledge used`。知識の計測に使う統計）。プログラムからの記録はこの規則で通ります。そこからレシピを採る `cpt knowledge adopt-recipe` は対象外で、人か、人の規則が決めます。
  - 判定者は `policy:default-knowledge-used (cpt (built-in))` です。`cpt autonomy show` に `cpt (built-in)` として出ます。
  - 人が `decision = "knowledge"` の規則を書くと、組み込みの規則の代わりにそれが決めます（shadow でも、別のコンパートメント向けでも。書いたら、知識の判断は人の規則だけで決めます）。パックの `forbid`、Cedar の forbid、`cpt hold decision:knowledge` で止められます。
- **受理と差し戻し：** 作業が届いてレビュー役が ok なら受理し、`out/` に入れます。concerns なら、その言葉を全部付けて同じ会話に差し戻します（`rounds` まで。監査ログに残すのは初めの1500文字です）。人が実行する確認や人への質問が残っている作業は、規則では受理しません。
- **振り分け：** 受け取る側の `classified = "auto"` が先です。それ以外の案は、`dispatch` の規則があれば確定します。
- **止める：**
  - `cpt hold <scope> --reason …`：誰でもかけられます（`--stop` を付けると、そのコンパートメントのセッションも止めます）。
  - `cpt unhold` で解除するのは人か、`unhold` の規則です（下の表）。規則は `all`、`decision:unhold`、hold を解く規則への hold を解きません。
  - 自律判断は `record` が Live を返した時点で確定します。その後の hold は次の判断から適用され、確定済みの作用は取り消しません。
  - hold した範囲では、規則による判断も自動の受け渡しも、分類役も止まります。
  - 自動の受け渡し（`cpt intake poll`・`watch`・`cpt work run`）は、作業を選ぶときと、それぞれのエージェントを起動する直前に hold を読みます。見る範囲はコンパートメントとレシピ、案件が開いた作業ならその案件（`matter:<c>/<id>`）と工程（`process:<c>/<名前>`）です。1回の poll が選んだ作業は1つずつ順に渡すので、前の作業のエージェントが動いている間に hold をかけると、残りの作業は起動しません。その作業は `open`・`due` のままで、`rounds` も `daily` も使いません。
  - すでに動いているエージェントは、hold では止まりません（止めるには `--stop`）。そのターンは終わりまで行われ、書いたものはこれまでどおり提出になり、レシピのレビュー役も起動します。その提出への規則による受理と差し戻しは、`all`、そのコンパートメント、そのレシピ、`decision:accept`・`decision:rework`、その規則のどれかに hold がかかっていれば行いません。その作業は `delivered` のまま人のレビューを待ちます。案件や工程だけの hold（`matter:`・`process:`）は、すでに動いていたエージェントの提出への規則の判定を止めません。hold を解いても、規則がひとりでに判定し直すのは、`review_delivered = true` に加えて `review_waiting = true` と書いた live の規則だけです。その規則は、次の `cpt autonomy tick` で、残っているレビュー役の助言で判定し直します（`cpt work review <id> --auto` で頼んだときと同じ判定です）。tick は、その時点で判定する規則が live で `review_waiting` を書いているときだけ判定します。影モードの規則、hold、時間帯や `daily` の外では何も記録しないので、何も変わらない poll で影の判定や1日の件数を使いません。そのため、統制パックの `shadow_agreed_min` で影モードにとどまっている規則は、tick では一致の記録が増えません（記録が増えるのは、引き渡し直後の判定と `--auto` です）。`review_waiting` を書いていない規則は、これまでどおり `--auto` で頼んだときだけ判定し直します（既存の規則の動きは変わりません）。
  - 人が `cpt work run <id>` で名指しした作業は、hold の中でも渡します（人の選択です）。
  - 範囲は `all`、`compartment:<c>`、`recipe:<c>/<r>`、`source:<c>/<s>`、`decision:<d>`、`rule:<id>`、`loop:<名前>`、`ext:<拡張>/<c>[/<id>]` です。`loop:` は `cpt loop` のループを1つ止めます（[ループ](work.md#loop)）。`ext:` は拡張が自分で確かめる範囲です（`cpt hold list` を読みます。たとえば cpt-desk は `ext:desk/<c>` で窓口ごと、`ext:desk/<c>/<スレッド>` でスレッドを1つ止めます）。
- **ブレーカー：** 失敗の連続や抜き取りでの不同意が上限に達すると、cpt が自分で hold をかけます（`by = "breaker"`）。hold は、上限に達した失敗や不同意を書くのと同じロックの中で、それより先に書きます。そのため、その間に規則が live で決めることはなく、途中でプロセスが落ちても hold は残ります。
- **取り消し：** `cpt work retract <id> --reason …` で、受理済みの成果を `out/`（と `share/`）から下げ、由来の印ごと `work/retracted/<id>/` に移します。作業は人のレビュー待ちに戻ります。
- **統制パック：** ガイドライン（金融庁の AI ディスカッションペーパーなど）が求める統制を、別のファイルで重ねられます。パックに書けるのは次のとおりで、どれも締める方向にだけ働きます。
  - `forbid`：任せない判断。判断の1つの操作だけを止めるときは `"<判断>:<操作>"`（`"label:widen"` なら、狭める規則は残してラベルを広げる規則だけを止めます。ひな形 `nist` が書いています）
  - `live = false`：すべての規則を影モードにとどめる
  - `shadow_agreed_min`：live にする前に、人と続けて一致した件数（鍵が答える間に人が不一致にしたら、記録するときに影モードに戻します）
  - `sample_min`：抜き取る割合の下限
  - `daily_max`、`hours`：1 日の件数と時間帯
  - `[spend_max.JPY]` の `each`、`day`、`month`：規則が任せる金額の上限（通貨ごと。書いていない通貨には効きません）。Cedar では `context has spend && context.spend.amount > 10000` のように、`context.spend` の `amount`・`currency`・`to`（相手先の集合）を読めます
  - `[breaker]`：ブレーカーの上限（方針の値と既定値（失敗3回、不同意1回）より緩い値は効きません）
  - `keys_min`：鍵の最低数
  - `keep_days_min`：ログを残す最低日数
  - `until_max_days`、`grace_max_days`：規則が作るコンパートメントの期限と猶予の上限（期限の無いものは規則では作れなくなります）
  - `close_requires_handover = true`：引き渡しの済んでいないコンパートメントのデータを、規則が消すこと（`cpt close --delete-data`）を断ります。データを残す close は規則のままです。Cedar では `forbid (principal, action == Cpt::Action::"close", resource) when { context.delete_data && !context.handed_over };` と同じです
  - `close_requires_backup = true`：最後のバックアップがそのときの中身を持っていないコンパートメントのデータを、規則が消すことを断ります。Cedar では `forbid (principal, action == Cpt::Action::"close", resource) when { context.delete_data && !context.backed_up };` と同じです
  - `backup_requires_owner_consent = true`：規則が作るバックアップには、持ち主の同意（契約の `backup = true`）がある契約の情報だけを入れます。申告で入るものは、tick では入れずに作り、プログラムからの `cpt backup pack` は人に回します。Cedar では `forbid (principal, action == Cpt::Action::"backup", resource) when { context has owner_consent && !context.owner_consent };` と同じです
  - ひな形のパックは `crates/cpt-services/templates/autonomy/fsa/fsa.toml`（金融庁の文書）と `crates/cpt-services/templates/autonomy/nist/nist.toml`（NIST AI RMF、SP 800-53）です。`cpt autonomy init --template fsa` で入ります。法令や統制との対応は、使う側で確かめてください。
- **端末の操作を任せる：** 次の操作も規則で任せられます。人がターミナルで実行すれば、規則と関係なくその場で決まります。プログラム（Kyberion、スケジュール、`cpt intake watch`）から実行されたときは、live の規則があるときだけ通します（確認の入力はありません）。影モードの規則なら記録して断ります。セッションの中からは、規則があっても断ります。

  | decision | コマンド | 規則に書ける条件 |
  |---|---|---|
  | accept / rework | 作業の引き渡し時、`cpt work review <id> --auto` | `recipe`、`advice`。再判定には `review_delivered = true` が必要。tick にも再判定させるときは `review_waiting = true` も |
  | share | `cpt share` | `to`（送り先）、`keys` |
  | dispatch | `cpt intake dispatch`、`cpt intake poll`/`watch`（振り分け役の案） | `source`（`<c>/<源>`）、`keys`（項目が来たコンパートメントの役割が、送る前に項目を読む） |
  | handover | `cpt handover pack`、`cpt handover ack`、`cpt autonomy tick`（`end = "handover"`） | `to`（ラベルの `[handover.<名前>]`）、`keys`（束に入るファイルを全部読み、全員が OK のときだけ置く） |
  | backup | `cpt backup pack`、`cpt backup audit`、`cpt autonomy tick`（ラベルの `every`、監査ログは1日1回） | `to`（ラベルの `[backup.<名前>]`、監査ログは `<config>/backup.toml` の `[audit.<名前>]`）。監査ログの写しは `compartment = "*"` の規則だけ |
  | restore | `cpt restore <世代> --missing`、`--replace` | （`--missing` は今のラベルのまま、無いファイルを足すだけ）。`--as` は `new` の規則で決まります。`--replace`（閉じたものの開き直しを含む）は `what = ["replace"]` と書いた規則だけ。`cpt audit restore` は人だけ（規則の判断を書くログがまだ無いため） |
  | release | `cpt release` | `from`（印を消してよい持ち主）、`keys`（必須） |
  | send | `cpt send deliver`、`cpt queue answer`、`cpt send reconcile` | `to`（**チャンネル名**。`[channel.<name>]` の name で、チャンネルの中の送り先ではありません）、`keys`。`cpt send reconcile`（届いたかわからない送信に受領を記録する）は `what = ["reconcile"]` と書いた規則だけ |
  | dispose | `cpt agreement dispose`、`cpt autonomy tick` | |
  | prune | `cpt audit prune`、`cpt autonomy tick` | `keep_days`（必須、全体の規則） |
  | tools | `cpt tools install/pin/remove` | `tools`（id）。install はハッシュで固定したダウンロードだけで、管理者権限の要る pkg は人だけ |
  | schedule | `cpt intake schedule install/remove` | |
  | new | `cpt new` | 通常の作成は `what = ["new"]` です。本人用の新規作成（`--personal`）には `new` の規則で `what = ["personal"]` を明示し、別途 `label` の規則で `what = ["widen"]` を指定します。省略や `*` で本人用の作成は委任されません。新しいラベルの allow は空です。`until_max_days`（期限が何日先までのものだけ。書くと期限の無いものは作らない）、`grace_max_days` |
  | close | `cpt close`、`cpt autonomy tick`（`end = "close"` か `"handover"` で期限と猶予が過ぎたもの） | `delete_data = true` のときだけ `--delete-data` も（パックの `close_requires_handover` があれば引き渡しの後だけ、`close_requires_backup` があれば今の中身のバックアップの後だけ） |
  | secret-remove | `cpt secret remove` | |
  | capture | `cpt device capture`、`cpt device doctor`、`cpt capture-audio/capture-camera/capture-window select` | `source`。マイクとカメラは周りの人も写すので、その源を名指しした規則（`source = "self/mic"`）だけが決めます（すべての源に向けた規則や Cedar の規則では開きません） |
  | agenda | `cpt agenda add/change/done/reopen/cancel/accept/decline` | 会議（`--ref capture:…`）は規則では載せません。規則の録音は、カレンダーから入った予定から始めます（record） |
  | record | `cpt capture-audio capture <イベント>`（その会議の許可が無いとき）、`cpt capture-audio start`（その場の録音。`adhoc_minutes` のある規則） | `compartment`（1つ、必須）、`source`（`<c>/<カレンダーの源>`、必須）、`daily`（20まで、必須）、`lead_minutes`（10分まで、既定0）、`grace_minutes`（15分まで、既定5）、`overrun_minutes`（30分まで、既定0）、`rule_accepted`（既定 false：人が受け入れた予定だけ）。[会議の録音を規則で始める](agenda.md#agenda)。その場の録音の規則は `source` の代わりに `adhoc_minutes`（720分まで）を書き、窓の項目は書きません（[その場の会議を録る](agenda.md#agenda)） |
  | knowledge | `cpt knowledge promote`、`used`、`adopt-recipe` | `keys`。promote はすべてのコンパートメントが読む共通知識になるので、鍵の役割が「このコンパートメントだけの情報を含まない」と確かめてから |
  | label | `cpt label set`、`cpt label edit` | 既定では狭めるだけ（allow や役割の権限を減らす、読むだけの役割を足す）。広げる変更は `what = ["widen"]` と書いた規則だけが決めます（`what = ["widen"]` の規則は狭めません。両方なら `["narrow", "widen"]`）。狭める規則の書き込みは、書く直前のラベルに対して狭めるだけかをもう一度確かめます（その間に人が狭めていれば、広げ戻さずに断ります）。AI が `cpt label propose` で案を書けば、人は `cpt queue` で一語（apply）答えるだけです。書く前に `cpt label check <c>`（標準入力に `{"text"}` または edit 形 `{"merge", "remove"}`、読むだけ）で、その文が通るかと、何を広げるか（`widens`）を確かめられます |

  | unhold | `cpt unhold <範囲>` | `compartment`（範囲のコンパートメント。`decision:`、`rule:` など、コンパートメントの無い範囲は `"*"` の規則だけ）、`what`（範囲。`matter:company-b/*` のような前方一致も可）。`all`、`decision:unhold`、hold を解く規則（自分を含む）への hold は解きません。決めた後に置かれた hold も解きません（決めたときに見た hold だけを、ロックの中で確かめて解きます） |
  | filter | `cpt filter pass <c> <sha256>` | `what`（必須。通してよい検出の種類。止めたものは `card`、印だけのものは [`flag:injection`](records.md#filter-flag) のように書きます。見つかったものがすべて書かれているときだけ通します）。秘密や未検査を示す種類（`secret`、`company-secret`、`secret-unchecked`、`unchecked`）は書けません。refuse は通せません。Cedar の規則では決めません |
  | secret-set | `cpt secret set <c> <名前>`（値は標準入力、64 KiB まで） | `what`（秘密の名前。前方一致も可）。値はどの出力にも監査ログにも出しません |
  | move | `cpt matter move <c>/<id> --to <状態>`、人の事実の `cpt fact record` | `what`（行き先の状態）。宣言の人の辺（`cause = { person = true }`）だけ。人の事実は [`fact:<工程>/<事実>`](process.md#fact-by-rule) と名指しした規則だけ |
  | decisions | `cpt decisions decide/confirm/reopen/withdraw/correct` | `what`（記録の種類：`decided`、`confirmed`、`reopened`、`withdrawn`、`corrected`） |
  | console | `cpt console revoke <id>` | `what = ["revoke"]`。許可を与える `cpt console grant` は人だけ |
  | external | `cpt mcp revoke <id>`、`cpt mcp revoke --compartment <c>`、`cpt mcp uninstall`、`cpt mcp install-skill`、外部 AI の `propose_autonomy` を影モードで保存すること | `what` で操作を名指しします（必須）。`revoke`：許可の取り消し。`uninstall`：クライアントの接続設定を消し、その grant を取り消す（grant のコンパートメントの規則が決めます）。`install-skill`：同梱の skill を入れる・更新する。`remove-skill`：接続設定と一緒に skill を消す（`--remove-skill`）。`replace-skill`：人が直した skill を上書き・削除する（`--force`）。skill の3つは機械全体に効くので `compartment = "*"` だけです。`save-shadow`：[下の項](#save-shadow)。委任した取り消しは現在の管理ツリーの grant に限ります。別ツリーで同名の区画が状態ディレクトリを共用していても対象に含めません。`to` に外部送信先（destination）を書くと、その宛先の grant だけ。発行（`cpt mcp grant`）と `revoke --all` は人だけ。Cedar の permit には書けません（TOML に書きます。Cedar の forbid は使えます） |
  | publish | `cpt kit publish <dir> --to <索引>` | `what`（必須。公開してよい索引）。公開は取り返せない開示なので、索引を名指ししない規則は決めません。`compartment` は `"*"`。この版では鍵は使えません（成果物は機械の置き場にあり、鍵の読むコンパートメントの中に無いため。鍵を名指す規則は委任できず、人が決めます） |
  | update | `cpt update run <名>`、`cpt kit upgrade <名>` | `what`（必須。入れてよい更新の名前、または更新してよいキットの名前）。`decision` だけの規則は何も委任しません。キットの更新では、判断は何も運ばれる前に、索引の答えたハッシュを名指して行われます |

- 読めない・壊れた grant ファイルを掃除するとき、規則の判定では compartment は `"*"`、destination は無しとして扱います。compartment や `to` で絞った規則では掃除できず、広い規則か人だけが掃除できます（権限を広げることにはなりません）。

- **後から任せられるようになった操作（`what` の名指し）：** ラベルを広げる、`--replace` の復元、送信の照合、答えが来なかった書き込みが行われたか（`cpt act settle` の `made`・`not-made`）、外部 MCP grant の revoke、拡張の確認と選択への答え（[`choice`](queue.md#choice)）、拡張の本人指定の質問への答え（[`reserved`](queue.md#reserved)）、Scout が本人に残した案の採用（[`scout:reserved`](work.md#scout-reserved)）、人の事実の記録（[`fact:<工程>/<事実>`](process.md#fact-by-rule)）は、もとの判断（`label`、`restore`、`send`、`act`、`external`、`answer`、`dispatch`、`move`）の規則が `what` で名指ししたときだけ決めます。前から書いてあった規則や Cedar の規則が、黙って広がることはありません。`what` の前方一致（`*`）も、これらを名指ししたことになりません。`publish` は判断そのものがこの扱いです：索引を `what` に名指しした規則だけが決めます（filter と update と同じく）。
- **`what` の書き方：** 操作の名前、すべての `*`、前方一致の `<始め>*`（`matter:company-b/*`）のどれかです。照合は道具の `reads` と同じ一つの実装（`cpt_core::pattern`）です。`*<終わり>`、`**`、途中の `*`、空の名前は、読み込むときに断ります。以前、`*<終わり>` や途中の `*` は `*` の文字を含むその名前だけを指していて、どの操作にも当たりませんでした。今のまま後方一致として読むと規則が黙って広がるため、断ります。操作の名前を並べるか、`<始め>*` で書きます（フィルターの規則の `what` は検出の種類で、これまでどおり名前だけです）。

- **二重の鍵：** share、handover、release、send、act、knowledge、dispatch の規則には `keys = ["checker", "second"]` のように役割を書けます。
  - それぞれの役割のエージェントが、別々の会話でファイルを読みます。全員が判定の行 `VERDICT <合言葉>: OK` で答えたときだけ通します。
  - 判定の行は、仕事のレビュー役と同じ形で、同じ読み方です。合言葉は cpt が鍵に尋ねるたびに決める乱数で、読んだファイルや前置きが判定の行の形の文を含んでいても、判定にはなりません。答えの最初の語は数えません。
  - 判定の行が無い答えは、断りではありません。同じ会話で一度だけ判定の行を尋ね直し、それでも無ければ「the key gave no verdict」として人が決めます（同じことを鍵にもう一度は尋ねません）。`CONCERNS`（判定が通らない judge も）は断りです。案件が頼んだ書き込みで、プロセスにその断り（`outcome = "refused"`）を原因とする辺があれば、書き込みは `refused` で終わり、案件はその辺を進みます（鍵の言葉は次の仕事に渡ります。[Process](process.md)）。辺が無ければ、これまでどおり「did not say OK」として人が決めます。
  - 尋ね直した答えも、判定の行だけで読みます（レビュー役とは違い、最初の語だけの OK は通しません。鍵は規則に行わせるものだからです）。尋ね直した起動は、監査ログの `key` の行に `verdict_run` として残ります。
  - 質問に答える鍵（`answer`）も同じです。答えは合言葉の付いた行 `ANSWER <合言葉>:` の後ろ、人に回すときは `ESCALATE <合言葉>:` です。行が無ければ一度だけ尋ね直し、それでも無ければ `no_verdict` として人の列に残します（[Queue](queue.md)）。
  - 鍵の役割は読むだけ（`shell = false`、`write = []`）でなければなりません。
  - 判定（`ok`、`concerns`、判定が無ければ `none`）は、監査ログに `key` として残ります（本文は残しません）。
  - release は鍵が 1 つ以上ないと規則として受け付けません。誰も読まずに印を消すことは「解放」と言えないからです。
  - label の規則では、`what = ["frame-widen"]` だけが `keys` を持ち、役割は `keys_in` のコンパートメントのものです（[下](#frame-widen)）。`rule` の規則も同じです（[下](#frame-add)）。
  - パックの `keys_min = { share = 2 }` で、鍵の最低数を決められます。
- **鍵のある規則が待つものを、誰が尋ねるか：** 待つ物がある判断は、tick が規則（と鍵）に尋ねます。誰かがコマンドを打つのを待ちません。
  - act（待っている書き込み）：`cpt matter tick` と `cpt autonomy tick`（`cpt intake poll`/`watch` も）。セッションの書き込みは、鍵のある規則ならその場では作らず、待ちます。待ちの理由は「規則 r の鍵が次の tick で読む」です（`cpt act list` の `waits`、`cpt queue` の見出し）。tick は、書き込みそのものを鍵に読ませます（工程が渡す引数。factory の merge なら `notes` と `reader`）。全員が OK なら規則が決めて作り、そうでなければ人に残します。プログラムの `cpt act deliver` と同じ判定、同じ鍵の問いです。
  - 鍵はエージェントなので、1つのコンパートメントで同時に1つの書き込みだけを決めます（tick どうし、tick とプログラムの `cpt act deliver` も。後から来た方は次の回に回すか、断ります）。hold の間は鍵を回しません。OK と言わなかった鍵には、変わっていない書き込みを二度と読ませません（人が決めます。待ちの理由がそう変わります）。規則の `daily` が数えるのは決めた数で、鍵に尋ねた回数ではありません。書き込みが作られるのは、tick と人の `cpt act deliver` が重なっても1回だけです（`docs/formal/work/keyed_act_tick.py`）。
  - send：`cpt autonomy tick`（流れの1回）。dispatch：`cpt intake poll`/`watch`（振り分け役の案）。answer：`cpt autonomy tick`、`cpt ask`、`cpt queue auto`。handover：`cpt autonomy tick` は `end = "handover"` で猶予が終わったときだけ（その前は `cpt handover pack`）。
  - share、release、knowledge promote：待つ物がありません。コマンドそのものが問いで、規則と鍵はその場で答えます。
- **ひとりでに行うこと：** `cpt autonomy tick`（`cpt intake poll`/`watch` も毎回呼びます）は、規則があるときだけ次を行います。人が実行しても、規則の判定だけで動きます。
  - 終わった契約が残したものの廃棄。そのセッションが動いていれば見送ります。
  - `keep_days` を過ぎた封印済みログの削除。パックの `keep_days_min` が下限になります。
  - 期限と猶予の過ぎたコンパートメントのうち、ラベルが `end = "close"` のものを閉じること（`close` の規則があるときだけ。[期限と猶予](lifecycle.md#expiry)）。期限が近いこと・過ぎたことを人に知らせるのは、規則が無くても行います。
  - 規則の枠の中の案を、`rule` の live の規則で期限付きに有効にすること。期限が切れたものを影モードに戻すのは、規則が無くても行います（[下](#frame-add)）。
  - ラベルの枠の中で足す案を、`frame-widen` の live の規則で期限付きに適用すること。期限が切れたものを取り除くのは、規則が無くても行います（[下](#frame-widen)）。
  - 待っている書き込みを、live の規則（鍵があれば鍵の OK の後）で作ること。`cpt matter tick` も毎回行います。
- **人に残すもの：** cpt の考え方は「責任は人が持ち、作業は AI に任せられる」です。人が必ず行うのは、責任を引き受ける行為と、人にしかできない行為だけです。
  - 規則を書く・承認する（[枠の中の規則を期限付きで有効にすること](#frame-add)を除く）：方針（`autonomy.toml`、統制パック、gate）を書くこと（`cpt autonomy init`、`cpt autonomy mode`）、拡張の設定を受け入れること（`cpt ext accept`）、抜き取りの確認（`cpt autonomy check`）。
  - 人の代わりを作ること：コンソールに許可を与えること（`cpt console grant`）。
  - 規則の判断を記録できないこと：監査ログの写しから新しいツリーのログを作ること（`cpt audit restore`）。
  - cpt の外の行為：契約の締結、OS の管理者権限が要る作業（pkg のインストールなど）。
  - hold の解除、ラベルを広げること、フィルターが止めた内容を通すこと、秘密の値の設定は、規則で任せられます（上の表。それぞれ守りがあります）。マイクとカメラの収録開始も、規則に任せられます。ただし、マイクとカメラは周りの人も写るので、取り込み源を名指しした `capture` の規則だけが始められます。カレンダーで予定された会議の録音は `record` の規則に任せられます（[会議の録音を規則で始める](agenda.md#agenda)）。
  - これ以外は、規則を書けば任せられます。規制業界で人の関与が必須の判断は、統制パック（`forbid`）や Cedar の forbid で任せないように締めます。
- **人の変更は、AI が案を書き、人が一語で決めます（`cpt label propose`、`cpt autonomy propose`、拡張の許可は `cpt ext propose`、定義は `cpt def propose`、外部 MCP の設定は `cpt mcp grant --propose` または MCP ツール `propose_mcp_setup`）。** ラベルを広げる変更、方針の規則、外部 MCP の grant は人のものですが、人がエディタで設定を書く必要はありません。定義の案だけは判断 `define` なので、そのコンパートメントの live の `define` 規則も `cpt def apply` で適用できます（[定義](agenda.md)）。
  - エージェントやプログラムが変更案を書きます。ラベルは新しい全文を `{"text": "...", "why": "..."}`、方針は足す規則を `{"rules": "[[rule]] ...", "why": "..."}` として標準入力で渡します。セッションと外部 MCP の提案ツールが案を出せるのは、自分のコンパートメントに限ったものだけです。方針の案では、どの `[[rule]]` も `compartment = "<そのコンパートメント>"` を名指ししている必要があります。
  - 案は作るときに検査します（ラベルが読めること、規則を足した方針を cpt が読み込めること）。案は `cpt queue` にその種類の判断として並び、変わる設定（`-`/`+`、表の中の設定は `[role.writer] shell = false` のように表の名前つき）、誰の案か、理由を見せます。ラベルを広げる案には、何を広げるか（`WIDENS allow` など）を見出しに出します。
  - 人に見せきれない大きな案（変わる設定や足す規則が40行を超えるもの）は作れません。分けて出します。見せていない変更を適用しないためです。
  - ラベルの案を、業務データを読めない別の AI に作らせるには、キット [settings-steward](../../kits/settings-steward/README.md) を使います。
  - 人は `cpt queue answer <q> apply` か `reject` の一語で答えます（端末、コンソール、方針が許すチャンネル）。ただし方針の規則、ラベルを広げる案、拡張の許可、外部 MCP の設定は、チャンネルでは適用しません（そのチャンネルに書ける誰もが答えられるため）。端末かコンソールで答えます。cpt が人の名前で変更し、監査ログに `label-changed` や `policy-changed` を残します。
<a id="save-shadow"></a>

  - **外部 AI の規則案は、影モードなら人を待たずに保存できます。** `external` で `what = ["save-shadow"]` と書いた live の規則が1つあると、外部 MCP の `propose_autonomy` は、自分のコンパートメントの影モードの規則をその場で `autonomy.toml` に足します。影の規則は何も決めません。決めたはずのことを、人の判断と並べて記録するだけです。人は一致の記録を見て、有効にするかどうかだけを決めます（コンソールの「任せる」か `cpt autonomy mode <id> live`）。この最初の規則も、AI が `propose_autonomy` で案を出し、人が `apply` と答えるだけで足せます。ひな形 `autonomous` には入っています。

    ```toml
    [[rule]]
    decision = "external"
    compartment = "company-b"
    what = ["save-shadow"]
    mode = "live"
    daily = 10
    ```

    コンソールの「任せる」では、「AI の提案」の印、何を任せる規則か、だれが何のために出したかを見てから、有効にするか消すかを選べます（端末では `cpt autonomy show`、`cpt autonomy remove <id>`）。保存されてまだ見比べていない規則は「次にやること」にも出ます。前にある影の規則は、あとから足した live の規則より先に答えます。そのときは `kept_in_shadow_by` に、先に答える規則の番号を出します。

    次のものは保存せず、今までどおり人の列に出します（理由も AI に返します）：live の規則、鍵の記録を取る規則（`key_record`。影でも AI を起動するため）、後ろにある live の規則を止めてしまう規則（先に一致した規則が答えるため）、cpt に組み込みの規則に取って代わる規則、一度に6件以上、そのコンパートメントの影の規則が20件あるとき、方針のほかの案が人の答えを待っているとき。規則には、だれの案か（`proposed_by`）と理由（`why`）を cpt が書き（規則の番号には影響しません）、監査ログには `policy-changed` と `proposed_by` を残します。セッションの中の `propose_autonomy` は、今までどおり人の列に出します。
  - 規則、エージェント、プログラムの答えでは適用しません（[枠の中](#frame)の案を任せる規則を除きます）。案を書いたあとにラベルや方針が変わっていたら適用せず、案の出し直しを求めます。
  - 外部 MCP の設定案は、クライアントの設定を書く場合（`--client`）だけ作れます。人の答えを待つものは1つのコンパートメントにつき3件までです。案には token を入れず、検査したコンパートメントのラベル、クライアント設定、skill、パス、環境のスナップショットを持ちます。適用するときにもう一度全部検査し、どれかが変わっていれば断ります。`cpt queue answer <q> apply` で初めて grant を発行し、クライアント設定と skill を書きます。チャンネルや規則では適用できません。適用に失敗した案は開いたままなので、直せる失敗は直して再度答え、変わった案は見送って出し直します。
  - 案は状態フォルダ（`proposals.json`）に置きます。セッションからは読み書きできません。
  - 提案を適用する際は、同じ管理ツリーの監査ログで ID、種類、区画、対象ファイル、拡張名（該当時）、提案者、変更前と提案文の SHA-256 を照合します。
  - 監査記録がない旧版の提案は適用できません。元の内容を確認して再提案し、新しい ID の提案を確認して回答してください。古い提案は `superseded` になり、保留一覧から外れます。変更前の版が変わった場合も同様です。この状態を保存した後は、同じ状態フォルダを使う端末やコンソールも更新版を使ってください。
  - **ラベルの案は、待つ間にラベルが変わると cpt が書き直します。** 対象は、`allow` と `devices` に足すか、外すだけの案です。同じ変更を今のラベルに合わせた新しい案（新しい番号の質問）にし、古い案は `superseded` にします。
    - 間に外したものは戻さず、足したものも消しません。変更がすでに済んでいれば、案を閉じます。
    - 古い案への答えや確認役の OK は、新しい案には使いません。古い質問に答えると、新しい番号を案内して断ります。確認役が OK と答えなかった案は、書き直しても確認役に尋ねず、人に聞きます。
    - 質問が書き直したものかは、`cpt queue list` の `replaces` で分かります。
    - ほかの項目も変える案は書き直しません。「the label changed since」と出るので、却下して出し直させます。却下したものは、次から規則では[適用されません](#turned-down)。この版より前に出た案も同じです。

```sh
echo '{"text":"<新しいラベルの全文>","why":"Gmail を Claude で読むため"}' | cpt label propose company-b
echo '{"rules":"[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"shadow\"","why":"振り分けを任せる"}' | cpt autonomy propose
cpt mcp grant company-b --destination agy --client agy --install-skill --propose --why "外部 AI をつなぐ"
cpt queue                       # label / policy / mcp の判断として並ぶ
cpt queue answer <q> apply      # 人の一語で適用（reject で見送り）
```

<a id="frame"></a>

### ラベルの枠（任せてよい設定の上限）

枠は、コンパートメントのラベルが、人に聞かずにどこまで変わってよいかの上限です。枠を決めるだけでは、何も自動で変わりません。案に枠の中かどうかの印が付きます。規則を書けば、**狭めるだけの案は自動で**（[下](#frame-narrow)）、**枠の中で足すだけの案は、別の AI に確かめさせて期限付きで**（[下](#frame-widen)）適用できます。

- **決めるのは人だけです。** 案は、セッションの外のプログラムなら出せます。標準入力で、ラベルに足すものを `{"merge": "...", "why": "..."}`（`cpt label edit` と同じ形）か、枠の全文を `{"text": "...", "why": "..."}` で渡します。人は `cpt queue` で、いまのラベルから何が増えるかを見て `apply` か `reject` で答えます。増えるものは cpt が計算して示し、案を出した側の説明とは別に見せます。規則では答えられず、チャンネルでも適用しません。
- **案を出した後にラベルか枠が変わったら、適用しません。** 同じ枠でも、任せることになる範囲が変わるためです。出し直しを求めます。答えを待つ案は、1つのコンパートメントにつき3件までです。
- **比べるのは、変更した後のラベル全体です。** 1回の変更ごとに比べると、小さな変更を重ねて超えられるためです。
- 枠は `<config>/controls/frames/<compartment>.toml` に、そのコンパートメントのラベルと同じ形で置きます。「いまのラベルに、足してよいものを加えたもの」と読みます。ほかの `controls/` のファイルと同じく、変更は人が受け入れます（`cpt ext accept`）。cpt を使い始めたときにすでにあった枠も、受け入れるまで働きません。`gate.cedar` の forbid も効きます。規則と同じくコンパートメントの名前で決まるので、同じ名前のコンパートメントが別の管理ツリーにもあれば、どちらにも当てはまります。

案の見出しと、`cpt label check` の `frame` は次のように答えます。

| `verdict` | 見出し | 意味 |
|---|---|---|
| `inside` | `INSIDE the frame you set` | 広げるが、変更後の全体が枠に収まる |
| `over` | `OVER the frame you set (<超えるもの>)` | 枠に収まらない。`why` が最初の一つ |
| `taken` | `inside the frame you set but it GIVES BACK what you took away (<外したもの>)` | 枠に収まるが、人が外したものを戻す |
| `narrows` | （印なし） | 何も広げない |
| `none` | （印なし） | 広げるが、枠が無い |
| `unusable` | `its frame is not used: <理由>` | 枠はあるが、受け入れた内容と違う、消えた、読めない、外したものの記録が無いのどれか。狭める変更にも答えない |

人が自分で枠を超えるラベルにしていることはあります。そのときは、狭める変更なら枠に届かなくても `narrows` です。
**人が外したものは、枠の中でも人に聞きます。** 枠を決めた後にラベルから外したもの（外した LLM や接続先、下げた件数、狭めた役割など）を戻す案は `taken` です。

- `allow` と `devices` は1つずつ、ほかは項目ごとに覚えます。たとえば会話の件数を下げた後は、どれだけ上げる案も `taken` です。
- だれが狭めたかは区別しません。規則やプログラムが狭めたものも、戻すときは人に聞きます。
- ラベルのファイルを手で直した場合は、cpt が最後に見たラベルと比べて分かります。cpt が一度も見ないうちに、手で足して手で外したものは分かりません。
- 枠を決め直すと、そこから覚え直します。同じ枠を出し直してもかまいません。いま対象のものは `cpt label frame show` の `asked` に出ます。

<a id="rule-frame"></a>

#### 規則の枠

AI が出す規則の案（`cpt autonomy propose` など）にも、任せてよい上限を決められます。`<config>/controls/rule-frames/<compartment>.toml` に、`autonomy.toml` と同じ `[[rule]]` の形で、「ここまで広い規則なら任せてよい」ものを並べます。

```toml
[[rule]]
decision = "dispatch"
compartment = "company-b"   # ファイル名と同じコンパートメントだけ
mode = "live"               # 書かなければ、影モードの規則だけが枠に収まる
daily = 10                  # 規則を何本足しても、合わせて1日10件まで
```

枠を決めただけでは、規則は自動では有効になりません。案の見出しに `INSIDE the frame you set`、`OVER the frame you set (<超えるもの>)`、`its frame is not used: <理由>` の印が付き、人が今までどおり決めます。`rule` の規則を書くと、枠の中の案だけを[期限付きで有効にできます](#frame-add)。

- **比べるのは、案を足した後の全体です。** 同じ判断を行う live の規則を、人が書いたものと `compartment = "*"` のものも含めて見ます。`daily` と、`spend` の `day`・`month` は合計で比べます。人の規則がすでに枠を超えていれば、同じ判断の案は枠に収まりません。
- **すべての項目が枠の規則以下のときだけ収まります。** 枠に書いた制限（`to`、`hours`、`keys`、`sample` など）が案に無ければ超えています。`source` と `files`、`answer` の `keys` は同じ値のときだけ収まります。名前を書いた規則だけが行う操作（`what` の `reconcile` など）は、枠にもその名前が要ります。
- 同じ判断を行う live の Cedar の規則があると、項目ごとに比べられないので、枠に収まらないとします。木の全体だけに書ける規則（`config`、`prune`、`update`）も、コンパートメントの枠には収まりません。
- 受け入れるのは人だけです。プログラムは `cpt config put controls/rule-frames/<compartment>.toml` で下書きを置けますが、人が `cpt ext accept` で受け入れるまで使いません。受け入れた後に変わったり消えたりした枠も使いません。

**人が外した規則を戻す案は、枠の中でも人に聞きます。** 枠を受け入れた後に外した規則、影モードに戻した規則、狭めた規則と重なる案には、`it GIVES BACK what you took away (<規則の番号> of <判断>)` の印が付きます。

- たとえば `daily` を 10 から 5 に下げた後は、同じ操作を任せる案はどれもこの印になります。別の道具や行き先だけの案は、重ならないので対象にしません。
- だれが外したかは区別しません。`autonomy.toml` を手で直した場合も、cpt が最後に見た規則と比べて分かります。cpt が一度も見ないうちに手で足して手で外したものと、`autonomy.cedar` から外したものは分かりません。
- 人がその範囲を任せる規則を書き直すか、案を `apply` すると、対象から外れます。枠の内容を変えて受け入れ直すと、そこから覚え直します。
- この記録が無い枠は使いません。この記録ができる前の cpt で受け入れた枠は、もう一度 `cpt ext accept` をしてください。

枠の中の案への答えを、規則と人で比べられます。次の影の規則を書くと、枠の中の案が出たときに「規則なら適用した」と記録し、人の答えと合っていたかを `cpt autonomy digest` の `shadow_agreed` と `shadow_disagreed` に数えます。尋ねるのは、live なら[有効にできる案](#frame-add)だけです。この規則は枠には書けません。

```toml
[[rule]]
decision = "rule"
compartment = "company-b"
what = ["frame-add"]
mode = "shadow"
```

<a id="frame-add"></a>

#### 枠の中の規則を、期限付きで有効にする

影モードで答えが合うと分かったら、`rule` の規則を live にできます。

```toml
[[rule]]
decision = "rule"
compartment = "company-b"       # 1つだけ
what = ["frame-add"]
mode = "live"
keys = ["checker"]              # 確かめる役割。全員が OK と答えたときだけ有効にする
keys_in = "settings-checks"     # その役割があるコンパートメント。company-b とは別
until_max_days = 14             # 有効にした規則が働く日数（1〜90）
daily = 3                       # 任意
```

`cpt autonomy tick` が、待っている案を鍵に見せます。鍵が読むのは、足す規則、同じ判断をいま行っている規則、日数、申請の理由です。company-b のファイルは渡しません。全員が OK なら `autonomy.toml` に足し、だれの案で、何を、いつまでかを人の列に知らせます。鍵の置き場所の条件は[ラベルを広げるとき](#frame-widen)と同じです。

**期限は規則の `until` に書きます。** その時刻から規則は何も決めません。tick が動いていなくても同じです。次の tick が影モードに戻し、人に知らせます。

- 早く止める：`cpt autonomy remove <番号>`、または `cpt hold rule:<番号> --reason "…"`。
- 期限なしで任せる：`cpt autonomy mode <番号> live`。期限が残っていても、影モードに戻った後でも使えます。
- `until` は、人が自分の規則に書いてもかまいません。コンパートメントを1つ名指しした規則だけに書けます。

次の案は、規則では有効にせず、人に聞きます。

- 枠を超えるもの。影モードの規則を含むもの。`rule` の規則（枠に書けないので、いつも枠の外です）。
- 枠を受け入れた後に外した規則と重なるもの。期限が切れた規則と重なるものも同じです。
- **期限付きで働いている規則と重なるもの。** 切れる前に次を足すと、人に聞かないまま続いてしまうためです。
- あなたが却下したもの、または鍵が OK としなかったものと重なるもの。件数や理由を変えても同じです。それを任せる案をあなたが `apply` すると終わります。
- 前に影の規則があって働かないもの。見出しに `it would DECIDE NOTHING yet` と出ます。cpt に組み込みの規則に取って代わるもの。
- セッションの中の AI、外部の AI、人が出したもの。

「重なる」は、同じ頼みを両方が決めうることです。道具（`tools`）や行き先（`to`）などがはっきり別なら、重なりません。分からないときは重なるとします。

1回の tick で有効にするのは1件です。規則を足すと、待っているほかの案は古い方針に向けたものになるので、出し直しが要ります。止めるには `cpt hold decision:rule --reason "…"` か、この規則を影モードに戻します。すでに有効になった規則は、それぞれの期限まで残ります。

#### 枠の中の案への答えを、影モードで比べる

`label` の影の規則に次の `what` を書くと、案が出たときに「規則なら適用した」と記録し、人が答えたときに合っていたかを付けます。規則ごとの数は `cpt autonomy digest` の `shadow_agreed` と `shadow_disagreed` に出ます。

```toml
[[rule]]
decision = "label"
compartment = "company-b"
what = ["frame-narrow"]    # 狭めるだけの案。枠の中で足すだけの案は "frame-widen"
mode = "shadow"
```

影モードの間は何も適用せず、案は今までどおり人が決めます。規則に尋ねるのは、人が枠を決めていて、変更後の全体が枠に収まる案だけです。外したものを戻す案も尋ねません。狭める案と広げる案は別の規則にします。

<a id="frame-narrow"></a>

#### 狭めるだけの案を自動で適用する

`what = ["frame-narrow"]` の規則を live にすると（`cpt autonomy mode <番号> live`）、セッションの外のプログラムが `cpt label propose` で出した、狭めるだけの案を、cpt がその場で適用します。返る `cpt.proposal/1` は `state` が `applied`、`decided_by` が規則です。人の列には、何を外したかと戻し方が知らせとして載ります（答えは要りません）。

次の案は、狭める案でも適用せず、人に聞きます。

- **元に戻せないことにつながるもの**：期限（`until`、`warn`、`grace`、`end`）、`[backup.*]`、`[handover.*]` を変える。期限を早めると、閉じてデータを消すことがあるためです。
- **役割を足すもの**：読むだけの役割を足すのは「狭める」と数えますが、人が消した役割を作り直せてしまいます。
- **前に答えが出たのと同じラベルになるもの**：人が断った案や、自動で狭めた後に人が元へ戻したものを、もう一度狭めません。
- 枠が無いか使えない、または変更後も枠を超えたままのもの。何も外さないもの（コメントだけの変更など）。
- **セッションの中の AI、外部の AI、人が出したもの。** 業務をする AI に自分の設定を変えさせないためです。

規則が自動で外したものも「外したもの」です。戻す案は人に聞きます。案を AI に出させて `apply` と答えるか、`cpt label edit` で自分で戻します。

止めるには `cpt hold decision:label --reason "…"` か、規則を `shadow` に戻します。`daily` で1日の件数を、`sample` で後から確かめる割合を決められます。規則が見るのは案を出したのがだれかではなく中身なので、セッションの外のどのプログラムが出しても同じに扱います。既存の `narrow` との違いは、`narrow` はプログラムが `cpt label set` と `cpt label edit` で直接書くのを許し、枠も上の除外も見ないことです。

<a id="frame-widen"></a>

#### 枠の中で広げる案を、期限付きで適用する

```toml
[[rule]]
decision = "label"
compartment = "company-b"       # 1つだけ
what = ["frame-widen"]          # これだけ
mode = "live"
keys = ["checker"]              # 確かめる役割。全員が OK と答えたときだけ適用する
keys_in = "settings-checks"     # その役割があるコンパートメント。company-b とは別
until_max_days = 14             # 足したものが残る日数（1〜90）
daily = 3                       # 任意
```

`cpt autonomy tick` が、待っている案を1つずつ鍵に見せます。鍵が読むのは、cpt が計算した変更、いま使えるもの、期限の長さ、申請の理由です。理由は「だまされているかもしれない AI の主張」と断って渡します。company-b のファイルは渡しません。全員が OK なら適用し、何をいつまで足したかを人の列に知らせます。OK としなかったときは、人への質問に、どの鍵が止めたかとその言葉（先頭の1000文字まで）を出します。鍵の言葉は AI の読みで、cpt は確かめていません。質問の番号は変わりません。言葉は状態フォルダに残し、監査ログには書きません。

**対象は、`allow` か `devices` に足すだけの案です。** 取り除けば元のラベルに戻るからです。次の案は人に聞きます。

- 役割、会話の件数、期限など、ほかの項目も変えるもの。枠を超えるもの。人が外したものや、期限が切れたものを戻すもの。
- <a id="turned-down"></a>**あなたが却下したもの、または鍵が OK としなかったものを含むもの。** ラベルのほかの所が変わっても、理由を変えても、ほかのものと一緒に出し直しても、規則は適用せず人に聞きます。
  - `api.example.com` と `example.com` のように、一方が他方を含む宛先も同じものとして扱います。
  - いくつかを一度に足す案を却下すると、その全部が対象です。
  - あなたがそれを足す案を `apply` で認めると、終わります。`cpt label edit` で足しただけでは終わりません。
- 前に同じラベルになる案が出ているもの。
- セッションの中の AI、外部の AI、人が出したもの。

**期限が切れたら、cpt が取り除いて知らせます。** 次の `cpt autonomy tick` か、そのコンパートメントで次に `cpt run` を始めるときの、早いほうです。

- 規則を消しても、止めても（hold）、期限は残ります。取り除けないときはセッションを始めず、理由を知らせます。たとえば、足した LLM を使う役割を後から書いた場合です。役割から外すか、自分で足し直します。
- 切れたときに動いているセッションは、始めたときの LLM のまま終わりまで動きます。
- `cpt autonomy tick` を定期的に動かしていないと、セッションを始めるまで取り除かれません。
- ずっと使うなら、`cpt label edit` で一度外し、自分で足し直します。日数を書かなければ、自分で足したものに期限は付きません。ラベルのファイルを手で直しただけでは、cpt には足し直したことが分かりません。

鍵の役割には、次のことを確かめてから尋ねます。合わなければ尋ねず、人に残します。

- 読むだけである（`write = []`、`shell = false`、`connections = []`、`devices = []`）。
- そのコンパートメントが、契約で company-b のファイルを読んでいない。このため、[設定係](../../kits/settings-steward/README.md)のコンパートメントは鍵に使えません。
- その役割が使える LLM を、company-b も許している。`judge:` の判定は、どの LLM に渡るかをここで確かめられないので、鍵に書けません。

この規則は、だれが案を出したかではなく中身を見ます。セッションの外のどのプログラムが出しても、枠、鍵、期限が同じに効きます。

<a id="for-days"></a>

#### 自分で広げるときに期限を付ける

あなたが自分で足すときにも、日数（1〜366）を付けられます。枠も規則も要りません。

```sh
cpt queue answer q12 apply --days 14     # 待っている案を、14日間だけ適用する
echo '{"merge":"allow = [\"codex\"]","days":14}' | cpt label edit company-b
```

- 切れたときの動きは、規則が足したものと同じです。cpt が取り除き、人の列に知らせます。
- 付けられるのは、`allow` か `devices` に足すだけの変更です。ほかの項目も変える案や、すでにあるものには付けられず、何も書かずに断ります。
- 延ばすときや期限を外すときは、一度外してから足し直します。
- チャンネルでの返事では付けられません。端末かコンソールの環境で `cpt queue answer` を使います。
- いま期限付きのものと期限は、`cpt label show` の `for_a_time` に出ます。規則が足したものも出ます。

```sh
echo '{"merge":"allow = [\"codex\"]","why":"別の AI に確かめさせることが多い"}' | cpt label frame propose company-b
cpt label frame show company-b    # cpt.label-frame/1。beyond が、いまのラベルより増えるもの
```

枠の案を AI に作らせるには、キット [settings-steward](../../kits/settings-steward/README.md#枠の案を作らせる) の `--frame` を使います。

<a id="cedar"></a>

### Cedar で書く（統制パックと gate）

統制パックと gate は、[Cedar](https://www.cedarpolicy.com/) のポリシーでも書けます。cpt に組み込んだ `cedar-policy` で評価するので、別のプロセスは起動しません。

- **forbid だけ：** permit を書くと読み込みで断ります。cpt が「すべて許可」を 1 つ足し、forbid が絞ります。パックや gate をどう書いても、cpt の中核や規則が許した範囲より広げることはできません。
- **スキーマで検査：** `cpt autonomy schema pack|gate` で表示されるスキーマに対して、読み込むたびに厳格モードで検査します。属性名の打ち間違い（`context.minuet`）は、その時点でエラーになります。
- **評価が失敗したら拒否：** Cedar はエラーになったポリシーを飛ばしますが、cpt はそれを拒否として扱います。
- **パック：** `<config>/controls/<名前>.cedar` に置き、`packs = ["名前"]` で指定します（.toml と並べても、片方だけでもかまいません）。
  - 問い合わせは、principal が `Cpt::Actor::"program"`（cpt 自身なら `"cpt"`）、action が判断（`Cpt::Action::"share"` など）、resource が `Cpt::Compartment::"<コンパートメント>"`（全体は `"*"`）です。
  - context には次が入ります。
    - 判断の中身：`to`、`owners`、`advice`、`age_days`、`delete_data`、`tool`
    - 規則の設定：`mode`、`keys_named`、`sample_permille`
    - 時刻：`minute`、`weekday`
    - これまでの実績：`decided_today`、`agreed_in_a_row`
  - `@then("shadow")` を付けた forbid は、拒否する代わりに規則を影モードにとどめます。
  - `@reason("…")` は断るときの説明、`@id("…")` は監査ログや `cpt autonomy show` に出る名前です。
  - 例は `crates/cpt-services/templates/autonomy/fsa/fsa.example.cedar` です。
- **gate：** `<config>/gate.cedar` に置きます。`gate.toml` のプログラムと併用でき、その場合は Cedar が先に判定します。単独でも使えます。
  - 起動前（`launch`）の context：`llm`、`agent`、`model`、`effort`、`role`、`ref`
  - ツール呼び出し前（`tool`）の context：`tool`、`reads`/`writes`（パス）、`shell`、`connection`
  - 中身は見えません。
  - 運用者のファイルの書き込み前（`config`、`cpt config put`）：principal と resource は `Cpt::Operator::"config"`、context は `file`（設定フォルダーからの相対パス）、`by`、`exists`、`was_sha256`、`sha256`（ほかの点と同じく `run` と `llm` もありますが、空です）。プログラムに変えさせないファイルは、ここで宣言します。判定には書き込む前の `gate.cedar` を使うので、`gate.cedar` 自身を禁じておけば、プログラムがその禁止を書き換えて外すことはできません。断ったときは `gate`（1）で、監査ログに `config-refused` を残します。

    ```cedar
    @reason("gate と統制パックは人が書く")
    forbid (principal, action == Cpt::Action::"config", resource)
    when { context.file == "gate.cedar" || context.file == "gate.toml" || context.file like "controls/*" };
    ```
  - ポリシーの本文は起動の記録に入り、hook はそこから読みます。セッションが自分の設定から外すことはできません。
- **確かめる：** `cpt autonomy verify` で、方針・パック・gate をまとめて読み、検査の結果を表示します。

```cedar
@id("disclosure-two-keys") @reason("a disclosure needs two independent readers")
forbid (principal, action in [Cpt::Action::"share", Cpt::Action::"release"], resource)
unless { context.keys_named >= 2 };

@id("office-hours") @then("shadow")
forbid (principal, action, resource) when { context.minute < 480 || context.minute >= 1200 };
```

#### 規則そのものを Cedar で書く（`<config>/autonomy.cedar`）

規則は `autonomy.toml` の `[[rule]]` の代わりに、Cedar の permit でも書けます。両方あれば TOML の規則が先に見られます。`owner` は `autonomy.toml` に書きます（規則があれば必須）。

- **permit が規則：** scope の action が委任する判断（複数可、省略は全部）、resource がコンパートメント（省略はすべてのコンパートメント）、`when` が条件です。`external` の規則は Cedar には書けません（`what = ["revoke"]` を必須にするため TOML に書きます。action を省略した permit も `external` を含むものとして断ります。forbid には使えます）。
- **注釈：** `@id`、`@mode("shadow"|"live")`（既定は shadow）、`@sample("0.1")`、`@daily("5")`、`@keys("checker,second")`、`@keep_days("30")`、`@reason`。知らない注釈（`@modee` など）は読み込みで断ります。
- **TOML と同じ必須項目：** release には `@keys`、prune には `@keep_days`。`@keys` は share、handover、release、send、act、answer、knowledge、dispatch だけです。
- **forbid は人の除外：** 同じファイルの forbid は、パックと同じようにすべての規則にかかります。
- **パックが先に効く：** TOML パックの forbid は禁じられた判断を規則から外します。TOML・Cedar とも、最初に一致した規則の鍵が `keys_min` に足りないときはそこで人に回します。後続の規則には進みません。抜き取り率・上限・時間帯も畳み込みます。
- **規則とcpt の値を結び付ける：** cpt は畳み込み後の id・mode・鍵の数・抜き取り率を、permit の `when` に書き足して評価します。context と規則が食い違うことはありません。

```cedar
@id("b-accept") @mode("live") @sample("0.1")
permit (principal, action == Cpt::Action::"accept", resource == Cpt::Compartment::"company-b")
when { context has advice && context.advice == "ok" && context.minute >= 540 };

@id("no-friday")
forbid (principal, action, resource) when { context.weekday == 5 };
```

#### 証明する（`cpt autonomy verify --prove`）

Cedar の記号コンパイラ（`cedar-policy-symcc`）で、規則とパックを SMT に変え、ソルバーに判定させます。TOML の規則も同じ形の permit に直して（`cpt autonomy show` で確認できます）一緒に扱います。判断ごとに次を証明し、成り立たなければ反例（その判断が live で通ってしまう具体的な依頼）を返します。

- `packs-only-take-away`：パックを足しても、規則だけのときより広がらない。
- `release-has-keys`：鍵なしの release が live で委任されることはない。
- `never-errors`：どの規則・パック・gate のポリシーも、どんな依頼でもエラーにならない。
- `<config>/autonomy.properties.cedar` の各 permit：そこに書いた依頼は、決して live で委任されない。
- `can_go_live`：live で委任され得る判断の一覧。live のつもりの規則がパックで死んでいる、といったことに気づけます。

```cedar
# autonomy.properties.cedar — 決して live で任せないもの
@id("never-share-to-a")
permit (principal, action == Cpt::Action::"share", resource) when { context has to && context.to == "company-a" };
@id("share-needs-two-keys")
permit (principal, action == Cpt::Action::"share", resource) when { context.keys_named < 2 };
```

- **ソルバー**。既定は cvc5（環境変数 `CVC5` にパス、または PATH 上）です。見つからないときは z3 を使います。規則によって z3 が symcc の出力を受け付けない場合は cvc5 を使用してください。`--solver NAME` または環境変数 `CPT_SMT` で選べます。別のソルバーは `<config>/proof-solvers.toml` に宣言し、運用者が `cpt ext accept` で設定を受け入れると、セッション外の自動実行でも選べます。ファイルを変更した場合は、再度受け入れが必要です。証明結果は選んだソルバーの応答に依存するため、信頼できる実行ファイルを絶対パスで指定してください。追加したソルバーには証明全体で120秒の制限があり、超過すると証明はエラーで終了します。z3 にも証明全体で120秒の制限があります（z3 には時間の制限が無いためです。cvc5 は1回の判定ごとに60秒の `--tlimit` が付いているので、変わりません）。超えると z3 を止め、`proof solver "z3" exceeded 120 seconds` で終わります。z3 の答え（モデル）は 16 MiB までで、超えると `proof solver "z3" wrote an answer over 16 MiB, so cpt stopped it` で終わります。z3 の標準エラーは読みません。時間は設定では変えられません。

  ```toml
  [solvers.my-solver]
  protocol = "smtlib2-stdio"
  command = ["/opt/proof/bin/my-solver", "--interactive"]
  ```

  プロセスは標準入力から対話式 SMT-LIB 2 を読み、判定とモデルを標準出力に返します。`cvc5` と `z3` の名前には組み込みの起動設定が使われます。
- **前提：** cpt が組み立てる依頼の性質（minute は 0〜1439、件数は 0 以上、context の decision は action と同じ、など）を前提として置きます。前提がないと、cpt が決して作らない依頼が反例として返ってきます。
- **証明の外：** 停止（hold）、ブレーカー、鍵が実際に何と答えるか、といった実行時の状態は含みません。証明は「方針がどこまで許すか」についてのもので、実行時の統制はその内側でさらに止めます。
