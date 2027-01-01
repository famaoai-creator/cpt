---
type: design-note
state: implemented
checked: 2027-01-01
---
# コンパートメント設定の簡素化計画

> 設計の記録です。仕様ではありません。現在の仕様は [工程のリファレンスの「キット」](../../reference/process.md)、[公開契約](../../core-surface.md)、[変更記録](../../changes/kit-adopt.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。「調査結果」と「摩擦点」は実装する前の姿です。実装では、`remove` の書き方が `role.old` や `allow:web` でなく `{"path": [...], "entry": ...}` になり、衝突のある提案（M3）は出さずに断る形になりました。

基準は `origin/main` の `eef3967`。[開発方針](../../development-policy.md)・[中核の責務](../../core-model.md)・[公開契約](../../core-surface.md) に従う。段階 1〜5 は実装済みである。この文書は、実装前の調査結果と、段階ごとの計画である。

## 調査結果:コンパートメントの設定は今どうなっているか

### 設定の表面

1つのコンパートメントの設定は、次のファイルに散らばっている。

| ファイル | 置き場所 | 書き方と受け入れ |
|---|---|---|
| `.label.toml` | コンパートメントのフォルダ | 人がエディタで直すか、`cpt label set`(全文・sha256 照合・狭化/拡大判定・監査)。拡大は人か `what = ["widen"]` の規則だけ |
| `defs/<型>/<名前>.toml` | コンパートメントのフォルダ | `cpt def add`・`cpt def change`・`cpt def propose` |
| `connections.toml` | `<config>/` | `cpt config put` で書き、人の `cpt ext accept` か `config` の規則で受け入れる(PERSONS_TO_ACCEPT ではない) |
| `autonomy.toml` | `<config>/` | 規則の追加は `propose_policy` でキューに出し、人が apply する |
| `<config>/ext/<名前>.toml` | `<config>/` | `cpt ext accept`、または区画の提案(`cpt ext propose`)を人が apply する |
| `.cpt-agreements.toml` | ツリーのルート | 人がエディタで書く |

`.label.toml` だけでも21個のトップレベルキー(`compartment`、`allow`、`personal`、`devices`、`lend`、`status`、`talk`、`role`、`inner`、`intake`、`recipe`、`scout`、`channel`、`keep`、`process`、`until`、`warn`、`grace`、`end`、`handover`、`backup`)があり、`intake`・`recipe`・`role` は入れ子の深い表である。

### 摩擦点(証拠つき)

**F1: 構造化された編集の入口が無く、全文置き換えしかない。**

`cpt label set` はラベルの全文を標準入力で受け取る。1つの `allow` 項目や1つの表を足すだけでも、呼ぶ側が「読む・TOML を解釈する・コメントを保って編集する・全文を再構成する」を全部やらなければならない。その結果:

- `projects/console/src/settings.rs` が `toml_edit` でコメントを保つ編集を**再実装**している(ただし `allow` と `role` だけ。`llm_text`・`window_text`・`label_text`)。ポリシーの「同じ処理は一か所に書く」「安全や整合性を決める処理は必ず一つの実装に」に反する重複で、connections.toml と models.toml にも同種の写しがある。
- `projects/cpt-ai` は LLM にラベル全文を再生成させて `cpt label set` に渡す(あるいは `write_file` で直接書く)。全文の faithful な再現は LLM の最も失敗しやすい仕事で、設定の壊れは入口で拒否されるとはいえ往復が要る。

**F2: キットの採用は TOML 断片の手動コピペである。**

キットの `[request]` は `label`・`connections`・`autonomy` の3つの TOML 断片を持つ。`cpt kit status` は各断片について `text`(採用すべき本文)と `adopted`(`says()` による意味論的な包含判定)を出すが、**書き込む機構は無い**。getting-started の手順2が「必要な表を `company-a/.label.toml` に追加します」で、人が断片を手でマージする。工程のピン留め(`process.*` の sha256)は中核が既に埋めている。欠けているのはマージと書き込みだけである。

なお採用はほぼ必ず拡大(intake・recipe・役割の追加)なので、人の判断が要る。そこは変えない。変えるのは「人が TOML を手でマージする」部分だけである。

**F3: 複数ファイル・複数の受け入れ経路の束ねが無い。**

キット1つを使い始めるには:`cpt kit install` → 人の `cpt ext accept` → ラベルへの採用(拡大=人の判断)→ connections.toml への採用(`config put` + `ext accept`)→ autonomy.toml への採用(規則の提案と apply)→ `cpt def add`(必須の定義ごと)。`cpt guide` は段階を診断して `next` を示すが、読み取り専用で、各手順は利用者が自分で束ねる。

**F4: `cpt new` は常に空の `allow` から始まる。**

ひな形の仕組みは `autonomy.toml` にだけある(`cpt autonomy init`、同梱+`<config>/templates/autonomy/` の外部ひな形)。コンパートメントには無い。ただし、働き方のパッケージは既にキットであり、別の雛形機構を足すと「同じことをする二つ目の経路」になる。F2 が解決すれば `cpt new` + キット採用で足りるはずである(要検証)。

## 提案する機構

中核に1つだけマージの実装を足し、ラベル・運用者ファイル・提案・キット採用の4つの入口が同じ実装を通るようにする。権限モデル(拡大は人か opt-in の規則、セッションは提案だけ、採用の受け入れは人)は**変えない**。

### M1: `cpt label edit` — 構造化された編集(中核)

標準入力で `cpt.label-edit/1` を受け、ラベルを構造的に編集する。

```json
{
  "schema": "cpt.label-edit/1",
  "was": "<sha256。label set と同じ楽観同時実行制御>",
  "merge": "<TOML 断片。ラベルの表の形で>",
  "remove": ["role.old", "intake.mail", "allow:web"]
}
```

マージの意味論(add-only、冪等、衝突は上書きせず報告):

- スカラー:ラベルに無ければ設定する。同じ値なら既に採用済み。違う値なら**衝突**として報告し、上書きしない(人の個人化を黙って狭めない・戻さない)。
- スカラーの配列(`allow`、`devices`、`inner` など):和集合。
- 表(`intake.x`、`recipe.x`、`role.x`、`process.x`、`backup.x` など):再帰マージ。表ごと無ければ丸ごと足す。
- `remove`:名前を指定して表を除く、配列から項目を除く。除くことは狭化なので、規則にも任せられる。

書き込みは `label set` と同じ道(ラベルのロック・sha256 照合・`widens` 判定・`holds` 検査・`cpt label` の監査行)を通る。拡大を含む編集は人か `what = ["widen"]` の規則だけ。狭化だけの編集は `label` の規則に任せられる。コメントと順序は `toml_edit` で保つ(中核に依存を足す。MIT/Apache、console が既に使っている。`Cargo.toml` に目的を書く)。

出力 `cpt.label-edit/1`:`changed`、`sha256`、`before_sha256`、`widens`(あれば)、`conflicts`(衝突したキーと今の値)、`added`・`removed`。

移行の証明:console の `label_text`(`allow`・`role` の部分)を消して `cpt label edit` を呼ぶようにし、重複を同じ変更で消す(ポリシー「すでにある重複は、その箇所を触る変更のときに共通の関数へ寄せます」)。

### M2: 運用者ファイルのマージ — `cpt config put` の拡張

`connections.toml` への採用は、同じマージが要る。`cpt config put` に `merge` の形(スキーマ `cpt.config-put/1` に任意項目 `merge` を足す。後方互換)を足し、M1 と同じマージ実装を運用者ファイルにも適用する。受け入れはこれまでどおり人の `cpt ext accept`(または `config` の規則)で、変えない。

対象はガバナンス対象の TOML 一般とし、キット採用以外(コネクタや接続の追加)にも効くようにする。autonomy.toml は対象外(規則はマージではなく、既存の `propose_policy` による追加と apply の道がある)。

### M3: 編集によるラベルの提案 — `cpt label propose` の拡張

セッションやエージェントは今、全文を再構成して提案する必要がある。`cpt label propose` が `cpt.label-edit/1` の形(merge/remove)も受け取れるようにし、**中核がマージ後の全文を計算して**提案として保存する。apply の道(全文・sha256 照合・キューでの一言の応答・チャネルからは拡大を apply できない)は一切変えない。提案の`widens` はこれまでどおり表示される。

これで「エージェントが変更だけを宣言し、中核が正しく全文を作る」形になり、全文再生成の失敗がなくなる。

### M4: `cpt kit adopt` — 採用の束ね

`cpt kit adopt <名前> --compartment <c>`。`cpt kit status` が既に計算しているもの(工程ピン留め埋め込み済みの断片、`says()` による採用判定)を使い、ファイルごとに:

| 対象 | 人が端末で実行 | セッション外のプログラム |
|---|---|---|
| `request.label` → `.label.toml` | M1 のマージでその場で書く(拡大=人の判断) | M3 でラベルの提案をキューに出す |
| `request.connections` → `connections.toml` | M2 のマージで `config put`。`cpt ext accept` を案内 | 同じ(書き込みは運用者プログラム可、受け入れは人) |
| `request.autonomy` → `autonomy.toml` | `propose_policy` で規則をキューに出し、人が apply | 同じ |

出力 `cpt.kit-adopt/1`:ファイルごとに `applied` / `proposed` / `already`(既に採用済み、`says()` が真)/ `conflict`(キーと今の値の一覧)と、次の一手(`cpt ext accept`、`cpt queue answer`、必須の定義が足りなければ `cpt def add` の案内)。冪等で、何度実行しても収束する。衝突は黙って解消せず、人が直すべきものとして列挙する。

意図的にやらないこと:採用の全自動。kit の request は grant(権限を広げる)なので、採用の判断は人に残る。変わるのは「TOML の手動マージ」だけで、「何を許すかを人が決める」ことは変えない。

### M5: 案内の接続(小さい)

- `cpt kit status` と `cpt guide` の `next`・`hint` を `cpt kit adopt` に向ける。
- getting-started の手順2を `cpt kit adopt` に書き換える。
- `cpt new --kit <名前>` のような新しい雛形機構は**足さない**。`cpt new` → `cpt kit adopt` の2段で足りるかを使ってみて確かめ、足りなければ別途検討する(F4 の検証)。

## 設計上の確かめごと(調査済みのものと、実装前に詰めるもの)

1. **マージの表現力 — 調査済み**:現行14キットの `request.label` をすべて検査した。12キットは `intake`・`recipe`・`role` の表だけ、scheduled-intake は `intake`・`recipe`、software-factory は表に加えて `allow`(配列)を持つ。スカラーの上書きや配列の除去を要する断片は**1つも無く**、add-only マージ(表は再帰、配列は和集合)で現行の全部をカバーできることを確認した。`[process.*]` の `sha256 = "filled-by-cpt-kit-status"` はプレースホルダで、`kit::status` が既に埋めているとおり、マージはピン留め埋め込み済みの断片を使う。
2. **`says()` との一致**:マージの結果は必ず `says()` を真にするべき(さもないと採用したのに未採用と出る)。マージと `says()` は意味論の裏表なので、片方だけ直ってずれることのないよう、**両者を1つのモジュールに置き、プロパティテスト(マージ後は必ず `says()` が真、冪等、add-only=既存の値を変えない)を書く**。
3. **autonomy の規則の重複**:2回目の adopt で同じ `[[rule]]` を二重に提案しないよう、`says()` の NARROWING(keys など人が足してよい項目)を考慮した既存判定をそのまま使う。
4. **採用の順序 — 調査済み**:`holds()` は `allow` の名が connections.toml で定義されていることを要求し、`Connections::load` はファイルを直接読む(受け入れの有無を見ない)。よって adopt は connections → ラベルの順で書けば検査に通る。`connections.toml` は GOVERNED だが PERSONS_TO_ACCEPT ではないので、受け入れは人か `config` の規則に任せられる。software-factory は `allow` に `factory-llm`・`dev` を要求し、同じキットの `request.connections` がその定義を持つので、この順序付けは必須である。
5. **形式モデル**:ラベル書き込みの同時実行は既存のロックのモデルでカバーされるか確認し、マージの意味論(add-only、衝突非上書き、冪等)を1ファイルのモデルとして足す(`docs/formal`、番号なし・題材の名前)。壊れたモデル(マージが既存値を上書きする版)で反例が出ることを確かめる。提案の適用は A4 で既にモデル化済み。

## 段階

| 段階 | 内容 | 完了条件 |
|---|---|---|
| 1 | `cpt label edit` + マージの中核実装 + スキーマ + core-surface 登録 + console の `label_text` 消去と移行 | console の統合テストが通り、console に TOML 編集コードが残らない。狭化/拡大の判断経路は既存テストのまま通る |
| 2 | `cpt config put` の `merge` + connections.toml への適用 | console の `llm_text` のうちマージで表せる部分を移行(残る箇所は理由を書く) |
| 3 | `cpt label propose` が edit 形を受ける | セッションから merge だけで提案でき、apply が全文と同じ道を通るテスト |
| 4 | `cpt kit adopt` + `cpt kit status`/guide/getting-started の案内更新 | meeting-minutes を新規コンパートメントに adopt し、`kit status` の終了コード 0 までを、ラベルを手で編集せずに辿れる end-to-end のテスト |
| 5 | 形式モデル + `docs/changes/` | モデル検査が終了コード 0。各段階で1ファイルずつ |

各段階で `cargo fmt --all`、`cargo test`、`cargo clippy --all-targets` を通し、利用者に見える変更は `docs/changes/` に1ファイルずつ足す。段階は独立にマージできる(1と2は並行可。3と4は1に依存)。

## やらないこと(削る)

- コンパートメントの雛形機構の新設(キットが担う。二つ目の経路にしない)
- 拡大/狭化の権限モデルの変更(人の判断を増やさないが、減らしもしない)
- `cpt guide` の書き込み化(読み取り専用の診断のまま。`next` が `cpt kit adopt` を指すだけ)
- 対話式の設定ウィザード(中核に入れない。console の仕事)
- `defs` の雛形生成(キットの `examples/` と `cpt def add` で既に足りている。摩擦が小さい)

## 開いた質問

1. `remove` の表記(`role.old`/`allow:web` のようなパス記法)はこれで十分か。表の中のキー単位の除去(`role.x.write` の1要素)は要るか。最初は表ごとと配列項目だけにして、要ると分かってから足す方向か。
2. `backup`・`handover` のような絶対パスを含む表のマージで、キットが `<compartment>` 以外のプレースホルダを要するか。現行は `status` の `fill` が `<config>`・`<compartment>` を置き換えるだけ。足りない例があれば洗い出す。
3. マージを cpt_client に出すか。中核の外のプログラムが「採用するとどうなるか」を前もって計算したい需要がありうるが、最初は中核だけに置き、需要が確かめられてから `cpt_client` に下ろすかを決める。
