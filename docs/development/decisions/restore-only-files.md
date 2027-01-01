---
type: decision
state: accepted
checked: 2027-01-01
---
# 復元で巻き戻すのはファイルだけで、監査ログと時計は戻さない

- **理由**：cpt は時刻と監査ログを「戻らないもの」として使う。古い監査ログで上書きすると、その後の引き渡し・受領・契約の終了・破棄の記録が消える。
- **いまの姿**：復元は監査ログに行を足して記録する。破棄した契約の情報は戻さず、契約の情報を含むファイルには印を付け直す。監査ログの写しを置けるのは、まだログの無いツリーだけ（`cpt audit restore`、人だけ）。実装は [src/restore.rs](../../../src/restore.rs)、仕様は[ライフサイクル](../../reference/lifecycle.md)の「復元」、テストは [tests/restore.rs](../../../tests/restore.rs)。
- **出典**：[バックアップと復元](../notes/compartment-backup-restore-concept.md)
