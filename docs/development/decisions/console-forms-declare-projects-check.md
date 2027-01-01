---
type: decision
state: accepted
checked: 2027-01-01
---
# 拡張の設定フォームは表示だけを宣言し、値が正しいかはその拡張が決める

- **理由**：独自のフォームの書き方や検査を Console に置くと、正しさの基準が2つになる。フォームが直接書くと、境界の際どい書き込みの道が増える。
- **採らなかった案**：独自のフォームの書き方。フォームから運用者ファイルへ直接書く。
- **いまの姿**：フォームは JSON Schema の部分集合（`kind = "form"`、`projects/console/src/form.rs`）。保存は `cpt config put` だけを通し、`[[form]]` に `check` があれば保存の前に拡張へ尋ねる（`cpt.settings-check/1`）。仕様は [projects/console/README.md](../../../projects/console/README.md)「拡張の設定フォーム」。
- **出典**：[console-ux-design.ja.md](../notes/console-ux-design.ja.md) §5.3、§12
