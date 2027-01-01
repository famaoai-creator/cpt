---
type: decision
state: accepted
checked: 2027-01-01
---
# desk のまとめ役は書かず、JSON の計画だけを返し、desk が確かめて実行する

- **理由**：記録なし（「書かない役割」とすることだけが書かれている）。
- **いまの姿**：まとめ役の役割は `write = []`・`shell = false` でなければ起動のたびに断る（`projects/desk/src/main.rs` の `check_coordinator`）。テストは同じファイルの `the_coordinator_cannot_go_beyond_what_the_desk_allows`。仕様は [projects/desk/README.md](../../../projects/desk/README.md)。
- **出典**：[desk-concept.md](../notes/desk-concept.md)
