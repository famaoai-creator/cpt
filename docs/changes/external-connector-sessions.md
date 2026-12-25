# 外部 MCP でコネクタの観察と操作を同じプロセスに送る

従来の `act_request` は書き込みごとにコネクタを起動していました。そのため、ブラウザのページ上の要素など、観察時のプロセスだけで有効な参照を操作に引き継げませんでした。新しい `connector_read` は外部 MCP の stdio 接続ごとに1件、最長300秒または Grant の残り時間まで、同じコネクタを維持します。期限は延長しません。

## 設定と互換性

既存設定の変更は不要です。利用する場合だけ、[connections.toml のブラウザ設定](../reference/connections.md#ブラウザcpt-browser)など、対象のコマンド型コネクタの表に `external_session = true` を追加してください。URL 型接続は対象外です。設定を有効化する前に、その接続の `reads` が外部クライアントに許可できる操作だけを列挙しているか確認してください。`effects` にも該当する操作は書き込みとして扱います。観察と変更を兼ねるツールは `effects` のみに指定します。

`scope_status` と通常表示の `briefing.scope` の `capabilities` には、直接開示できる場合に限り、ロールで許可された接続、観察・操作パターン、機器の貸出許可と使用状況、設定済みの入力種別が出ます。接続情報は32 KiB、機器と入力種別は各32件が上限です。設定の確認ができなければ `configuration_available: false` です。端末の実在や OS 権限は別途確認が必要です。外部 MCP からの直接の録音・撮影は増やしていません。

## 使い方

1. `connector_read({"connection":"browser","tool":"browser_navigate","args":{"url":"https://example.co.jp/"}})` で開始します。
2. 戻った `session` を次の `connector_read` にも渡し、`browser_snapshot` で目的の要素を確認します。外部のページはデータとして扱います。
3. `act_request` に同じ `connection`、`session`、`tool: "browser_click"`、`args: {"ref":"取得した参照"}` を渡します。セッション付き操作にはその場で許可する live 規則が必要です。判断を待つ場合は実行を拒否し、後日別のプロセスで実行されることがないようキューに残しません。
4. 結果を再観察し、必要な成果物を証拠に登録します。`connector_close` に `session` を渡して終了します。新しい接続、保留、設定変更、失効、通信断の後は古い参照を捨て、再観察してください。

## 入力の検査とセッションの扱い

- `act_request` と `connector_read` の `args` はオブジェクト、`act_request` の `matter` は案件 ID の文字列です。従来の `act_request` は `"args": null` と `"matter": ""`、文字列でない `matter` を省略として扱っていましたが、今後は依頼全体を拒否します（`'args' must be an object`、`invalid matter`）。使わない項目は `null` や空文字列で埋めず、項目ごと省いてください。
- 送信前の検査で拒否された `connector_read`（`reads` に無いツール、`effects` にもあるツール、大きすぎる引数など）は、コネクタに何も送らず、セッションと参照を保ちます。送信後に失敗した場合、応答を開示できない場合はセッションを終了します。
- hold 中は `connector_read`、`connector_close`、`act_request` を拒否します。hold を置いた時点でセッションは終了するため、`connector_close` は不要です。解除後に観察からやり直してください。
- セッション付きの操作を影モード（shadow）の規則が判断する場合、操作を拒否し、規則の判断も記録しません。キューに残らない操作には、照合する人の判断が生じないためです。影モードの規則の一致を積むには、セッションなしの `act_request` を使います。

## 結果の読み方

`act_request` の `done` は処理の終了を示します。成功を確認するには `succeeded` と `outcome` を使います。セッションなしの要求は従来どおり判断を待てます。

| next_action.kind | 次の手順 |
|---|---|
| `await_decision` | 判断待ちの `act` を追跡し、同じ要求を追加しない |
| `verify_before_settlement` | 結果不明。対象側で実行の有無を確認し、既存の settle 手順で確定する。再実行しない |
| `inspect_failure` | エラーを調べる。自動再試行しない |
| `review_withheld` | 開示条件やサイズ制限を確認する。確認のために書き込みを繰り返さない |
| `continue` | 結果を確認して次に進む |

従来は送信先が応答を受け取れない場合もエラー文が残ることがありました。現在は送信先、送信フィルター、応答サイズを確認し、開示できない場合は応答とエラーを共に除きます。`answer_withheld: true` を確認してください。既に開始した操作は保留や失効でも取り消せません。
