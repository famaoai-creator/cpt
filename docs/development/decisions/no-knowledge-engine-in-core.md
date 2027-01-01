---
type: decision
state: accepted
checked: 2027-01-01
---
# 中核に知識エンジン、知識グラフ、オントロジーを作らない

- **理由**：Kyberion では、概念で引く検索がキーワード検索に勝ったのは、概念の ID を事前に与えたときだけで、実データでの効果も確かめられていないため。
- **いまの姿**：中核の知識は Markdown のメモと skills（`src/knowledge.rs`、`src/skills.rs`）。リンクのグラフと概念による抜粋は、中核の外の [projects/knowledge](../../../projects/knowledge/README.md) にある。
- **出典**：[knowledge-factory-plan.md](../notes/knowledge-factory-plan.md)
