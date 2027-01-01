---
type: decision
state: accepted
checked: 2027-01-01
---
# desk のまとめ役は、スレッドを報告のターンでは閉じられない

- **理由**：実モデルの評価で、まとめ役が仕上がったスレッドを報告のターンで閉じがちだった。契約の文言だけでは止まらなかった。
- **いまの姿**：報告に答えるターンの `close` は desk が断り、スレッドは続きの依頼のために開いたまま残る（`projects/desk/src/main.rs`）。例外として、版が古いと確認できた改善用スレッドは `tick` が閉じる（[desk_obsolete_threads.py](../../formal/projects/desk_obsolete_threads.py)）。仕様は [projects/desk/README.md](../../../projects/desk/README.md)。
- **出典**：[desk-concept.md](../notes/desk-concept.md)「評価から決めた設計」2
