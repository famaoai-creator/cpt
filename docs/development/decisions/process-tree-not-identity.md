---
type: decision
state: accepted
checked: 2027-01-01
---
# プロセスの親子関係だけでは本人性を保証しないことを、前提として受け入れる

- **理由**：記録なし。
- **いまの姿**：変数・実行中の起動・親プロセスのどれかからセッションの中と分かるか、判断できないときは断る（[`src/main.rs`](../../../src/main.rs) の `session_evidence_for`）。起動元との関係を失い、変数も消したプロセスは見分けられない（[autonomy の前提](../../formal/autonomy/README.md)、[sessions の限界](../../formal/sessions/README.md)）。
- **出典**：[formal-handoff.md](../notes/formal-handoff.md)
