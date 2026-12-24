# SQLite と serde_json を、既知の脆弱性が直った版に上げた

- `Cargo.lock` が固定していた `libsqlite3-sys` 0.30.1 と `serde_json` 1.0.154 には、RustSec に登録された脆弱性がありました（RUSTSEC-2026-0459、RUSTSEC-2026-0649、RUSTSEC-2026-0650、RUSTSEC-2026-0659）。`rusqlite` 0.44（`libsqlite3-sys` 0.41.0）と `serde_json` 1.0.157 に上げました。
- `cpt` に組み込まれる SQLite が新しくなります。ストア、監査ログの索引、usage のクエリが読むデータベースは、これまでどおり開けます。移行は要りません。
- ストアを開くとき、上限・authorizer・クエリの期限を設定できなければエラーになります。これまでは設定の結果を見ていませんでした。
