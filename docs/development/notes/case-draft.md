---
type: design-note
state: implemented
checked: 2027-01-01
---
# 案件と工程の設計（`cpt process`、`cpt matter`）

> 設計の記録です。仕様ではありません。現在の仕様は [案件・工程・書き込み・キット](../../reference/process.md#matter)、残りの予定は [ロードマップ](../roadmap.md) にあります。書いた後に変わった点：`cpt matter move` と `cpt unhold` は「人だけ」と書いてありますが、今は名指しした規則（`move`、`unhold`）にも任せられます。キットの形式には `cpt.kit/3` が加わりました。

この文書は、案件（matter）と工程（process）の設計と、その理由を書く。使い方と細かい振る舞いは [工程のリファレンス](../../reference/process.md#matter) の「案件と工程：宣言した道を、記録された原因で進む」が正である。

実装：`src/process.rs`（宣言と検査）、`src/matter.rs`（案件）、`src/act.rs`（書き込み）、`src/kit.rs`（キット）、`src/filter.rs`（フィルタ）、`src/judgment.rs`（判断の記録）。

## 前提：人を待たずに進む

cpt は、人が介在しなくても仕事が進むことを前提にする。既定の方針のひな形 `autonomous`（`cpt autonomy init`）は、日々の判断を live な規則で任せ、決めたものの一部を後から抜き取り、失敗や不同意が続けばブレーカーが止める。金融機関のように統制が要る使い手は、ひな形 `fsa`／`nist`（`crates/cpt-services/templates/autonomy/`）、統制パック（`<config>/controls/*.toml`）、Cedar の forbid で細かく締める。権限を広げる操作（ラベルを広げる、`cpt unhold`、`cpt ext accept`）は、どのひな形でも人だけが行う。

案件と工程もこの前提で設計している。どの選択も「人がいなくても進み、壊れたら安全な側で止まる」を基準にする。

## 1. 位置づけ

- **工程（process）** は、道の形の宣言である。状態、状態の間の辺、辺を通るのに要る原因を書く。
- **案件（matter）** は、その道を1件ずつ進むものである（例：issue 1件から、PR を作ってマージするまで）。決定の台帳（`cpt decisions`）が「case」という語を使うため、こちらは matter と呼ぶ。
- 辺は **cpt 自身が、原因の記録に合わせて進める**（8.1）。1つの状態から出る辺の原因は重ならないように宣言させるので、cpt に道を選ぶ余地はない。
- 外の仕組み（工程エンジン、CI を読むプログラム）は、原因を作る側に回る。案件を動かすことはできない。
- 中核が持つ、状態を持つ部品は次のとおり。

| 部品 | 状態遷移 |
|---|---|
| 作業（work） | 固定（開く → 受理／差し戻し／却下） |
| 送信の封筒（`cpt send`） | 固定（待つ → 配達／取り下げ） |
| 作用の封筒（`cpt act`） | 固定（asked → executing → done／unknown／withdrawn） |
| **案件（matter）** | **工程の宣言で形を決める** |

中核の外に置くもの：決まった手順のステップの実行、提供者（GitHub など）の知識、再試行の作戦。

## 2. 工程の宣言

```toml
# <config>/processes/fix-issue.toml
schema  = "cpt.process/1"
name    = "fix-issue"
version = 1
start   = "implement"
final   = ["done", "dropped"]
open_on = { inbox = "issues" }       # この受信箱の1件ごとに案件を1つ開く

[state.implement]
work       = "fix"                   # 入るたびに、ラベルのレシピ fix の作業を開く
max_visits = 3                       # 超えて入ろうとしたら hold して人に回す

[state.open_pr]
work    = "fix"
actions = ["github:create_pull_request"]   # この状態でだけ通る書き込み

[state.wait_ci]
timeout = "6h"                       # これより長くいたら hold

[state.merge]
actions   = [{ tool = "github:merge_pull_request", args = { pull_number = "{matter.pr}", sha = "{matter.sha}" } }]
do        = "github:merge_pull_request"    # 入ったら cpt が頼む
exclusive = "repo"                   # 同じ鍵の案件は同時に1つだけ

[fact."gh.checks"]
from = "source:gh"                   # この事実を記録できるのは源 gh だけ

[[edge]]
from  = "implement"
to    = "open_pr"
cause = { work = "accepted" }

[[edge]]
from  = "open_pr"
to    = "wait_ci"
cause = { act = "github:create_pull_request" }
binds = { pr = "number" }

[[edge]]
from  = "wait_ci"
to    = "merge"
cause = { fact = "gh.checks", is = { status = "success" } }
binds = { sha = "sha" }

[[edge]]
from  = "wait_ci"
to    = "implement"
cause = { fact = "gh.checks", is = { status = "failure" } }
note  = "CI が落ちた。PR の check を読んで直す"   # 次の作業の目的の {why} に入る

[[edge]]
from  = "merge"
to    = "done"
cause = { act = "github:merge_pull_request" }

[[edge]]
from  = "*"
to    = "dropped"
cause = { person = true }            # 人が端末で動かす辺

[[require]]
state = "merge"
after = ["wait_ci"]                  # merge へのどの道も wait_ci を通る
```

### 置き場所と採用

- **宣言は Narrow のクラス**に入れる（`src/ext.rs` の拡張点 `process`）。宣言は通れる道を狭めるだけで、何も許可しない。cpt が辺を通すのは、自分が記録した原因があるときだけである。
- **使ってよいかは Grant のクラス**にする。コンパートメントのラベルに書く。

  ```toml
  [process.fix-issue]
  file   = "fix-issue.toml"
  sha256 = "…"                       # cpt process check が出す値
  ```

- 宣言のファイルは運用者の管理下のファイルである。ファイルが変わってラベルの sha256 と合わなくなったら、案件は進まない。

## 3. 原因として認めるもの

辺を通るには、宣言された原因に当たり、**まだ使われていない** cpt 自身の記録が1つ要る。記録は、案件が今の状態に入った後のものに限る。1つの記録は1回しか原因に使えないので、二重に通ることはない。

| 原因 | 何か |
|---|---|
| `work` | 案件がこの状態で開いた作業の受理または却下。受理は autonomy の規則か人が決める |
| `fact` | 事実。誰が記録できるかは宣言の `from` が決める（8.2） |
| `act` | 案件がこの状態で頼んだ書き込みが、接続先から成功で返った。`is` で答えの値を見て、`binds` で残せる |
| `decision` | 決定の台帳の `<case>/<issue>` に、この状態に入った後で記録され、今も有効な決定。顧客の承認などを工程の条件にできる。`by`（決めた人）と `confirmed = true`（証拠のある決定）で、数える決定を絞れる。`evidence_from`（pull の取り込み元の名前か `"*"`）を書くと、証拠が cpt 自身の読んだ中身である決定だけを数える |
| `person` | 端末の人が `cpt matter move` で動かした（人のための辺だけ） |

- 受信箱の1件（`open_on`）は案件を開く。
- 長く留まること（`timeout`）は原因ではない。案件を hold する。

**認めないもの：** LLM が「できた」「緑です」と言ったこと、エンジン自身の主張、セッション。セッションからは `cpt matter` も `cpt fact` も断る。

### 案件が持つ値（binds）

- PR 番号や SHA のような小さな値に限る。識別子の形でない値が来たら、案件を hold する。
- 値を書けるのは原因の記録（事実、書き込みの答え）からだけで、エンジンが自由には書けない。
- 値は、作業の目的（`{matter.<名前>}`）、書き込みの引数の縛り（4章）、Cedar の文脈に使う。

## 4. cpt が確かめること

1. **辺**：今の状態から出る、宣言にある辺であること。原因の記録があり、未使用で、同じコンパートメントのものであること。
2. **状態に結びついた書き込み**：案件の作業のセッションからの書き込みは、今の状態の `actions` にあるものだけ通る。テストや受理を飛ばしてマージを頼むことは、エンジンにもセッションにもできない。
3. **引数の縛り**：`actions` の `args` が `{matter.<名前>}` を指すとき、その値でない呼び出しは判断の前に断る。CI が通ったその PR、その SHA だけがマージされる。
4. **前の滞在の書き込みは届けない**：状態を出て入り直した後は、前に頼んで待っている書き込みを届けない。
5. **ループの上限**：`max_visits` を超えて入ろうとしたら、`matter:<c>/<id>` を hold して人に回す。
6. **hold**：範囲は `matter:<c>/<id>`、`process:<c>/<名前>`、`compartment:<c>`。hold の間は辺を通さない。解除は人の `cpt unhold` である。
7. **同時に1つ**：`exclusive` の鍵が同じ状態には、案件が同時に1つしか入らない。ほかは待ち、待ちすぎは `timeout` で拾う。業務を知らない汎用の排他なので、中核に置く。
8. **Cedar の文脈**：`act` の判断に `tool`（道具名）、`to`（接続名）、`effect`、案件があれば `matter`（`process`、`state`、`visited`）を渡す。統制パックはこれで工程に条件を足せる。

   ```cedar
   // 統制パック：wait_ci を通っていない案件からはマージしない
   @id("merge-after-ci")
   forbid (principal, action == Cpt::Action::"act", resource)
   when { context has matter && context.to == "github" && context.tool == "merge_pull_request"
          && !context.matter.visited.contains("wait_ci") };
   ```

## 5. 宣言を使う前に確かめること

- **形の検査（`cpt process check`）**：ソルバは要らず、グラフの計算で確かめる。
  - 1つの状態から出る辺の原因が重ならない（選択が残らない）。
  - すべての状態が start から届き、どの状態からも終わりに届く。
  - どのループも `max_visits` のある状態を通る。
  - `[[require]]` のとおり、指定した状態を通らずに目的の状態へ行けない（支配関係で調べる）。
  - 主張（`from = "any"`）の事実は、終わりの状態へ向かう辺にしか使わない。
- **再生（`cpt process replay <file> --compartment <c>`）**：記録された各 move の原因を候補の宣言に当て、違う先へ送る歩、どこへも送らない歩、候補にない状態にいる案件を示す。何も動かさない。
- **影**：ラベルの `[process.<名前>]` に `shadow = { file, sha256 }` を書くと、tick のたびに候補を再生し、違いを1件1回だけ監査ログに残す。案件を動かすのは使っている宣言だけである。十分に一致したら、人が候補を `file`／`sha256` に置き換える。

## 6. 記録

- 監査ログに `"access": "matter"` の行（open、move、work、fact、abandon）として残す。cpt が進めた move には、原因の参照、宣言の sha256、`by = "cpt"` が入る。
- 源の実行は `"access": "matter-source"`、影の違いは `"access": "process-shadow"`、書き込みは `"access": "act"` の行に残す。
- 索引でコンパートメントごとに畳む。
- 本文は残さない。残すのはハッシュと値（binds）だけである。

## 7. コマンドと契約

```sh
cpt process check <file> [--compartment <c>]   # 形の検査と sha256
cpt process list                           # どのコンパートメントがどの宣言を使い、今それが通るか
cpt process replay <file> --compartment <c>
cpt matter list | show <c>/<id>
cpt matter tick                            # 開く、源に聞く、辺を進める（cpt autonomy tick も毎回行う）
cpt matter move <c>/<id> --to <state>      # 人だけ：人のための辺
cpt matter abandon <c>/<id> --reason …     # セッションの外なら誰でも（狭める方向なので）
cpt fact record <c>/<id> --name <fact> --value '{"…":"…"}'
cpt act request <c> --tool <conn:tool> [--args <json>] [--matter <id>]
```

JSON の契約：`cpt.process/1`（`schemas/`）、`cpt.fact/1`（源への要求）、`cpt.matter/1`、`cpt.act/1`。外のプログラムは `crates/cpt-client` 経由で使う。

## 8. 設計の選択と理由

### 8.1 辺は cpt が原因に合わせて進める

- 原因が記録されたら、cpt がその場で辺を進める。エンジンが落ちても状態は正しく進む。エンジンは状態を持たない反応役になり、再起動したら `cpt matter list` の待っているもの（`waits_for`）を読んで続ける。
- エンジンに辺を申し出させる形はとらない。理由：エンジンが落ちると案件が止まり、エンジンが状態を覚え損ねると原因を取りこぼし、エンジンに道を選ぶ余地が残るため。
- そのため `cpt process check` で、1つの状態から出る辺の原因が重ならないことを求める。選択が要る形は宣言として断る。
- 判断が要る分岐は辺に置かない。作業（LLM）の受理や、決定の台帳の決定（規則、人）の結果として原因になる形にする。

### 8.2 事実は出どころを宣言し、度合いを付ける

辺を人の代わりに進めるのは事実である。事実の出どころが偽れないことが、任せられる範囲を決める。

| `from` | 記録するもの | 度合い | 使える辺 |
|---|---|---|---|
| `source:<id>` | cpt が `<config>/sources.toml` の源（sha256 で固定）を箱の中で実行して得たもの | `computed`（ネットワークなし）、`observed`（`hosts` を出口 egress door 経由で読む）、`received`（取り込み元に届いた出来事だけから作った） | どの辺も |
| `person` | 端末の人（`cpt fact record`） | `person` | どの辺も |
| `any` | セッションの外のプログラムか人 | `asserted` | 終わりの状態へ向かう辺だけ |

- 源は中核の外のプログラムだが、実行の囲いと記録は cpt にある。Compute のクラスと同じ考え方である。
- 源の答えは検査する。頼んでいない事実、入れ子の値、長い文は断る。

### 8.3 辺が持つ作用は、cpt 自身の物だけ

- 状態に入ったとき、cpt がするのは次だけである：作業を開く（`work`）、宣言した書き込みを頼む（`do`）、止める（hold）。
- 作業はレシピの `run` と同じ扱いで起動し、`daily`、`rounds`、予算、hold が効く。作業の受理は autonomy の規則か人が決める。
- `do` で頼む書き込みも、ほかの書き込みと同じ判断（9章）を通る。外への作用を辺そのものに持たせることはしない。理由：中核が業務の知識を持つことになるため。

### 8.4 キット

- 工程、固定した源、キット自身のプログラムを1つのフォルダ（`cpt.kit/1`、`cpt.kit/2`）にまとめて配る。`cpt kit install` が入れるのは、狭めるもの（工程）と計算するもの（源）だけである。
- ラベル、接続の `effects`、autonomy の規則は書かない。許可にあたるものは要求として `cpt kit status` が示し、人が採る。

## 9. 書き込みの構成：判断は1か所、届け方は2つ

```
セッションの書き込みツール呼び出し ─┐
状態の do                        ───┼─▶ 判断（1か所）──┬─ すぐ決まる ─▶ その場で実行（inline、bridge）
外のプログラム（cpt act request） ───┘                  └─ 待つ必要あり ─▶ 作用の封筒にして待つ（deferred）
```

### 判断が見るもの

- autonomy の規則（`decision = "act"`）と Cedar
- 統制パック
- 案件の状態（4章）
- 由来の印：セッションが他のコンパートメントの情報を読んでいたら、規則があっても待たせる
- hold、ブレーカー、日々の上限、フィルタ

### 届け方

- **その場で実行（inline）**：live な規則が鍵なしでその場で決めたもの。bridge が接続先へ渡し、答えは同じターンでエージェントに返る。エージェントは1つの会話の中で作業を続けられる。
- **待つ（deferred）**：規則がない、影、鍵がある、他のコンパートメントの情報を読んだセッション、Cedar の forbid。作用の封筒に書き、エージェントには「待っている」と答える。live な規則（鍵があれば鍵の OK の後）か人が `cpt act deliver` で決めたときに、cpt がセッションの外で同じ bridge を通して呼ぶ。成功の答えは案件の `act` の原因になる。

### 道具ごとの宣言

```toml
# <config>/connections.toml
[github]
kind    = "connector"
reads   = ["get_*", "list_*", "search_*"]
effects = { "create_pull_request" = "reversible", "create_*" = "reversible", "merge_pull_request" = "irreversible" }
```

- `reads` にも `effects` にもない道具は断る。
- `irreversible` の道具は、規則に `irreversible = true`（Cedar なら `@irreversible("true")`）があるときだけ規則で決める。
- **1回まで**：呼ぶ前に `executing` を記録する。途中で切れたものは `unknown` として残し、呼び直さない。
- **頼んだとおりに**：頼んだときの封筒の sha256 を cpt の状態フォルダに残し、一致するときだけ届ける。

### この構成にする理由

自律で進めるときの一番の摩擦は、書き込みのたびにセッションが終わり、封筒が届くまで待たされることである。安全な書き込みはその場で済ませ、待つ必要のあるものだけ待たせる。判断の場所が1つなので、統制と記録は弱くならない。

### 送信との関係

案件の作業が送るメッセージ（`cpt send`）は、`send:<チャンネル>` の書き込みとして扱う。状態の `actions` にあるときだけ書け（`args = { to = "…" }` で宛先も縛れる）、配達されると `act = "send:<チャンネル>"` の原因になる。送るかどうかは `send` の判断が決める。

## 10. 中身の検査と判断の成績

- **フィルタ（`cpt filter`）**：intake・fact・act・send の4段で中身を見て、pass／flag／hold／refuse を返す。書き換えはしない。書き込みは、引数と、拠りどころになった項目（案件の値、作業の項目）の両方を見る。hold は人が通す（今は `filter` の規則にも一部を任せられる。[仕様](../../reference/records.md)）。flag は Cedar の `context.flags` に渡す。
- **判断の記録（`cpt judgment`）**：鍵の答えと作業の助言を型付き（bool・score・choice）で残し、後の人の決定と照らして成績にする。規則の `key_record` と Cedar の `context.keys_weakest` は、成績が足りない間は規則を影に留めるために使う。

## 今後

### コンパートメントをまたぐ案件（v2）

- 1つの案件は1つのコンパートメントの中だけで進む。1つの案件が2社にまたがると、どちらの方針（autonomy、統制パック、keep）で判断するかが決まらず、ほかのコンパートメントの案件の状態を原因にすると、その情報が流れることになるためである。
- 設計の方向：A社の案件が契約に沿った封筒を出し、B社はそれを受信箱で受けて自分のコンパートメントの案件を開く。B社の結果も同じ道で戻る。それぞれの方針と hold がそのまま効き、由来の印も今の仕組みで運ばれる。

### 再生の範囲

- 再生は記録された原因を候補の辺に当てるだけである。候補で開くはずだった作業や、源への問い合わせは再現しない。
