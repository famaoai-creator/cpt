# 外部・内部 MCP の日常作業ループ改善

以前の `cpt mcp` / `cpt mcp --external` には、探索・編集・長時間委任・常駐巡回のそれぞれで以下の摩擦がありました。

- `read` の行・バイトスライスが `[engine: ...]` ヘッダを含めて計算されていたため、`search` が返す 1-based の `line` と 1 行ずれていた。
- `search` のヒットが検索起点からの相対パス（`path`）と相手区画内相対パス（`compartment_path`）しか持たず、`read` へ渡すパスを呼び出し側で組み立てる必要があった。
- `list` に `scope`（`own` / `common` / `agreements` / `all-readable`）がなく、合意フォルダの事前一覧ができなかった。
- `resume` の `next_action`（`create_artifact`）が `work/` 配下の未作成成果物でも `work_write` を案内していなかった。
- `work_write` が全文書き込みのみで、単一箇所置換や追記ができなかった。
- 外部 MCP から `flag_knowledge` / `propose_knowledge` が呼べなかった。
- `delegate` が同期ブロックのみで、MCP 進捗通知や非同期 `submit` / `poll` / `cancel` がなかった。
- `briefing` に `inbox/` 件数・差し戻し件数・要対応 `act` 件数および `since` 以降の変化ダイジェストがなかった。
- Grant の更新時に MCP クライアントの再接続が必要だった。
- 複数区画接続時にツール定義数を絞るプロファイル指定がなかった。

## 新しい動作

- **`read` の行・バイト番号を本文基準に修正**：`[engine: ...]` ヘッダはスライス後に付与されます。`search` の `line` と `read({ start_line, end_line })` が一致します。
- **`search` に `read_path` を追加**：各ヒットに自区画起点でそのまま `read` に渡せる `/`-正規化済みの `read_path` を添えます。
- **`list` に `scope` を追加**：内部・外部とも `own` / `common` / `agreements` / `all-readable` を指定できます（`path` との同時指定は拒否、省略時は従来どおり自区画 `.`）。外部 MCP の `scope` 一覧は宛先不許可の合意フォルダを開く前に除外し、不許可ファイルを名前も件数も出さずに省略します。
- **`resume` の `create_artifact` が `work_write` を案内**：対象が `work/` 配下でプロファイル・モード・egress・役割が許す場合、`executable: false` のまま `tool: "work_write"` と `arguments: { path }` を返します。
- **`work_write` の部分編集と追記**：`old_text`/`new_text`（厳密に 1 件一致のみ、`overwrite: false` と併用不可）および `append: true` + `content` を追加しました。いずれも `expected_sha256`、パスロック、由来継承、監査ログ先行に従い、応答に `mode`（`write` / `edit` / `append`）を含めます。
- **外部 MCP に `flag_knowledge` / `propose_knowledge` を追加**：`flag_knowledge` は `[intake.flags]` ドロップ源がある区画で Grant の由来タグを引き継ぎます。`propose_knowledge` は対象ノートの由来 egress を確認してから提案します。
- **`delegate` の進捗通知と非同期ジョブ**：同期実行中に `_meta.progressToken` がある場合は、本文・ツール名・エラー文を含めない固定メッセージで `notifications/progress` を返します。`submit: true` / `poll`（`wait_seconds` 最大 30 秒）/ `cancel` による非同期実行（同時 4 件まで、終了後 16 件保持、Grant ID と `(root, compartment, destination)` に束縛、返却前に再検証）にも対応します。
- **`briefing` の変化検知**：常時 `inbox_count` / `rework_count` / `act_attention_count` を返し、`since`（Unix 秒）指定時は `changes`（`inbox_new_count` / `reworked_works` / `decided_issues` / `act_updates`）を追加します。`act` エンベロープと差し戻し Work の由来も egress 検査の対象に含めます。
- **Grant のホットリロード**：`CPT_EXTERNAL_GRANT_FILE` / `CPT_EXTERNAL_GRANT_KEYRING` は呼び出しごとに再読込します。初回に固定した `(root, compartment, destination)` と異なるトークンに差し替わった場合や失効した場合は fail-closed で拒否します。`mode` または `role` が変わった場合は `notifications/tools/list_changed` を送ります。
- **ツールプロファイル（`--profile` / `CPT_EXTERNAL_PROFILE`）**：`full` / `read` / `work` / `minimal` で公開ツールを絞り込めます（Grant の `mode` より広げることはできません）。`cpt mcp grant --profile <p>` は `cpt.mcp-grant/1` とクライアント設定の `args` に反映します。

## 移行

既存の設定・Grant の移行は不要です。`read` の `start_line` / `offset` を `[engine: ...]` ヘッダの 1 行ずれに合わせて調整していたクライアントは、本文の 1-based 行番号・バイト位置に戻してください。`ExternalServer` を直接構築するコードは `ExternalServer::from_token` または `ExternalServer::new` を使用します。
