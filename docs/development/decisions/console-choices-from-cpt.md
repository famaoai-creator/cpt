---
type: decision
state: accepted
checked: 2027-01-01
---
# Console の設定の選択肢は cpt の答えから取り、画面に持たない

- **理由**：エージェント・モデル・エフォートの候補を画面に直書きしていたため、Claude のモデルしか出なかった。モデル表も中核に直書きされ、開発ポリシー §1 に反していた。
- **採らなかった案**：モデルに自由文の説明を付ける（翻訳されず、古くなる）。
- **いまの姿**：`cpt agents`（`cpt.agents/1`、`src/context.rs` の `agents`）が、アダプターの表と `models.toml` を合わせて返す。モデルの区分は閉じた値 `fast`・`balanced`・`deep`（`crates/cpt-adapter/src/lib.rs` の `TIERS`）。仕様は [projects/console/README.md](../../../projects/console/README.md)「設定の画面」。
- **出典**：[console-ux-design.ja.md](../notes/console-ux-design.ja.md) §1、§5.1
