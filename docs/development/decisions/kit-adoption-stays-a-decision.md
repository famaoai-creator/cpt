---
type: decision
state: accepted
checked: 2027-01-01
---
# キットの採用は全自動にせず、コンパートメントの別のひな形も作らない

- **理由**：キットの要求は権限を広げるので、何を許すかの判断は残す。働き方のひな形はキットが既に担い、別に作ると同じことをする2つ目の経路になる。
- **採らなかった案**：`cpt new --kit` のような新しいひな形の仕組み。中核の対話式の設定ウィザード。
- **いまの姿**：`cpt kit adopt`（`src/kit.rs`）がマージと提案だけを行う。ラベルを広げられるのは、人か `what = ["widen"]` の規則。仕様は [工程のリファレンスの「キット」](../../reference/process.md)、テストは `tests/kit.rs` と `tests/meeting_minutes_kit.rs`。
- **出典**：[compartment-config-simplification-plan.md](../notes/compartment-config-simplification-plan.md)
