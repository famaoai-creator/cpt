# セキュリティ・性能・拡張性・運用の全体改善

セキュリティ、性能、依存の軽さと拡張性、汎化、運用・保守の観点から全体を見直し、設定や外部拡張で柔軟に運用でき、かつ本体だけで安全・高速に動作するよう改善しました。

## セキュリティ

- Core・クライアント・コンソール・アダプタの 9 クレート/バイナリルートに `#![forbid(unsafe_code)]` を追加し、メモリ安全性をコンパイル時に強制しました。
- `state/active-launches/` と `session_evidence_for` / `pid_definitely_gone` / `docs/formal/sessions/session_outside_tree.py` により、管理ツリー外や別作業ディレクトリからのセッション偽装・昇格を抑止しました。
- `cpt console` の `root.is_some()` 必須化、`create_new_private` による権限ファイル作成、`list` / `revoke` のセッション制限を徹底しました。
- `filters.toml` / `generation-extensions/` を `PERSONS_TO_ACCEPT` に追加し、`ext` の承認状態ロック (`accepted_lock`)、`standing` のフェイルクローズ化、`controls/*.cedar` 構文検証、`governed_path` のロック内解決、有界読み込みを実装しました。
- `document` / `agent` / `filter` / `kit` / `update` / `restore` の TOCTOU 対策 (`open_in_place` + `sha256` 再検証、ランダムな秘密権限一時ディレクトリ、`hidden_text` タグ密輸拒否、サイズ超過コンテンツの既定 `Hold` 化) を行いました。
- `egress` の内部 IP 範囲拡大 (RFC 1918/6598/2544/NAT64/6to4/Teredo 等)、WASM 実行の `StoreLimitsBuilder` とフェイルクローズ、SQLite ストアの式長/深さ/クエリ期限、Console/MCP HTTP の同時接続・SSE 上限と有界ヘッダ読取、全ファイルロックの `platform::lock_file` 統一を実施しました。

## 性能

- SQLite 監査インデックス (`src/index.rs`) と SQLite ストア (`src/store/sqlite/mod.rs`) の `PRAGMA user_version` による初期化高速パスを導入しました。
- `src/cedar.rs` の Cedar スキーマ解析を `OnceLock` でキャッシュし、`hook` の JSON 解析・アダプタ取得・分類 (`classify`) を 1 回に削減しました。
- `diff` のストリーミング SHA-256 化と未変更スナップショットの書込スキップ、`audit::heal` からのシール一覧返却による二重走査解消、`audit::each` / `scan_events` へのストリーミング移行 (`judgment`, `doubtful`, `backup`, `handover`, `restore`, `proposal`, `matter`, `cli/matters`, `intake`) を実装しました。
- `access::JudgeCache`、正規ファイルの冗長 `locate` 回避、`intake::drop_scan` の `(size, mtime_ns)` メタデータキャッシュにより繰り返しアクセスを高速化しました。

## 拡張性・依存・運用・保守

- `crates/cpt-document/Cargo.toml` の `image` 依存を `png` / `jpeg` のみに絞り込み、不要な画像デコーダを削減しました。
- `filters.toml` 拡張を `cpt ext installed` / `cpt ext check` に統合し、ピン留め検証と JSON Schema (`cpt.filter-1.{request,answer}.schema.json`) を追加しました。
- WASM アダプタ探索を `adapter::every` に統一し、`store` のエラーを型付き `CptError` に整理、`life::tidy` の古い `.tmp` / `active-launches` 清掃、`mcp/tools.rs` と `cpt_client::{files,layout,store,dialog}` のモジュール分割を実施しました。
