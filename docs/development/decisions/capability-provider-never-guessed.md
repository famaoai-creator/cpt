---
type: decision
state: accepted
checked: 2027-01-01
---
# 提供者が2つ以上あっても cpt は選ばず、使えないときも別の提供者に替えない

- **理由**：どれに頼むかは、録音や文書をどこに渡すかと同じ判断だから。呼んだ後に失敗して別の相手でやり直すと、同じ情報を2か所に渡すことになる。
- **採らなかった案**：入れた順、名前の順、速いほうで選ぶこと。
- **いまの姿**：名指しが無ければ `ambiguous` と候補を返す（`crates/cpt-services/src/uses.rs` の `resolve`）。モデルは [capability_use.py](../../formal/boundaries/capability_use.py) と [capability_call.py](../../formal/projects/capability_call.py)。
- **出典**：[capability-use-concept.md](../notes/capability-use-concept.md)
