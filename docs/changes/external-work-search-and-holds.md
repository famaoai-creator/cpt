# 外部 MCP の作業を絞り込み、保留中の変更を止める

以前は `resume` が保留を知らせても、外部 MCP から直接提出できました。今後は全体または対象区画の hold を、変更操作と委譲の受付時に確認します。`raise_issue`、`propose_decision`、`work_open`、`work_evidence`、`work_deliver`、`connector_read`、`connector_close`、`act_request`、`send`、`delegate` を拒否し、理由を監査に残します。受け付け済みの処理は取り消しません。読み取りには従来の権限と開示条件が適用されます。

以前は先頭5件にない作業を探すために全件を取得していました。目的が分かる場合は次のように検索できます。

```json
{"query":"quarterly","status":"open","limit":5,"offset":0,"compact":true}
```

- `briefing` と `work_list` は ID または目的の部分一致を使います。英字の大文字と小文字を区別しません。`query` は空白だけの文字列を除く1行、UTF-8 で256バイトまでです。`status` は CLI の `open`（due と stuck を含む）、`due`、`stuck`、`delivered`、`accepted`、`rejected` です。
- `briefing` は未完了の作業だけを新しい順に返します。`active_count` は絞り込み前、`matched_count` は絞り込み後の件数です。`next_offset` が数値なら次の `offset` に使います。予定と未決事項は検索対象外で各5件までです。
- 完了分を含めるには `work_list` を使います。従来の配列と ID 順を保ちます。指定件数より短いページまで `offset` を進めます。どちらのツールも `limit` は1〜100、`offset` は0から始まる符号なし32ビット整数です。省略時は先頭から、概要は5件、一覧は全件です。各ページは取得時点の状態です。
- `compact: true` で一覧を要約し、`briefing` と `resume` の権限情報を絞ります。`resume` では重複する `summary` を省略します。待機情報や詳細な権限を確認する場合は通常表示を使います。[一覧の応答上限と復旧手順](external-work-detail-checks.md)も参照してください。
- 一覧は記録済みの証拠だけで提出を勧めていました。今後は未検証の成果物を `evidence_status: unchecked` と表示します。`resume` は照合した時点で一致なら `verified`、不足や変更があれば `gaps` を返します。未提出の成果物が対象でない場合は `not_applicable` です。提出時に再照合します。

既存の Grant とデータの移行は不要です。再接続後、保留中の変更に依存した処理は `structuredContent.kind` が `held` のとき停止し、解除後に `resume` で再確認してください。[運用手順](../operations.md)と[実機評価の手順](../../eval/README.md)を参照してください。
