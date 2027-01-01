---
type: decision
state: accepted
checked: 2027-01-01
---
# 複数のコンパートメントの学びを混ぜて全体の知識を作らない

- **理由**：記録なし（Kyberion の `wisdom:distill` のような全体の要約をしない、とだけある）。コンパートメント間の語彙の対応表は、表そのものが情報の漏れになるため作らない。
- **採らなかった案**：全体を横断する要約。語彙の対応表。
- **いまの姿**：キュレーターはコンパートメントごとに動き、common へは1件ずつ `cpt knowledge promote` で上げる。ほかのコンパートメントの印が付いたものは上がらない（`src/knowledge.rs`）。仕様は [知識](../../reference/records.md#knowledge)。
- **出典**：[knowledge-factory-plan.md](../notes/knowledge-factory-plan.md)
