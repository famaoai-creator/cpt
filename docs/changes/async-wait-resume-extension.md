# 非同期の待ち・再開拡張（`cpt-resume`）

従来は、セッションが `ask_person` で質問したまま終了すると後日の回答から自動で続きが走らず、`intake drop` で置いたメモも元の案件や前段 Work の受理とは自動で結び付きませんでした。

中核（`src/`・`crates/`）を変更せずに使える拡張 [`projects/resume`](../../projects/resume/README.md)（`cpt-resume`）を追加しました。`cpt store`（拡張 `resume`）に待ち条件（Queue 回答・`inbox/<source>/<name>` 投入・前段 Work 受理）と再開操作（`work-run`・`ask`・`open-work`）を ID・ハッシュ・相対パスのみで記録し、`cpt-resume tick` が短いブリーフィングで続きを起動します。`carries = true` の質問は自動転送せず保留し、hold・CAS リース・原子的状態遷移・`retry` 時の監査確認を備えています。Console 用の `cpt.panel/1` 出力（`cpt-resume panel`）も含みます。

既存の設定やデータへの破壊的変更・移行はありません。利用する場合は `<config>/ext/resume.toml` に `[cpt] scopes` を追加して `cpt ext accept` を実行してください。
