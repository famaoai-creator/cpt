# シェルを無効にした役割にも選定した知識を渡せます

従来、Workflow でノートを選ぶには Claude Code の管理シェルが必要でした。
`cpt.run-plan/1` の `session_knowledge_read: true` は CPT 側の対応を示します。
エージェントが MCP を利用できるかは実行時に確認します。セッション専用の
`knowledge_read(owner, note, sha256)` は所属区画と共通領域の閲覧可能な現行版を読みます。
`cpt.ask/1` の任意項目 `facts.knowledge_reads` は同じ三項目を持つ配列です。
読み取りは成果物への採用を保証しません。

CPT と [Workflow](../../projects/workflow/README.md) を更新し、承認前の計画は再作成してください。
[Codex の区画別認証](../reference/agents.md#codex)と
[採用した抜粋の原文照合](../../projects/knowledge/README.md)も参照してください。
既存のレビュー設定はそのまま使えます。

実モデル試験はデバッグ版の三つの CLI をビルドし、ログイン済みの Codex CLI で
`python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live` を実行します。
合成資料を外部送信し、モデル利用料が発生する場合があります。通常のテストでは送信しません。
区画の認証とは独立して、解決した抜粋への回答と Workflow の計画作成を検査します。
