# 最初の仕事を登録して成果物を受け取る

> **すぐに仕事を頼みたいとき**は、`cpt do 議事録を作って 会議.txt` のように、やりたいこととファイルを渡してください。準備は cpt が示し、一度確認して始めます（[やりたいことから始める](reference/start.md)）。このページは、その中で起きることを1つずつ手で試すためのものです。

CPT は、仕事の目的、確認する条件、実際に提出されたファイルを区画ごとに記録します。最初は架空の数字を使って、1件の仕事（Work）を自分で作り、提出し、受理します。LLM の契約や自動化の設定は不要です。

## 1. 最初の区画を作る

macOS / Linux の通常の端末で、リポジトリのルートから始めます。[ビルドの前提](../README.md#demo)を確認してください。インストール済みなら最初の行は省けます。

```sh
cargo install --locked --path .
cpt --version
repo="$PWD"
demo=$(mktemp -d) && cd "$demo" || exit 1
touch .cpt-root.toml
cpt guide
cpt new company-a
cd company-a
cpt guide
```

管理ルートは `.cpt-root.toml` があるフォルダです。`company-a` が作業区画です。`guide` の `stage` が `create` から `allow` に進みます。既存の設定によっては先に `extensions` が出ます。手動の例は `manual` に沿って続けられます。作業を中断したら、同じ区画で `cpt work list` と `cpt queue` を確認してください。

- **AI と相談しながら進める**場合は [MCP の設定](../projects/cpt-ai/mcp/SETUP.md) か [ローカルランナー](../projects/cpt-ai/README.md) を使います。`/status` はモデルを呼ばずに環境を確認できます。
- **画面で進める**場合は [Console](../projects/console/README.md) を別途導入し、管理ルートで `cpt-console init`、`cpt-console check`、`cpt-console gui` の順に実行します。設定のホームで区画ごとの準備状況を、作業画面で成果物を確認できます。

### 案内が進まないとき

- `select` では `compartments` から作業先を選び、`cpt guide --compartment company-a` のように指定します。入れ子の区画では、今いる場所に最も近い有効なラベルを使います。案内の `folder` に移動してから作業してください。
- `connections` では、手元の端末で `cpt connections list` を実行し、区画の `allow` と照合します。設定エラーの詳細に設定値が含まれ得るので、出力をそのまま AI に渡さないでください。
- `install` は指定したキットが未導入です。[キットの手順](#kits)で配置先と必要な区画を確認します。

## 2. 成果物を作って提出する

```sh
cpt work open --goal "削減額をまとめる" --artifact work/summary.md --ask "数字の根拠は妥当か"
cpt work list
```

新しい区画なら最初の ID は `w1` です。以降は `open` の出力の `work` を使います。`list` の `next` には次の操作が出ます。最初にファイルを作り、条件番号 0 の証跡として内容のハッシュを記録します。

```sh
printf '%s\n' '500円から400円になり、100円削減。' > work/summary.md
cpt work evidence w1 0
cpt work deliver w1
cpt queue
```

`evidence` の `ok` が true、`deliver` の `status` が `delivered` になり、キューに受理の判断が出ます。提出後は `cpt work list --status delivered` で探します。提出前に内容を変えたら証跡を取り直します。

## 3. 内容を確認して受理する

```sh
cat work/summary.md
cpt work review w1
```

500 − 400 = 100 を確認します。この例では `satisfied?` に `y`、`verdict` に `accept` と答え、メモは空のまま Enter を押します。直してもらうときは `rework` と理由を入力します。

```sh
cpt work show w1
cat out/summary.md
cpt queue
cpt audit verify
```

`accepted` になり、`out/summary.md` に同じ内容があり、この仕事の判断がキューから消え、監査の `ok` が true なら完了です。`work show` は区画の中から実行します。

## 4. 次の仕事を AI に任せる

`cpt llms` で候補を確かめ、[接続先](reference/network.md#allow) と [隔離の範囲](reference/agents.md#limits) を読み、区画の `.label.toml` の `allow` に利用する接続名だけを指定します。例は `allow = ["codex"]` です。`cpt guide` は既定の接続を先頭に表示します。`cpt run --print` で計画を確認し、`cpt run` で区画用のアカウントにサインインします。検出と起動計画だけではログインやモデルの利用は確認できません。

新しい Work で `--artifact work/next.md` を指定し、区画で起動した AI に「500円から400円への変化を1行で work/next.md に書いて」と頼めます。提出とレビューは上と同じです。役割を用意したら [`cpt work run --role`](reference/work.md#run-work) で直接渡せます。会話を窓口にまとめる場合は [Desk](../projects/desk/README.md) を使います。

<a id="kits"></a>

## 5. 繰り返す仕事をキットにする

| やりたいこと | キット |
|---|---|
| 会議の記録を作り、宿題を追う | [議事録](../kits/meeting-minutes/README.md) → [宿題の追跡](../kits/action-tracker/README.md) |
| 新着を整理し、定期的に報告する | [受信箱の振り分け](../kits/inbox-triage/README.md) ・ [定期集計](../kits/periodic-digest/README.md) ・ [報告書](../kits/report-writing/README.md) |
| 予定に合わせて取り込む | [予定取り込み](../kits/scheduled-intake/README.md) |
| 契約や決定との整合性を調べる | [契約レビュー](../kits/contract-review/README.md) ・ [決定との照合](../kits/decision-conformance/README.md) ・ [統制の証跡](../kits/compliance-evidence/README.md) |
| 納品物、知識、ソフトウェアを作る | [納品物](../kits/deliverable-factory/README.md) ・ [知識](../kits/knowledge-factory/README.md) ・ [開発](../kits/software-factory/README.md) |
| 顧客との契約を終える | [引き渡し](../kits/customer-offboarding/README.md) |

議事録の例です。スキルは全区画から読める `common` に置きます。既存の共通区画がある場合は `new common` を省きます。キットのインストールは運用者の設定にも影響するので、必要なものだけ入れてください。

```sh
cd "$demo"
cpt new common
kit="$repo/kits/meeting-minutes"
cpt kit check "$kit"
cpt kit install "$kit"
cpt ext status
cpt guide --compartment company-a --kit meeting-minutes
```

1. `cpt kit adopt meeting-minutes --compartment company-a` でキットの要求を採用します。ラベルと connections.toml にはマージされ (既存の値は上書きせず、衝突は列挙されます)、方針の規則は `cpt queue` に提案として出ます。提案があれば `cpt queue` で内容を確認し、一語 (apply) で適用します。
2. 拡張の差分をすべて確認し、承認できる場合のみ端末で `cpt ext accept` を実行します。
3. 本人が対話端末で登録します。練習用の定義は `cpt def add company-a "$kit/examples/minutes-format.toml"` で登録します。実務では自社に合わせます。
4. `cpt guide --compartment company-a --kit meeting-minutes` で `extensions_accepted`、`kit.all_adopted`、`kit.missing_required` を確認します。`cpt kit status` の終了コード 0 はラベルなどの要求と定義の充足を表します (未設定の間は 1 です)。AI の起動と拡張の承認は別に確認します。

```sh
cpt intake put company-a transcripts --name weekly.md --text '[10:00] 来週は見積を確認します。'
cpt intake poll --no-run --compartment company-a
cpt work list --compartment company-a
```

`minutes@1` の Work ができたら、AI を起動せずに取り込みまで確認できました。実行する場合は設定を確認した上で `next` のコマンドを使います。

## 6. 運用を見直す

まずは `cpt queue` で自分が判断します。繰り返す判断が見えたら [規則の影モード](reference/autonomy.md) で人の判断と比較し、`cpt autonomy digest` で結果を確認してから委任する範囲だけ live にします。`cpt autonomy init` の既定のひな形は live の規則を含みます。導入前に `cpt autonomy templates` を確認してください。

差し戻しが多い業務は [Workflow の履歴と訂正](../projects/workflow/README.md)、費用は `cpt cost --by compartment,month` で見直せます。例のフォルダは `$demo` に残ります。作業が済んだら `cd "$repo"` で戻れます。
