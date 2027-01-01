---
type: decision
state: accepted
checked: 2027-01-01
---
# キットは許可を持ち込まず、要るものを要求として示すだけにする

- **理由**：市場から来たキットも安全に扱うための根幹で、緩めない。
- **いまの姿**：ラベル、接続の `effects`、規則は要求として示し、採るかどうかはキットの外の判断で決まる（`cpt kit status`、`cpt kit adopt`）。実装は [src/kit.rs](../../../src/kit.rs)、仕様は[工程とキット](../../reference/process.md)の「キット：仕事のやり方をまとめて入れる」。
- **出典**：[キットの個人化と市場](../notes/kit-sharing-concept.md)
