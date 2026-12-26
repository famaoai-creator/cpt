# 外部 MCP の成果物書き込み・範囲読み取り・検索拡張・構成雛形生成

PR #249 の再評価で挙がった、外部エージェント運用時の摩擦点を改善しました。

## 変更前

- 外部 MCP（Bridge 2）に `work/` 配下へファイルを書き込むツールがなく、ハンドオフ先の確認用 Work で成果物を書き出すたびに `delegate` か手作業が必要でした。
- `read` は 256 KiB で一括切り詰めされ、後半を行やバイト範囲で読み続けられませんでした。`search` は自区画限定・大文字小文字区別固定文字列のみでした。
- 外部 MCP の `kit_overview` が空配列 `[]` を返すとき、未導入か・未採用キットがあるのかを区別できませんでした。また送信元スコープから `cpt work handoff` の状態（`planned` / `linked` / `copy_present`）を読み取り専用で確認する手段がありませんでした。
- `cpt-compartment-plan` の入力テンプレートを毎回手書きする必要があり、`opened_sha256` の転記に手間がかかりました。

## 変更後

- **外部 MCP `work_write`**: ロールの書き込み許可範囲かつ `work/` 配下に限定し、隠しファイル・ドットファイル・親参照・シンボリックリンクを拒否します。最大 256 KiB、既定で上書き拒否（`overwrite: true` と任意の `expected_sha256` で楽観ロック可能）、書き込み前の監査記録（fail-closed）を行い、Unix ではディレクトリ相対・`O_NOFOLLOW` で書き込みます。同じ Grant で他区画から読んだ由来タグ（`grant:<id>`）を自動で書き込みへ継承するため、インデックス版を 7 から 8 に上げました（既存インデックスは自動で再構築されます）。
- **`read` の範囲指定**: 内部・外部 MCP 共通で `start_line` / `end_line`（1 始まり）または `offset` / `limit`（UTF-8 バイト）を受け付けます。256 KiB で切り詰めるときも既存の切り詰め表記を維持したまま継続位置を案内します。
- **`search` の拡張**: 内部・外部 MCP 共通で `ignore_case` と `glob`（完全一致・`prefix*`・`*suffix`）を追加し、自区画に加えて `common` および有効な片方向合意のフォルダーも検索対象にしました。外部 MCP では走査前にも起点の由来で egress 判定を行います。
- **`kit_overview` のヒント**: 外部 MCP の `scoped` かつ承認済み（`extensions_accepted: true`）の応答に、未採用キットの有無だけを示す任意の `has_unadopted_kits`（bool）を追加しました。キット名や他区画情報は引き続き返しません。
- **外部 MCP `work_handoff_preview`**: 有効な送信元合意と一致する 1 件の引き渡しについて、`owner` / `reader` / `agreement` / `artifact` / `shared` / `stage` / `copy_present` / `plan_sha256` と、未実施時の `operator_preview_args`（`executable: false`）を読み取り専用で返します。受け手区画の状態（`follow_up`、`completed`、`result`）は返しません。
- **`cpt-compartment-plan --init`**: 現在の管理ツリー（最大 16 区画・各 32 キットと 64 件の Work・32 件の有効な合意）から検証済みの `cpt.compartment-template/1` 雛形を読み取り専用で標準出力へ出します。

## 互換性・移行

既存の設定・テンプレート・Grant データの移行は不要です。外部 MCP クライアントは再接続すると新しいツールと項目を取得できます。`cpt` 本体のインデックスは版変更（7→8）により初回読み込み時に監査ログから自動で再構築されます。
