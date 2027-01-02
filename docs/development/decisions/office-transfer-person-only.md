---
type: decision
state: accepted
checked: 2027-01-01
---
# `solo-office` の振込の承認は本人だけにし、規則に任せない

- **理由**：差し替えられた口座は、確認役の AI も見落とすため。
- **いまの姿**：承認の質問は `person_only` で、`pay file` は端末からの答え（`via = "terminal"`）だけを承認とみなす。`what = ["reserved"]` の規則が答えても、振込データは作らない（[`kits/solo-office/bin/office.py`](../../../kits/solo-office/bin/office.py)、[説明](../../../kits/solo-office/README.md)）。支払いの台帳を通しても同じ。
- **出典**：[payment-concept.md](../notes/payment-concept.md)
