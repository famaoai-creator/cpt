---
type: decision
state: accepted
checked: 2027-01-01
---
# 外への書き込みは1か所で判断し、その場か後かの2通りで届ける

- **理由**：安全な書き込みまで封筒で待たせると、書き込みのたびにセッションが終わり、自律の一番の摩擦になる。判断の場所が1つなので、統制と記録は弱くならない。
- **採らなかった案**：すべての書き込みを封筒にして待たせること。
- **いまの姿**：`src/act.rs`。live の規則が鍵なしで決めればその場で、ほかは `out/act/` の封筒で待つ。仕様は [cpt act](../../reference/process.md#act)、テストは `tests/act.rs`。
- **出典**：[case-draft.md](../notes/case-draft.md)
