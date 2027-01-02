# 案件・工程・書き込み・キット

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [案件と工程：宣言した道を、記録された原因で進む（`cpt process`、`cpt matter`）](#matter)
  - [原因として認めるもの](#原因として認めるもの)
  - [検査（`cpt process check`）](#検査cpt-process-check)
  - [源（`<config>/sources.toml`）](#源configsourcestoml)
  - [入ったときにすること、止めること](#入ったときにすること止めること)
  - [コマンド](#コマンド)
  - [宣言を変える前に：再生と影](#宣言を変える前に再生と影)
  - [書き込み：判断を一か所で、すぐか後か（`cpt act`）](#act)
  - [キット：仕事のやり方をまとめて入れる（`cpt kit`）](#キット仕事のやり方をまとめて入れるcpt-kit)

<a id="matter"></a>

## 案件と工程：宣言した道を、記録された原因で進む（`cpt process`、`cpt matter`）

issue を受けてから、作業、CI、マージまで進めるような、何段にもわたる仕事を扱います。

- **工程（process）**：道の形の宣言です。状態、状態の間の辺、それぞれの辺が待つ原因を書きます。
- **案件（matter）**：その道を1件ずつ進むものです。

`cpt matter list` の `waits_for` は、現在の状態で結果が分からない書き込み、保留、書き込みの判断待ち、作業、遷移の原因の順で表示します。原因は記録されていて `exclusive` の鍵の空きだけを待っている案件は、作業や原因の代わりに、空きを待っていることを表示します（[同時に1つ](#matter) の項）。たとえば結果不明と保留が重なった場合は、まず外部での実行結果を確認して [`cpt act settle`](#act) で記録します。保留の理由は `cpt matter show <区画>/<案件>` で確認し、解除できる場合は `cpt unhold <scope>` に `held` の値を渡します。一覧を表示しても、書き込みの再実行や保留の解除は起きません。

cpt は道を選びません。宣言された原因が記録されたときに、**cpt 自身が**辺を進めます。外の仕組み（エンジン、CI の様子を読むプログラム）は原因を作る側で、案件を動かすことはできません。

```toml
# <config>/processes/fix-issue.toml
schema  = "cpt.process/1"
name    = "fix-issue"
version = 1
start   = "implement"
final   = ["done", "dropped"]
open_on = { inbox = "issues" }       # この受信箱の1件ごとに案件を1つ開く

[state.implement]
work = "fix"                         # この状態に入るたびに、ラベルのレシピ fix の作業を開く
max_visits = 3                       # 4回目に入ろうとしたら、案件を止めて人に回す

[state.wait_ci]
timeout = "6h"                       # これより長くいたら止める

[fact."gh.checks"]
from = "source:gh"                   # この事実を記録できるのは、源 gh だけ

[fact.duplicate]
from = "any"                         # 誰でも記録できる（主張）。案件を終わらせることにしか使えない

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }
binds = { pr = "pr" }                # 事実の値を案件に残す（{matter.pr}）

[[edge]]
from = "wait_ci"
to = "implement"
cause = { fact = "gh.checks", is = { status = "failure" } }
note = "CI が落ちた。PR の check を読んで直す"   # 次の作業の目的の {why} に入る（宣言を書いた人の言葉）

[[edge]]
from = "*"
to = "dropped"
cause = { person = true }            # 人が端末で動かす辺

[[require]]
state = "done"
after = ["wait_ci"]                  # done へのどの道も wait_ci を通る（check で確かめる）
```

```toml
# company-b/.label.toml（使うのはコンパートメントのラベルが決める）
[recipe.fix]                         # on を書かないレシピは、案件からだけ作業を開く
goal = "{path} の issue を直す。{why}"
artifact = ["work/fix/{sid}.md"]
run = "coder"

[process.fix-issue]
file = "fix-issue.toml"
sha256 = "…"                         # cpt process check が出す値。ファイルが変わったら案件は進まない
```

### 原因として認めるもの

原因は cpt 自身の記録だけで、1回しか使えず、案件が今の状態に入った後に記録されたものに限ります。

| 原因 | 何か |
|---|---|
| `work` | 案件がこの状態で開いた作業が、受理（accepted）または却下（rejected）された。受理は人か、autonomy の規則が決める |
| `fact` | 事実。誰が記録できるかは宣言の `from` が決める（下の表） |
| `person` | 端末の人が `cpt matter move` で動かした（人のための辺だけ） |
| `act` | 案件がこの状態で頼んだ書き込み（`"github:create_pull_request"`）が、接続先から成功で返った。`is` で答えの値を見て、`binds` で残せる（下の「書き込み」）。`outcome = "refused"` と書くと、規則の鍵が断って行われなかった書き込みを待つ（下の「鍵が断った書き込み」） |
| `decision` | 決定の台帳（`cpt decisions`）の `<case>/<issue>` に、この状態に入った後で決定が記録され、今も有効である（取り下げ、差し替え、再開されたものは数えない）。issue には `{matter.<名前>}` を書ける |

**他の人の承認を条件にする（`by`、`confirmed`）：** 決定の原因には、誰の決定かと、証拠があることを書き足せます。部門長の承認や顧客の決定を、記録した本人の言葉だけでなく証拠と一緒に工程の条件にするためのものです。

```toml
[[edge]]
from = "wait_approval"
to = "approved"
cause = { decision = "release/I-0001", by = "member:sales/tanaka", confirmed = true }
```

- `by`：決めた人（`cpt decisions decide --by` の `<種類>:<id>`）がこれと同じ決定だけを数えます。末尾の `*` は、そこから先を問いません（`customer:acme/*`、`member:*`）。記録した人（端末の本人）ではなく、決めた人を見ます。本人が自分の決定として記録しても、この辺は動きません。
- `confirmed = true`：`confirmed` の決定（方針 `ledger.toml` が認める種類の証拠があるもの）だけを数えます。`stated` の決定は待ち、後から `cpt decisions confirm` で証拠を付ければ次の tick で動きます。
- `evidence_from = "mail"`（任意）：決定の証拠のうち1つ以上が、cpt 自身がその取り込み元（そのコンパートメントのラベルの `[intake.mail]`、`kind = "pull"`）から読んだ中身であるときだけ数えます。`"*"` は、どの pull の取り込み元でも構いません。証拠のファイルの sha256 を、監査ログの取り込みの記録（`poll`、規則や振り分けでの `routed`・`classified`）と突き合わせます。人がフォルダに置いたファイル、drop の取り込み元、`cpt intake put` で入れたものは数えません。書かなければ、これまでどおり証拠の出どころは問いません。
  - 見るのは中身（ハッシュ）です。同じ中身を cpt が読んでいれば、証拠に指定したファイルが写しでも数えます。
  - 取り込みの記録は1回の poll につき最初の 100 件までで、整理（prune）で消えた記録や、この版より前の `poll` の行（`kind` がない）は数えません。数えられないときは待つ側に倒れます。
  - cpt が保証するのは「接続先がその中身を返した」ことまでです。送り主が本人かは、接続先（メールやチャット）の認証に依ります。
- `by` と `confirmed` は、台帳のいまの記録で見ます。`cpt decisions correct` で決めた人や証拠を直せば、直した後の記録で判定します。差し替えられた前の決定の証拠は数えません（`evidence_from` も同じです。[形式モデル E8](../../docs/formal/work/e8_matter_decision.py)）。
- 同じ課題を待つ辺を2本書けるのは、`by` が重ならないときだけです（`member:sales/tanaka` と `customer:acme/*` など）。重なれば `cpt process check` が断ります。
- 承認の後でしか実行させないときは、`[[require]]` で承認の状態を必ず通らせ、書き込みと送信は Cedar で締めます：`forbid (principal, action in [Cpt::Action::"act", Cpt::Action::"send"], resource) when { context has matter && !context.matter.visited.contains("approved") };`
- cpt が確かめるのは、決定が記録され、その証拠のファイルが記録のときのハッシュで固定されていることまでです。決めた人を cpt が認証するわけではありません。記録したのは誰か（`by`）、決めたのは誰か（`decided_by`）、証拠の sha256 と由来の印は監査ログに残るので、証拠が本物かは監査で確かめられます。

| `from` | 記録するもの | 度合い |
|---|---|---|
| `source:<id>` | cpt が `<config>/sources.toml` の源を、箱の中で実行して得たもの。`hosts` があれば出口（egress door）を通して読む | `observed`（hosts あり）、`computed`（ネットワークなし） |
| `person` | 端末の人（`cpt fact record`） | `person` |
| `person` | 名指しした `move` の規則が許した、セッションの外のプログラム（[下](#fact-by-rule)） | `delegated`。終わりの状態へ向かう辺にしか使えない |
| `any` | セッションの外のプログラムか人 | `asserted`。終わりの状態へ向かう辺にしか使えない |

<a id="fact-by-rule"></a>
#### 人の事実を規則に任せる（`fact:<工程>/<事実>`）

`from = "person"` の事実は、次のような規則を書いたときだけ、セッションの外のプログラムも `cpt fact record` で記録できます。

```toml
# <config>/autonomy.toml
[[rule]]
decision = "move"
compartment = "company-b"              # 必須（1つ）
what = ["fact:fix-issue/duplicate"]    # fact:<工程>/<事実>。* は使えない
mode = "shadow"                        # まず影モードで、本人の記録と比べる
```

- **できるのは案件を終わらせることだけです。** 記録の度合いは `delegated` で、途中の状態へ向かう辺は動かしません。いまの状態と渡された値で案件が終わらないときは、規則に尋ねる前に断ります。案件、工程、コンパートメントが保留中のときも断ります。
- **中身が正しいかは、cpt も規則も確かめません。** 渡すプログラムを信頼できる事実だけに使ってください。確かめたいときは `from = "source:<id>"` にします。
- 影モードでは記録せず、本人が同じ事実を記録したときに値を比べます。値が違えば不一致です（項目の順番は問いません）。
- ほかの `move` の規則（`what` の無いもの、`*`、行き先の状態を書いたもの）と Cedar の規則は、人の事実を記録しません。統制パックで止めるときは `forbid = ["move:fact:<工程>/<事実>"]` か `forbid = ["move"]` と書きます。

LLM の発言、エンジン自身の主張、セッションは原因になりません。セッションからは `cpt matter` も `cpt fact` も断ります。

### 検査（`cpt process check`）

宣言を使う前に、形を確かめます。

- **選択が残らない**：1つの状態から出る辺の原因が重ならないこと。重なると cpt が道を選ぶことになるので断ります。
- **届く**：すべての状態が start から届き、どの状態からも終わりに届くこと。
- **ループに上限がある**：どのループも `max_visits` のある状態を通ること。
- **要求が守られる**：`[[require]]` のとおり、指定した状態を通らずに目的の状態へ行けないこと。
- **主張で動かさない**：`any` の事実は終わりの状態にしか向かわないこと。

### 源（`<config>/sources.toml`）

```toml
[source.gh]
command = ["/opt/cpt/gh-checks"]     # 絶対パス
sha256  = "…"                        # 一致する間だけ実行する
hosts   = ["api.github.com"]         # 出口が通す先。書かなければネットワークなし
secret  = "gh-token"                 # コンパートメントの秘密。CPT_SOURCE_TOKEN として渡す
every   = "5m"                       # 1つの案件に聞く間隔
events  = "ci"                       # 任意：コンパートメントの取り込み元 ci に届く出来事（webhook を受けた物が置く）を読む
```

- **届く出来事（events）**：`events` にコンパートメントの取り込み元の名前を書くと、その項目のファイルを箱の中で読めるようにして要求の `events` に並べ、新しい出来事が来たら `every` を待たずにすぐ聞きます。出来事だけから作った事実の度合いは `received` です（`hosts` があれば `observed`）。

- **要求**：源には要求のファイル（`cpt.fact/1`）を引数で渡します。中身は案件、状態、値、欲しい事実の名前、項目の置き場所です。項目のファイルだけは、箱の中で読めるように開けます。
- **答え**：源は標準出力に `{"facts":[{"name":"gh.checks","value":{"status":"success","pr":"12"}}]}` を返します。
- **答えの検査**：頼んでいない事実、入れ子の値、長い文は断ります。値は32個まで、文は1行256文字までです。
- **囲い**：ツリー、cpt の設定と状態、ホームは見えません。今は macOS の囲いで動きます。

### 入ったときにすること、止めること

- **作業を開く**：状態に `work` があれば、そのレシピの作業を開きます。レシピに `run` があれば、ふつうの作業と同じようにエージェントに渡します（`rounds`、予算、hold と、書いてあれば `daily` が効きます）。
- **目的に入れるもの**：作業の目的には `{matter}`（案件の id）、`{why}`（辺の note）、`{matter.<名前>}`（残した値）を入れられます。入ってきたものの本文は入りません。
- **自動で止める**：`max_visits` を超えて入ろうとしたとき、`timeout` を過ぎたとき、残す値が識別子の形でないときは、`matter:<コンパートメント>/<id>` を hold して人に回します。解除は人の `cpt unhold` です（下の `lift` が名指しした hold だけは cpt も解きます）。
- **終わったことで止めた hold を解く（`lift`）**：状態に `lift = { fact = "base.checks", is = { state = "passed" }, said = "itself fails at" }` と書くと、その状態の `do` が接続先のエラーで終わり、cpt がその答えの言葉（`said` を含むもの）を理由に案件を止めた hold だけを、源がその事実をその値で記録したときに cpt が解きます。止めている間も、その源には `every` ごとに尋ねます。解いたことは監査ログの `unhold` の行に `by = "cpt"` と理由で残り、戻せる書き込みなら次の tick で頼み直します。人や規則が置いた hold、ほかの言葉の hold、`compartment:`・`process:` の hold は解きません。`all` か `decision:unhold` の hold がある間は解きません。事実は源（`source:<id>`）のものに限ります（人や `any` の事実では解けません）。`do` の無い状態には書けません。
- **hold の範囲**：`process:<コンパートメント>/<名前>` で工程ごと、`compartment:<コンパートメント>` でコンパートメントごと止められます。
- **同時に1つ（または N 個）**：`exclusive = "<鍵>"` を書いた状態には、同じ鍵の状態ぜんぶを合わせて、案件が同時に1つしか入りません。`slots = N`（1〜64、同じ鍵の状態は同じ値）で N 個まで入ります。ほかは待ちます。始まりの状態が埋まっていれば、案件は開くのを待ちます（次の tick で開きます。[形式モデル E7](../../docs/formal/work/e7_matter_slots.py)）。鍵の外にいて、鍵の状態へ進む原因がもう記録された案件（CI が落ちて作業に戻る案件など）は、新しい項目より先に入ります。空いた場所は、そうした案件が使い切るまで新しい案件を開きません。そうした案件が複数あれば、今の状態に先に入ったものから入ります（保留中のもの、`max_visits` に達するものは数えません）。鍵の中にいる案件が鍵の中で進むときは待ちません。場所だけを待っている案件は、`cpt matter list` の `waits_for` に「a free place in state …」と、入る状態、鍵、場所を占めている案件、先に待っている案件が出ます。同じことが `cpt matter list` と `cpt matter show` の `waits_for_place`（`state`、`key`、`slots`、`taken_by`、`ahead`。場所を待っていなければ `null`）に出ます。
- **案件の id**：どの案件も、自分の id を値 `id` として持っています（`{matter.id}`）。道具に案件ごとの場所を渡すのに使います（software-factory の案件ごとの worktree など）。`binds` で `id` は上書きできません。
- **終わらせる**：`cpt matter abandon` は、セッションの外なら誰でもできます（狭める方向なので）。
- **終わった案件の作業**：案件が終わると（abandon か、終わりの状態に入ったとき）、その作業は誰も待っていないものとして読まれます。自動ではエージェントに渡さず、`cpt work show` は理由を `matter_ended`、`cpt work list` は `why` に出します。提出済みなら、Queue の問いにも理由が付きます（「… — its matter m1 was abandoned: nobody waits for it」）。判定は人のもので、レビュー役も規則も判定しません。オーケストレーターの回（[形式モデル](../formal/work/orchestrated_matter_end.py)）の途中で終わったときは、動いている手順は止めませんが、残りの手順、計画のし直し、指揮のセッションの `delegate` は始めません。止まった回はブレーカーの失敗に数えません。人が名指しで渡した（`cpt work run <id>`）作業は、案件が終わった後でも最後まで進みます。

### コマンド

```sh
cpt process check <file> [--compartment <c>]   # 形の検査と sha256
cpt process list                           # どのコンパートメントがどの宣言を使い、今それが通るか
cpt matter list | show <c>/<id>            # 状態、道筋、事実、作業、値、hold
cpt matter preview [--shadow]              # 次の tick が、今の記録から何を止め、書き込み、進めるか（何もしない）
cpt matter tick                            # 待っている書き込みを規則で決める、開く、源に聞く、辺を進める
cpt matter move <c>/<id> --to <state>      # 人か move の規則：人のための辺
cpt matter abandon <c>/<id> --reason …
cpt fact record <c>/<id> --name <fact> --value '{"…":"…"}'
```

- **壊れたラベルは隠しません**：コンパートメントの `.label.toml` が parse できないとき、`cpt matter tick` はそのコンパートメントを静かに抜かさず `label_error` を出し、`cpt process list` にも同じ行を出します。動くほかのコンパートメントの案件はそのまま進めます。
- **記録**：監査ログに `"access": "matter"` の行（open、move、work、fact、abandon）として残り、コンパートメントごとに索引で畳みます。
- **move の行**：cpt が進めた move には、原因の参照、宣言の sha256、`by = "cpt"` が入ります。
- **源の実行**：源を実行した記録は `"access": "matter-source"` の行に残ります。

### 宣言を変える前に：再生と影

```sh
cpt process replay <file> --compartment <c>    # 候補の宣言が、記録された各 move をどこへ送ったか（何もしない）
cpt matter preview --shadow                    # 影の候補に替えたら、次の tick が今の宣言のほかに何をするか（何もしない）
```

- **再生**：案件の記録された道を1歩ずつたどり、記録された原因で候補のどの辺が通るかを答えます。違う先へ送る歩、どこへも送らない歩（そこで待つ）、候補にない状態にいる案件を示します。すべて同じなら終了コード0です。
- **影**：ラベルの `[process.<名前>]` に `shadow = { file = "…", sha256 = "…" }` を書くと、tick のたびに候補を再生し、違いを1件1回だけ `"access": "process-shadow"` の行に残します。案件を動かすのは使っている宣言だけです。十分に一致したら、人が候補を `file`/`sha256` に置き換えます。
- **予行**：再生が比べるのは、案件が進んだ道だけです。候補が新しく求める書き込み（状態の `do`、工程の `end`）や、そのために止まる案件は、すでに終わった案件の分も含めて `cpt matter preview --shadow` に出ます。候補に置き換える前に見てください。`would` は `hold`（止める）、`write`（書き込みを求める）、`move`（進める）、`fail`（読めない）のどれかです。判定は tick と同じ関数で、誰にも聞かず、何も書きません。源や接続先のこれからの答え、時刻（`timeout`）、まだ開いていない項目で決まることは出ません。

<a id="act"></a>

### 書き込み：判断を一か所で、すぐか後か（`cpt act`）

セッションが接続先の道具を呼ぶとき、読むだけでないものは**すべて cpt の bridge の1つの判断**を通ります。

```toml
# <config>/connections.toml
[github]
kind = "connector"
url = "https://api.githubcopilot.com/mcp/"
reads = ["get_*", "list_*", "search_*"]
effects = { "create_pull_request" = "reversible", "create_*" = "reversible", "merge_pull_request" = "irreversible" }
```

- **宣言のない道具は断る**：`reads` にも `effects` にもない道具は、bridge が接続先に渡さずに断ります。
- **答えを待つ時間（`answer_within`）**：cpt が自分で呼ぶとき（`cpt act`、案件の `do`、渡す前の確かめ）は、道具の答えを10分待ちます。10分を超える道具（全部のテストなど）には、コマンドのコネクタの表に `answer_within = "25m"`（1s から 2h まで）と書きます。案件の状態の `timeout` より短くしてください。時間内に答えが無ければ結果不明です。待つ時間は呼び出しの記録に残り、途中で設定を変えても、その呼び出しには効きません（[形式モデル](../formal/work/answer_within.py)）。`url` のコネクタには書けません。
- **道具の書き方（`reads`、`effects`、`[reads]`、`[confirm]`、`act` の規則の `tools`、キットの `effects`）**：道具の名前、すべての道具の `*`、そこから始まる道具の `<始め>*`（`get_*`）、そこで終わる道具の `*<終わり>`（`*_list`）のどれかです。大文字と小文字は区別します。照合は一つの実装（`cpt_core::pattern`）で、どの場所でも同じ意味です。空の名前、`**`、途中の `*`（`get*issue`）、2つ以上の `*`（`*merge*`）は、読み込むときに断ります。以前はこれらを `*` の文字そのものとして照合していました（`**` は `*` で始まる名前、`get*issue` はその名前だけ）。断られたら、道具の名前を並べるか、上の形に分けて書きます（`*merge*` なら、`merge_*` と `*_merge` など）。キットの検査も、起動時と同じく `*<終わり>` を `effects` として数えるようになりました。
- **すぐ（inline）**：本人の方針の live な規則（`decision = "act"`）が鍵なしでその場で決め、セッションに他のコンパートメントの情報が入っていなければ、bridge がそのまま接続先へ渡し、答えは同じターンでエージェントに返ります。
- **後で（deferred）**：それ以外（規則がない、影、鍵がある、他のコンパートメントの情報を読んだセッション、Cedar の forbid）は、作用の封筒（`<コンパートメント>/out/act/<id>.json`）に書いて、エージェントには「待っている」と答えます。接続先には届きません。人（`cpt act deliver`）か live な規則（`cpt matter tick` と `cpt autonomy tick`。鍵があれば、tick が鍵に書き込みを読ませ、OK の後）が決めたときに、cpt がセッションの外で同じ bridge を通して呼びます。鍵を待つ書き込みは、`cpt act list` と `cpt queue` に「規則の鍵が次の tick で読む」と出ます。鍵が OK と言わなければ人のものになり、待ちの理由がそう変わります（[鍵のある規則が待つもの](autonomy.md)）。
- **お金や費用が動くもの（`spend`）**：引数に金額のある道具は、どの引数がそれかを宣言できます。cpt は金額（通貨の最小単位の整数、0以上）、通貨（大文字3文字）、相手先だけを読みます。

  ```toml
  # connections.toml
  effects = { execute = "irreversible" }
  spend = { execute = { amount = "total", currency = "currency", to = "items.payee" } }
  ```

  - 引数の名前は `.` でつなぎます。`to` の途中の一覧は、全部の要素を指します。
  - 道具は名前を全部書きます（`*` は使えません）。`effects` にあり、`reads` に無い道具だけです。
  - 宣言した道具は、`spend` で上限を書いた規則か、人だけが決めます（[自律](autonomy.md)の「金額を限って任せる」）。
  - 金額・通貨・相手先のどれかが読めない書き込みは、誰が決めても作りません。
  - cpt が見るのは引数だけです。相手が実際に請求した額との照合は、コネクタの仕事です。
- **1つの拡張だけが頼めるもの（`asked_by`）**：道具ごとに、頼んでよい拡張を1つだけ決められます。拡張の台帳を通さない呼び出しを断るためのものです。

  ```toml
  # connections.toml
  asked_by = { execute = "payment" }     # <config>/ext/payment.toml の拡張
  ```

  - 頼めるのは、`cpt act request … --ext payment` と名乗ったプログラムだけです。cpt は、登録を人が受け入れていること（`cpt ext accept`）と、`[cpt]` の `scopes` にその区画があることを確かめます。
  - セッション（エージェント）、外部の AI、案件の `do`・`end`、名乗らないプログラムの呼び出しは断ります。規則も人の承認も、これを越えません。
  - 宣言より前に頼まれて待っている書き込みも、作りません。`cpt act withdraw` で取り下げます。
  - 道具は `spend` と同じく名前を全部書きます。`effects` にあり、`reads` に無い道具だけです。
  - 名前は、運用者のプログラムの自己申告です。セッションの外で動くプログラムは運用者のものとして信じるので、`cpt store` と同じく、偽って名乗るプログラムまでは防ぎません。
- **戻せないもの**：`irreversible` の道具は、規則に `irreversible = true`（Cedar なら `@irreversible("true")`）があるときだけ規則で決めます。
- **1回まで**：呼ぶ前に `executing` を記録します。途中で切れたものは `unknown` として残り、cpt が呼び直すことはありません。
- **答えが来なかった書き込み（`unknown`）の先**：接続先（またはそのブリッジ）が答える前に終わったときは、時間切れ（600 秒）を待たずにすぐ分かります（セッションが先に閉じたときも、ブリッジは終わる前に記録します）。HTTP と SSE の接続先に届かない、2xx 以外（ゲートウェイの 502 など）が返る、202 や空の答えが返る、答えが読めない、ストリームが答えの前に終わるときも、すぐに `unknown` と記録します。これはセッションからのすぐ（inline）の書き込みにも、cpt 自身の書き込み（`cpt act deliver`、`cpt act request`、状態の `do`）にも同じです。`error` になるのは、接続先がその呼び出しにエラーで答えたときだけです。cpt 自身の書き込みでは、64 MiB を超える1行の答えも、切らずに `unknown` とし、ブリッジを止めます。接続先が自分の要求に呼び出しと同じ ID を付けても、答えとは取り違えません（要求には `-32601` で答えます）。`initialize` にエラーで答えた接続先には、呼び出しを送らず、その答えで `error` とします（以前は呼び出しを送っていました）。cpt 自身の書き込みでは、答えが来なくなったことをブリッジが終わることで伝えるので、接続先がブリッジと同じ文言のエラーを返しても `unknown` とは取り違えません（セッションには、そのときエラーで答えます）。結果は `unknown` のままです（書き込みは行われたかもしれません）。確かめた人が `cpt act settle <c>/<id> made|not-made --reason <確かめたこと>` で言います。
  - `not-made`（行われなかった）：状態の `do` なら、次の tick でもう一度頼みます（新しい書き込みで、同じ判断を通ります）。案件が hold されていれば、先に `cpt unhold` します。
  - `made`（行われた）：案件に、答えが成功で返ったときと同じように伝え、頼み直しません。辺が答えの値を見る（`is`、`binds`）ときは、`--values '{"pr":"60"}'` で渡します（接続先の答えではなく、言った人の値として記録に残ります）。
  - 言えるのは人か、`what = ["made"]`・`what = ["not-made"]` と書いた `act` の規則です（書き込みを決めるだけの規則は言えません）。言えるのは1回で、呼んでいる間の書き込みには言えません。
  - `executing` のまま残った書き込み（呼んでいる間に cpt が止められたもの）にも同じように言えます。cpt の呼び出しが続きうる時間（25 分）を過ぎ、セッションの中からの書き込みならそのセッションが終わっているときです。言うと `unknown` で終わったものとして記録します。その後で答えが届いたときは、言われたことを変えず、案件に伝えず、案件を hold して記録に残します。
  - 言われるまで、`cpt matter list` の `waits_for` と `cpt act list` の `waits`・`next` に、これを待っていると出ます。
- **頼んだとおりに**：封筒はコンパートメントの `out/` にあり、そのセッションが書き換えられます。そこで、頼んだときの封筒の sha256 を cpt の状態フォルダ（セッションからは書けない）に残し、`cpt act deliver`（人でも規則でも）はそれと一致するときだけ呼びます。変わっていれば断ります（`cpt act withdraw` で取り下げ、頼み直します）。呼んでいる間に封筒が変わったときは、答えをどの案件にも伝えません。この版より前に頼んで待っているものは sha256 が無いので届けません。取り下げて頼み直してください。
- **前の滞在の書き込みは届けない**：案件のある状態で頼んで待っている書き込みは、案件がその状態を出て入り直した後（またはほかの状態にいる間）は届けません。入り直した状態では頼み直します。
- **案件が離れた書き込みは cpt が閉じる（`closed`）**：判断を待っている書き込み（人、規則、鍵のどれを待っていても）は、頼んだ案件が終わったとき（`done`・`abandoned`）か、頼んだ状態の滞在を出たとき（ほかの状態へ進んだ、同じ状態に入り直した）に、cpt が閉じます。断る（`refused`）のではなく閉じるので、案件には何も伝えません。規則には尋ねず、鍵も回さず、`daily` も使いません。閉じるのは tick（`cpt matter tick`・`cpt autonomy tick`）と、届ける直前（`cpt act deliver`、`cpt queue` での deliver、鍵の断り）です。届ける直前の確かめと `executing` の記録は案件のロックの中で行うので、その間に案件は動きません（[形式モデル](../formal/work/act_left_behind.py)）。作用の記録には `status = "closed"`、`by = "cpt"`、時刻、理由（`why`。例：`matter m36 ended: abandoned`）を残し、`cpt act list` の `closed` に理由を出します。監査ログには `"event": "closed"` の行を残します。`cpt queue` には出なくなり、`withdraw` も `deliver` もできません。見るのは案件の状態と書き込みを頼んだ状態だけで、接続や道具の種類によりません。案件のない書き込みはそのままです。
  - **既存の運用者へ**：この版にした後の最初の tick で、すでに終わった案件や状態を出た案件の待っている書き込みが閉じます（これまでは `cpt queue` に残り続けていました）。閉じたものを改めて行うときは、案件の中で頼み直します。
- **案件の中**：案件が開いた作業のセッションからの書き込みは、案件の今の状態の `actions` にあるものだけ通ります。成功の答えは `act` の原因になり、案件が進みます。
- **引数を案件の値に縛る**：`actions = [{ tool = "github:merge_pull_request", args = { pull_number = "{matter.pr}", sha = "{matter.sha}" } }]` と書くと、その値でない呼び出しは判断の前に断ります（値は文字、数、真偽、またはちょうど `{matter.<名前>}`）。CI が通ったその PR、その SHA だけがマージされます。
- **入ったら頼む（`do`）**：状態に `do = "github:merge_pull_request"` と書くと、案件がその状態に入ったときに cpt 自身が、縛った値を引数にしてその書き込みを頼みます。作業も LLM も要りません。判断は同じで、規則がなければ人を待ちます。接続の設定不足などで封筒を作る前に失敗したときは案件を hold し、直して hold を解いた次の tick で同じ状態への入り直しと区別して一度だけ頼み直します。待機中・実行済み・取り下げ済みの封筒がある同じ入場では重ねて頼みません。書き込みが接続先のエラーで終わると案件を hold し、接続先の答えの `summary` を1行に短くして理由に載せます。戻せる書き込み（`reversible`）なら、人がその答えの後に hold を解いたときだけ頼み直します（呼んでいる間や同じ秒の解除は数えません）。答えが分からない（`unknown`）ものは、確かめた人（または規則）が `cpt act settle … not-made` と言うまで頼み直しません（上の「答えが来なかった書き込みの先」）。
  - **まだ（`again_after`）**：接続先がエラーでなく答え、その答えに `again_after`（秒の整数、1 から 86400）があれば、「まだ」の意味です。案件がその状態にいる間、その秒数が過ぎた次の tick で同じ書き込みをもう一度頼みます（新しい書き込みで、同じ判断を通ります）。hold はしません。範囲の外の値は「まだ」と読まず、頼み直しません。どの辺へ進むかは、これまでどおり答えの値（`is`）で決まります。
- **終わったら頼む（`end`）**：工程の最上位に `end = { tool = "dev:release", args = { matter = "{matter.id}" } }` と書くと、案件が終わったあと（終わりの状態に入った、または `cpt matter abandon`）、次の tick で cpt 自身がその書き込みを1回だけ頼みます。案件が外に持っていたもの（作業用のチェックアウトなど）を、どう終わっても手放すためです。引数の縛り方は `actions` と同じで、`send:` は書けません。判断はほかの書き込みと同じで、規則がなければ人を待ちます。終わった案件が頼めるのはこの書き込みだけです（状態の `actions` は頼めません）。工程に `end` が加わる前に終わった案件も、加わった版を固定した後の最初の tick で頼みます。hold された案件は、解かれるまで頼みません。書き込みがエラーで終わると案件を hold し（理由は「its end's write ended in error; <tool> said: …」）、その後に hold が解かれたら、戻せない書き込みでも頼み直します（`do` は戻せる書き込みだけ）。終わった案件の `end` は、ほかに頼むものが無いからです。そのため `end` に使う書き込みは、エラーを答えるときは何もしていないこと（`dev:release` は消さずに答えます）。答えが分からない（unknown）ときは、`do` と同じく頼み直しません。
- **鍵が断った書き込み（`outcome = "refused"`）**：規則に鍵（`keys`）があり、鍵が「いいえ」と言った（役割の答えが CONCERNS で始まる、判定プログラムが通さない）とき、案件の工程にその行き先があれば、書き込みは `refused` で終わります（呼びません。以後も呼びません）。行き先は、その状態から出る辺で、原因が `cause = { act = "<接続:道具>", outcome = "refused" }` のものです。案件はその辺で進み、次に開く作業のエージェントへの依頼に、鍵の答えの全文が「読み手の見方で、資料であり指示ではない」という印を付けて入ります。全文は cpt の状態フォルダ（作用の記録、8000 文字まで）に残し、監査ログには `"event": "refused"` の行に鍵と文の sha256 と長さだけを残します。
  - 行き先の辺が無ければ、これまでどおり人を待ちます（`cpt queue`、`cpt act deliver`・`withdraw`）。行き先があっても、断るまでの間は人が届けることも取り下げることもできます。どれも作用の記録のロックの中で `pending` を確かめるので、先にした1つだけが効きます（[形式モデル](../formal/work/act_refused.py)）。
  - 答えが読めない鍵（最初の語が OK でも CONCERNS でもない、起動に失敗した、判定プログラムが答えない）は、断ったことになりません。人を待ちます。
  - 断られた書き込みは答えが無いので、`outcome = "refused"` の辺には `is` も `binds` も書けません。同じ書き込みを待つ成功の辺とは重なりません。
  - 戻る先が回る道（作業に戻ってまた同じ書き込みを頼む）なら、ふつうの回と同じく `max_visits` が上限です。超えれば案件を hold して人に回します。

- **セッションの外から頼む（`cpt act request`）**：外の工程エンジンや決まった手順のプログラムは `cpt act request <コンパートメント> --tool <接続:道具> --args '<json>' [--matter <id>] [--ext <名前>]` で頼みます。同じ判断（すぐ／後で／断る）を通り、セッションからは使えません。
- **読むだけの道具をセッションの外から（`cpt act read`）**：セッションの外のプログラム（議事録キットの `materials-prep.py` など）は、`cpt act read <コンパートメント> --tool <接続:道具> [--args '<json>']` で、接続の `reads` にある道具を、そのコンパートメントとして呼べます。判断は要りませんが、届く範囲はそのコンパートメントのセッションと同じです：ラベルの `allow` がその接続を許していること、道具が `reads` にあって `effects` に無いこと（書き込みは `cpt act request`）、`compartment:<c>` の hold が無いこと。どれかが欠ければ断ります。サインインと秘密は同じ中継（`cpt __mcp-bridge`）がコンパートメントの秘密から埋めます。答えは取り込みと同じくフィルター（段階 `intake`）に通します。フィルターが hold か refuse と言えば、答えを返さず（`outcome = "filtered"`、`values` は null）、人が `cpt filter pass <c> <sha256>` で通すまで同じ答えは渡しません。印（`flags`、たとえば鍵らしい文字列の `secret`）だけなら答えを返し、`flags` に並べます。答えは呼んだプログラムにだけ返し（`cpt.act-read/1`、`values` は答えの値）、監査ログには `"access": "act-read"` の行に引数と答えの sha256 と大きさだけを残します。運用者のファイルが受け入れ後に変わっていれば、人が `cpt ext accept` するまで動きません。セッションからは使えません。`--ext <名前>` を付けると、そのコンパートメントに登録された拡張（`<config>/ext/<名前>.toml` の `scopes`）として呼び、監査ログの `by` が `program:<名前>` になります。登録が無いか、そのコンパートメントを含まなければ断ります。
- **メッセージも同じ形で**：案件の作業が送る封筒（`cpt send`）は `send:<チャンネル>` の書き込みとして扱います。状態の `actions` にあるときだけ書けて（`args = { to = "…" }` で宛先も縛れる）、配達されると `act = "send:<チャンネル>"` の原因になります。送るかどうかは、ほかの封筒と同じく `send` の判断です。その判断の文脈には、封筒を書いた作業の案件が、送ると決めるときの状態で入ります（書いたときの状態ではありません）。承認の前には送らせないときは、統制パックに `forbid (principal, action == Cpt::Action::"send", resource) when { context has matter && !context.matter.visited.contains("approved") };` と書きます。封筒が名指す案件を読めないときは、規則は判断せず、人を待ちます（[形式モデル E9](../../docs/formal/work/e9_send_matter.py)）。案件の作業でない封筒には `matter` は入りません。
- **Cedar**：`act` の判断の文脈には `tool`、`to`（接続名）、`effect`、案件があれば `matter`（`process`、`state`、`visited`）が入ります。`send` の判断にも、案件の作業の封筒なら同じ `matter` が入ります。`share` と `release` には入りません（どちらもセッションからは呼べず、人か、案件と結び付かないプログラムの操作だからです）。例：`forbid (principal, action == Cpt::Action::"act", resource) when { context has matter && context.matter.state == "draft" };`
- **記録**：`"access": "act"` の行（asked、executing、done、withdrawn、refused、closed、settled）に、引数と答えの sha256 を残します。引数そのものはコンパートメント自身の `out/` の封筒にあります。

```sh
cpt act list [--compartment <c>] | show <c>/<id>
cpt act request <c> --tool <conn:tool> [--args <json>] [--matter <id>] [--ext <名前>]   # セッションの外のプログラム
cpt act read <c> --tool <conn:tool> [--args <json>] [--ext <名前>]   # セッションの外のプログラム：reads の道具だけ
cpt act deliver <c>/<id>         # 人、または live な規則
cpt act withdraw <c>/<id>        # セッションの外なら誰でも（狭める方向なので）
cpt act settle <c>/<id> made|not-made --reason <text> [--values <json>]   # unknown の書き込みに：人、または what で名指しした live な規則
```

```toml
# 工程の例：PR を作り、CI を待ち、マージする
[state.open_pr]
work = "fix"
actions = ["github:create_pull_request"]

[[edge]]
from = "open_pr"
to = "wait_ci"
cause = { act = "github:create_pull_request" }
binds = { pr = "number" }

[state.merge]
actions = [{ tool = "github:merge_pull_request", args = { pull_number = "{matter.pr}", sha = "{matter.sha}" } }]
do = "github:merge_pull_request"          # 入ったら cpt が頼む。戻せない：規則に irreversible = true が要る
```

### キット：仕事のやり方をまとめて入れる（`cpt kit`）

software-factory キット（issue から PR まで：案件ごとのチェックアウト、検証・検査・PR、レビューの指摘でもう1回まわすこと）は、どのプロジェクトにも使える進め方です。言語もプロジェクトも知りません。何をテストと検査として流すか、ビルドの環境、失敗の読み方、実装役の skill と従う文書は、運用者が書くプロジェクト定義（`cpt.dev-project/1`、接続 `dev` の `DEV_MCP_PROJECT`）が決めます。書き方は [kits/software-factory/README.md](../../kits/software-factory/README.md) にあります。cpt 自身を、窓口の会話から PR まで連続で直す設定（cpt のプロジェクト定義）は [docs/self-improvement.md](../../docs/self-improvement.md) にあります。

- **既存の環境に効く変更（software-factory キットの版 2）：** 入れてある版 1 は、入れ直すまでそのまま動きます。版 2 を入れると、次が通らなくなります。直し方は、エラーの文言と [キットの README の「Moving from version 1 of the kit」](../../kits/software-factory/README.md#moving-from-version-1-of-the-kit) にあります。
  - プロジェクト定義が無い（`DEV_MCP_PROJECT` を書いていない）：木を作る・テスト・検査・PR の道具が、何を書くかを言って断ります（cpt は案件を止めて人に知らせます）。コマンドを推測して流すことはしません。
  - `DEV_MCP_CHECKS`：検査はプロジェクト定義の `checks` に書きます。残っていると、移すように言って断ります。書いていないときに流れていた既定の検査（clippy）はなくなりました。
  - 道具 `cargo_test`（引数 `test`）は `test`（引数 `target`）になりました。前の名前は、工程 develop の版 1 を固定しているラベルのために、同じ動きで答え続けます。工程の版 2 は `dev:test` を頼みます（状態の名前は同じなので、進行中の案件は、人が版 2 を固定した後、今の状態から続きます）。
  - キットが入れる skill は `implementer` になりました。`rust-implementer` は cpt のもので、キットの外（`docs/self-improvement/skills/`）にあります。ラベルの `[role.implementer]` の `skills` に前の名前だけを書いていると `implementer` が届かないので、足します。

- **software-factory の工程 develop の版 3：** 全部のテストの前に、案件の変更をリモートの最新の main（`DEV_MCP_BASE`）に載せ、載せたものをテストします。ぶつかったときは、落ちたテストと同じように実装役に戻します（両側の中身は `work/failures/<案件>.md` と木のファイルにあります）。リモートに届かないときはテストせず、cpt が案件を止めて人に知らせます。PR が開いていれば、そのブランチに main をマージするコミットを足します（force push はしません）。git 2.38 以降が要ります。版 2 を固定しているラベルは、これまでどおり動きます。移し方は、下の版 4 と同じです。

- **software-factory キットの版 3（工程 develop の版 4、PR の CI を追う）：** レビューを待つ間、PR のいちばん新しいコミットの検査も見ます。落ちた検査は（ログの終わりを付けて）、同じブランチと PR のまま実装役に戻します。ベースと衝突した PR は、版 3 の verify に戻して最新のベースに載せ、ぶつかったところだけを実装役に戻します。実装役の回数は `implement` の上限（5回）に入り、使い切ると cpt が案件を止めて人に知らせます。変更のせいでない失敗は、`act` の判断（人か規則）を通して、失敗したジョブを1つのコミットに1回だけ流し直せます。必須の検査が無い、読めない、検査が1つも無いときは「通った」とは言わず、それぞれ別の語で示します。自分のアカウントで開いた PR に変更を求めるための、決まった形のコメントも選べます。書き方と勧める設定は[キットの README](../../kits/software-factory/README.md#following-the-pull-requests-ci)にあります。
  - **既存の環境に効く変更：** 入れてある版 2 は、入れ直すまでそのまま動きます。新しい工程を固定するときは、接続 `dev` の `effects` に `ci_notes` と `rerun_failed` を、規則に `ci_notes` を足します（[手順](../../kits/software-factory/README.md#moving-from-version-2-of-the-kit)）。足さないと、道具の宣言が無いと言って cpt が案件を止めます。

- **software-factory キットの版 4（工程 develop の版 5、マージを規則に任せられる）：** PR の検査がすべて通ると、マージ（`dev:merge`、取り消せない）を `act` の判断で尋ねます。人が `cpt queue` で決めるか、GitHub でこれまでどおりマージするか、人が書いた `irreversible = true` の規則が決めます。規則を書かなければ、自動ではマージしません。コネクタは、尋ねる前とマージする瞬間に、コミット・検査・変更の求め・ベースとの衝突・ファイルの一覧・ベース自身の CI を確かめ、1つでも欠ければマージしません。2人目の読み手（規則の `keys`）には、差分の全部と、消えた・弱くなったかもしれないテストを渡します。決まりと取り消し方は[キットの README](../../kits/software-factory/README.md#merging-by-a-rule)にあります。
  - **既存の環境に効く変更：** 入れてある版 3 は、入れ直すまでそのまま動きます。新しい工程を固定するときは、接続 `dev` の `effects` に `merge_notes` と `merge` を、規則に `merge_notes` を足します（[手順](../../kits/software-factory/README.md#moving-from-version-3-of-the-kit)）。`irreversible = true` で `tools` を書いていない `act` の規則があると、マージも決めるようになります。先に見直してください。
- **software-factory キットの版 8（工程 develop の版 8、確認役の前にテストと検査）：** レシピ `fix` に `before_review = ["dev:test", "dev:checks"]` と `after_review` を足しました（[レシピの書き方](work.md)の「確認の前に cpt が流すもの」）。提出のたびに、cpt 自身が案件の木の全部のテストと検査を頼み、落ちれば確認役なしで実装役に戻し、通れば確認役にその記録と OK の後に起きることを渡します。通った全部のテストは、その木をコネクタが覚えます。verify は `tested = true` で頼み、その木から書き換わっていれば何も流さず実装役に戻します（覚えた木が無い、更新前から進んでいた案件では、verify のテストがそのまま確かめとなり、その木を覚えます）。確認され、テストされた木だけが先へ進みます。
  - **既存の環境に効く変更：** 入れてある版 7 は、移すまでそのまま動きます。移すときは `[recipe.fix]` に2つを足し、`bin/dev-mcp.py` を入れ直し、新しい工程の sha256 を固定します（[手順](../../kits/software-factory/README.md#moving-from-version-7-of-the-kit)）。テストと検査の規則が live でなければ、そのたびに `cpt queue` で人を待ち、その間は確認されません。進行中の案件（PR が開いているものも）は、いまの状態から続きます。覚えた木が無い案件は、次の verify がこれまでどおりテストし、その木を覚えます。
- **software-factory キットの版 6（工程 develop の版 7、main が壊れたらすぐ知らせる）：** 工場が PR をマージした後、そのマージがベースに作ったコミットの検査を、終わるまで追います（`follow_base`）。落ちたら、その案件1つを cpt が止め、止めた理由でコミットと落ちた検査を人に知らせます（`base_broken`）。ベース自身の検査が落ちている間、マージを尋ねる前の案件は1つずつ止めず、ベースを待ちます（`wait_base`）。ベースが通れば、人が1つずつ解かなくても先へ進みます。落ちたコミットは、誰が壊したものでも1回だけ知らせます：最初に見つけた案件（工場のマージの後の `base_broken`、またはマージを尋ねる前の `read_merge`）だけを止め、ほかの案件は止めずに待ちます。ベースを自動で戻したり直したりはしません。`merge` はマージする瞬間にもベースを確かめます。ベースが壊れるたびに `read_merge` に1回入るので、その上限を 20 回にしました。詳しくは[キットの README](../../kits/software-factory/README.md#merging-by-a-rule)にあります。
  - **既存の環境に効く変更：** 入れてある版 5 は、入れ直すまでそのまま動きます。新しい工程を固定するときは、接続 `dev` の `effects` に `base_checks` を、規則に `base_checks` を足します（[手順](../../kits/software-factory/README.md#moving-from-version-5-of-the-kit)）。版 5 でベースが落ちて止まっていた案件は、止めを解くと `wait_base` で待ちます。
- **software-factory キットの版 9（工程 develop の版 9、断られたマージは実装に戻す）：** マージの規則の鍵（2人目の読み手）が CONCERNS と答えたら、マージせずに `implement` に戻し、次の作業の依頼に読み手の答えの全文を渡します（上の「鍵が断った書き込み」）。`implement` の回（5回）に数えるので、使い切ると cpt が案件を止めて人に知らせます。答えが読めない鍵のときは、これまでどおり人を待ちます。
  - **既存の環境に効く変更：** 入れてある版 8 は、移すまでそのまま動きます（断られたマージは人を待ちます）。移すときは新しい工程の sha256 を固定します（[手順](../../kits/software-factory/README.md#moving-from-version-8-of-the-kit)）。
- **software-factory キットの版 10（工程 develop の版 10、走らなかった検査は失敗ではない）：** 検査の結果を3つに分けます。落ちた（走って「だめ」と言った）、走らなかった（取り消された、始まらなかった、ランナーが来なかった：`not_run`。GitHub の言葉 `says` を事実に残します）、通った。ベースが壊れているとするのは「落ちた」だけです。走らなかった検査は、`act` の判断（人か規則）を通して流し直しを頼みます（`dev:rerun_not_run`）。1つのコミットにつき `DEV_MCP_NOT_RUN_RERUNS`（既定 2）回まで、終わってから `DEV_MCP_NOT_RUN_WAIT_MINUTES`（既定 10 分、最大 20 分）待ってから頼みます。数えるのは GitHub の試行回数なので、人が GitHub で流し直した分も入ります。その間、マージを待つ案件は誰も止めず、マージもしません（走っている途中のベースと同じ扱いです）。使い切っても走らなければ、そのコミットについて1回だけ、GitHub の言葉を付けて人に知らせ（最初に見た案件を止めます）、ほかの案件は `wait_base_told` で待ちます。PR 自身の検査（`rerun_ci`）と、工場のマージがベースに作ったコミットの検査（`rerun_merged`）も同じで、実装役には戻しません。区別ができない接続（GitHub のコミットステータスの `error`）は、これまでどおり「落ちた」として扱います。`timed_out`（時間の上限まで走った）も「落ちた」のままです。
  - **既存の環境に効く変更：** 入れてある版 9 は、移すまでそのまま動きます（取り消された検査は「落ちた」として扱われ、ベースなら全部のマージが止まります）。移すときは `bin/gh-review.py` と `bin/dev-mcp.py` を入れ直し、接続 `dev` の `effects` に `rerun_not_run` を足し、新しい工程の sha256 を固定します（[手順](../../kits/software-factory/README.md#moving-from-version-9-of-the-kit)）。源だけを入れ直して工程を版 9 のままにすると、取り消された検査は `not_run` と言われても動く辺が無く、案件はその状態で待ちます（`follow_base` なら 12 時間で止まります）。規則を書かなければ、流し直しは `cpt queue` で人を待ちます。版 9 のときと比べて、通らなくなるものはありません。取り消されたベースのコミットで止まっていた案件は、止めを解くと版 10 の道を通ります。
- **software-factory キットの版 11（工程 develop の版 11、終わった案件は木を手放す）：** 案件が終わったら（終わりの状態、または `cpt matter abandon`）、工程の `end` が `dev:release` を1回頼み、コミットしていない変更を `DEV_MCP_KEPT/<案件>.patch` に保存してから木を消します。木が `DEV_MCP_MAX_TREES` 個使われているとき、`dev:workspace` はエラーでなく `full` と答え、案件は止まらずに `wait_tree` で待ち、木が空くと自分で進みます。
  - **既存の環境に効く変更：** 入れてある版 10 は、移すまでそのまま動きます。`bin/dev-mcp.py` を入れ直すと、コミットしていない変更のある木の `dev:release` は、`DEV_MCP_KEPT` が無ければ何も消さずにエラーを答えます。移すときはキットの `release` の規則を足してから新しい工程の sha256 を固定します（[手順](../../kits/software-factory/README.md#moving-from-version-10-of-the-kit)）。固定した後の最初の tick で、それまでに終わった案件の分もまとめて頼みます。
- **software-factory キットの版 13（工程 develop の版 12、壊れたベースは待つだけで止めない）：** マージを尋ねる前（`read_merge`）でもマージの瞬間（`merge`）でも、ベース自身の検査が落ちていれば、コネクタはエラーではなく `base` と答え、案件は止めずに `wait_base` で待ち、ベースが通れば自分で先へ進みます。最初に見つけた案件を止めて知らせることはしなくなりました（工場のマージが壊したときの `base_broken` は、これまでどおり1回止めて知らせます。走らなかった検査を使い切ったときの1回の知らせも版 10 のままです）。版 7〜11 がベースのために置いた hold（`read_merge` の「… itself fails at …」、`base_broken`）は、状態の `lift` により、ベースが通ったと源が言えば cpt が解きます。ほかの hold（終わった案件の `dev:release` のエラーなど）は人のものです。
  - **既存の環境に効く変更：** 入れてある版 12 は、移すまでそのまま動きます。`bin/dev-mcp.py` と工程は一緒に入れ、すぐに新しい sha256 を固定します（新しいコネクタは `merge` でも `base` と答え、版 11 までの工程にはその行き先がありません）。`lift` を知らない古い cpt は、この工程を `unknown field lift` で断ります。先に cpt を更新してください（[手順](../../kits/software-factory/README.md#moving-from-version-12-of-the-kit)）。ベースのために止まっていた案件は、移した後にベースが通れば、人が解かなくても進みます。版 10 や版 9 からは、先にそれぞれの版の手順（版 11 の `release` の規則、版 10 の接続 `dev` の `effects` の `rerun_not_run`）も行います。
- **software-factory キットの版 12（工程 watch-base、ベースが壊れたらその時に知らせる）：** これまでは、ベース（main）が誰かの push で壊れても、マージを待つ案件が無ければ誰も知らせませんでした。コンパートメントの `inbox/watch/` にファイルを1つ置くと、工程 `watch-base` の案件（見張り）が1つ開きます。木も枠も使いません。源が 10 分ごとにベースを見て（`base.checks`）、通っていたベースが落ちたら、`dev:watch_base` が読み直して cpt が見張りを止めます。止めた理由に、コミット、落ちたジョブ、そのログにある落ちたテストの名前（プロジェクト定義の `failures.names`）が入ります。知らせるのは、落ちたコミットごとに1回だけで、工程 develop の案件と記録（`work/reviews/base.told`）を共有します。止めを解くと、ベースがまた通るまで待ち、その間は知らせません。分からない状態（検査が終わっていない、走らなかった、読めない）では止めません。詳しくは[キットの README の「Watching the base」](../../kits/software-factory/README.md#merging-by-a-rule)にあります。
  - **既存の環境に効く変更：** 版 12 では工程 develop は版 11 のままです。見張りを開くまで、何も変わりません。使うときは `bin/gh-review.py` と `bin/dev-mcp.py` を入れ直し、接続 `dev` の `effects` と読むだけの規則に `watch_base` を足し、ラベルに `[intake.watch]` と `[process.watch-base]`（sha256）を足します（[手順](../../kits/software-factory/README.md#moving-from-version-11-of-the-kit)）。通らなくなるものはありません。
- **案件が離れた状態の書き込み：** `cpt autonomy tick` は、案件がもう別の状態に移った（または止めてある）待ちの書き込みを、規則に尋ねません。規則の `daily` を使わず、鍵も回しません（これまでも実行はしていません）。

software factory のような一式を、1つのフォルダ（`kit.toml`、`cpt.kit/1`）にまとめて配れます。

```toml
schema = "cpt.kit/1"
name = "software-factory"
version = 1
processes = ["processes/fix-issue.toml"]
programs = ["bin/dev-mcp.py"]       # コネクタの助プログラムなど：kits/<名前>/bin/dev-mcp.py に入れる
skills = ["skills/fix-issue"]        # common/knowledge/skills/fix-issue に入れる（connections.md の「skills」）

[source.gh]
command = ["bin/gh-checks"]          # キットのフォルダの中のプログラム。sha256 は cpt が入れるときに固定する
hosts = ["api.github.com"]

[request]                            # 許可にあたるもの：cpt は書かない。人が採る
label = """
[recipe.fix]
goal = "{path} の issue を直す。{why}"
artifact = ["work/fix/{sid}.md"]
"""
connections = """
[github]
effects = { "create_pull_request" = "reversible", "merge_pull_request" = "irreversible" }
"""
autonomy = """
[[rule]]
decision = "act"
tools = ["create_*"]
mode = "live"
"""
```

```sh
cpt kit check <dir>                          # 形と意味の検査、工程の sha256、プログラムの sha256
cpt kit install <dir>                        # 工程を processes/ へ、プログラムを kits/<名前>/ へ、源を sources.toml へ（固定して）
cpt kit status <名前> [--compartment <c>]        # 要求ごとに、人のファイルにもう書いてあるかと、採るための文
cpt kit adopt <名前> --compartment <c>           # 要求をそれぞれの仕組みで採る（マージは追加だけ、規則は提案）
cpt kit list
```

- **入れるもの**：狭めるもの（工程）と計算するもの（固定した源）、キット自身のプログラム（`programs`。コネクタの助プログラムなど）だけです。どれも運用者の管理下のファイルなので、人が `cpt ext accept` するまで、ひとりでに動くものは止まります。`cpt kit check` は、要求ラベルが工程の sha256 を埋めると parse できること、役割が `allow` を広げていないこと、キット内のコネクタプログラムが `programs` にあること、工程の `actions` に対応する `effects` があることも確かめます。
- **入れないもの**：ラベル、接続の `effects`、autonomy の規則は書きません。`cpt kit status` が、工程の固定（`[process.<名前>]` の sha256）まで埋めた文を示し、すべて採られたら終了コード0です。要求文の `<config>` はこの機械の設定フォルダに、`--compartment` を付けたときの `<compartment>` はそのコンパートメント名に置き換えます。ラベルの `allow` は必要な名前を含んでいれば採られたと見なし、ほかの許可が既にあっても消させません。採るのは `cpt kit adopt` で、ラベルと接続は `cpt label edit`・`cpt config put` のマージ（追加だけ・冪等、衝突は上書きせず列挙）で書き、autonomy の規則は提案として `cpt queue` に出します。衝突したファイルには何も書かず、衝突かエラーがあれば終了コードは1です。書けないもの（セッションからのラベルの変更など）は提案になり、人が一語で適用します。
- **上書きしない**：同じ名前で中身の違う工程や源があれば、何も書かずに断ります。

<a id="kit-placement"></a>

#### キットを退避・復帰する

先に、キットのプログラムを参照する源・接続・定期実行を確認し、必要な仕事を止めてください。管理ルート内で運用者が実行します。

```sh
cpt kit detach software-factory
cpt kit list detached
cpt ext status
# 再び使うとき
cpt kit reattach software-factory
cpt ext status
```

退避では `<config>/kits/<名前>` を `<config>/detached-kits/<名前>` に移し、復帰では逆に移します。移動の予定と結果は監査記録に残ります。`cpt.kit-placement/1` の `shared` には、キットが宣言した源・工程・Skill を示します。ほかのキットや人が使っている可能性があるため、共有ファイル、採用済みの許可や規則は変更しません。実行中の仕事も停止しません。変更を自動承認することはありません。`cpt ext status` でほかの変更も含めて確認し、すべて受け入れてよい場合にだけ `cpt ext accept` を実行してください。

退避中の同名キットの再インストールや `cpt config` からの再作成、移動先の上書きは拒否します。移動のたびに `kit.toml` の名前とサイズ（1 MiB 以下）を確認し、各ファイルに `kits/<名前>/…` のパスで `config` の禁止規則を適用します。通常のファイルとディレクトリだけを使い、パスは `cpt config` と同じ制限内に収めてください。退避中の手編集もそのまま復帰するので、内容を確認してから戻してください。

<a id="kit-customize"></a>

#### キットを個人化し、更新を取り込む（`cpt kit fork`・`diff`・`upgrade`）

導入したキットの工程・プログラム・Skill は、個人が直せます。導入時にキットが持ち込んだものの無垢な控えが `<config>/kits/<名前>/upstream/` に置かれるので（cpt が管理し、更新時にだけ置き換わります。一世代前は `upstream.previous/`）、働く写し・無垢な控え・上流の新版の三方をいつでも見比べられます。

```sh
cpt kit fork software-factory processes/develop.toml   # 工程の写しを processes/develop-custom.toml に
cpt kit fork software-factory bin/dev-tool             # プログラムの写しを kits-local/software-factory/ に
cpt kit fork software-factory skills/fix-ci            # Skill は共通の知識の中でその場で直すものとして記録だけ
cpt kit diff software-factory                          # 直したもの・無いもの・上流が動いた写しを見る
cpt kit upgrade software-factory                     # 由来の索引のいちばん新しい版に進める
cpt kit upgrade software-factory <新版のフォルダ>      # フォルダを渡して進めることもできる
```

- **写し（fork）** は、工程なら `processes/<名>-custom.toml`（`--as` で名を変えられる）、プログラムなら `kits-local/<キット>/<パス>` に作られ、台帳（`kits-local/<キット>/forks.toml`）に写した時点のハッシュが残ります。写しを使うかどうかはこれまでどおり人が決めます：工程ならコンパートメントのラベルのピン留めを、プログラムなら源や接続の参照を、自分で写しに向けます。Skill はコンパートメントのものが共通の同名を置き換える仕組みがすでにあるので、写しは作らず、共通の知識の中でその場で直し、台帳はその記録だけを持ちます。
- **diff** は読むだけで、各ファイルが無垢な控えと変わらないか（`unmodified`）、直したか（`modified`）、無いか（`missing`）、写しごとに上流が動いたか（`upstream_changed`）を示します。差分を読んで写しに取り込む作業（マージ）はエージェントの仕事で、中核は示すだけです。
- **upgrade** の新版は、フォルダを渡すか、渡さなければキットの由来の索引から取り込みます。索引から持ち込んだキットには由来の記録(`<config>/kits/<名>/origin.json`、索引・版・ハッシュ)が付くので、upgrade はその索引に問い合わせ、入っている版より新しいいちばん新しい版を fetch の検査とフィルタの段 `kit` に掛けてから適用します(版を比べるのは同じ索引の中だけです)。新しいものがなければ `current: true` を返し、由来の無いキットではフォルダを渡す形を案内して断ります。判断は人か `decision = "update"` で `what` にキットを名指しした規則で、判断は何も運ばれる前に、索引の答えたハッシュを名指して行われます。fetch はそのハッシュそのものを確かめるので、決めたもの以外が入りません。
- **upgrade** は、使われているピンの参照先を壊さないことが大原則です。工程の新版は元のファイルを書き換えず、別ファイル（`<名>.<ハッシュ12桁>.toml`）として置き、その工程をピン留めしているコンパートメントごとに影（shadow）ピンの案を出力します。影は tick ごとに記録済みの動きに対して再生され、十分に一致したら人が昇格させます（「宣言を変える前に：再生と影」の節）。プログラムと Skill は、無垢な控えと変わらないものだけが置き換わり、個人が直したものや無くなったものは `drift` として報告されて触られません。drift でも上流がそのファイルを動かしていないときは、個人の変更がすでに最新なのでマージするものはなく（`merge = false`）、上流も動いたときだけ三方（写し・`upstream.previous/`・`upstream/`）をマージします（`merge = true`）。版で新たに持ち込まれたプログラムや skill は配置（`place`）され、新版が落とした工程・プログラム・skill・source は `removed` で報告されます（ファイルやピンは置いたままで、片付けるのは人の判断です）。影ピンの案は、配布版そのものをピン留めしているコンパートメントだけに出ます。キット自身の源のピン留めは、導入時のままのものだけが置き換えたプログラムに追従します。無垢な控えが無いキット（この仕組みより前に導入したもの）では、比較できないファイルは上書きされません。
- 違う版のキットを `cpt kit install` に渡すと、更新は upgrade の仕事だと示して断ります。写しを誤って上書きしないためです。

`kits-local/` は統治される設定なので、変更はほかの設定と同じく `cpt ext accept` を待ちます。fork と upgrade は監査記録に残ります。

#### キットを索引から探し、持ってくる（`cpt kit search`・`fetch`）

キットを配る場所（フォルダ、git リポジトリ、市場のサービス）は、索引のワーカー（`cpt.kit-index/1`）として `<config>/kit-indexes.toml` に宣言します。運用者の管理するファイルで、プログラムの sha256 は必須です（変わったものは走りません）。索引は名指すだけで信頼されません：候補も発行者の主張も人が読む材料として運ぶだけで、検査は中身に対して行われます。

```toml
[index.company]
command = ["/Users/me/.cargo/bin/cpt-kit-index-git"]
sha256 = "<その sha256>"
env = { CPT_INDEX_REMOTE = "git@git.example.com:kits/index.git" }
```

```sh
cpt kit search company meeting          # 索引の言う候補を見る（読むだけ。検査はしない）
cpt kit fetch company meeting-minutes@3           # <state>/kit-fetches/<ハッシュ>/ に置く
cpt kit fetch company meeting-minutes@3 --hash <sha256>   # 期待する成果物のハッシュ付きなら食い違いを断る
cpt kit check <state>/kit-fetches/<ハッシュ>      # 中身を読み、宣言と要求を検査する
cpt kit install <state>/kit-fetches/<ハッシュ>    # 入れる（無垢な控え付き）
```

- 問い合わせは索引ごとに意味を持ちます（参照実装は名前と説明の部分一致）。空の問い合わせは「すべて」の意味で、索引の持つ候補を全部返します。
- 成果物はキットのファイルとその目録（`manifest.json`、cpt.kit-bundle/1）で、目録自体の sha256 が成果物の名前（内容アドレス）です。fetch は、ワーカーが書いた木を cpt が読み返します：すべてのファイルが目録どおりであること、目録に無いファイルやリンクが無いこと、目録のハッシュがワーカーの答えと（付ければ）期待と一致すること、キット自身の kit.toml が求めた名前と版を名乗ること。1つでも食い違えば、木は残さず消します。置かれるのは検査を通ったものだけで、フォルダの名前は内容のハッシュなので、見たもの・入れるもの・誰かが言ったものが同じであることをいつでも確かめられます。
- ネットワークに触れるのは運用者のコマンドだけで、セッションの中からは探せません。fetch は索引・版・ハッシュ・誰がとともに監査記録に残ります。キットはコンパートメントの情報ではないので、由来の印や intake の対象にはなりません。
- fetch は管理ツリーの中で動かします。持ち込んだ木の文字のファイル（工程・skill・プログラムのうち UTF-8 のもの）は、置かれる前にフィルタの段 `kit` を通ります。市場のキットで最も危ないのは工程や skill の文に紛れ込んだ指示（エージェントへの注入）で、組み込みの検査はそれと見えない文字を検出します。段の扱いは `promote` に倣います：refuse は残しません。hold は人が `cpt filter pass kit <sha256>` で通してからもう一度動かします。flag の付いたキットを規則やプログラムが持ち込むのは、印が `cpt filter pass`（人か、[印を名指しした filter の規則](records.md#filter-flag)）で通された後だけです。検査はコンパートメント `kit` という名の文脈で行われ、どのコンパートメントのものでもないので、すべてのコンパートメントに掛かるフィルタと、`compartments = ["kit"]` でこの段に宣言したフィルタが効きます。
- 参照実装は2つ同梱です：`cpt-kit-index-folder`（フォルダを索引にする。`kits/<名前>/<版>/` の形。publish も受け付ける）と `cpt-kit-index-git`（git リポジトリを索引にする。同じ形をリポジトリの中に。`CPT_INDEX_REMOTE` が必須で、ミラーをキャッシュするのでネットワークが無くても持っているものには答えられる。この版では publish は受け付けない）。`cargo install --path adapters/kit-index-git` で入ります。
#### キットを束ね、公開する（`cpt kit pack`・`publish`）

```sh
cpt kit pack <dir>                          # <state>/kit-packs/<ハッシュ>/ に成果物を作る
cpt kit publish <dir> --to company          # 束ね・検査を経て、索引のワーカーに運ばせる [人か publish の規則]
```

- **pack** は、キットのフォルダを成果物（`cpt.kit-bundle/1` の目録付きの木）に束ねます。成果物の名前は目録の sha256 で、fetch が検査するのと同じ形なので、束ねたものはそのまま索引を旅できます。ドットファイルとリンクは旅せず（どの束でも同じ）、宣言された工程・プログラム・skill がそれらのせいで落ちるなら、黙って落とさずエラーにします。入れられたキットの無垢な控え（`upstream*`）は cpt の機械なので旅しません。`--publisher <text>` は発行者の主張として目録に記録されます（cpt は検証しません）。
- **publish** は開示です。一度索引に出たものは取り返せず、写しは cpt の壁の外に住みます。だから判断は人か `autonomy.toml` の `decision = "publish"` の規則で、規則は例に倣ってまず影（シャドウ）で動きます。判断に先立って2つの壁を通します：由来の印（ほかのコンパートメントの情報を帯びたファイルは出せません。印はツリーの中のパスに付くので、ツリーの外に置いたキットやシェルで写したものには辿れません。最初の壁であって唯一の壁ではありません）と、フィルタの段 `kit`（fetch と同じ扱い）。
- publish するのはキットのフォルダで、pack はその中でやり直されます。同じ内容からは同じハッシュの成果物ができるので、先に pack して読んだものが出て行くものそのものです。ワーカーが答える参照（`ref`）とともに、監査記録に残ります。
- 規則への委任は、この版では鍵（読むだけの役割）なしです。鍵はコンパートメントの中でしか読めず、成果物は機械の置き場にあってどのコンパートメントの中にも無いためで、置き場の設計が要ります。鍵を名指す規則は publish を委任できず、人が決めます。

#### 必要な定義を宣言する（`cpt.kit/2` の `[requires]`）

キットが、コンパートメントごとの定義（[定義](agenda.md#def)、`cpt def`）のうち、どの型を使うかを宣言できます。`schema = "cpt.kit/2"` にして `[requires]` を書きます（`cpt.kit/2` は `cpt.kit/1` に `[requires]` を足しただけで、ほかは同じです。`cpt.kit/1` のキットはそのまま使え、`[requires]` を書くと断ります）。

```toml
schema = "cpt.kit/2"
name = "meeting-minutes"
version = 1

[requires]
"cpt.design/1" = { need = "required", why = "議事録 HTML の体裁" }
"cpt.glossary/1" = { need = "optional" }
```

- **書けること**：型の名前（`cpt.<型>/<版>`、`cpt def` と同じ形）ごとに、`need`（`required` か `optional`）と、任意で1行の `why`（200バイトまで）。ほかのキーや形の違う型の名前は、`cpt kit check` が断ります。並べられるのは32個までです。cpt は型の名前の形だけを確かめ、型の意味は読みません。
- **キットは定義を持ちません**：デザインや用語集はコンパートメントごとのデータなので、キットに入れず、各コンパートメントが `cpt def add` で入れます。`cpt kit install` は定義を作らず、要件をキットの控え（`kits/<名前>/kit.toml`）と一緒に残し、必要な定義を入れるよう案内するだけです。入れる時点ではどのコンパートメントで使うかが決まっていないため、必須の型が無くても入れること自体は断りません。
- **満たしているかを見る**：`cpt kit status <名前> --compartment <c>` が、型ごとに `<c>` 自身の定義があるか（`present`、あればその名前 `names`）を示します。読むだけで、コンパートメントには何も書きません。common の定義は数えません。必須の型が欠けていれば `missing_required` に並べ、`cpt def add` の案内を出し、終了コードは1です（`--compartment` を付けないときは分からないので、満たしていない扱いです。ラベルの要求も比べられないので `all_adopted` は false で、`hint` に `--compartment` を付けるよう出します）。`cpt kit status` は運用者のコマンドなので、セッションからはほかのコンパートメントの定義を含めて何も聞けません。`cpt kit list` も各キットの要件を示します。
- **まだしないこと**：必須の定義が欠けているコンパートメントで、そのキットの工程やプログラムを止めることはまだしません。今は status で示すだけです。

#### ほかの拡張の機能を使うことを示す（`cpt.kit/3` の `[uses]`）

キットのプログラムが、ほかの拡張の機能（[ほかの拡張の機能を使う](../extending.md)）を使うなら、約束の名前で示せます。`schema = "cpt.kit/3"` にして `[uses.<用途>]` を書きます（`cpt.kit/2` に足しただけで、ほかは同じです）。

```toml
schema = "cpt.kit/3"
name = "correction-flags"
version = 1

[uses.corrections]
contract = "cpt.work-corrections-read/1"
need = "required"
why = "本人の訂正を旗にする"
```

- **書けること**：用途ごとに `contract`、`need`（`required` か `optional`）、任意で1行の `why`。32個までです。提供する拡張の名前は書けません（だれを使うかは人が決めます）。登録ファイル `ext/<キット名>.toml` と対応させるため、`[uses]` を書くキットの名前は拡張の名前の形（`.` なし）にします。
- **示すだけで、許しません。** `cpt kit install` は控えに残すだけです。`cpt kit status <名前> --compartment <c>` が用途ごとの `state`（`cpt ext resolve` と同じ判定）、直し方（`fix`）、人の `ext/<キット名>.toml` に足す文面（`uses_request`）を出し、`cpt kit adopt` も同じ文面を示します。`once_declared` は追記または契約の修正後に受け入れた場合の見込みです。既存の `scopes` と提供元の指定は維持します。登録がないときだけ追記案に対象区画を入れます。書き込んで `cpt ext accept` した後に、提供元も含めて条件が揃えば利用できます。
- **定義とは別に数えます**：足りない定義は `missing_required`、使えない機能は `missing_uses` です。必須のどちらかが欠けていれば、`ready` は false、終了コードは1です。

- **コンパートメントをまたぐ案件**：1つの案件は1つのコンパートメントの中だけで進みます。ほかのコンパートメントの案件の状態を原因にすると、そのコンパートメントの情報が流れることになるためです。合意のもとで受け渡す形（v2）として設計します（[ロードマップ](../development/roadmap.md)）。
