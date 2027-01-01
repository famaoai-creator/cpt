# API 接続のファイル操作限定と構成ハッシュの記録

従来、API 接続はファイル操作ツールに加えて MCP サーバーと許可された WebFetch を提示しており、`cpt run --print` の `session_knowledge_read` は `mcpServers` に `cpt` が含まれるかどうかを見ていませんでした。また、実行時と現在の接続構成が同一かを機械的に照合するためのハッシュは出力・記録されていませんでした。

- API 接続の `settings` に `file_tools_only = true` を設定すると、MCP サーバーと WebFetch を無効にし、ファイル操作（Read / Write / Edit / List / Grep）のみを提示します。既定は `false` です。`cpt run --print` の `session_knowledge_read` は、`mcpServers` マップが存在して `cpt` が含まれない場合（`file_tools_only = true` を含む）に `false` を返します。
- `cpt.run-plan/1`、起動時の監査記録、および `cpt.context/1` の各実行項目に、接続構成の照合用ハッシュ `connection_profile_sha256` を追加しました。過去の実行記録には項目が省略されるだけで互換性に影響はありません。

既存の設定や保存データの移行は不要です。API 接続で MCP を使う場合は `file_tools_only` を指定しないか `false` にしてください。
