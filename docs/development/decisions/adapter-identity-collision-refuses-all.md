---
type: decision
state: accepted
checked: 2027-01-01
---
# 違う WASM モジュールが同じ名前かホームの接尾辞を名乗ったら、どちらの接続も使わせない

- **理由**：一覧で先に読んだほうを勝たせても、直接指定した接続の起動は防げず、ホームが混ざる。
- **採らなかった案**：列挙順の先勝ち。
- **いまの姿**：接続のパスごとに SHA-256 と宣言を確かめ、値を共有する全接続を拒否する。同じ SHA-256 の共有は通る。実装は [src/adapter/mod.rs](../../../src/adapter/mod.rs) の `checked_modules`、仕様は[拡張の手引き](../../extending.md#pin-matrix)、テストは [tests/wasm_adapter.rs](../../../tests/wasm_adapter.rs)。
- **出典**：[拡張シーム整合計画](../notes/ext-seam-alignment-plan.md)
