# Antigravity CLI（`agy`）のモデル一覧・標準単価・1.6.x 隔離を更新

2026-12-23 時点の `agy models`（v1.6.2）と Gemini API 公表価格に合わせ、`agy` アダプターのモデル一覧を 10 モデルから 15 モデルへ更新しました。あわせて、エフォート接尾辞付き ID の解決、`agy` 1.6.x の新しい起動経路の拒否、パートナー Claude モデルの単一情報源化、コンソールの `1M` 表示統一を行いました。

今後は組み込み版・WASM 版ともに次のように動きます。詳細は [エージェントの起動と隔離](../reference/agents.md#agy) を参照してください。

| モデル | 窓 | 最大出力 | 入力 | 出力 | キャッシュ読み取り | 区分 |
|---|---|---|---|---|---|---|
| `gemini-helium` | 1,048,576 | 65,536 | $1.50 | $7.50 | $0.075 | `fast`（既定） |
| `gemini-pro-orchestrator-neon` | 1,048,576 | 65,536 | — | — | — | `balanced` |
| `gemini-pro-orchestrator` | 1,048,576 | 65,536 | — | — | — | `deep` |
| `claude-opus-5-5` | 1,000,000 | 128,000 | $4 | $20 | $0.20 | `deep` |
| `claude-sonnet-5-5` | 1,000,000 | 128,000 | $2 | $10 | $0.10 | `balanced` |

単価は100万トークンあたり（USD）です。`gemini-helium` は Gemini 4 と同じく 1M 窓全体で一律単価（読み取り 0.05 倍・書き込み 1.25 倍）です。Orchestrator は計画役と実行役を組み合わせる複合モードのため単一の標準単価を持たず、`transcript_full.jsonl` に記録された各ターンの実モデル ID で換算します。`claude-opus-5-5` と `claude-sonnet-5-5` は `claude` アダプターの定義を直接参照するため、窓・出力・区分・単価（5 分 / 1 時間キャッシュ書き込み含む）は常に一致します。

## 動作が変わるもの

- **`model_tier = "fast"` の既定が `gemini-4-hydrogen` から `gemini-helium` に変わります。** 接続に `tiers.fast` も、該当する `model`・`models` もない Antigravity CLI の役割が対象です。`gemini-4-hydrogen` のままにするには、接続に `tiers = { fast = "gemini-4-hydrogen" }` を書きます。`deep`（`gemini-4-carbon`）と `balanced`（`gemini-4-neon`）の既定は変わりません。
- **エフォート接尾辞付きモデル ID でも `model_tier` と `min_context` を解決できます。** `connections.toml` や `--model` に `gemini-helium-high`・`gemini-4-neon-high`・`claude-opus-5-5-high` などを書いても、`normalize_model`（今回 `-minimal` も追加）で正規化して自身のエージェントの表だけを参照します。他エージェントの表には漏れません。
- **`agy` 1.6.x の起動経路を拒否対象に追加しました。** サブコマンドの `agentview`・`server` と、フラグの `--hub`・`--hub-port`・`--server` を拒否します。
- **コンソールのトークン数表示を統一しました。** `1_048_576`（Gemini）が `1.0M`、`1_000_000`（Claude）が `1M` と不統一だった表示を、両方とも `1M` にそろえました。

## 外部 WASM アダプターを使う場合

外部の WASM モジュールとして `agy` アダプターを読み込んでいる場合は、`adapters/builtin-wasm` から `--features agy` で再ビルドし、`connections.toml` の `adapter_sha256` を更新してください。
