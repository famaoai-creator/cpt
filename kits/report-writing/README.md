# キット `report-writing`：資料の下書き

取締役会資料、上位向けの進捗報告、提案書の下書きを作る一式です（`cpt.kit/2`）。人がブリーフ（何のための資料か、読み手、会議日、事実と資料）を置くと、資料の Work が1つ開き、書き手が構成のある Markdown を書き、確認役がコンパートメントの書き方の規則に照らして確かめます。機械で決められる点は `report-lint` が確かめ、受理した資料は `render-report` が1つの HTML にします。

コンパートメントごとに違うもの（資料の種類と節、題の長さ、使わない言い回し、デザイン）はキットに入れません。各コンパートメントが型付きの定義（`cpt def add`）で入れます。型の中身は [`types/`](types/) に、架空のコンパートメント `example-co` の例は [`examples/`](examples/) にあります。

PowerPoint への出力はこのキットに入れていません（後の段階です）。HTML は印刷して配れる形にしてあります。

## プログラムの約束

`bin/` のプログラムは cpt と同じ約束で答えます。終了コードは 0 が済んだ、1 が見つけた（`report-lint` の指摘）、2 がエラー（入力が読めない、UTF-8 でない、定義の形が違う）です。思わぬ失敗も 2 のエラーで、1（見つけた）にはなりません。エラーは標準エラーに `cpt.error/1` の1行で出し、標準出力には答えの JSON だけを出します。cpt の約束は Python のクライアント `bin/cpt_client.py` に従います。これは `crates/cpt-client/python/cpt_client.py` の写しです（試験が同じ内容であることを確かめます）。デザインと HTML のページは、同じく写しの `bin/cpt_page.py` が作ります（議事録のキットと同じ部品です）。定義の値の読み方は `bin/reportlib.py` にあります。

定義は必ず cpt から渡します。プログラムの `--style`・`--design` には、`cpt def show <c> <型> <名前>` の答え（`cpt.def-show/1` の JSON）を保存したファイルを渡します。定義の TOML ファイルをそのまま渡すと、エラーで断ります（cpt が確かめて見せた内容だけを使うため）。

## 入れる

```sh
cpt kit check kits/report-writing
cpt kit install kits/report-writing           # skill を common/knowledge/skills/ へ、プログラムを <config>/kits/report-writing/bin/ へ
cpt ext accept                                # 人：入れたプログラムを受け入れる
cpt kit status report-writing --compartment <c>   # ラベルに採る表と、足りない定義
cpt def add <c> report-style.toml             # 必須：cpt.report-style/1
```

| 型 | 要否 | 使うもの | 中身 |
|---|---|---|---|
| `cpt.report-style/1` | 必須 | report-writer、report-check、report-lint | [types/report-style.md](types/report-style.md) |
| `cpt.design/1` | 任意 | render-report（無ければ素の HTML） | [types/design.md](types/design.md)（議事録のキットと同じ型） |

`cpt kit status` は必須の型が無い間、終了コード1で `missing_required` に `cpt.report-style/1` を出します。

### ラベルに採る表（要求）

キットはラベルを書きません。`cpt kit status` が示す次の表を、人がそのコンパートメントの `.label.toml` に採ります。

- `[intake.briefs]`（`drop`）：ブリーフを置く場所 `inbox/briefs/`。
- `[intake.sources]`（`drop`）：ブリーフが引く資料（数字、状況のメモ、前の資料）を置く場所 `inbox/sources/`。レシピは無く、Work は開きません。
- `[intake.reviews]`（`drop`）：人のレビューの回（cpt-console が保存1回ごとに書く `<sid>--<work>--review-NNN.json`）を置く場所 `inbox/reviews/`。レシピは無く、Work は開きません。レビューは同じ資料の Work を差し戻します（資料1つに Work 1つ）。
- `[recipe.report]`：置いたブリーフ1つにつき、資料の **Work を1つ** 開きます。成果物は `work/reports/<sid>.md`（Markdown）だけです。HTML はこの成果物から作る派生物で、別の Work は作りません。`rounds = 2`、`daily = 5`。
- `[role.report-writer]`：`work/reports` だけに書く。シェルなし、接続なし、skill `report-writer`。
- `[role.report-check]`：何も書かない確認役。skill `report-check`。

## 流れ

1. **ブリーフを置く**：人が `inbox/briefs/<名前>.md` にブリーフを置きます（[例](examples/brief.md)）。冒頭に `種類`（`[[kind]]` の名前）、`読み手`、`会議日`、`目的`、`資料` を書きます。資料は `inbox/sources/` に置きます。セッションの外のプログラムから置くなら、安定した表面の `cpt intake put <c> <源> --name <名前> --text <文>` を使います。

   ```sh
   cpt intake put example-co sources --name aoba-status-2026-12.md --text "$(cat aoba-status-2026-12.md)"
   cpt intake put example-co briefs --name aoba-update-2026-12.md --text "$(cat brief.md)"
   ```

2. **report-writer**：`[recipe.report]` が Work を開き、書き手が `cpt.report-style/1` に沿って `work/reports/<sid>.md` を書きます。ブリーフと資料だけから書き、数字と主張のすべてに `[source: <ファイル名>]` を付け、分からないことは推測せずに `【要確認】` と書きます。
3. **report-check**：確認役がブリーフ・資料・書き方と突き合わせ、`ACCEPT` か `CONCERNS`（直し方つき）を返します（`rounds = 2`）。受理は人か、人が書いた規則です。
4. **lint**：受理の前に、機械で決められる点を `report-lint.py` で確かめます（セッションの外で。確認役にはシェルを渡していません）。

   ```sh
   cpt def show <c> cpt.report-style/1 default > style.json
   python3 <config>/kits/report-writing/bin/report-lint.py work/reports/<sid>.md \
     --style style.json --sources inbox/sources --sources inbox/briefs
   ```

   見つけるもの（`cpt.report-lint/1`、見つけたら終了コード1）：

   | 規則 | 内容 |
   |---|---|
   | `title-missing` / `title-too-long` | 題（`# `）が無い、`title.max_chars` より長い |
   | `header-missing` | `header_fields` の項目が冒頭に無い |
   | `kind-unknown` | 冒頭の種類が書き方に無い |
   | `section-missing` / `section-order` | 種類の節が無い、順番が違う |
   | `too-many-sections` | 節が `max_sections` より多い |
   | `summary-not-first` | `summary_first` なのに最初の節が `summary_section` でない（結論を先に） |
   | `banned-phrase` / `alarm-word` | 使わない言い回し（例「前回報告」）、警告・煽りの言葉（「」の中の引用は除く） |
   | `no-source` | 数字のある行に `[source: …]` が無い（`【要確認】` の行は除く） |
   | `unknown-source` | `--sources` のフォルダーに無いファイルを引いている |
   | `number-not-in-source` | 行の数字が、引いた資料のどこにも無い（カンマと先頭の0は除いて比べる） |
   | `done-no-source` / `done-not-in-source` | 「完了」などの語に引用が無い、引いた資料が完了と書いていない（「完了予定」は計画として扱う） |
   | `date-before-meeting` | 予定の節（`schedule_sections`）の日付が会議日より前 |

   `【要確認】` の数は `unknowns` に出します（指摘ではありません。人が埋める箇所の数です）。種類は `--kind`、無ければ冒頭の `種類`、それも無ければ書き方の唯一の種類です。会議日は `--meeting-date`、無ければ冒頭の `会議日` です。引いた資料が本当にそう書いているか、主語・目的語、節に一つの考えか、ページ数は、確認役が確かめます。

5. **HTML にする**：受理した資料を1つの HTML にします。

   ```sh
   cpt def show <c> cpt.design/1 <名前> > design.json      # 任意
   python3 <config>/kits/report-writing/bin/render-report.py \
     work/reports/<sid>.md out/report-<sid>.html --design design.json [--hide-sources]
   ```

   デザインが無ければ素の HTML です。資料の中のリンクは文字として出し、Content-Security-Policy で外部リソースをブロックします。ピン留めしたロゴがある場合は、`--assets` に画像の基準ディレクトリを渡すと HTML 内に埋め込みます。外部参照を含むデザインの値は使わず、`ignored_tokens` に出します。`[source: …]` は小さく出し、`--hide-sources` で外せます（引用の要らない読み手向けの写し）。`【要確認】` は目立たせ、数を `unknowns` に出します。結果は `cpt.report-render/1`（出力のパスと SHA-256）です。

6. **レビューと更新**：議事録のキットと同じ流れです。人が cpt-console でレビューを保存すると `inbox/reviews/` に回のファイルができ、人が同じ Work を差し戻します。書き手は全部のコメントと修正を反映し、`work/reports/<sid>.review-log.md` に `## Round N` と `C1…`・`E1…` の行を追記します。

## 資料の決まり（skill に書いたこと）

- **ブリーフと資料だけから書く**：記憶やほかのコンパートメントの情報は使いません。
- **数字と主張には出典を付ける**：`[source: <ファイル名>]`。数字は資料のとおりに書き、計算・丸め・推測で補いません。
- **完了と書くのは資料が完了と書いているときだけ**：計画・方針は実施ではありません。
- **分からないことは `【要確認】`**：推測で埋めません。
- **結論を先に、一つの節に一つの考え**：最初の節は要旨。上位向けの報告は、できていることを先に、課題は事実と対応で書き、警告の言葉で強調しません。
- **主語・目的語を省かない**：誰が、何をしたかを書きます。
- **予定の日付は会議日以降**。

`report-lint.py` は、このうち機械で決められるものを確かめます。

## 入っているもの

| パス | 種類 | 内容 |
|---|---|---|
| `kit.toml` | 宣言 | `cpt.kit/2`、`[requires]`、ラベルの要求 |
| `skills/report-writer/` | skill | ブリーフと資料から資料の下書きを書く |
| `skills/report-check/` | skill | 下書きをブリーフ・資料・書き方に照らして確かめる |
| `bin/report-lint.py` | プログラム | 資料を書き方に照らす機械的な確認（題、節、言い回し、出典、数字、完了、日付） |
| `bin/render-report.py` | プログラム | Markdown の資料 → 1つの HTML（デザイン、ロゴ、出典の表示・非表示） |
| `bin/cpt_client.py` | ライブラリ | Python の `cpt_client`（`crates/cpt-client/python/cpt_client.py` の写し）：渡されたファイルと `cpt def show` の定義の読み方も |
| `bin/cpt_page.py` | ライブラリ | `cpt_page`（`crates/cpt-client/python/cpt_page.py` の写し）：デザイン、固定したロゴの照合、Markdown から HTML へ |
| `bin/reportlib.py` | ライブラリ | 定義の中の一覧と表の読み方 |
| `types/*.md` | 文書 | 定義の型の中身（cpt は解釈しない） |
| `schemas/*.json` | スキーマ | `cpt.report-style/1`、`cpt.report-lint/1`、`cpt.report-render/1` |
| `examples/*` | 例 | 架空の `example-co` の書き方・デザイン・ブリーフ・資料・資料の下書き |

プログラムは Python 3 の標準ライブラリだけを使い、cpt の JSON の答えと渡されたファイルだけを読みます。cpt の状態や監査ログのファイルを直接読まず、ほかのプログラムも起動しません。

## 例を動かす

架空データの例です。定義を登録し、`cpt def show` の JSON を渡します。

```sh
KIT="$PWD/kits/report-writing"
cpt def add example-co "$KIT/examples/report-style.toml"
cpt def add example-co "$KIT/examples/design.toml"
cpt def show example-co cpt.report-style/1 default > style.json
cpt def show example-co cpt.design/1 plain-green > design.json
python3 "$KIT/bin/report-lint.py" "$KIT/examples/report.md" --style style.json --sources "$KIT/examples/sources"
python3 "$KIT/bin/render-report.py" "$KIT/examples/report.md" out/report.html --design design.json
```

`report-lint` は指摘なし（`"ok": true`、`"unknowns": 1`）で終了コード0、`render-report` は `out/report.html` と、その SHA-256 を返します。

## 確認済み件数から割合を計算する

区画の外部プログラムを実行できる担当者が、原資料から独立に確認した件数と、AI が抽出した件数を別々に用意します。両ファイルとも UTF-8 の JSON で、例は `{"part":29,"total":37}` です。1ファイルは最大1 KiB、整数で 0 ≤ part ≤ total、1 ≤ total ≤ 9007199254740991 とします。重複キーや追加項目は受け付けません。

```sh
python3 bin/report-share.py reviewed.json extracted.json
```

一致すると `cpt.report-share/1` の JSON を返します。出力の `percent` は百分率を小数第1位に四捨五入した値（例では 78.4）、`source_sha256` は確認済みファイルのバイト列の SHA-256 です。入力不備や不一致は終了コード2で停止します。同じ集計対象・期間であることや確認済み資料の信頼性は担当者が確認してください。

報告書に使う場合は区画の通常の資料取り込み手順で計算結果も引用元に含め、件数と割合の出典を明記します。元の件数だけを引用して割合を追記すると、数値の出典を検査する設定では指摘を受けます。
