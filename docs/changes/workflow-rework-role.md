# Workflow で差し戻し後の担当を指定する

従来は差し戻しのたびに呼び出し側で担当を選び直す必要がありました。通常の `plan` と `run` で `--rework-role <役割>` を付けると、CPT が記録した差し戻し回数が1以上の版で指定した役割を使います。起動失敗や権限拒否では切り替えません。

設定と保存済みデータの移行は不要です。指定を省略すると従来どおりです。[実行例と権限の確認](../../projects/workflow/README.md#差し戻し後に別の担当へ切り替える)を参照してください。

API 接続では従来、ファイル操作に加えて MCP と許可された WebFetch を提示していました。接続の `settings` に `file_tools_only = true` を設定すると MCP と WebFetch が無効になり、`cpt run --print` の `session_knowledge_read` も偽になります。既定は無効で移行は不要です。MCP を使う場合はこの設定を削除してください。
