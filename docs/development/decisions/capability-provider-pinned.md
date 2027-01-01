---
type: decision
state: accepted
checked: 2027-01-01
---
# 機能を提供するプログラムは sha256 で必ず固定する

- **理由**：人のいないときに、人の権限で動くプログラムだから。ビルドし直すたびに1か所を直す手間と引き換えに、差し替わらないようにする。
- **いまの姿**：固定と違えば `changed` を返し、確かめた写しだけを動かす（`src/ext/uses.rs`、`crates/cpt-client/src/uses.rs`）。仕様は [extending.md](../../extending.md)、テストは `tests/ext_uses.rs`。
- **出典**：[capability-use-concept.md](../notes/capability-use-concept.md)
