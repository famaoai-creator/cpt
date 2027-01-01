---
type: design-note
state: implemented
checked: 2027-01-01
---
# 知識の工場（knowledge factory）

> 設計の記録です。仕様ではありません。現在の仕様は [知識](../../reference/records.md#knowledge) と [キットの README](../../../kits/knowledge-factory/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

知識を、使う → 欠けを旗で知らせる → キュレーターが直す → 次の仕事で使う、の環で回す仕組みです。中核は小さな部品（旗、計測、filter の段）だけを持ち、環はキット `kits/knowledge-factory` でつなぎます。使い方は [リファレンスの「知識」](../../reference/records.md#knowledge) の節にあります。

材料は3つです。

- LangChain「How to build a knowledge factory for AI agents」（2026-11-21）：使う → 旗 → 定期的な手直し → 次の仕事で使う、の環。
- Devin の実装案：中核を変えずに、キットとして環を1本つなぐ。
- Kyberion のオントロジーと知識ライフサイクル（`/Volumes/data/devin/kyberion`）：作ったものと、失敗から得た教訓。

## 1. 部品

| 記事の部品 | cpt |
|---|---|
| skills（仕事のやり方） | `knowledge/skills[-<エージェント>]/`。common とコンパートメントの2段、役割で絞る、キットで配る |
| 業務の知識 | `knowledge/` のメモ |
| データの取り方 | 接続先（`connections.toml`）と、取り方を書いた skill。データは写さない |
| 欠けの知らせ（旗） | MCP ツール `flag_knowledge` → コンパートメントの `inbox/flags/` |
| キュレーター | キット `knowledge-factory`（レシピ `curate`、役割 `curator` と `curator-check`、skill `curator`） |
| 全体への共有 | `propose_knowledge` → `cpt knowledge promote`。判断 `knowledge`、鍵が要る。filter の段 `promote` |
| 取得と利用の記録 | `cpt-knowledge resolve`（版を固定した取得）、`cpt knowledge used`（受理した作業での利用）、起動時の skills の名前と sha256 |
| 環の計測と新しさ | `cpt knowledge health`（MCP `knowledge_health`） |
| 改訂の効果の測定 | `cpt-knowledge compare` / `adopt` / `measure`（レシピの版ごとの初回受理率） |
| 定期実行 | `cpt intake schedule install` |

## 2. 原則（Kyberion の教訓から）

1. **入口は1つ。** Kyberion では知識の候補を捕まえる場所が9か所、キューが4本に散り、移すたびに取りこぼしが見つかりました。cpt では、旗は必ずコンパートメントの `inbox/flags/` に入ります。全体へ上げる道は `propose_knowledge`（と端末の `cpt knowledge promote`）だけです。
2. **範囲は捕まえた時点で決まる。** 旗も知識も、置かれたコンパートメントのものです。由来の印は cpt が自動で付けます。上げるときに範囲を推測しません。
3. **環を最初から測る。** Kyberion は「上げた 348 件、取得 0、利用 0」でした。上げた知識が次の仕事に届いていなかったのです。cpt では、届いた・使われた・旗が立った、を知識ごとに数えます。
4. **新しさは時間ではなく、成功した利用で決める。** 今の版で受理された作業があれば「確かめ済み」です。時間がたっただけでは古いとしません。古いと知らせるのは旗だけです。失敗した作業を、読んだ知識のせいにはしません。
5. **コンパートメントをまたいで合成しない。** Kyberion の `wisdom:distill`（全体の要約）のように、複数のコンパートメントの学びを混ぜて全体の知識を作ることはしません。キュレーターはコンパートメントごとに動きます。common には1件ずつ、印を確かめてから上げます。
6. **任せ方は人が書いた規則で決める。** Kyberion の charter（署名した委任）と lane（自動、再発 N 回、レビュー、人）の区別は、cpt では `autonomy.toml` の規則で表します。コンパートメントの中では、AI が自分の知識と手順を直してかまいません。全体へ上げる判断は開示にあたるので、鍵（読むだけの役割による確認）を付けます。
7. **語彙を混ぜない。** distill（作業から候補を作る）、promote（全体の知識にする）、flag（欠けを知らせる）、curate（コンパートメントの知識を直す）は、別の言葉として使い分けます。

## 3. 仕組み

### 旗（`flag_knowledge`）

作業中のセッションが、間違っている・古い・足りない知識に気付いたら、MCP ツール `flag_knowledge` で知らせます。中身は、対象（メモか skill、無い知識なら `missing`）、種類（`wrong`・`stale`・`missing`）、分かれば読んだ版、何が違ったか、分かれば正しい情報です。

- `inbox/` は原本を置く場所で、セッションは書けません（中核の規則で、役割では広げられません）。そのため旗はツールで受け、cpt がセッションの代わりに `inbox/flags/` に置きます。旗には、そのセッションが読んだものの由来の印が付きます。
- 旗を受けるのは、ラベルに `[intake.flags]`（`kind = "drop"`）があるコンパートメントだけです。無いところでは読む人がいないので、断ります。
- 旗は、読んだ版が書いてあればその版が変わったとき、書いていなければ知識がその後に変わったときに閉じます。直さなくてよかった旗は、人がファイルを `inbox/flags/` から出すと閉じます。
- 全体の知識（common）についての旗は、旗を出したコンパートメントに届きます。

### キュレーター（キット `knowledge-factory`）

`cpt kit install kits/knowledge-factory` で、skill `curator` を `common/knowledge/skills/curator/` に入れます。ラベルの表は要求として示すだけで、人が採ります（`cpt kit status knowledge-factory`）。

- 取り込み `[intake.flags]`：旗を項目として拾います。
- レシピ `curate`：旗が来るたびに作業を開きます。成果物は変更報告書 `work/curate/{sid}.md` で、必須です。1日の上限（`daily`）があります。
- 役割 `curator`：`knowledge/` と `work/curate/` だけに書きます。シェルなし、接続先なし。
- 役割 `curator-check`：読むだけの確認役（レシピの `review`）。

工程（process）は使わず、レシピだけで足ります。

キュレーターは旗をうのみにせず、確かめてから、そのコンパートメントの `knowledge/` を直接直します。直した知識は次のセッションから効きます。報告書には、判定（`fixed`・`already-right`・`could-not-confirm`・`needs-person`）、確かめたもの、直したファイルをすべて書きます。報告書の受理は事後の確認です。既定のひな形 `autonomous` では、確認役が ok と言った作業は live の規則で受理され、一部が抜き取りで人に見せられます。差し戻しても直した知識は元に戻りません。報告書に直したファイルが全部あるので、戻すのは人です。

キュレーターは common を直しません。common についての旗には `needs-person` と書き、人に回します。全体に広げたいものは `propose_knowledge` に回します。

### 人の訂正からの旗（`correction-flags.py`）

人が作業を差し戻した・却下した・受理を取り消したとき、その言葉（判定のメモ、コンソールのレビュー回）は、キュレーターが直す材料になります。運用者のタイマーが `cpt-work-coverage --corrections`（projects/workflow）の一覧を、`correction-flags.py` で同じ `inbox/flags/` への旗にします（入口は1つ）。

- 旗は置き場所を指すだけです（Work、監査ログの行、レビュー回のファイル名）。人の言葉はキュレーターが `work_show` と `inbox/reviews/` から自分で読むので、由来の印が付いたまま知識に届きます。
- 本人の判定だけを拾います。規則の判定や確認役の懸念は、手順の改善（desk の `[improve]`）の材料です。
- 報告書には、その直しが今後も当てはまるか（一般化の根拠）を書きます。1件の作業だけの好みは直しません。
- 定義（`cpt def`）の直しは、同じ直しが2件以上の別の作業にあるときだけ、`propose_definition` で提案します。人か、そのコンパートメントの `define` 規則が適用します（Kyberion の corroboration にあたります。信頼の段階や TTL は持ち込みません）。
- 使い方は [キットの README](../../../kits/knowledge-factory/README.md) です。

### 環の計測と新しさ（`cpt knowledge health`）

計測は監査ログの索引を読むので、プロジェクトではなく中核の連携機能です（MCP `knowledge_health`）。メモと skill ごとに出します。

- **届いた：** 起動時に写した skill（今の版で届いた数も）
- **使われた：** 受理した作業での利用（`cpt knowledge used` の記録）
- **旗：** 開いた旗の数

同じ答えの `state` が新しさです。`reported_problem`（開いた旗がある）、`verified`（今の版が受理された作業にあった）、`changed_since_verified`（前の版はあった）、`unverified` のどれかです。`common` の欄は、全体の知識のうち届いたものと使われたものの数で、上げても届かない知識を見つけるためにあります。セッションが数えるのは、自分のコンパートメントの利用だけです。

`cpt knowledge used` の記録は統計なので、cpt の組み込みの規則 `default-knowledge-used` で通ります。人が `decision = "knowledge"` の規則を書けば、それが代わりに決めます。

### 全体へ上げる（promote）

- セッションは `propose_knowledge` で提案するだけです。端末からは `cpt knowledge promote` で直接上げられます。
- 上げる判断は、任せられる判断 `knowledge` です。全コンパートメントが読む知識になるので、規則で任せるときは鍵（読むだけの役割が「このコンパートメントだけの情報を含まない」と確かめる）が要ります。`autonomous` のひな形には、その書き方がコメントで入っています。規則がなければ人が決めます。
- 他のコンパートメントの印が付いたものは上がりません。
- 上げる前に filter の段 `promote` が中身を見ます。秘密は refuse（上げない）、カード番号などは hold（人が `cpt filter pass` で通してから）、仕込まれた指示などの flag は人だけが上げられます。Kyberion の「自動で上げるのは public だけ、秘密語の検査付き」にあたります。
- 金融機関など統制の厳しい組織は、ひな形 `fsa` / `nist`、統制パック、Cedar の forbid で絞ります（影モードから live、開示は鍵2つ、など）。`cpt hold decision:knowledge` で止めることもできます。

## 4. しないこと

- 中核に知識エンジンや知識グラフを作らない。形式は Markdown のメモと skills です。
- オントロジーは作らない。Kyberion では、概念で引く検索がキーワード検索に勝ったのは、概念の ID を事前に与えたときだけでした。実データでの効果も確かめられていません。
- コンパートメント間で語彙を対応付ける表（Kyberion の `exactMatch`）は作らない。対応表そのものが情報の漏れになるからです。
- 全体のオントロジーに実行の規則を集める作り（Kyberion の Intent Domain Ontology）はしない。
- トレースの基盤は作らない。差し戻しの理由や確認役が挙げた懸念を、トレースの代わりに使います。

## 5. 危険と対策

| 危険 | 対策 |
|---|---|
| キュレーターの誤りで知識が悪くなる | 変更報告書を必須にする、確認役と抜き取り、報告書から人が戻せる |
| 旗が大量に来る | レシピの1日の上限、キュレーターが重なった旗をまとめる |
| コンパートメントの秘密が common に漏れる | 印による拒否、鍵、filter の段 `promote` |
| 上げた知識が使われない（Kyberion の 348/0/0） | `cpt knowledge health` の `common` の欄で、届いた・使われたを数える |

## 6. 今後

- **キュレーターが計測を読む（一部実装済み。skill `curator` が `hygiene` の欄から退役の候補を報告する。定期的に開くレシピはない）：** `knowledge_health` を入力に直す順番を決め、届かない・使われない知識を退役の候補として報告する（Kyberion の「どの問いにも使われない概念は退役」）。
- **直した効果の測定：** キュレーターが直した後の初回受理率を `compare` / `measure` で測り、悪くなっていれば直すか元に戻す。元に戻すことも作業として記録する。
- **作業の中で候補を作る（distill）：** `fix-issue` のような工程の完了の手前に distill の作業を挟む。学びの候補は旗として `inbox/flags/` に置く（入口は1つ）。
- **実測で必要と分かったものだけ中核へ：**
  - セッションの記録（transcript）の要約を読む連携機能。差し戻しの理由だけでは原因が分からない場合のため。
  - 型の語彙。common が小さな型の集まりを持ち、コンパートメントが `broader` で細かくする。ID には `<コンパートメント>:` を付ける。コンパートメントから common の語彙へは書かない。受け入れの基準は答えるべき問い（competency question）。common の語彙を変える前の衝突検査は各コンパートメントの側で行う（全体を横断して読まない）。
