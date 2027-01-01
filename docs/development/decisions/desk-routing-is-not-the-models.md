---
type: decision
state: accepted
checked: 2027-01-01
---
# どのコンパートメントの窓口に渡すかは、モデルではなく cpt-desk が決める

- **理由**：記録なし。コンパートメントのあいだでは何も渡さない、という決まりと組で書かれている。
- **いまの姿**：手がかりは `--to`、先頭の `@名前`、いるフォルダ。食い違えば断り、なければ聞き返す（`projects/desk/src/main.rs` の `route`）。チャンネルの発言は、そのチャンネルを持つ窓口の設定（`channels`）で決まる。モデルは [f10_desk_front.py](../../formal/projects/f10_desk_front.py)。仕様は [projects/desk/README.md](../../../projects/desk/README.md)「いくつものコンパートメントを1つの窓口で」。
- **出典**：[desk-concept.md](../notes/desk-concept.md)
