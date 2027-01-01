---
type: decision
state: accepted
checked: 2027-01-01
---
# cpt-ops の LLM プランナーは、決まった種類の行動だけを返し、修復と改善の起票は指示できない

- **理由**：記録なし（安全不変条件として書かれている）。
- **いまの姿**：行動は閉じた型 `PlanAction`。LLM の答えは入口で `repair_and_retry` と `file_improvement_issue` を断り、名前・パス・プログラムを検査する（`projects/ops/src/planner.rs` の `parse_llm_plan`）。テストは `projects/ops/tests/unit_ops.rs` の `llm_plan_parser_validates_actions_and_paths_strictly`。仕様は [outer-loop-ops.md](../../outer-loop-ops.md) §3。
- **出典**：[outer-loop-ops-improvement-plan.md](../notes/outer-loop-ops-improvement-plan.md) 2.3
