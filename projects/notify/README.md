# cpt-notify — 通知判定層

判断待ち（`cpt queue`）、期限（`cpt agenda`）、ループ停滞（`cpt loop`）から「知らせる候補」を作り、人が書く方針（`<config>/ext/notify.toml`）の規則で **今知らせる／定時にまとめる／黙る** を決め、決定と理由を台帳（`cpt store`、拡張 `notify`）に記録します。

既定は shadow です。決定は記録と表示だけで、送信は一切しません。方針に `[[push.route]]` を書いて受け入れた場合だけ、`notify` / `batch` の決定を宣言済みの外部宛先へ署名つき webhook で push します（下記「イベント push」）。チャネル送信の出口は別途です。

## セットアップ

`<config>/ext/notify.toml` に方針と、状態を持つ範囲を書いて、`cpt ext accept` で受け入れます。

```toml
# <config>/ext/notify.toml
utc_offset = "+09:00"
quiet_hours = ["23:00", "07:00"]
batch_times = ["07:40", "14:40", "20:40"]
daily_limit = 3                 # 緊急でない通知の、直近24時間の上限
renotify_max = 2                # 同じ事実を知らせる回数の上限
renotify_interval_hours = 24    # 再通知の最小間隔
queue_notify_after_hours = 24   # 判断待ちがこれを超えたら知らせる

[deadline]
notify_within_hours = 24        # 期限がこれ以内なら知らせる
batch_within_days = 7           # 期限がこれ以内ならまとめる（どちらの窓にも入らない期限は候補にしない）

[[rule]]                        # 種類ごとの基本判定（任意、1種類に1つ、全区画に効く）
kind = "loop_stalled"           # queue_decision | deadline | loop_stalled
verdict = "notify"              # notify | batch | silent

[cpt]
scopes = ["company-a", "operator"]  # 台帳を持つ区画と、頻度管理の operator
```

判定するのは `[cpt] scopes` に書いた区画だけです。書いていない区画は飛ばし、出力の `unregistered` に名前を出します。

書かない項目は静か寄りの既定値になります。知らない項目はエラーになります（打ち間違いで通知が黙って広がったり狭まったりしないため）。

## 使い方

```sh
cpt-notify check-settings   # 方針ファイルの検証
cpt-notify candidates       # 候補と判定案を表示（記録しない）
cpt-notify tick             # 判定して台帳に記録し、決定を表示（送信しない）
cpt-notify decisions        # 記録済みの決定履歴（新しい順）
cpt-notify pushes           # イベント push の台帳（新しい順）
```

`--compartment <c>` で区画を絞れます。`tick` は OS のタイマーや `cpt loop` から定期実行する想定です。

## 判定の規則

上から順に評価します。最初の3つは方針で緩められません。

1. **hold 優先**: 区画（または `all`）に hold があれば黙る。ループの停滞は、そのループの hold（`loop:<名前>`）でも黙る
2. **理由の消滅**: 判定時点で解消済みなら黙る（候補自体が現在の状態から作られるので、解消したものは候補になりません）
3. **再通知の条件**: 同じ事実は、回数上限と最小間隔を満たすまで二度知らせない。沈黙を理由に間隔は詰めません
4. 種類ごとの基本判定（`[[rule]]`）
5. 緊急度: 期限超過（`cpt agenda` が `overdue` とするもの。終日の期限はその日の終わりに過ぎる）・期限接近・ループ停滞・長く待つ判断待ちは知らせる。先の期限と新しい判断待ちはまとめる
6. 静穏時間と1日の上限: 緊急でない通知は定時へ回す（期限超過だけは静穏時間でも知らせる判定になり、1日の上限にも数えません）。上限の枠は緊急なものから使います

決定には理由コード（`hold_active`、`already_notified`、`quiet_hours`、`deadline_within_24h` など閉じた語彙）と理由文が付き、黙った決定も含めて台帳に30日残ります。

候補は一度に1000件までです。超えた分は緊急でないものから外し、件数を出力の `dropped` に出します。

始まった予定や、仕事が受け入れ済みの期限は候補になりません。停滞したループを `cpt` が判断待ちに入れたお知らせは、ループの停滞と同じ事実なので数えません。

## 同時実行と失敗

- `tick` が重なっても、同じ事実を二度知らせず、回数も失いません。事実と決定は区画ごとに1つのトランザクションで書き、読んだ後に変わっていれば判定し直します。
- 1日の上限の枠は、operator スコープの1つのトランザクションで取ります。`operator` を scopes に書かないと、重なった `tick` が合わせて上限を超えることがあります。
- 台帳に書けなかった区画は出力の `failed` に理由と一緒に出し、ほかの区画は記録して、終了コード 2 で終わります。

## 境界

- 判定層は権限を付与しません。候補の要約は、運用者が `cpt queue` / `cpt agenda` / `cpt loop` で既に見られるメタ情報だけで、区画のファイル内容は含みません。他の区画の情報を含む質問（`carries`）は、文面を写しません。
- 台帳は区画ごとに分かれます。区画をまたぐのは、通知の時刻と、内容を読めない識別子（ハッシュ）だけです（operator スコープ）。`operator` を scopes に書かない場合は、区画ごとの決定履歴から数えます。
- 監査ログのカーソル（どこまで見たか）を operator スコープに記録します。候補の生成は現在の状態から行うため、カーソルは進捗の記録です。

## イベント push

外部サポート役へ決定を届ける出口です。既定は無効で、次の3つが揃ったときだけ送ります。

1. `connections.toml` に宛先が宣言されている（`[moka]` に `kind = "external"`）
2. 区画のラベルの `allow` にその宛先名がある
3. 方針に経路が書かれ、`cpt ext accept` で受け入れられている

```toml
# <config>/ext/notify.toml に追加
[push]
retry_max = 3                   # 1イベントの試行回数の上限（初回含む）
retry_interval_minutes = 30     # 最初の再送待ち。以後は倍々

[[push.route]]
destination = "moka"            # connections.toml の kind = "external" の名前
url = "https://example.invalid/hook"   # https のみ（http はこの機械宛てだけ）
secret_env = "CPT_NOTIFY_PUSH_SECRET"  # 共有秘密を持つ環境変数の名前。秘密自体は書かない
# compartments = ["company-a"]  # 省略時は判定する全区画
# verdicts = ["notify"]         # 省略時は notify と batch。silent は決して送らない
```

- ペイロード（`cpt.notify-push/1`）は決定のメタ情報と1行の要約だけです。区画のファイル内容、`fact_key`、根拠の文面は含みません。他の区画の情報を含む質問の文面は、候補の時点で写されていません。
- egress の判定（宛先宣言とラベルの `allow`）は、キューに入れる時と各試行の時に行います。どちらかを取り除けば push は止まり、拒否は理由つきで台帳に残って再送されません。
- 署名は `x-cpt-signature: sha256=<HMAC-SHA256>` で、対象は `<x-cpt-timestamp>.<本文>` です。`x-cpt-event-id` はイベントごとに安定しているので、受信側はこれで重複を排除できます。再送でも同じ ID です。
- 失敗（接続不可、5xx、408、429）は上限まで再送し、他の 4xx と上限到達は最終失敗として台帳に残ります。秘密の環境変数が無い場合も試行として数え、送らずに記録します。
- `tick` の出力に `push` の集計（queued / sent / refused / failed / retrying）が付き、`cpt-notify pushes` で台帳を見られます。監査ログの生イベントは送りません。送るのは判定を通った決定だけです。

スキーマ: `schemas/cpt.notify-candidate-1.schema.json`、`cpt.notify-decision-1.schema.json`、`cpt.notify-tick-1.schema.json`、`cpt.notify-settings-1.schema.json`、`cpt.notify-push-1.schema.json`。
形式モデル: `docs/formal/projects/notify_judgment.py`（hold 中は決して知らせない、同じ事実は条件なしに二度知らせない、`tick` が重なっても途中で止まっても回数と上限を守る、egress が通らない間は push せず試行は上限まで）。
