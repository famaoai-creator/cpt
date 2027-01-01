---
type: decision
state: accepted
checked: 2027-01-01
---
# 設定の部分的な変更は中核の1つのマージを通し、既にある値を上書きしない

- **理由**：部分的な編集の入口が無く、console がコメントを保つ編集を作り直し、AI はラベルの全文を書き直していたため。人が直した値を黙って広げたり狭めたりしない。
- **いまの姿**：`src/merge.rs` を、`cpt label edit`・`cpt label propose`・`cpt config put`・`cpt kit adopt` が使う。違う値は `conflicts` に返す。仕様は [core-surface.md](../../core-surface.md)、モデルは [config_merge.py](../../formal/boundaries/config_merge.py)、テストは `tests/label_edit.rs` と `tests/kit.rs`。
- **出典**：[compartment-config-simplification-plan.md](../notes/compartment-config-simplification-plan.md)
