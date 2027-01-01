---
type: decision
state: accepted
checked: 2027-01-01
---
# 規則の判断が確定した後に置かれた hold は、その判断を取り消さない

- **理由**：判断が hold より先のため。
- **いまの姿**：hold は以降の判断に効く。`record` は autonomy のロックの中で hold を確かめてから確定する（[`src/autonomy/decide.rs`](../../../src/autonomy/decide.rs)、[前提](../../formal/autonomy/README.md)）。
- **出典**：[formal-handoff.md](../notes/formal-handoff.md)
