---
type: decision
state: accepted
checked: 2027-01-01
---
# 質問に答えても、作業の担当や権限は移らず、任意の AI に Queue 全体は見せない

- **理由**：記録なし（共有の単位を、回答を待つ1つの問いと決めている）。
- **採らなかった案**：任意の AI に Queue 全体の閲覧や回答を許す機能。
- **いまの姿**：セッションは自分の質問の回答だけを読む。誰がどの規則で答えたかは `answer_source` に出る（`src/mcp.rs`、`src/queue.rs`）。仕様は [Queue](../../reference/queue.md#ask)、テストは `tests/autonomy_cli.rs`。
- **出典**：[actor-delegation-concept.md](../notes/actor-delegation-concept.md)
