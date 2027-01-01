---
type: decision
state: accepted
checked: 2027-01-01
---
# サンドボックスのドライバーは組み込みだけにし、設定から任意のラッパーを読み込まない

- **理由**：使う前に試すプローブだけでは、悪意のある実装の安全性を保証できない。
- **いまの姿**：オペレーターは `box.toml` の `kind` で登録済みの名前を選ぶだけ。新しい OS の実装には、読み書きとネットワークの実機試験を求める。登録表は [sandboxes.rs](../../../crates/cpt-adapter/src/driver/sandboxes.rs)、仕様は[拡張の手引き](../../extending.md)の「サンドボックスのドライバー」。
- **出典**：[拡張シーム整合計画](../notes/ext-seam-alignment-plan.md)
