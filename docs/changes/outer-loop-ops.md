# Goal-Driven Outer Loop（`cpt-ops`）の収束・安全境界・コンソール統合を強化しました

`projects/ops`（`cpt-ops`）について、実環境での収束性・並行更新安全性・3 クラス自己修復の安全境界・`cpt-console` 連携・入力検査を強化しました。

## 変更内容

- **実コマンド連携と冪等性の修正**:
  - `RetryWork` で `cpt work run --compartment <c> <id>` を渡し、`delivered` や `waits` 待機中のワークを再投入しないようにしました。
  - `EnsureIntakeSchedule` で `cpt intake schedule install --every <seconds>s` を渡し（`docs/core-surface.md` に `intake --every` を追記）、`RealCptBackend::open_work` で `--ref` とともに `--source-sha256` を渡すようにしました。
  - `cpt-ops init-snippets` の `[loop.ops-outer]` を `--settings` 形式に統一し、`ext/ops.toml` が定期実行でも読み込まれるようにしました。
  - `say --dry-run` で台帳に保存されないよう修正し、同一 `tick` 内の複数 `EnsureLoop` の `sha256` 更新、`intake_drops` の重複排除、回復時の `repair_counts` リセット、`agreed_in_a_row` / `shadowed_by` による shadow 規則昇格判定を導入しました。
- **安全境界と CAS 状態管理**:
  - `cpt store` の `ledger/state` 保存を `load_versioned` + `cas_state`（`update_state`）に変更し、`tick` と `say` / `pause` / `complete` の並列更新による上書き消失を防ぎます。
  - 人の抜き取り不同意に由来する `breaker` hold を Class 1 自動 `unhold` 対象から除外し、`unknown` / 未確定 `act` がある区画の `OpenWork`・`UnholdScope`・`ReinstallLoopSchedule`・`RetryWork` を停止します。
  - 読み取り専用 LLM プランナー出力の検証を厳格化し、`RepairAndRetry` / `FileImprovementIssue` の拒否と識別子・パス検査を追加しました。
- **コンソール統合・入力境界・形式検証**:
  - `cpt-ops panel` を `cpt.panel/1` 準拠の `badges` 配列・数値 `badge`・`ja` / `en` 対応に更新し、`projects/ops/console.form.json` と `cpt-ops check-settings`（`cpt.settings-check/1`）を追加しました。
  - `goal_text`・`Settings`・標準入力の上限と `cpt_client::name` 検査を徹底し、形式検証モデル [docs/formal/projects/ops_reconcile_safety.py](../formal/projects/ops_reconcile_safety.py) を追加しました。

## 必要な対応

- 既存の `loops.toml` で `[loop.ops-outer]` を `--cpt ... --root ...` で登録している場合は、`--settings <abs-cpt>` に変更すると `ext/ops.toml` の設定が有効になります。
- 詳しい仕様・手順は [docs/outer-loop-ops.md](../outer-loop-ops.md) と [projects/ops/README.md](../../projects/ops/README.md) を参照してください。
