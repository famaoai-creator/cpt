---
type: decision
state: accepted
checked: 2027-01-01
---
# 期限切れは状態として書き込まず、使うたびにラベルの期限と「今日」から決める

- **理由**：今あるアクセスの判定に条件を足すだけで済む。「今日」を監査ログの最後の行の日付より前にしないので、時計を戻しても期限の切れたコンパートメントは戻らない。
- **採らなかった案**：ラベルの `status` に期限切れの値を足すこと。
- **いまの姿**：動いているセッションも、日付が変わったあとの呼び出しから断る（猶予があれば読むだけ）。段階の算出は [src/expiry.rs](../../../src/expiry.rs)、許す使い方の判定は [crates/cpt-core/src/expiry.rs](../../../crates/cpt-core/src/expiry.rs)、仕様は[期限と猶予](../../reference/lifecycle.md#expiry)、モデルは [C8](../../formal/boundaries/c8_expiry_z3.py)。
- **出典**：[期限と引き渡し](../notes/compartment-expiry-handover-concept.md)
