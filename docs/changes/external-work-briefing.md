# 外部 MCP で作業の状況を確認し、別のセッションから再開する

従来は権限、予定、決定、作業を個別に読み、作業一覧の ID、状態、目的から次の手順を判断していました。

`tools` または `both` の Grant で、次の読み取り専用ツールを使えます。

- `briefing({})` は権限と保留の状況、未完了の作業、未決の議題、予定を返します。各一覧は全件数と先頭5件です。作業は新しく開いた順です。残りは `work_list`、`decisions`、`agenda` で確認します。決定台帳の由来を開示できない場合は概要も拒否します。
- `resume({"id":"w1"})` は指定した作業の記録、完了条件、証拠、メモ、決定への参照を返します。未提出なら成果物と証拠を照合し、差異を `artifact_gaps` に示します。セッションの起動や自動提出はしません。両ツールの応答は各256 KiBまでです。
- `work_list` は区画内の ID を維持し、CLI と共通の `stands`、`waits`、`next`、`last_error`、`wants` などを返します。`daily_wait_known: false` の場合は日次制限を確認できていません。

`next` は CLI の案内です。外部からは `resume` の `next_action.executable` が真のときだけ、依頼の範囲で `tool` と `arguments` を使います。権限と状態は呼び出し時に再検査します。提出後は人または規則によるレビューを待ちます。

失敗時は従来のエラー文に加えて `structuredContent` に `kind`、`retryable`、`recovery` が入ります。自動再送はしません。`check_work` なら同じ ID で再確認し、`scope_unavailable` なら接続と Grant を確認します。開示拒否時も委譲先があり保留されていない場合だけ `delegate` を候補にします。

既存のデータや Grant の移行は不要です。更新後に MCP を再接続し、必要に応じて利用者が `cpt mcp install-skill codex` で手順を更新します。[運用手順](../operations.md)も参照してください。
