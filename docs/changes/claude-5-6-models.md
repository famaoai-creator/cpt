# Claude アダプターに Opus 5.6 と Sonnet 5.6 を追加

従来は `claude-opus-5-6` と `claude-sonnet-5-6` がモデル表になく、`cpt context` は窓の大きさを、`cpt cost` は標準単価を出せませんでした。

今後は組み込み版・WASM 版ともに次のように動きます。

| モデル | 窓 | 最大出力 | 入力 | 出力 | キャッシュ読み取り | 区分 |
|---|---|---|---|---|---|---|
| `claude-opus-5-6` | 1,000,000 | 128,000 | $4 | $20 | $0.20 | `deep` |
| `claude-sonnet-5-6` | 1,000,000 | 128,000 | $2 | $10 | $0.10 | `balanced` |

単価は100万トークンあたりで、2026-12-23 時点の [Anthropic の公表価格](https://platform.claude.com/docs/en/about-claude/pricing)です。5.5 と同額です。

## 動作が変わるもの

- **`model_tier = "balanced"` の既定が `claude-sonnet-5-5` から `claude-sonnet-5-6` に変わります。** 接続に `tiers.balanced` も、該当する `model`・`models` もない Claude Code の役割が対象です。5.5 のままにするには、接続に `tiers = { balanced = "claude-sonnet-5-5" }` を書きます。`deep`（`claude-fable-5-2`）と `fast`（`claude-haiku-5-5`）の既定は変わりません。
- **API 接続（`agent = "api"`、`protocol = "anthropic"`）は、`stop_reason` が `schema_enforcement_failed` の応答を失敗として扱います。** 従来は、途中で切れた可能性のあるツール呼び出しも実行していました。接続の `body` でスキーマを渡している場合だけ起こります。
- **`model-prices.json`（USD）の部分一致が、別のモデルの単価を使わなくなります。** 従来は `claude-opus-5` の項目だけがあると、`claude-opus-5-6` もその単価で計算していました。今後は、一致した名前が標準単価の表にある別のモデルなら、そのモデル自身の標準単価を使います。Codex・Grok・Gemini のモデルも同じです。契約の単価を使うには、そのモデルの ID で項目を足してください。日付やエフォートの付いた ID と、`aliases` に書いた独自の別名は従来どおりです。精算済みの記録は変わりません。
- **ツールや指示が変わった会話の再開を API が 400 で断ったとき、理由と続け方を表示します。** 従来は「モデルと接続設定を確認」とだけ表示していました。

## 5.6 に切り替えるとき

- 接続の `models` で使えるモデルを限っている場合は、5.6 の ID を足してください。
- `model-prices.json` の通貨が USD 以外で、`claude-opus-5` や `claude-sonnet-5` だけがあり 5.6 の項目がないと、名前の部分一致でその単価が使われます。5.6 の項目を足してください。
- エフォートを指定しないと、5.6 は `medium` で動きます（Sonnet 5.5 の API の既定は `high`）。必要なら `effort` を書いてください。
- Opus 5.6 は30日間のデータ保持が必要です。ゼロデータ保持の契約では、Anthropic の承認がなければ使えません。その場合は `claude-opus-5-5` を使ってください。
- API 接続で会話を再開するときの注意は [API で動かす](../reference/agents.md#api) を参照してください。

外部の WASM モジュールとして `claude` アダプターを読み込んでいる場合は、`adapters/builtin-wasm` から `--features claude` で再ビルドし、`connections.toml` の `adapter_sha256` を更新してください。
