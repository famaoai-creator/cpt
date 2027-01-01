---
type: decision
state: accepted
checked: 2027-01-01
---
# 中核がバックアップを書くのはふつうのフォルダだけで、暗号化やクラウドはワーカーが運ぶ

- **理由**：ツール固有のものは中核に書かず、拡張の入口から足す（[開発ポリシー](../../development-policy.md)）。
- **採らなかった案**：ワーカーの契約に `list` と `get` を持たせること。戻すときは、ワーカーの道具でフォルダに取り出してから `cpt restore` を使う。
- **いまの姿**：契約は `cpt.bundle-put/1`（`put` と `remove`）。ワーカーは `<config>/backup.toml` に sha256 付きで書く。実装は [src/put.rs](../../../src/put.rs)、同梱の例は [adapters/bundle-put-folder](../../../adapters/bundle-put-folder/)、モデルは [a14_bundle_put.py](../../formal/autonomy/a14_bundle_put.py)。
- **出典**：[バックアップと復元](../notes/compartment-backup-restore-concept.md)
