---
type: decision
state: accepted
checked: 2027-01-01
---
# 案件を進める事実は出どころを宣言し、主張だけの事実は終わりの状態へ向かう辺にしか使わない

- **理由**：辺を人の代わりに進めるのは事実なので、出どころを偽れないことが、任せられる範囲を決めるため。
- **採らなかった案**：LLM の「できた」やエンジン自身の主張を原因として認めること。
- **いまの姿**：宣言の `from` が `source:<id>`・`person`・`any` を分け、`any` の事実は `asserted`、名指しした規則がプログラムに記録させた `person` の事実は `delegated` になる。どちらも終わりの状態へ向かう辺だけに使える（`src/matter.rs`、`crates/cpt-work/src/process.rs`）。セッションからは記録できない。仕様は [工程](../../reference/process.md#matter)、テストは `tests/matter.rs`。
- **出典**：[case-draft.md](../notes/case-draft.md)
