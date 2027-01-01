---
type: decision
state: accepted
checked: 2027-01-01
---
# 案件の辺は、記録された原因に合わせて cpt が進める

- **理由**：エンジンに辺を申し出させると、エンジンが落ちたときに案件が止まり、状態を覚え損ねると原因を取りこぼし、道を選ぶ余地も残るため。
- **採らなかった案**：外のエンジンが辺を申し出る形。原因が重なり、選択が要る工程の宣言。
- **いまの姿**：`src/matter.rs` が辺を通し、`cpt process check`（`crates/cpt-work/src/process.rs`）が原因の重なりを断る。人のための辺は、人か `move` の規則が動かす。仕様は [工程](../../reference/process.md#matter)、テストは `tests/matter.rs`。
- **出典**：[case-draft.md](../notes/case-draft.md)
