---
type: decision
state: accepted
checked: 2027-01-01
---
# 契約で受け取った情報は読む側の人の申告でバックアップに入れ、破棄は写しにも届かせる

- **理由**：cpt は人ごとに動き、守られたかを後からの検査で確かめる作りなので、それに揃える。申告は「持ってよい」ことの根拠で、契約が終わったあとまで持つ根拠にはならない。
- **採らなかった案**：持ち主の事前の同意（契約の `backup = true`）を必ず求めること。
- **いまの姿**：持ち主の `backup = false` は申告に勝つ。統制パックの `backup_requires_owner_consent` で、規則が作る世代に持ち主の同意を必須にできる。契約の情報は世代の中で契約ごとに分けて置き、`cpt agreement dispose` がその部分を消す。届かない写しは `backups.unreached` に出す。実装は [src/backup.rs](../../../src/backup.rs) と [src/dispose.rs](../../../src/dispose.rs)、仕様は[バックアップ](../../reference/lifecycle.md#backup)、モデルは [A12](../../formal/autonomy/a12_backup_dispose.py)。
- **出典**：[バックアップと復元](../notes/compartment-backup-restore-concept.md)
