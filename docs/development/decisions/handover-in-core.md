---
type: decision
state: accepted
checked: 2027-01-01
---
# 引き渡しは中核に置く

- **理由**：印の確かめ、フィルタ、監査ログへの記録、任せる判断はどれも中核の仕組みで、外に置くと中核の内部を読むか、同じ判定をもう1つ作ることになる。
- **採らなかった案**：`projects/` 側に置くこと。
- **いまの姿**：宛先はツリーの外のふつうのフォルダだけ。束の書き方と確かめ方はバックアップと同じ [src/bundle.rs](../../../src/bundle.rs) を使う。実装は [src/handover.rs](../../../src/handover.rs)、仕様は[引き渡し](../../reference/lifecycle.md#handover)。フォルダ以外の宛先を足すときは、中核に書かずワーカー契約にする（まだ無い）。
- **出典**：[期限と引き渡し](../notes/compartment-expiry-handover-concept.md)
