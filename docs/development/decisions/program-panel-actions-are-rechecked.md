---
type: decision
state: accepted
checked: 2027-01-01
---
# 拡張パネルの操作は、Console がパネルを動かし直して確かめ、人の許可は渡さない

- **理由**：画面から届いた内容は信用しないため。窓口に話すなどの操作は cpt のコマンドではなく、拡張のものなので、別の入口が要る。
- **いまの姿**：いまもその操作が出ていて、宣言された欄だけが届いたときに実行する（`projects/console/src/actions.rs` の `program_input`）。`CPT_CONSOLE_GRANT` は渡さない。テストは `projects/console/tests/extension.rs` の `a_program_panel_s_own_action_runs_only_as_the_panel_offers_it_now`。仕様は [projects/console/README.md](../../../projects/console/README.md)「表示 `board` と、拡張パネル自身の操作」。
- **出典**：[console-day-ui.md](../notes/console-day-ui.md)
