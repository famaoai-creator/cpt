---
type: decision
state: accepted
checked: 2027-01-01
---
# 知識の欠けの知らせは、コンパートメントの `inbox/flags/` だけで受ける

- **理由**：Kyberion では、候補を捕まえる場所が9か所、キューが4本に散り、移すたびに取りこぼしが見つかったため。
- **いまの姿**：セッションは MCP ツール `flag_knowledge`（`src/knowledge.rs`）、人の訂正は `kits/knowledge-factory/bin/correction-flags.py` から同じ場所に入る。仕様は [知識](../../reference/records.md#knowledge)、テストは `tests/knowledge_flags.rs`。
- **出典**：[knowledge-factory-plan.md](../notes/knowledge-factory-plan.md)
