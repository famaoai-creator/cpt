---
type: decision
state: accepted
checked: 2027-01-01
---
# cpt-ops は、結果の分からない書き込みがある区画を自動で動かさない

- **理由**：記録なし（安全不変条件として書かれている）。
- **いまの姿**：未確定の書き込みがある区画では、作業の開設と再実行、保留の解除、ループの登録を止めて人に確認する。書き込みの一覧が読めないときは業務操作をすべて止める（`projects/ops/src/reconcile.rs`、`projects/ops/src/repair.rs`）。人が置いた保留と、人の不同意による保留は自動で解かない。モデルは [ops_reconcile_safety.py](../../formal/projects/ops_reconcile_safety.py)。仕様は [outer-loop-ops.md](../../outer-loop-ops.md) §3。
- **出典**：[outer-loop-ops-improvement-plan.md](../notes/outer-loop-ops-improvement-plan.md) 2.2
