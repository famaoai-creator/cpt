---
type: decision
state: accepted
checked: 2027-01-01
---
# 1つの案件は1つのコンパートメントの中だけで進む

- **理由**：またがると、どちらの方針（autonomy、統制パック、keep）で判断するかが決まらない。ほかのコンパートメントの案件の状態を原因にすると、その情報が流れる。
- **いまの姿**：案件はコンパートメントごとに開き、畳む（`src/matter.rs`）。仕様は [工程](../../reference/process.md#matter)。受け渡しの形（v2）は [ロードマップ](../roadmap.md) にある。
- **出典**：[case-draft.md](../notes/case-draft.md)
