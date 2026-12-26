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
cpt-notify feedback <fact-key|candidate-id> --verdict useful|too-early|too-late|unneeded|acted [--note <text>]
                            # 判定への人の反応を記録する
cpt-notify observe          # 状態から反応を導出して記録する（下記）
cpt-notify report           # 集計と方針変更の提案を表示する（適用はしない）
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

## フィードバックと方針の改善

判定が当たっていたかを台帳に残し、方針の調整につなげます。反応には2つの出所があり、混ぜません。

- **人の反応**（`feedback`）: `useful`（知らせてよかった）、`too-early`、`too-late`、`unneeded`（知らせなくてよかった）、`acted`（対応した）を、fact-key か candidate-id で記録します。同じ事実への新しい記録が、その人の現在の評価になります。
- **観測**（`observe`）: 状態から導出します。知らせる／まとめる判定の事実が候補でなくなれば `resolved`（判断待ちが答えられた、期限が settled した、ループが回復した等。本人が対応した証明ではありません）、7日たっても開いたままで人の反応がなければ `no_response` を記録します。同じ事実への観測は一度だけです。`tick` の後に定期実行する想定です。

`report` は、有用率（人の評価のうち `useful` の割合、種類ごとにも）、反応の内訳、黙った決定の事後検証（理由コード別の件数と、黙る／まとめる判定のあとに緊急になった・`too-late` と言われた事実＝見落としの候補）を表示します。

あわせて、方針ファイルの変更**提案**を表示します。提案が出るのは、同じ種類の事実3件以上に同じ訂正（`unneeded` / `too-early` / `too-late`）が付いたときだけです。観測した反応、とくに沈黙（`no_response`）だけでは決して提案しません。提案は差分（TOML断片）と根拠の件数を示すだけで、**自動適用はしません**。方針を変えるのは、人が `<config>/ext/notify.toml` を編集して `cpt ext accept` したときだけです。

反応の記録は区画ごとの台帳に180日残ります。

## 同時実行と失敗

- `tick` が重なっても、同じ事実を二度知らせず、回数も失いません。事実と決定は区画ごとに1つのトランザクションで書き、読んだ後に変わっていれば判定し直します。
- 1日の上限の枠は、operator スコープの1つのトランザクションで取ります。`operator` を scopes に書かないと、重なった `tick` が合わせて上限を超えることがあります。
- 台帳に書けなかった区画は出力の `failed` に理由と一緒に出し、ほかの区画は記録して、終了コード 2 で終わります。

## 境界

- 判定層は権限を付与しません。候補の要約は、運用者が `cpt queue` / `cpt agenda` / `cpt loop` で既に見られるメタ情報だけで、区画のファイル内容は含みません。他の区画の情報を含む質問（`carries`）は、文面を写しません。
- 台帳は区画ごとに分かれます。区画をまたぐのは、通知の時刻と、内容を読めない識別子（ハッシュ）だけです（operator スコープ）。`operator` を scopes に書かない場合は、区画ごとの決定履歴から数えます。
- 監査ログのカーソル（どこまで見たか）を operator スコープに記録します。候補の生成は現在の状態から行うため、カーソルは進捗の記録です。

スキーマ: `schemas/cpt.notify-candidate-1.schema.json`、`cpt.notify-decision-1.schema.json`、`cpt.notify-tick-1.schema.json`、`cpt.notify-settings-1.schema.json`、`cpt.notify-feedback-1.schema.json`、`cpt.notify-report-1.schema.json`。
形式モデル: `docs/formal/projects/notify_judgment.py`（hold 中は決して知らせない、同じ事実は条件なしに二度知らせない、`tick` が重なっても途中で止まっても回数と上限を守る）。
