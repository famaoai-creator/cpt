# case：宣言された状態遷移を検査して記録する（叩き台）

状態：叩き台 第2版（2026-12-07）。第2版で、9章の決めたいことに推奨を入れ、10章に書き込みの構成（作用の一本化）を足した。

**実装の状況（2026-12-07）**：

- **名前**：ledger がすでに「case」を使っているため、実装では1件を **matter（案件）** と呼ぶ（`src/matter.rs`、`cpt matter`）。宣言は process（`src/process.rs`、`cpt process`）のまま。
- **入れたもの**：
  - 宣言と `cpt process check`
  - 原因の記録に合わせて cpt が進める仕組み（9.1）
  - 原因：作業の受理と却下、事実、人、**書き込みの成功（`act`）**、**台帳の決定（`decision`、今も有効なものだけ）**
  - 事実の出どころの宣言と度合い（9.2）。源は箱の中で、egress door を通して実行する
  - 入ったときに作業を開くこと（9.3）
  - `max_visits`、`timeout`、`exclusive`
  - hold の範囲 `process:` と `matter:`
  - `cpt autonomy tick` からの実行
  - **10章の作用の一本化**（`src/act.rs`、`cpt act`）：接続の `effects` 宣言、bridge での1つの判断（inline／deferred／refused）、宣言のない道具の拒否、`irreversible` は規則が明示したときだけ、呼ぶ前の `executing` 記録で1回まで、状態の `actions` による制限
  - **Cedar の文脈**：`act` の判断に `effect`、`tool`、`to`、`matter`（process、state、visited）
  - **再生と影**（5章）：`cpt process replay <file> --compartment <c>`、ラベルの `shadow = { file, sha256 }`（tick ごとに再生し、違いを1回ずつ監査ログへ）
- **確認のあとに足したもの（2026-12-07）**：
  - 状態の `actions` に引数の条件（`args = { pull_number = "{matter.pr}" }`）。判断の前にコアが照らし合わせる
  - 状態の `do`：入ったときに cpt 自身が、縛った値でその書き込みを頼む（同じ判断を通る）
  - `cpt act request`：セッションの外のプログラム（工程エンジン）が書き込みを頼む入口
  - 送信の封筒を `send:<チャンネル>` の書き込みとして案件に結びつけ、配達を `act` の原因にする
  - 源の `events`：取り込み元に届いた出来事を箱の中で読み、すぐ聞く。度合いは `received`
  - キット（`cpt.kit/1`、`cpt kit`）：工程と固定した源だけを入れ、許可にあたるものは要求として示す
  - 拡張点の一覧の修正（connector の `effects`、kit）と、管理下のフォルダを中まで見ること
- **フィルタと判断の記録（2026-12-07）**：
  - フィルタ（`src/filter.rs`、`cpt filter`）：intake・fact・act・send の4段で中身を見る。pass／flag／hold／refuse で、書き換えはしない。書き込みは、その引数と、拠りどころになった項目（案件の項目、作業の項目）の両方を見る。hold は人だけが通せる。flag は Cedar の `context.flags` に渡す
  - 判断の記録（`src/judgment.rs`、`cpt judgment`）：鍵の答えと作業の助言を型付き（bool・score・choice）で記録し、人のあとの決定と照らして成績にする。規則の `key_record` と Cedar の `context.keys_weakest` は、成績が足りない間は影に留めるためにだけ使う
- **まだのもの**：
  - コンパートメントをまたぐ案件（9.4、v2 のまま）
  - 再生は記録された原因を候補の辺に当てるだけで、候補で開くはずだった作業や源の問い合わせは再現しない
  - 送信の判断は `send` の規則のまま（`act` の規則と一本にはしていない。案件と原因の面でだけ揃えた）

## 1. 位置づけ

- **case** は、ひとつの工程の1件である（例：issue 1件から、PR を作ってマージするまで）。
- **process** は、case の形の宣言である。状態と辺、辺を通るのに要る原因を書く。
- 遷移はコアが**原因の記録に合わせて自分で進める**（9章の1）。1つの状態から出る辺の原因は互いに重ならないように宣言させるので、コアに選択の余地はない。外の工程エンジンは、状態に入ったときの外向きの仕事（ステップ、提供者の呼び出し）をして、原因を作る側に回る。
- コアが持つ状態の部品は次の3つになる。

| 部品 | 状態遷移 |
|---|---|
| work | 固定（open → due → delivered → accepted / rework / rejected） |
| envelope | 固定（pending → sending → delivered / withdrawn） |
| **case** | **process の宣言で形を決める** |

コアの外に置くもの：辺の選び方、決定論的なステップの実行、提供者（GitHub など）、再試行の作戦。

## 2. process の宣言

```toml
# software-factory パックの processes/fix-issue.toml
schema  = "cpt.process/1"
name    = "fix-issue"
version = 3
start   = "implement"
final   = ["done", "abandoned"]
open_on = { inbox = "issues" }          # 受信箱の1件で case が開く（その項目が最初の原因になる）

[state.implement]
work       = "fix"                      # この状態で case が持つ作業（レシピ名。レシピはラベル側）
max_visits = 3                          # ループの上限。超えたら hold して人に回す

[state.test]
expects = ["step.test"]                 # この状態で待つ事実

[state.open_pr]
actions = ["pr.create"]                 # この状態でだけ作れる作用の封筒

[state.wait_ci]
expects = ["gh.checks"]
timeout = { after = "6h", then = "ask" }   # ask（人に知らせる）| hold

[state.merge]
actions = ["pr.automerge"]

[[edge]]
from  = "implement"
to    = "test"
cause = { work = "accepted" }

[[edge]]
from  = "test"
to    = "open_pr"
cause = { fact = "step.test", is = { result = "ok" }, evidence = true }

[[edge]]
from  = "test"
to    = "implement"
cause = { fact = "step.test", is = { result = "fail" } }

[[edge]]
from  = "open_pr"
to    = "wait_ci"
cause = { envelope = "pr.create", fate = "delivered" }
binds = { pr = "/answer/number", head_sha = "/answer/head_sha" }

[[edge]]
from  = "wait_ci"
to    = "merge"
cause = { fact = "gh.checks", is = { status = "success", head_sha = "{case.head_sha}" } }

[[edge]]
from  = "wait_ci"
to    = "implement"
cause = { fact = "gh.checks", is = { status = "failure", head_sha = "{case.head_sha}" } }

[[edge]]
from  = "merge"
to    = "done"
cause = { envelope = "pr.automerge", fate = "delivered" }

[[edge]]
from  = "*"
to    = "abandoned"
cause = { person = true }               # breaker と timeout の hold もここに来る
```

### 置き場所と採用

- **宣言（process）は Narrow のクラス**に入れる。宣言はエンジンが通れる道を狭めるだけで、何も許可しない。辺が起こせるのはコア自身の物（作業、封筒）への作用だけで、それも判断の関門を通る（9章の3）。外への作用は作用の関門（10章）を通る。
- **使ってよいかは Grant のクラス**にする。コンパートメントのラベルに書く。

  ```toml
  [process.fix-issue]
  use = "software-factory/fix-issue@3"
  sha256 = "…"
  ```

- 宣言のファイルは、統治される運用者ファイル（`ext` の GOVERNED）にする。変わったら、人が `cpt ext accept` するまで無人の実行は止める。記録には `process_sha256` を付ける。

## 3. 原因として認めるもの

辺を通るには、宣言された原因に当たり、**まだ使われていない**コアの記録が1つ要る。1つの記録は1回しか原因に使えないので、二重に通ることはない。

| 種類 | 何か | 誰が作るか | 備考 |
|---|---|---|---|
| `item` | 受信箱に置かれた1件 | intake とチャンネル | case を開く。ref が合えば進める原因にもなる |
| `work` | case が持つ作業の受理・却下 | 人、または `accept` の規則 | 判断はすでに関門を通っている |
| `envelope` | case が作った封筒の結果（delivered / withdrawn） | cpt の配達 | 届いた答えから `binds` を取る |
| `fact` | 構造を持った観測（CI の状態、ステップの結果） | **sha256 で固定した拡張プログラムだけ**。`cpt fact record` で記録する | セッションからは記録できない。証跡のハッシュを付ける |
| `decision` | 決定の台帳（`cpt decisions`）の決定 | 人、記録の経路 | 顧客の承認などを工程の条件にできる |
| `person` | 端末の人の操作 | 人 | `abandoned` へ動かすのは誰でもよい（狭める方向なので）。それ以外は人だけ |
| `timer` | ある状態に一定時間いた | `cpt autonomy tick` | `timeout` の宣言から作る |

**認めないもの：** LLM が「できた」「緑です」と言ったこと、エンジン自身の主張、セッションからの MCP 呼び出し。セッションは case を動かせず、事実も記録できない。

### case が持つ値（binds）

- PR 番号や head SHA のような小さな値に限る。
- 値を書けるのは原因の記録（封筒の答え、事実）からだけで、エンジンが自由に書くことはできない。
- 値は事実との照合（`{case.head_sha}`）と、Cedar の文脈に使う。

## 4. コアが検査すること

1. **辺の検査**：申し出が、宣言にある辺で、今の状態から出る辺であること。原因の記録があり、未使用で、同じコンパートメントのものであること。
2. **状態に結びついた作用**：`pr.automerge` の封筒は、case が `merge` の状態にあるときだけ作れる。テストと受理を飛ばしてマージの封筒を作ることは、エンジンにもセッションにもできない。
3. **ループの上限**：`max_visits` を超えたら、case を hold して人に知らせる。
4. **hold**：範囲に `case:<c>/<id>` と `process:<c>/<name>` を足す。hold 中は辺を通さない。
5. **Cedar の文脈**：決定のスキーマに case の情報を渡す。

   ```cedar
   // 統制パック：テストを通っていない case からはマージしない
   @id("merge-after-test")
   forbid (principal, action == Cpt::Action::"decide", resource)
   when { context.decision == "send" && context has case
          && context.action == "pr.automerge" && !context.case.visited.contains("test") };
   ```

   Devin が bridge に入れた時間の文脈（`session_events`、`prior_same`）と同じ考え方にそろえる。session_events が1つのセッションの中の履歴なのに対して、case はセッションをまたぐ工程の履歴を Cedar に見せる。

## 5. 採用の前に確かめること

- **図の検査（`cpt process check`）**：ソルバは要らず、グラフの計算で確かめられる。
  - start から final に届く。
  - 宣言にある作用の状態に至るどの道も、指定した状態を通る（例：`merge` の前に `test` と、受理を原因とする辺）。支配関係で調べる。
  - ループはすべて `max_visits` で抑えられている。
  - レポートの形は Devin の `analyze` の変更と合わせる（`failed`、`inconclusive`、`assuming`）。
- **再生（`cpt case replay --process <新しい宣言>`）**：過去の case の原因の記録に、新しい宣言を当てて、どこで違う結果になるかを出す。`cpt gate replay` と同じ形にする。
- **影モード**：新しい版の宣言は shadow で採用できる。古い版で進めながら、新しい版ならどう判定したかを記録する。

## 6. 記録

- 監査ログに追記する：`case_open`、`case_move`（辺、原因の参照、process_sha256、誰の申し出か）、`case_refused`（理由の種類）、`fact`。
- 索引（index）で case ごとに畳む。決定の台帳と同じ畳み方を使う。
- 本文は残さない。残すのはハッシュと値（binds）だけ。

## 7. コマンドと契約

```sh
cpt process check <file>           # 図の検査
cpt process list                   # 採用されている宣言と版、sha256
cpt case list [--state <s>]        # コンパートメントごとの case
cpt case show <c>/<id>             # 道筋、原因、値、待っているもの
cpt case duties [--compartment <c>]                  # エンジンが読む：状態に入って、まだ済んでいない外向きの仕事
cpt case abandon <c>/<id> --reason …                 # 誰でもできる（狭める方向）
cpt case replay --process <file> [--since <days>]
cpt fact record <c> --name gh.checks --ref <case|ext-ref> --json <file>   # 固定した拡張プログラムだけ
```

JSON の契約：`cpt.case/1`、`cpt.fact/1`、`cpt.process/1`（`schemas/`）。エンジンは `crates/cpt-client` 経由で使う。

## 8. Devin の変更（AgentCore の考え方）との関係

| Devin の変更 | case との関係 |
|---|---|
| 全コネクタを bridge に通し、Cedar の `connect` で引数と時間の文脈を見る | 同じく「データの通り道で決める」。ただし GitHub への書き込みは今までどおり封筒（send）に置く。bridge の引数の検査を書き込みの経路にはしない。bridge は読み取りを狭めるのに使う（例：`org/repo` 以外の issue を読ませない） |
| egress proxy（閉じた網の唯一の出口、全通信を監査） | 決定論的なステップ（clone、fetch、テスト）を外で動かすとき、囲いと `github.com` だけを通す proxy の組み合わせが使える。**ただし今はどこからも有効にされていない**（`egress_proxy` はすべて `None`） |
| LLM 契約の `retention`/`routing` を launch の gate に渡す | 変更は要らない。工程の LLM の段階でも、そのまま gate が効く |
| `cpt gate replay` | `cpt case replay` を同じ形で作る |
| `analyze` の inconclusive と assuming | `cpt process check` のレポートを同じ形にする |

## 9. 決めたいこと（推奨つき）

どれも「人がいなくても進み、壊れても安全な側で止まる」を基準に選んでいる。

### 9.1 誰が辺を進めるか → 推奨：コアが原因に合わせて進める

| 案 | 自律運転での振る舞い |
|---|---|
| A. エンジンが申し出て、コアが検査する | エンジンが落ちると case は止まる。エンジンが状態を覚えていないと、原因を取りこぼす。エンジンに「どの辺か」を選ぶ余地が残る |
| **B. 原因が記録されたら、コアがその場で進める** | エンジンが落ちても状態は正しく進む。エンジンは状態を持たない反応役になり、再起動したら `cpt case duties` を読んで続ける |

- 条件：`cpt process check` で「1つの状態から出る辺の原因は重ならない」ことを確かめる。選択が要る形は宣言として断る。
- 判断が要る分岐は辺に置かない。作業（LLM）や決定（人、規則）の結果として原因になる形にする。

### 9.2 事実を記録できる者 → 推奨：事実ごとに出どころを宣言し、信頼の度合いを付ける

```toml
[fact."gh.checks"]
from = "provider:github"      # sha256 で固定した拡張。ほかの者が同じ名前で記録しても原因にならない

[fact."step.test"]
from = "step:test"
level = "computed"            # cpt の囲いで、入力のハッシュ付きで実行したものだけ
```

| 度合い | 何か | 作用へ向かう辺の原因になるか |
|---|---|---|
| `computed` | cpt の囲い（`cpt box`、egress proxy）で実行し、入力と出力のハッシュがある | なる |
| `observed` | 固定した提供者が外の API から読み、通信は egress proxy の記録に残る | なる |
| `asserted` | エンジンなど、上のどちらでもない者の主張 | ならない（hold や人への問いに向かう辺だけ） |
| `person` | 端末の人 | なる（人の上書きとして記録） |

- ステップの実行は外のプログラムが持つ。ただし、`computed` として数えるには、コアの囲いで実行する。実行の中身は外、囲いと記録はコアにある形で、Compute のクラスと同じ考え方である。
- 自律運転で一番効くのはこの部分である。人の代わりに辺を進めるのが事実なので、事実の出どころが偽れないことが、任せられる範囲を決める。

### 9.3 辺に作用を持たせるか → 推奨：コア自身の物への作用だけ持たせ、判断の関門を通す

| 案 | 自律運転での振る舞い |
|---|---|
| A. 作用なし（作業の起動や差し戻しもエンジンがする） | エンジンが落ちると、状態は進んでも作業が開かない。コアは小さく保てる |
| **B. 作業を開く、差し戻す、封筒を取り下げる、をコアがする** | エンジンなしでも、作業とエージェントの起動まで進む。外向きの仕事だけがエンジンに残る |
| C. 外への作用もコアがする | コアが業務の知識を持つことになる。とらない |

- B の作用も判断である。たとえば CI 失敗の辺で implement に戻るのは、判断 `rework` になる。そのため autonomy の規則（shadow / live、hold、breaker、daily）を通す。live な規則が無ければ `cpt queue` で人に回る。
- 状態に入ったときの作業（`work = "fix"`）は、レシピの `run` と同じ扱いで起動する。

### 9.4 コンパートメントをまたぐ case → 推奨：1つの case は1つのコンパートメント。またぐときは case 同士をつなぐ（v2）

- 1つの case が2社にまたがると、どちらの方針（autonomy、統制パック、keep）で判断するかが決まらない。
- かわりに、A社の case が share（契約に沿った封筒）を出し、B社がそれを受信箱で受けて、自分のコンパートメントの case を開く。B社の結果も同じ道で戻る。
- それぞれのコンパートメントの方針と hold がそのまま効き、由来の印も今の仕組みで運ばれる。v1 では入れない。

### 9.5 （追加）同じ資源を取り合う case

- 同じリポジトリの同じブランチに、2つの case が同時にマージしようとする。
- 状態に `exclusive = "repo:org/repo"` を書けるようにし、同じ鍵の状態に同時に入れる case を1つにする。ほかの case は待つ。待ちすぎは `timeout` で拾う。
- これは業務を知らない汎用の排他なので、コアに置いてよい。

## 10. 書き込みの構成：送るだけ → 作用を一本化する

「書き込みは封筒（send）だけ」をやめ、**作用（action）と判断を1つにして、届け方を2つにする**。

```
セッションの書き込みツール呼び出し ─┐
エンジン／提供者からの作用の依頼 ───┼─▶ 判断（1か所）──┬─ 今すぐ決まる ─▶ その場で実行（bridge）
チャンネルへの投稿（今の send）  ───┘                   └─ 待つ必要あり ─▶ 封筒にして保留
```

### 判断（1か所）が見るもの

- autonomy の規則と Cedar（`decide`、`connect`）
- 統制パック
- case の状態（9.3 と 4章の2）
- 由来の印：セッションが他のコンパートメントの情報を読んでいたら、外への作用は人に回す
- hold、breaker、daily

### 届け方

- **その場で実行（inline）**：live な規則が今すぐ認め、鍵も人も要らないもの。bridge が実行し、結果（PR 番号など）をそのままエージェントに返す。エージェントは1つの会話の中で作業を続けられる。
- **保留（deferred）**：人、鍵の LLM、shadow での一致の確認、case の状態待ちが要るもの。bridge は封筒を作り、エージェントには「保留：封筒 <id>」と返す。届いた結果は case の原因になる。

### ツールごとの宣言

```toml
[github]
kind  = "connector"
reads = ["get_*", "list_*", "search_*"]

[github.effects]
"create_branch"       = "reversible"
"create_pull_request" = "reversible"
"add_comment"         = "reversible"
"merge_pull_request"  = "irreversible"
"delete_*"            = "irreversible"
```

- `irreversible` は既定で保留にする。規則で inline にしてよいと書いたときだけ、その場で実行する。
- 宣言のないツールは断る。
- **1回だけの実行**：inline でも、実行の前に「実行中」を記録してから呼ぶ。封筒と同じで、途中で止まったものは送り直さない。

### この構成にする理由

自律運転で一番の摩擦は、書き込みのたびにセッションが終わり、封筒が届くまで待たされることである。安全な書き込みはその場で済ませ、待つ必要のあるものだけ待たせる。判断の場所が1つなので、統制と記録は今より弱くならない。

今の send（チャンネルへの投稿）は、この構成の「保留」の届け方そのものなので、作り直さずに使える。
