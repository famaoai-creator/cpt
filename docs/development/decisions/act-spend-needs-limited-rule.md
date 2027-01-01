---
type: decision
state: accepted
checked: 2027-01-01
---
# 金額を宣言した書き込みは、上限と相手先を書いた規則だけが決める

- **理由**：前から書いてあった広い `act` の規則が、黙って支払いを始めないため。
- **採らなかった案**：規則ごとの累計（規則を書き直すと0に戻り、手段を分けると上限を増やせる）。
- **いまの姿**：`connections.toml` の `spend` が金額の場所を宣言し、`autonomy.toml` の `spend` が上限を書く（[仕様](../../reference/autonomy.md)）。累計は区画と通貨ごとに、判断を記録するロックの中で数え、失敗しても戻さない（[`src/spend.rs`](../../../src/spend.rs)、[モデル](../../formal/autonomy/spend_limit.py)）。
- **出典**：[payment-concept.md](../notes/payment-concept.md)
