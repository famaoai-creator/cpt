---
type: decision
state: accepted
checked: 2027-01-01
---
# `cpt read` は読むだけにし、文書を書く操作は `cpt document` に分ける

- **理由**：読むことと書くことを、判定と監査の上で分けておくため。
- **いまの姿**：書く操作は [`src/document.rs`](../../../src/document.rs) が判定・監査つきで実行し、変換は [`crates/cpt-document`](../../../crates/cpt-document/src/command.rs) の純粋な関数が行う。使い方は [文書の仕様](../../reference/media.md#document)。
- **出典**：[document-media-port-plan.md](../notes/document-media-port-plan.md)
