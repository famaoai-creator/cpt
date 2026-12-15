# Antigravity CLI（`agy`）アダプターに標準価格表・最新モデル・最新機能を反映

従来は `agy` アダプターの `model_limits` が空で、Antigravity CLI（Gemini 4 系列など）の標準単価換算、`model_tier` による自動選択、最新の CLI 機能・ツール・隔離設定に対応していませんでした。

今後は組み込み版・WASM 版ともに次の変更が入ります。詳細は [エージェントの起動と隔離](../reference/agents.md#agy) を参照してください。

- **標準モデル表と標準単価（USD）**: Gemini 4（`gemini-4-carbon`・`gemini-4-neon`・`gemini-4-hydrogen`・`gemini-4-argon`）および Gemini 3 系列（`gemini-3.8-flash`・`gemini-3.6-flash`・`gemini-3.5-flash`・`gemini-3.5-flash-lite`・`gemini-3.1-pro`・`gemini-3.1-flash-lite`）の計10モデル（1,048,576 トークン窓、最大出力 65,536）と標準単価を収録しました。価格ファイルがなくても `cpt cost` で USD 換算できます（`model-prices.json` の設定があればそちらを優先します）。エフォート接尾辞（`-high` 等）や `-preview`、`models/` 接頭辞も正規化して照合します。
- **最新の `agy`（1.5.31）のツール・設定・隔離**:
  - `--effort` に `none` を追加しました。
  - `define_subagent`・`send_message`・`swarm`・`run_workflow`・`schedule` を拒否対象に追加し、`update_steps`・`ask_question`・`exit_plan_mode` をセッション内ツールとして扱います。
  - `settings.json` に `command(*)`、`web` 無効時の `read_url(*)`、`disableTelemetry: true` を設定し、`agentMode`・`effort`・`enableTerminalSandbox`・`sandboxProxy`・`disableTelemetry`・`orchestrator`・`customModels` を予約キーに追加しました。
  - 共有スキル配置先（`.gemini/config/skills/`）、記憶バックアップ対象（`.gemini/antigravity-cli/brain/`）、ホーム保護対象（`.gemini/`）、除去環境変数接頭辞（`AGY_`）、headless 引数、`install_paths`、`explain_failure`、`usage_limit` を宣言しました。

外部の WASM モジュールとして `agy` アダプターを読み込んでいる場合は、`adapters/builtin-wasm` から `--features agy` で再ビルドし、`connections.toml` の `adapter_sha256` を更新してください。
