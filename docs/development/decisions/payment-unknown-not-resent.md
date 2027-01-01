---
type: decision
state: accepted
checked: 2027-01-01
---
# 結果の分からない支払いは再送せず、別の手段へも自動で切り替えない

- **理由**：中核は結果の分からない `act` を自分でやり直さないので、それに合わせる。
- **採らなかった案**：同じ ID なら安全に送り直せる手段での再送。手段の自動選択。
- **いまの姿**：手段に頼む前に `running` を記録し、分からなければ `unknown` にする。次の試行は、始まっていない、または払われていないと確かめた後だけ。手段は人が決める（[`projects/payment/src/ledger.rs`](../../../projects/payment/src/ledger.rs)、[モデル](../../formal/projects/payment_submission.py)）。
- **出典**：[payment-concept.md](../notes/payment-concept.md)
