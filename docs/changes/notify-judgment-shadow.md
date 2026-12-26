# 通知判定層（cpt-notify、shadow）を追加

## 以前の動作

判断待ち（`cpt queue`）、期限（`cpt agenda`）、ループ停滞（`cpt loop`）はそれぞれ一覧で見られましたが、「いま知らせるか、まとめて後で知らせるか、黙るか」を決める仕組みはありませんでした。外部のサポート役や運用プログラムが各一覧を自分で読み、重複排除・静穏時間・頻度上限・再通知の条件を各自で実装する必要がありました。

## 新しい動作

拡張プログラム `projects/notify`（`cpt-notify`）を追加しました。中核（`src/`）は変更していません。安定したコマンド（`label show`、`queue list`、`agenda`、`hold list`、`loop list`、`audit follow`、`settings`、`store`）だけを使います。

- 候補の生成: 現在の状態から `queue_decision`（開いている判断待ち）、`deadline`（方針の窓の中にある開いた予定・期限）、`loop_stalled`（停滞中のループ）の候補を作ります。解消済みのものは候補になりません。
- 判定: 人が書く方針（`<config>/ext/notify.toml`）の決定的な規則で `notify` / `batch` / `silent` と理由コードを決めます。hold 優先、理由の消滅、再通知の回数上限と最小間隔は方針で緩められません。既定値は静か寄りです（静穏時間 23:00–07:00、緊急でない通知は直近24時間で3通まで、同じ事実は最大2回・24時間間隔）。
- 台帳: 決定（黙ったもの含む）と事実ごとの通知履歴を `cpt store`（拡張 `notify`、区画スコープ）に記録します。`tick` が重なっても、同じ事実を二度知らせず、回数も失いません。決定は30日残ります。通知回数の数え上げだけは内容を含まない operator スコープを使います（書かない場合は区画ごとの履歴から数えます）。`[cpt] scopes` に書いていない区画は判定せず、出力に名前を出します。
- **shadow 段階**: `cpt-notify tick` は決定を記録して表示するだけで、送信は一切しません。`candidates` は記録なしの判定案、`decisions` は決定履歴、`check-settings` は方針ファイルの検証です。
- スキーマ `cpt.notify-candidate/1`、`cpt.notify-decision/1`、`cpt.notify-tick/1`、`cpt.notify-settings/1` を `projects/notify/schemas/` に追加しました。
- 形式モデル `docs/formal/projects/notify_judgment.py` で、hold 中は決して知らせないこと、同じ事実は再通知の条件なしに二度知らせないこと、理由が消えたら知らせないこと、重なった `tick` や途中で止まった `tick` でも回数と1日の上限を守ることを確かめています。
- どの hold が区画を静かにするかの判定は `cpt_client::hold::quiets` の1つにし、`cpt-companion` も同じものを使います（`cpt-companion` の動作は変わりません）。

## 移行

既存の設定・データへの影響はありません。使う場合は `<config>/ext/notify.toml` に方針と `[cpt] scopes`（台帳を持つ区画と `operator`）を書き、`cpt ext accept` で受け入れてください。書き方は `projects/notify/README.md` にあります。出口への接続（チャネル送信、イベント push）と人の反応の記録は次の段階です。
