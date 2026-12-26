# cpt-notify の出口接続（live モード）

## 従来の動作

`cpt-notify`（通知判定層）は shadow 段階で、知らせる／まとめる／黙るの決定を台帳（`cpt store`、拡張 `notify`）に記録して表示するだけでした。送信は一切しませんでした。

## 新しい動作

方針ファイル `<config>/ext/notify.toml` に `[outlet] mode = "live"` と区画ごとの経路（`[[outlet.route]]`）を書くと、`cpt-notify tick` が次を行います。

- 知らせる判定を、その区画自身のチャネルへの `cpt send` 封筒として渡します。文面は定型文（事実、なぜ今か、根拠への参照、delivery id）です。
- まとめる判定は `batch_times` の定時を過ぎた最初の `tick` で、区画ごとに1通の digest（件数と最も重要なものを先に表示）として渡します。定時までに理由が消えたものは送らず `expired` として記録します。
- 届けるかどうかは従来どおり人か、`autonomy.toml` の live な `send` 規則が決めます。規則が無ければ封筒は人の判断を待ちます。
- 外に出す文面には、判断待ちの題を書きません（未承認の送信文が入ることがあるため）。フィルターが文面を断ったときは、題も名前も含まない文面で渡し直します。
- egress 判定は cpt が行います。断られた場合は `retry_interval_minutes`（既定30分）間隔で `retry_max`（既定3回）まで試し、尽きたら `failed` として記録します。経路の無い区画は `refused` として残し、経路を足せば渡します。hold 中は渡しません。
- 届いたかどうか分からないもの（途中で止まった `tick`、チャネルのエラー）は送り直さず、`unknown` として記録します。
- 結果は台帳、`tick` の出力（`outlet.deliveries`）、新しい `cpt-notify deliveries` コマンドに残ります。`failed`、`refused`、`unknown` になったものがある `tick` は終了コード 2 で終わります。
- 決定に `delivery_id` が付きます（live の notify / batch のみ）。`tick` と `decisions` の出力の `shadow` は outlet mode を反映します。`check-settings` は `outlet_mode` と `outlet_routes` を返します。

使い方は `projects/notify/README.md` の「出口（live）」と「定期実行（cpt loop への登録）」を見てください。

## 移行

- 何もしなければ shadow のままで、既存の動きは変わりません。台帳には delivery テーブルと、fact の列（`live`、`last_batched_at`、`batch_count`）が追加されます（自動マイグレーション）。
- shadow の間に数えた回数は、live にすると数え直します（誰にも届いていないため）。
- live にするには、`notify.toml` に `[outlet]` と `[[outlet.route]]` を書き、`cpt ext accept` で受け入れます。自動で届けさせたい場合は `autonomy.toml` にチャンネル名を名指しした live な `send` 規則も書きます。
- `mode = "live"` で経路が1つも無い設定、同じ区画への経路の重複、知らない項目はエラーになります。
