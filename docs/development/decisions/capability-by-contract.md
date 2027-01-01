---
type: decision
state: accepted
checked: 2027-01-01
---
# ほかの拡張の機能は製品名でなく約束の名前で指し、使う側の宣言を人の許可とする

- **理由**：製品を名指しすると、入れ替えのたびに全員の設定を直すことになる。宣言を省けるようにすると、拡張を入れただけで会議の文字起こしなどが始まる。
- **採らなかった案**：足りない拡張を自動で入れること。登録と別の「対応一覧」ファイル（受け入れの対象が2つになり、食い違う）。キットの `[requires]` に約束の名前を書いて兼ねること。
- **いまの姿**：登録ファイルの `[cpt.provides]` と `[cpt.uses]`（`crates/cpt-services/src/uses.rs`、`src/ext/uses.rs`）。セッションの案には書けない（`src/proposal.rs`）。仕様は [extending.md](../../extending.md)、テストは `tests/ext_uses.rs`。
- **出典**：[capability-use-concept.md](../notes/capability-use-concept.md)
