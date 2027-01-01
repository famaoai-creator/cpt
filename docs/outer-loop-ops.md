# Goal-Driven Outer Loop（`cpt-ops`）の設計

CPT のコア（`src/`）を変更せず、セッション外（Control Plane）から複数コンパートメントの運用・収束・自己修復・改善起票を回すための拡張アーキテクチャです。

## 1. なぜ「特権コンパートメント」ではなく Outer Loop 拡張か

- **Data Plane と Control Plane の分離**: 下位コンパートメントが扱うメール・議事録・PR 本文などの非信頼入力にはプロンプトインジェクションの危険があります。Outer Loop の観測対象を `cpt label show` / `cpt intake status` / `cpt loop list` / `cpt hold list` / `cpt work list` / `cpt act list` / `cpt autonomy digest` などの**構造化メタデータのみ**に限定することで、下位の本文汚染から運用権限を守ります。
- **セッション境界の維持**: `cpt-ops` は常に `cpt run` セッション外で動作し（`cpt.require_operator`）、`autonomy.toml` に人が明示登録した `live` ルール（`schedule`, `config`, `dispatch`, `unhold`, `new`）の範囲でのみ自律実行します。`NEVER` 領域（`policy`, `ratify`, `ext`, `admin`）は人限定のままです。

## 2. アーキテクチャ

```text
人（端末 / Console / Slack）
  │  自然言語ゴール（例: 1時間おきにメール確認して振り分け / ブラウザで稟議承認）
  ▼
cpt-ops say（Planner）
  ├─ 決定論的 JA/EN コンパイラ（オフライン・常時利用可能）
  └─ 任意: 読み取り専用 LLM プランナー（read-only:<c>:<role>、メタデータ JSON のみ入力）
  │  └─ 型付きアクション列（cpt.ops-plan/1）+ DesiredState を生成
  ▼
Operator Store（cpt store, ext = "ops", scope = "operator", tree_local = true）
  │  Goal 台帳・修復回数・起票済みフィンガープリント・CAS リース
  ▼
cpt-ops tick --live（Reconciler + 3-Class Self-Healer）
  ├─ [収束] loops.toml（cpt config put → cpt ext accept --sha256）、schedule、work open を冪等に適用
  ├─ [修復] Class 1（自動修復）/ Class 2（software-factory へ改善起票）/ Class 3（人へエスカレーション）
  └─ [改善] autonomy digest から shadow 規則の live 昇格候補を抽出・提案
```

- **Operator Store（`cpt store`, `ext = "ops"`, `scope = "operator"`, `tree_local = true`）**: Goal 台帳・修復回数・起票済みフィンガープリント・排他リースを CAS マージで保持し、`tick` と `say` / `pause` の並行更新で変更を失いません。
- **Console 連携**: 動的パネル（`cpt-ops panel`、`ja` / `en` 対応）と設定フォーム（`projects/ops/console.form.json` + `cpt-ops check-settings`）を提供します。

## 3. 安全不変条件

1. **書き込みの結果を確認してから操作する**。`cpt act list` が失敗した場合や応答が不完全な場合、`say` と `tick` は業務操作を止め、確認を求めます。目標の保存と通知は継続します。`requires_settlement` が真の区画では新規 Work、再実行、hold 解除、ループの設定・登録などを止めます。全区画に関わる intake と watch の登録も停止します。旧版の応答では `outcome` と `next` を使います。確認済みで `requires_settlement` が偽なら再開できます。
2. **禁止スコープ・抜き取り不同意の自動 `unhold` 拒否**: `all`、`decision:unhold`、`rule:`、人（`by = "person:..."`）が置いた hold、および人の抜き取り不同意（`disagreed`）による `breaker` hold は自動解除しません。`by = "breaker"` かつ設定で許可されたスコープ（既定 `["loop:"]`）で不同意由来でないもののみ対象です。
3. **コマンド直接生成の禁止**: プランナーが返せる行動は閉じた 9 種類の `PlanAction`（`ensure_compartment`, `ensure_intake_schedule`, `ensure_loop`, `ensure_loop_schedule`, `dispatch_intake_drop`, `open_work`, `repair_and_retry`, `file_improvement_issue`, `ask_person`）だけです。LLM プランナー出力は入口で `RepairAndRetry` / `FileImprovementIssue` を拒否し、識別子とパスを検査します。
4. **権限不足の安全な降格**: `autonomy.toml` に該当ルールがない・shadow モード・`people_only` / `refused` が返った場合はクラッシュせず `NeedsPerson` 状態として記録・通知します。

関連: [projects/ops/README.md](../projects/ops/README.md) · [core-model.md](core-model.md) · [reference/autonomy.md](reference/autonomy.md) · [outer-loop-ops-improvement-plan.md](development/notes/outer-loop-ops-improvement-plan.md)
