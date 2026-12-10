# cpt

変更する前に [docs/development-policy.md](docs/development-policy.md) を読み、従ってください。要点：

- ツール固有の実装は、アダプター、WASM、seam、ワーカー契約などの拡張の入口を通します。中核（`src/`）に直接書きません。
- 人の判断は `autonomy.toml` の規則で AI に任せられるようにします。人だけの操作は増やしません。必須の統制は統制パックや Cedar の forbid で締めます。
- 中核の外（`projects/`、拡張、外部のプログラム）は、必ず中核が提供する連携機能（`cpt` コマンド、`cpt_client`、MCP ツール、アダプター・WASM・seam の ABI、スキーマ）を通してアクセスします。足りなければ、迂回せずに中核へ一般的な連携機能として足します。
- 変更ごとにテストを足し、`cargo fmt --all`、`cargo test`、`cargo clippy --all-targets`、README の更新を済ませます。
- 並行・時刻・状態の遷移・境界や権限に関わる変更は、`docs/formal` のモデルを直すか足して、モデル検査を通します。
