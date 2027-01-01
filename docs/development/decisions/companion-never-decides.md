---
type: decision
state: accepted
checked: 2027-01-01
---
# コンパニオンは見た目だけを持ち、承認も権限の変更もしない

- **理由**：中核の境界と統制を緩めずに、親しみやすい表現だけを足すため。
- **いまの姿**：状態は読み取り専用の `cpt` コマンドだけで読む（`projects/companion/src/source.rs`）。対象の区画か `all` に保留がある間は、音声が届いても `phase = "held"`・`mouth = 0` にする（`projects/companion/src/bridge.rs`、[companion_presentation.py](../../formal/projects/companion_presentation.py)）。仕様は [projects/companion/README.md](../../../projects/companion/README.md)。
- **出典**：[companion-concept.md](../notes/companion-concept.md) §1、§6
