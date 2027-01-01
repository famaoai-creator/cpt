---
type: decision
state: accepted
checked: 2027-01-01
---
# フックの明示的な許可は専用の要求 `render_allow` で返し、失敗したら拒否する

- **理由**：記録なし。
- **いまの姿**：判定の無い呼び出し（`render(None)`）は許可を意味しない。`render_allow` を持たないモジュールでは、エージェント自身の確認に任せる。持つと宣言したのに失敗したら拒否する。実装は [src/hook.rs](../../../src/hook.rs) と [src/adapter/wasm.rs](../../../src/adapter/wasm.rs)、宣言の仕様は[拡張の手引き](../../extending.md)の `capabilities`。
- **出典**：[拡張シーム整合計画](../notes/ext-seam-alignment-plan.md)
