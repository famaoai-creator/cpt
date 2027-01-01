---
type: decision
state: accepted
checked: 2027-01-01
---
# 中核に「支払い」を入れず、払い方はコネクタにして必ず `act` の判断を通す

- **理由**：外への書き込みは `act` の1つに集まっており、別に作ると hold、鍵、案件との結び付きを2回書くことになる。`uses` の呼び出しは1回ごとの `act` の判断を通らない。
- **採らなかった案**：中核の新しい判断 `pay`。手段を `[cpt.provides]` にすること。
- **いまの姿**：依頼・状態・二重払いの防止は [`projects/payment`](../../../projects/payment/README.md)、手段は `cpt.payment-method/1` を守るコネクタ。台帳を通さない呼び出しは接続の `asked_by` で断る（[書き込みの判断](../../reference/process.md)）。
- **出典**：[payment-concept.md](../notes/payment-concept.md)
