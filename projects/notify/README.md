# cpt-notify — 通知判定層（shadow）

判断待ち（`cpt queue`）、期限（`cpt agenda`）、ループ停滞（`cpt loop`）から「知らせる候補」を作り、人が書く方針（`<config>/ext/notify.toml`）の規則で **今知らせる／定時にまとめる／黙る** を決め、決定と理由を台帳（`cpt store`、拡張 `notify`）に記録します。

**いまは shadow 段階です。** 決定は記録と表示だけで、送信は一切しません。決定ログを見て方針を調整してから、出口（チャネル送信、イベント push）へ接続します。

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
batch_within_days = 7           # 期限がこれ以内なら候補にする（まとめる）

[[rule]]                        # 種類ごとの基本判定（任意）
kind = "loop_stalled"           # queue_decision | deadline | loop_stalled
verdict = "notify"              # notify | batch | silent

[cpt]
scopes = ["company-a", "operator"]  # 台帳を持つ区画と、頻度管理の operator
```

書かない項目は静か寄りの既定値になります。知らない項目はエラーになります（打ち間違いで通知が黙って広がったり狭まったりしないため）。

## 使い方

```sh
cpt-notify check-settings   # 方針ファイルの検証
cpt-notify candidates       # 候補と判定案を表示（記録しない）
cpt-notify tick             # 判定して台帳に記録し、決定を表示（送信しない）
cpt-notify decisions        # 記録済みの決定履歴（新しい順）
```

`--compartment <c>` で区画を絞れます。`tick` は OS のタイマーや `cpt loop` から定期実行する想定です。

## 判定の規則

上から順に評価します。最初の3つは方針で緩められません。

1. **hold 優先**: 区画（または `all`）に hold があれば黙る
2. **理由の消滅**: 判定時点で解消済みなら黙る（候補自体が現在の状態から作られるので、解消したものは候補になりません）
3. **再通知の条件**: 同じ事実は、回数上限と最小間隔を満たすまで二度知らせない。沈黙を理由に間隔は詰めません
4. 種類ごとの基本判定（`[[rule]]`）
5. 緊急度: 期限超過・期限接近・ループ停滞・長く待つ判断待ちは知らせる。先の期限と新しい判断待ちはまとめる
6. 静穏時間と1日の上限: 緊急でない通知は定時へ回す（期限超過だけは静穏時間でも知らせる判定になります）

決定には理由コード（`hold_active`、`already_notified`、`quiet_hours`、`deadline_within_24h` など閉じた語彙）と理由文が付き、黙った決定も含めてすべて台帳に残ります。

## 境界

- 判定層は権限を付与しません。候補の要約は、運用者が `cpt queue` / `cpt agenda` / `cpt loop` で既に見られるメタ情報だけで、区画のファイル内容は含みません。
- 台帳は区画ごとに分かれます。区画をまたぐのは、内容を含まない通知回数の数え上げ（operator スコープ）だけです。`operator` を scopes に書かない場合は、区画ごとの決定履歴から数えます。
- 監査ログのカーソル（どこまで見たか）を operator スコープに記録します。候補の生成は現在の状態から行うため、カーソルは進捗の記録です。

スキーマ: `schemas/cpt.notify-candidate-1.schema.json`、`cpt.notify-decision-1.schema.json`、`cpt.notify-tick-1.schema.json`、`cpt.notify-settings-1.schema.json`。
形式モデル: `docs/formal/projects/notify_judgment.py`（hold 中は決して知らせない、同じ事実は条件なしに二度知らせない）。
