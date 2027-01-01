---
type: decision
state: accepted
checked: 2027-01-01
---
# ラベルの直接編集は信頼する管理者の操作とし、ロックと監査の保証は CLI 経由の変更に限る

- **理由**：記録なし。
- **いまの姿**：人がエディタで書き換えるとロックを通らず、`set` と重なると反例がある（C3）。受容した制約として [boundaries](../../formal/boundaries/README.md) に残している。セッションには管理領域への書き込みを許さない。
- **出典**：[formal-handoff.md](../notes/formal-handoff.md)
