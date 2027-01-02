# 外部 MCP の `waiting` に配送の健全性を出す（`delivery_health`）

## 従来の動作

`waiting` は判断待ちと止まったループを返しましたが、送信封筒がどうなっているかは
返しませんでした。チャネルプログラムが無い、署名秘密が短い、といった理由で
`cpt-notify` の呼び鈴（bell）が届かなくても、ループの鮮度は正常に見え、
外部の常駐エージェントは不達に気づけませんでした。気づくには人の権限で
`cpt-notify deliveries` の `last_error` を見るしかありませんでした。

## 新しい動作

`waiting` の応答に `delivery_health` が加わりました。Grant の区画について、
件数と経過と分類だけを返します。

- `pending_count`: まだ投稿されていない封筒の数
- `sending_count`: 投稿したが結果が分からない封筒の数
- `oldest_sending_age_seconds`: そのうち最も古いものの、最初の投稿からの経過秒
  （無ければ `null`）
- `stuck_count`: `sending` のうち、自力では再投稿されないもの（再投稿の約束が
  無い、または使い切った）の数。人の判断（`cpt send status`、reconcile）待ちです
- `last_error_class`: `sending` の封筒で直近の投稿失敗の分類。決まった語だけです
  （`channel_program_missing`、`channel_program_unusable`、`channel_timeout`、
  `channel_program_failed`、`http_status`、`http_unreachable`、`transport_failed`）

封筒の本文、チャネル、宛先、エラーの文は返しません。エラーの文は監査ログに
残り、人が読みます。分類は投稿が失敗したときに封筒の記録（fate）へ
`error_class` として残るようになりました（従来の記録には無く、その場合は
`null` です）。

守りは `waiting` の他の部分と同じです。Grant の宛先へ区画が送ってよいときだけ
返し、読んだことを監査ログに残します。mode と profile の条件も同じです。

## 移行

- 操作は要りません。すでに発行した Grant でも、サーバーをつなぎ直すと
  `delivery_health` が付きます。
- 呼び鈴が来ないこと自体を検知したい常駐エージェントは、`waiting` を定期的に
  読み、`stuck_count` が増えたとき、または `oldest_sending_age_seconds` が
  閾値を超えたときに知らせる形にできます。
- 見せたくない外部クライアントは、`--profile minimal` にするか、Grant を
  取り消してください。
