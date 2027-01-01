---
type: design-note
state: implemented
checked: 2027-01-01
---
# コンソールの「今日」画面：一日の作業を画面だけで

> 設計の記録です。仕様ではありません。現在の仕様は [projects/console/README.md](../../../projects/console/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

`cpt-console gui` を開くと最初に出る **今日** レイアウトの設計メモです。人がその日にすることを、端末に戻らずにこの画面で済ませられるようにします。中核（`src/`）は変えていません。コンソールの組み込みパネルと、拡張パネル（プログラムパネル）の一般的な仕組みだけで作っています。

その後、タブを目的別に分け、規則・ループ・保留・予算は「任せる」「見守る」へ移しました。いまの構成は [projects/console/README.md](../../../projects/console/README.md) にあります。以下は作ったときの設計の記録です。

## 調べたもの

| 製品 | 取り入れたこと | 出典 |
|---|---|---|
| Hermes Agent（Nous Research）の Web ダッシュボード | 127.0.0.1 だけで開き、一度だけ使えるリンクで入る。セッション一覧と、Linear 風のカンバン（タブとして足すプラグイン） | [Web dashboard](https://hermes-agent.nousresearch.com/docs/user-guide/features/web-dashboard)、[hermes-webui](https://github.com/nesquena/hermes-webui)、[構成の解説](https://yoniebans.github.io/hermes-architecture/) |
| OpenClaw の Control UI（2026.8.1 の新しい Web UI） | 会話が中心。注意が要るセッションに印（attention chips）を付け、承認・ファイル・設定を会話のすぐ横に置く。cron の一覧と実行履歴、実行の承認 | [Control UI](https://docs.openclaw.ai/web/control-ui.md)、[The new web UI](https://docs.openclaw.ai/releases/2026.8.1/the-new-web-ui.md) |
| Linear のトリアージと受信箱 | キーだけで捌く：J/K で移動、1 で受理、2 で却下、H でスヌーズ、`G` `I` で受信箱へ。優先度で並べる | [Triage](https://linear.app/docs/triage)、[Inbox](https://linear.app/docs/inbox.md) |
| OpenAI Codex アプリのレビュー | 自動で動いた結果はレビューのキューに入り、差分に行ごとのコメントを付けて返す。承認は1回だけかセッション中ずっとかを選ぶ | [Review](https://developers.openai.com/codex/app/review.md) |

Devin・Cursor・Claude の Projects などにも共通する点は次のとおりです：エージェントの作業は**スレッド（カード）**として見える、**人を待っているもの**が数で目立つ、**レビュー**は成果物の上で行う、自動で決めたことは**あとから抜き取りで確かめる**。

## cpt への当てはめ

| 共通する型 | cpt の概念 | 今日の画面で |
|---|---|---|
| 受信箱・トリアージ（Linear） | `cpt queue`（受理・送信・振り分け・質問） | 「あなたを待つこと」：↑↓で行を選び、`a` で最初の操作（答える・受理する）、Enter で詳細 |
| 会話とスレッド、注意の印（OpenClaw・Hermes のカンバン） | cpt-desk の窓口とスレッド | 「窓口とスレッド」：状態ごとのレーン（待ち・動いている・報告済み・止まった）。カードから「続きを頼む」「閉じる」、上の「窓口に話す」 |
| レビューのキュー（Codex） | Work の判定と成果物のレビュー（`work review`） | 「判定を待つ作業」：納品された Work を開き、行を直し・文にコメントして新しい回として保存 |
| 自動の判断の抜き取り | `cpt autonomy digest` と `cpt autonomy check` | 「規則が決めたこと」：確認待ちの抜き取りを先頭に。「同意する」「同意しない」（メモつき） |
| cron の一覧と実行履歴（OpenClaw） | `cpt loop list` と `cpt loop watch` | 「ループ」：最後の実行・成功・連続失敗、止まったものは赤。ループの監視が遅れていれば知らせる。「止める」「止めるのをやめる」 |
| 止める・再開 | `cpt hold` / `cpt unhold` | 「保留」と各ループの行から。止めるのは誰でも（理由つき）、解くのは人だけ |
| 予定 | `cpt agenda` | 「予定」：期限切れ・24時間以内を数える。足す・済みにする・変える |
| 費用 | `cpt cost` の `budgets` | 「予算」：コンパートメントごとに今月の使った割合。80% で黄、100% で赤 |
| ひと目で分かる板 | ほかのパネルのバッジ | 一番上の「今日」タイル：0 でないものから片付ける。押すと該当するレイアウトへ |

## 見た目と操作

- **色は状態だけに使います**：緑＝済み・正常、黄＝あなたを待つ、赤＝止まった・失敗・超過、青＝動いている、灰＝まだ・影。表の行・カード・タイルの左端の帯と、レーンの点に出ます。色だけに頼らず、必ず文字（「止まった」など）と数も並べます。
- **数**：パネルの見出しにバッジ、レーンに件数、今日のタイルに数を出します。
- **キー**：`g t` で今日の画面、`j`/`k` でパネル間、↑↓ で行やカードの間、`a` で選んだ行の最初の操作、Enter で詳細、`/` で絞り込み、`r` で読み直し、`?` でキーの一覧。
- **ライト・ダーク**と配色は Kyberion の UI キットのトークンを使い、コントラストはキットの基準に従います。外部の CDN は使わず、資産はコンソールに同梱です（CSP は `script-src 'self'`）。
- **ラベルは日本語**（`locale = "en"` で英語）。

## 拡張：プログラムパネル自身の操作（`program`）

窓口に話しかける・スレッドを続けるといった操作は、cpt のコマンドではなく cpt-desk のものです。そこで、拡張パネル（`<config>/ext/console.toml` の `[[panel]]` で登録し、sha256 で固定して `cpt ext accept` した外部プログラム）が、自分の操作を `{"kind":"program","panel":…,"name":…,"fields":[…]}` として出せるようにしました。

- 画面から届いた内容は信用しません。コンソールはそのパネルを**もう一度動かし、いまもその名前の操作が出ているか**を確かめ、**そのとき宣言された欄だけ**を受け付けます（4000字まで、制御文字なし、選択肢・必須を確認、宣言のない欄は断る）。
- 通ったら、パネルのリクエストに `action: {name, input}` を添えてもう一度動かし、その答え（新しいパネル）を表示します。プログラムは、ふだんの拡張パネルと同じ制限（環境変数を消す、ツリーの根で動く、時間と出力の上限）で動きます。
- 人の許可（`CPT_CONSOLE_GRANT`）が要る cpt の操作は、これまでどおり `person` の操作として、コンソールの許可リストを通ります。プログラムパネルがその許可を受け取ることはありません。

cpt-desk は `cpt-desk panel` でこの形を話します（projects/desk/README.md）。登録されていなければ、「窓口とスレッド」の枠には登録のしかたが出ます。

## まだ端末が要ること

- `cpt-console gui` の起動と `cpt console grant`。人の許可は、端末で人が起動したコンソールにだけ与えられます。標準入力が端末でないときと `--view-only` は見るだけです。許可は画面からは出せません。
- 見るだけの画面での人の操作。待ち行列の回答、作業の判定、`cpt ext accept` などは「端末で答える」「端末で判定する」「端末で確かめて承認する」で、決まったコマンドだけを入れた端末を開きます。
- 許可がある画面では、その操作を画面で実行します。`cpt queue answer`、`cpt work review`、`cpt ext accept`、`cpt agenda`、`cpt unhold`、`cpt autonomy check`、`cpt hold`、`cpt stop`、`cpt release`、`cpt decisions` などです（全部は `projects/console/src/actions.rs` の `PERSON`）。
- `cpt loop watch schedule install` と `cpt loop` の登録（OS のスケジューラーに書くので、人が端末で行います）。画面には、そのためのコマンドをコピーするボタンがあります。
- `PERSON` に無い人だけの操作（`cpt close`、`cpt share` など）。コンパートメントの作成（`cpt new`）は、許可がある画面の設定から行います。
