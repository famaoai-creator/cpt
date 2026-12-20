# キット `periodic-digest`：定期ダイジェスト（日次・週次のまとめ）

決まった周期で、コンパートメントの intake 源に届いたものを前回のまとめ以降の分だけ集め、1つの束にして inbox に置き、Work がまとめ（前回からの変化・要対応・参考）を書く一式です（`cpt.kit/2`）。例えば、障害・脆弱性の通知の日次まとめ、ニュースの週次まとめ、組織の朝のまとめに使えます。

考え方は [`scheduled-intake`](../scheduled-intake/README.md) と同じです。運用者のタイマーがセッションの外でプログラムを1回起動し、その結果を drop の intake 項目にします。Work を開くのは通常のレシピです。

コンパートメントごとに違うもの（読む源、周期、節、上限、「要対応」の基準）はキットに入れません。各コンパートメントが型付きの定義（`cpt def add`）で入れます。型の中身は [`types/`](types/) に、架空のコンパートメント `example-co` の例は [`examples/`](examples/) にあります。

## プログラムの約束

`bin/` のプログラムは cpt と同じ約束で答えます。終了コードは 0 が済んだ、1 が見つけた（`digest-collect` の断ったもの、`digest-lint` の指摘）、2 がエラー（入力が読めない、定義の形が違う、セッションの中から起動した）です。思わぬ失敗も 2 のエラーです。エラーは標準エラーに `cpt.error/1` の1行で出し、標準出力には答えの JSON だけを出します。cpt の呼び方は Python のクライアント `bin/cpt_client.py`（`crates/cpt-client/python/cpt_client.py` の写し。試験が同じ内容であることを確かめます）に従います。キットだけの共通部分（計画の読み方、束の形）は `bin/digestlib.py` にあります。

定義は必ず cpt から渡します。`--plan` には `cpt def show <c> cpt.digest-plan/1 <名前>` の答え（`cpt.def-show/1` の JSON）を保存したファイルを渡します。定義の TOML ファイルをそのまま渡すと、エラーで断ります。

## 入れる

```sh
cpt kit check kits/periodic-digest
cpt kit install kits/periodic-digest           # skill を common/knowledge/skills/ へ、プログラムを <config>/kits/periodic-digest/bin/ へ
cpt ext accept                                 # 人：入れたプログラムを受け入れる
cpt kit status periodic-digest --compartment <c>   # ラベルに採る表と、足りない定義
cpt def add <c> digest-plan.toml               # 必須：cpt.digest-plan/1
```

| 型 | 要否 | 使うもの | 中身 |
|---|---|---|---|
| `cpt.digest-plan/1` | 必須 | digest-collect、digest-lint、digest-writer、digest-check | [types/digest-plan.md](types/digest-plan.md) |

`cpt kit status` は必須の型が無い間、終了コード1で `missing_required` に `cpt.digest-plan/1` を出します。周期を `scheduled-intake` の `cpt.cron-schedule/1` で決めない理由は [types/digest-plan.md](types/digest-plan.md#周期を-cptcron-schedule1-で決めない理由) にあります。

### ラベルに採る表（要求）

キットはラベルを書きません。`cpt kit status` が示す次の表を、人がそのコンパートメントの `.label.toml` に採ります。計画の `sources` に書く源（`[intake.alerts]` など）は、そのコンパートメントに前からあるものを使います。

- `[intake.digests]`（`drop`、`first = "emit"`）：`digest-collect.py` が束を置く場所 `inbox/digests/`。初回の取り込みでも項目を扱うよう `first = "emit"` にします。
- `[recipe.digest]`：置いた束1つにつき、まとめの **Work を1つ** 開きます。成果物は `work/digests/<sid>.md`（Markdown）だけです。書き手は `digest-writer`、確認は `digest-check`、2回まで差し戻し、1日3件まで。
- `[role.digest-writer]`：`work/digests` だけに書く。シェルなし、接続なし、skill `digest-writer`。
- `[role.digest-check]`：何も書かない確認役。skill `digest-check`。

## 流れ

1. **集める（セッションの外、運用者のタイマー）**：`digest-collect.py collect` が、計画の `sources` の `inbox/<源>/` の直下にある普通のファイルだけを読みます。リンクや特殊なファイルは読まずに `refused` に出し、`.` で始まる名前（書きかけ）は飛ばし、計画の `skip` に合う名前は `skipped` に出します。1ファイル 8 MiB を超えるもの、UTF-8 でないものも断ります。
2. **選ぶ**：前回の区切り（`cut`）以降に届いた（更新時刻が新しい）もので、前回の束に入っていないものを、古い順に選びます。初回は計画の `period` の分（1時間・1日・7日）だけさかのぼります。`max_items` と `max_bytes` を超える分は次の期間の束に回し、`more: true` と `waiting` に出します。
3. **束にする**：項目ごとに源・名前・届いた時刻・sha256 と、本文（`item_bytes` まで。切ったら `truncated: true`）を1つの Markdown にします。本文は `~~~~text` の囲みに入れ、囲みの長さを本文の中の `~` より長くするので、本文が見出しや囲みを偽れません。束の先頭には計画の節と `action_rule`、前回の束の名前を書きます。
4. **置く**：`cpt intake put <c> digests --name <計画>-<YYYYMMDD[-HH]>.md --file …` で置きます（cpt が drop 源であること、保留が無いこと、名前が新しいことを確かめ、監査に残します）。置けたときだけ、状態ファイル（`cpt.digest-state/1`）に区切りと束の項目を書きます。同名の束が既にある（「is already there」）ときは置けたものとみなし、`inbox/digests/` のその束を読み直して区切りを書きます。状態ファイルを失っても、同じ期間の束から復元できます。
5. **まとめる（セッション）**：次の intake poll が束を取り込み、`[recipe.digest]` が Work を開きます。`digest-writer` が束だけからまとめを書き（すべての行に `[item: <源>/<名前>]`、前回からの変化を先に、「要対応」は `action_rule` に当たるものだけ、分からないものは【要確認】）、`digest-check` が ACCEPT か CONCERNS（直し方つき）で答えます。
6. **確かめる（任意、セッションの外）**：`digest-lint.py` が、節とその順番、すべての行に束の項目の引用があること、束に無い項目を引用していないこと、行数の上限を確かめます。

同じ期間に2回目以降を実行しても、新しい束は置きません（`nothing-new`、または `already-put` で新しい項目は `waiting` に出て次の期間に回ります）。そのため、タイマーを期間より細かく回しても束は期間に1つです。束はその期間で最初に実行したときに置かれるので、まとめが欲しい時刻にタイマーを合わせます。

### タイマーで動かす（セッションの外）

状態ファイルの親フォルダは先に作り、管理ツリーの外に置きます。同じコンパートメントと計画には常に同じ状態ファイルを渡します。計画の答えは、計画を変えたときに保存し直します。

```sh
cpt def show example-co cpt.digest-plan/1 morning-ops > /absolute/operator/digest/morning-ops.json

python3 "$CPT_CONFIG_DIR/kits/periodic-digest/bin/digest-collect.py" collect "$(command -v cpt)" \
  --folder /absolute/tree/example-co --compartment example-co \
  --plan /absolute/operator/digest/morning-ops.json \
  --state /absolute/operator/digest/state.json

cpt intake poll --no-run /absolute/tree        # 取り込みを待たずに確かめるとき
```

macOS では launchd の `StartCalendarInterval`（例：毎朝 7:30）で、Linux では運用者の crontab や systemd ユーザータイマーで、同じ引数を指定します。

```cron
CPT_CONFIG_DIR=/absolute/operator/cpt-config
CPT_STATE_DIR=/absolute/operator/cpt-state
30 7 * * * /absolute/bin/python3 /absolute/operator/cpt-config/kits/periodic-digest/bin/digest-collect.py collect /absolute/bin/cpt --folder /absolute/tree/example-co --compartment example-co --plan /absolute/operator/digest/morning-ops.json --state /absolute/operator/digest/state.json >> /absolute/operator/digest/collect.log 2>&1
```

cpt の各呼び出しは30秒で打ち切ります。セッションの中から起動すると、エラーで断ります（`cpt caller` で確かめます）。

### 注意

- 「届いた時刻」はファイルの更新時刻です。更新時刻を古いまま保ってコピーしたファイルは、区切りより前とみなされ、束に入りません。
- 区切りは、全部を束に入れたときは実行した時刻、上限で残したときは最後に入れた項目の時刻です。同じ時刻の項目は、状態ファイルの項目の鍵（`<源>/<名前>/<sha256>`）で見分けます。
- `refused` が1件でもあると終了コードは1です。源のフォルダ自体がリンクなど読めないときは、何も置かず、区切りも進めません（`status: refused`）。

## プログラム

| プログラム | いつ | 何をする | 出力 |
|---|---|---|---|
| `bin/digest-collect.py collect <cpt> --folder <dir> --compartment <c> --plan <json> --state <file> [--now <iso>]` | タイマー（セッションの外） | 新しく届いた項目を1つの束にし、`cpt intake put` で `inbox/digests/` に置く。`--now` は試験用 | `cpt.digest-collect/1`（`put`・`already-put`・`nothing-new`・`refused`） |
| `bin/digest-lint.py <digest.md> --plan <json> --bundle <bundle.md>` | まとめの後 | 節・順番・引用・行数を決定的に確かめる | `cpt.digest-lint/1`（`section-missing`・`section-order`・`uncited`・`unknown-item`・`too-many`・`bundle-over`） |

状態ファイルの形は `cpt.digest-state/1` です。スキーマは [`schemas/`](schemas/) にあります。

## 例

- 計画：[`examples/digest-plan.toml`](examples/digest-plan.toml)（障害・脆弱性の通知 `alerts` とニュース `news` を毎朝まとめる）
- まとめ：[`examples/digest.md`](examples/digest.md)

## 検証

```sh
cargo test --test periodic_digest_kit
```
