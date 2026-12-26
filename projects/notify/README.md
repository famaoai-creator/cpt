# cpt-notify — 通知判定層

判断待ち（`cpt queue`）、期限（`cpt agenda`）、ループ停滞（`cpt loop`）から「知らせる候補」を作り、人が書く方針（`<config>/ext/notify.toml`）の規則で **今知らせる／定時にまとめる／黙る** を決め、決定と理由を台帳（`cpt store`、拡張 `notify`）に記録します。

**出口は既定で shadow です。** 決定は記録と表示だけで、送信は一切しません。決定ログを見て方針を調整し、`[outlet] mode = "live"` と区画ごとの経路を書いたときだけ、知らせる判定と定時のまとめを、その区画自身のチャネルへ `cpt send` の封筒で渡します（下の「出口（live）」）。`[[push.route]]` を書けば、宣言済みの外部の宛先へ署名つき webhook でも送ります（下の「イベント push」）。どちらも書かなければ何も送りません。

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
cpt-notify tick             # 判定して台帳に記録し、決定を表示（live なら出口へ渡す）
cpt-notify decisions        # 記録済みの決定履歴（新しい順）
cpt-notify deliveries       # 出口へ渡した記録（新しい順）
cpt-notify pushes           # イベント push の記録（新しい順）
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

- ペイロード（`cpt.notify-push/1`）は決定のメタ情報と1行の要約だけです。区画のファイル内容、`fact_key`、根拠への参照は含みません。判断待ちの題には、まだ承認していない送信文が入ることがあるので、出口と同じく種類だけを書きます。
- 経路、宛先の宣言、ラベルの `allow` は、キューに入れる時と、試行する `tick` ごとに確かめます。どれかを取り除けば止まり、`refused` として理由を残して再送しません（あとで許しても、そのイベントは送りません）。hold がかかっている間は送らず、次の試行へ回します。
- 署名は `x-cpt-signature: sha256=<HMAC-SHA256>` で、対象は `<x-cpt-timestamp>.<本文>` です。`x-cpt-event-id` は再送でも変わらないので、受信側はこれで重複を排除してください。送った直後に `tick` が止まると、同じ ID でもう一度送ることがあります。
- `notify` は知らせるたびに1イベント、`batch` は `tick` を繰り返しても事実ごとに1イベントです（30日の保管の間）。
- 失敗（接続不可、5xx、408、429）は上限まで再送し、他の 4xx と上限到達は `failed` として残します。秘密の環境変数が無い場合も試行として数え、送らずに記録します。1つの `tick` が送るのは区画ごとに50件までで、残りは次に回します。
- `tick` の出力の `push` に件数（queued / sent / refused / failed / retrying）が付きます。`failed` か `refused` がある `tick` は終了コード 2 で終わります。監査ログの生イベントは送りません。
- 決定を台帳に書いてからキューに入れるので、その間に `tick` が止まると、そのイベントは送られません（決定は `cpt-notify decisions` に残ります）。

## フィードバックと方針の改善

判定が当たっていたかを台帳に残し、方針の調整につなげます。反応には2つの出所があり、混ぜません。

- **人の反応**（`feedback`）: `useful`（知らせてよかった）、`too-early`、`too-late`、`unneeded`（知らせなくてよかった）、`acted`（対応した）を、fact-key か candidate-id で記録します。同じ事実への新しい記録が、その人の現在の評価になります。反応の対象は、その事実を最後に知らせた（またはまとめた）決定です。
- **観測**（`observe`）: 状態から導出します。知らせる／まとめる判定の事実が候補でなくなれば `resolved`（判断待ちが答えられた、期限が settled した、ループが回復した等。本人が対応した証明ではありません）、7日たっても開いたままで人の反応がなければ `no_response` を記録します。同じ事実への観測は一度だけです。live の決定は、届いた（`delivered`）ものだけを観測します。候補が上限を超えて `dropped` があるときは、解消したかどうかを区別できないので何も記録せず、エラーで終わります。`tick` の後に定期実行する想定です。

`report` は、有用率（人の評価のうち `useful` の割合、種類ごとにも）、反応の内訳、黙った決定の事後検証（理由コード別の件数と、黙る／まとめる判定のあとに緊急になった・`too-late` と言われた事実＝見落としの候補）を表示します。

あわせて、方針ファイルの変更**提案**を表示します。提案が出るのは、同じ種類の事実3件以上に同じ訂正（`unneeded` / `too-early` / `too-late`）が付いたときだけです。観測した反応、とくに沈黙（`no_response`）だけでは決して提案しません。提案は差分（TOML断片）と根拠の件数を示すだけで、**自動適用はしません**。方針を変えるのは、人が `<config>/ext/notify.toml` を編集して `cpt ext accept` したときだけです。

反応の記録は区画ごとの台帳に180日残ります。`observe` と `report` が読むのは区画ごとに新しい方から10万件までで、超えたときは出力の `truncated` が `true` になります。

## 出口（live）

方針ファイルに出口を書くと、`tick` が知らせる判定を封筒にして渡します。書かなければ shadow のままで、既存の動きは変わりません。

```toml
[outlet]
mode = "live"                   # shadow（既定）| live。live には経路が1つ以上必要
retry_max = 3                   # 封筒を渡す試行の上限（既定 3）
retry_interval_minutes = 30     # 試行の間隔（分、既定 30）

[[outlet.route]]                # 区画ごとに1つ。その区画自身のチャネルへだけ送る
compartment = "company-a"
channel = "ops"                 # ラベルの [channel.ops]
to = "C0123OPS"                 # そのチャネルで送ってよい先
```

渡し方は既存の送信経路そのものです。区画のフォルダの中で `cpt send <チャンネル> <宛先> --text ...` を実行し、封筒を作ります。文面は定型文（事実、なぜ今か、根拠への参照、delivery id）です。届けるかどうかは従来どおり人か、`autonomy.toml` の live な `send` 規則が決めます。規則が無ければ封筒は人の判断を待ち（`waiting`）、`cpt queue` に並びます。自動で届けさせたい場合は、チャンネル名を名指しした規則を書きます。

```toml
# <config>/autonomy.toml
owner = "山田太郎"              # 規則の責任者（規則があるなら必須）
[[rule]]
decision = "send"
compartment = "company-a"
to = ["ops"]                    # チャンネル名
mode = "live"
```

- **egress 判定は cpt が行います。** チャネルがその宛先へ送れない、フィルターが文面を拒む、といった場合は封筒が作られず、`egress_refused` として記録します。他の区画の情報を運ぶ封筒は、誰が決めても出ません。経路の無い区画の通知は `no_route` の `refused` として残し、経路を足せば渡します。hold がかかっている間は渡さず、次の試行へ回します。
- **外に出す文面**: 判断待ちは種類と id だけを書き、題は書きません（題には、まだ承認していない送信文や書き込みの内容が入るため）。期限の題とループの名前は書きます。フィルターが文面を断ったときは、題も名前も含まない文面（種類と理由コードだけ）で渡し直します。
- **まとめ（batch）** は `batch_times` の定時を過ぎた最初の `tick` で、区画ごとに1通の digest にして渡します。件数と最も重要なものを先に示します。定時までに理由が消えたものは送らず、`expired` として記録します。同じ事実を digest に載せるのも `renotify_max` 回まで、間隔は `renotify_interval_hours` 以上です。この回数は単独の通知とは別に数えるので、先に載った期限も、近づけば改めて知らせます。静穏時間や1日の上限でまとめに回った通知は、digest に載れば知らせた1回と数えます。
- **再試行** は、cpt が封筒を作らずに断ったと分かるときだけです。`retry_interval_minutes` 間隔で `retry_max` 回まで試し、尽きたら `failed` として記録します。届かなかった通知は、知らせた回数にも1日の上限にも数えず、`renotify_interval_hours` の後にまた試します。静穏時間に当たった再試行は、静穏時間の終わりまで待ちます。
- **二重送信の防止**: 決定と同じトランザクションで台帳に積み、claim を取った1つの `tick` だけが渡します。渡す途中で止まった `tick` の分や、答えが返らなかった分は、届いたかもしれないので送り直さず、`unknown` として記録します。`cpt send list` とチャネルを見て確かめてください。
- **自分の封筒は知らせません。** `send` の規則が無いと封筒は `cpt queue` に並びますが、それを新しい判断待ちとして数えません。
- 結果は台帳と `tick` の出力（`outlet.deliveries`）、`cpt-notify deliveries` に残ります。`failed`、`refused`、`unknown` になったものがある `tick` は終了コード 2 で終わります。

| 状態 | 意味 |
|---|---|
| `queued` / `composing` | 渡す時刻を待っている / 渡している途中 |
| `waiting` | 封筒が人か規則を待っている |
| `delivered` | cpt が送った |
| `closed` | 封筒が取り下げられた |
| `unknown` | 届いたかどうか分からない（送り直さない） |
| `failed` | 試行を使い切った |
| `refused` | 経路が無い。経路を足せば次の `tick` で渡す |
| `expired` / `superseded` | 理由が消えた / 同じ事実をほかの封筒で渡した |

shadow の間の決定は誰にも届いていないので、live にすると知らせた回数を数え直します。

### 定期実行（cpt loop への登録）

`tick` は `cpt loop` に登録して回します。まとめの定時（`batch_times`）を過ぎてから次の `tick` で digest が出るので、間隔は定時に対して十分短くします（例: 5分）。

```toml
# <config>/loops.toml
[loop.notify]
compartment = "company-a"       # ループの所属（判定は scopes の全区画）
program = "/abs/path/cpt-notify"
args = ["tick", "--cpt", "{cpt}"]
every = "5m"
```

```sh
cpt ext accept                          # 人：notify.toml と loops.toml を受け入れる
cpt loop schedule notify install        # 人：OS に登録する
cpt loop status notify                  # 最後の実行と、止まっていないか
```

## 同時実行と失敗

- `tick` が重なっても、同じ事実を二度知らせず、回数も失いません。事実と決定は区画ごとに1つのトランザクションで書き、読んだ後に変わっていれば判定し直します。
- 1日の上限の枠は、operator スコープの1つのトランザクションで取ります。`operator` を scopes に書かないと、重なった `tick` が合わせて上限を超えることがあります。
- 台帳に書けなかった区画は出力の `failed` に理由と一緒に出し、ほかの区画は記録して、終了コード 2 で終わります。
- 出口の delivery は決定と同じトランザクションで積むので、判定の途中で止まっても通知だけが失われることはありません。

## 境界

- 判定層は権限を付与しません。候補の要約は、運用者が `cpt queue` / `cpt agenda` / `cpt loop` で既に見られるメタ情報だけで、区画のファイル内容は含みません。他の区画の情報を含む質問（`carries`）は、文面を写しません。
- 台帳は区画ごとに分かれます。区画をまたぐのは、通知の時刻と、内容を読めない識別子（ハッシュ）だけです（operator スコープ）。`operator` を scopes に書かない場合は、区画ごとの決定履歴から数えます。
- 監査ログのカーソル（どこまで見たか）を operator スコープに記録します。候補の生成は現在の状態から行うため、カーソルは進捗の記録です。

スキーマ: `schemas/cpt.notify-candidate-1.schema.json`、`cpt.notify-decision-1.schema.json`、`cpt.notify-delivery-1.schema.json`、`cpt.notify-push-1.schema.json`、`cpt.notify-tick-1.schema.json`、`cpt.notify-settings-1.schema.json`、`cpt.notify-feedback-1.schema.json`、`cpt.notify-report-1.schema.json`。
形式モデル: `docs/formal/projects/notify_judgment.py`（hold 中は決して知らせない、同じ事実は条件なしに二度知らせない、`tick` が重なっても途中で止まっても回数と上限を守る、出口は egress が通らない内容を渡さず、途中で止まっても同じ通知を二度渡さない、push は egress が通らないイベントを送らず試行は上限まで、方針は人が受け入れたときだけ変わり、提案は人の訂正3件から出る）。
