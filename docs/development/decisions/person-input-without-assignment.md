---
type: decision
state: accepted
checked: 2027-01-01
---
# 人から情報をもらうだけなら、中核に担当者管理を足さない

- **理由**：実行中の質問（`ask_person`）と、後日のメモの取り込みの2通りで、人がメモを1度渡すだけで下書きの提出まで進められたため。
- **採らなかった案**：担当の引き受け・返上・期限を Work に持たせる正式な割り当て。担当不明による重複作業、引き受けの証明、旧担当の起動拒否が必要になったときだけ再評価する。
- **いまの姿**：質問は [Queue](../../reference/queue.md#ask)、後日の取り込みは [Work](../../reference/work.md)。テストは `tests/human_input.rs` と `tests/handoff.rs`。
- **出典**：[actor-delegation-concept.md](../notes/actor-delegation-concept.md)
